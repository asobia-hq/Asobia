//! Downloads: `game.install` and (protocol 1.16, feature `installs`) Asobia's own queue,
//! `game.update`, `game.repair`, `game.uninstall`, `installs.*` and `install.changed`.
//! The rules are in `docs/spec/install.md`.
//!
//! ```text
//! game.install -> a Steam copy? Steam's own dialog (steam.rs), answer {}
//!              -> else a copy that is not installed, of a store an engine downloads:
//!                 a job of the queue (asobia-install's Scheduler), answer {job}
//! game.update / game.repair / game.uninstall -> only for a game an engine of Asobia
//!              installed (its owner), to that engine; an uninstall checks at once that the
//!              game does not run and its saves can be copied
//! the job's thread: Hooks::before (an uninstall: the copy of the saves, the game's
//!              launch lock held until the files are gone) -> the engine
//! news: install.changed for every change (the whole job), library.changed when one ends
//!       done (its owner changed); the queue in `installs.json` of the data folder
//! a launch: refused while the game has an update, a repair or an uninstall on its way
//!       (install.game_busy) or one left its files unfinished (install.files_unfinished);
//!       else every job is held at once (the launch's gate)
//! a watch thread: a launch runs -> the queue holds every job; none -> they go on
//! the gate also tells the launcher where an engine installed a game (`EngineFiles`): its
//!       saves' `<base>`, and the folder no program may run from while its files change
//! ```
//!
//! The engines: legendary for Epic games once an Epic account is signed in (`epic/`,
//! `asobia-legendary`), and in tests the fake engine or the fake legendary. A game an
//! engine still has counts as installed in the listings (`Installs::mark`).
//!
//! | File | What it holds |
//! |---|---|
//! | `mod.rs` | [`Installs`]: the methods, the hooks, the news, the watch |
//! | `steam.rs` | Steam's own download dialog |
//! | `file.rs` | the queue's file: read at the start, written whole after every change |

mod file;
mod steam;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use asobia_api::HostPath;
use asobia_install::{
    Added, Failure, Guard, Hooks, InstallEngine, Installation, Job, LaunchRefused, NotStoppable,
    Phase, Queue, Refused, Request, Saved, SavesCopy, Scheduler, Sink, Stage, Target, Timing, Verb,
    kinds,
};
use asobia_platform::opener::Opener;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{LibraryChanged, LibraryChangedEvent};
use asobia_rpc::methods::installs::{
    InstallChangedEvent, InstallJob, InstallPhase, InstallStage, InstallStarted, InstallVerb,
    InstallsListResult, UninstallParams,
};
use asobia_rpc::methods::jobs::JobId;
use asobia_rpc::methods::launch::PreSnapshotPolicy;
use asobia_rpc::methods::library::{GameSummary, InstallBlock, PlayState};
use asobia_rpc::{EventBus, RpcError};
use uuid::Uuid;

use crate::launch::{EngineFiles, EngineKeeps, LaunchGate, Launcher, UninstallCopy};
use crate::library::{EngineCopyState, Library};
use crate::log::Log;

/// How many jobs run at once on one disk.
pub const JOBS_PER_DISK: usize = 1;

/// How often the watch asks whether a launch runs.
const PLAYING_POLL: Duration = Duration::from_millis(500);

/// What the downloads need from the rest of the daemon.
pub struct InstallSetup {
    pub library: Arc<Library>,
    pub launcher: Arc<Launcher>,
    pub opener: Arc<dyn Opener>,
    pub log: Arc<Log>,
    pub data_dir: PathBuf,
    /// The engines, asked in this order (empty in a normal run, for now).
    pub engines: Vec<Arc<dyn InstallEngine>>,
}

/// The daemon's downloads; see the module docs.
pub struct Installs {
    scheduler: Scheduler,
    library: Arc<Library>,
    launcher: Arc<Launcher>,
    opener: Arc<dyn Opener>,
    log: Arc<Log>,
    /// The protocol's events, once the server is made (`Installs::set_events`).
    events: Arc<OnceLock<EventBus>>,
    watch: Mutex<Option<JoinHandle<()>>>,
    stopping: Arc<AtomicBool>,
    /// The queue's file of the last run could be neither read nor put aside, or a newer
    /// Asobia wrote it: it is not written over, so no new job is taken this run (its owner
    /// would be lost at the next start).
    file_kept: bool,
}

impl Installs {
    /// The queue of the last run, its engines and its news. Nothing runs before
    /// [`Installs::start`].
    pub fn new(setup: InstallSetup) -> Arc<Self> {
        let events = Arc::new(OnceLock::new());
        let mut keep_file = false;
        let mut queue = match file::read(&setup.data_dir) {
            file::Read::Saved(saved) => {
                let n = saved.jobs.len();
                if n > 0 {
                    setup
                        .log
                        .line(&format!("install: {n} jobs of the last run go on"));
                }
                Queue::restore(saved, JOBS_PER_DISK)
            }
            file::Read::None => Queue::new(JOBS_PER_DISK),
            file::Read::Newer => {
                keep_file = true;
                setup.log.line(
                    "install: the queue's file is of a newer Asobia; it stays as it is, and no \
                     job is taken this run",
                );
                Queue::new(JOBS_PER_DISK)
            }
            file::Read::Bad(why) => {
                keep_file = file::still_there(&setup.data_dir);
                let kept = if keep_file {
                    "it stays as it is, and no job is taken this run"
                } else {
                    "it was put aside"
                };
                setup.log.line(&format!(
                    "install: the queue's file could not be read ({why}); {kept}, the queue \
                     starts empty"
                ));
                Queue::new(JOBS_PER_DISK)
            }
        };
        // Jobs of an engine that is not there this run (turned off, or none at all) fail
        // now: they would wait "in the queue" for ever and keep the daemon from stopping.
        let engine_ids: Vec<String> = setup.engines.iter().map(|e| e.id().to_owned()).collect();
        let orphans = queue.fail_orphans(&engine_ids).len();
        if orphans > 0 {
            setup.log.line(&format!(
                "install: {orphans} jobs of the last run have no engine this run; they failed"
            ));
        }
        let sink = Arc::new(BusSink {
            library: Arc::clone(&setup.library),
            events: Arc::clone(&events),
            data_dir: setup.data_dir.clone(),
            log: Arc::clone(&setup.log),
            save_failed: AtomicBool::new(false),
            keep_file,
        });
        let hooks = Arc::new(DaemonHooks {
            launcher: Arc::clone(&setup.launcher),
            engines: setup.engines.clone(),
        });
        let scheduler = Scheduler::new(queue, setup.engines, hooks, sink, Timing::default());
        setup
            .library
            .set_engine_providers(scheduler.stores().into_iter().collect());
        setup
            .library
            .set_sign_in_providers(scheduler.stores_after_sign_in().into_iter().collect());
        Arc::new(Self {
            scheduler,
            library: setup.library,
            launcher: setup.launcher,
            opener: setup.opener,
            log: setup.log,
            events,
            watch: Mutex::new(None),
            stopping: Arc::new(AtomicBool::new(false)),
            file_kept: keep_file,
        })
    }

    /// The protocol's events, once the server exists.
    pub fn set_events(&self, events: EventBus) {
        let _ = self.events.set(events);
    }

    /// An engine's accounts changed (an Epic account signed in or out): which stores get
    /// Download is worked out again, the library is listed again, and the window hears
    /// `library.changed`.
    pub fn providers_changed(&self) {
        self.library
            .set_engine_providers(self.scheduler.stores().into_iter().collect());
        self.library
            .set_sign_in_providers(self.scheduler.stores_after_sign_in().into_iter().collect());
        if let Err(e) = self.library.refresh() {
            self.log
                .line(&format!("install: cannot read the library: {}", e.key()));
        }
        if let Some(bus) = self.events.get() {
            let _ = bus.emit::<LibraryChangedEvent>(LibraryChanged {});
        }
    }

    /// Starts the jobs of the last run and the watch of launches. Without an engine there
    /// is nothing to watch.
    pub fn start(self: &Arc<Self>) {
        if self.scheduler.engines().is_empty() {
            return;
        }
        // The watch first: the launch gate holds every job when a game starts, and only
        // the watch lets them go on when it ended. Without it, the gate is not set either
        // (else the first launch would hold every job until the daemon restarts).
        let me = Arc::downgrade(self);
        let stopping = Arc::clone(&self.stopping);
        let spawned = thread::Builder::new()
            .name("install watch".into())
            .spawn(move || {
                while !stopping.load(Ordering::Acquire) {
                    thread::sleep(PLAYING_POLL);
                    let Some(installs) = me.upgrade() else {
                        return;
                    };
                    installs
                        .launcher
                        .with_busy(|busy| installs.scheduler.set_playing(busy));
                }
            });
        let watching = match spawned {
            Ok(handle) => {
                *self.watch.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle);
                true
            }
            Err(_) => {
                self.log
                    .line("install: the watch could not start; downloads do not wait for games");
                false
            }
        };
        self.launcher.set_gate(Arc::new(Gate {
            installs: Arc::downgrade(self),
            holds: watching,
        }));
        // With the launches' slots held, so no launch slips in between (its gate holds
        // the jobs itself; a stale "nobody plays" must not undo that).
        if watching {
            self.launcher
                .with_busy(|busy| self.scheduler.set_playing(busy));
        }
        self.scheduler.pump();
    }

    /// `game.install`: Steam's own dialog for a Steam game, else a job of the queue.
    pub fn install(&self, game: &GameId) -> Result<InstallStarted, RpcError> {
        if steam::install(&self.library, self.opener.as_ref(), &self.log, game)? {
            return Ok(InstallStarted { job: None });
        }
        // A game an engine of Asobia installed and still has: no second download over it
        // (a stale window, a second one, the CLI). Installed again only once its engine no
        // longer has it.
        if self.engine_has(game) {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        }
        let copies = self
            .library
            .engine_copies(game)
            .map_err(|e| self.read_error(e))?;
        if copies.iter().any(|c| c.state == EngineCopyState::Installed) {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        }
        // Never a fresh download over files that may be there (a drive not plugged in,
        // a download that did not finish).
        let Some(copy) = copies
            .iter()
            .find(|c| c.state == EngineCopyState::NotInstalled)
        else {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        };
        let target = Target {
            provider: copy.provider.clone(),
            external_id: copy.external_id.clone(),
        };
        let Some((engine, disk)) = self.scheduler.engine_for(&target, Verb::Install) else {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        };
        self.submit(
            game,
            target,
            Verb::Install,
            engine,
            disk,
            SavesCopy::Required,
        )
    }

    /// `game.update` and `game.repair`.
    pub fn update(&self, game: &GameId, verb: Verb) -> Result<InstallStarted, RpcError> {
        let (owner, disk) = self.owned(game, verb)?;
        self.submit(
            game,
            owner.target,
            verb,
            owner.engine,
            disk,
            SavesCopy::Required,
        )
    }

    /// `game.uninstall`: the checks that answer at once, then a job whose first step is
    /// the copy of the saves.
    pub fn uninstall(&self, params: &UninstallParams) -> Result<InstallStarted, RpcError> {
        let copy = match params.pre_snapshot {
            PreSnapshotPolicy::Required => SavesCopy::Required,
            PreSnapshotPolicy::AllowIncomplete => SavesCopy::AllowIncomplete,
            PreSnapshotPolicy::Skip => SavesCopy::Skip,
            PreSnapshotPolicy::Unknown => return Err(RpcError::new(codes::INVALID_PARAMS)),
        };
        let game = &params.game;
        let (owner, disk) = self.owned(game, Verb::Uninstall)?;
        if self.launcher.state_of(game) != PlayState::Idle {
            return Err(RpcError::new(codes::GAME_RUNNING));
        }
        self.launcher.check_uninstall(game, uninstall_copy(copy))?;
        self.submit(
            game,
            owner.target,
            Verb::Uninstall,
            owner.engine,
            disk,
            copy,
        )
    }

    /// `installs.list`: the `seq` first, then the state (`docs/spec/ipc.md`, "Events").
    pub fn list(&self, bus: &EventBus) -> InstallsListResult {
        let state_seq = bus.state_seq();
        InstallsListResult {
            jobs: self
                .scheduler
                .jobs_and_marks()
                .iter()
                .map(|(job, unfinished)| wire(job, start_later(&self.library, job), *unfinished))
                .collect(),
            state_seq,
        }
    }

    /// Whether a job of `kind` (any verb when `None`) of the store `provider` is on its way
    /// (not ended): a sign-out keeps the account's folder meanwhile (a download's resume
    /// data is there).
    pub fn has_active(&self, provider: &str, verb: Option<Verb>) -> bool {
        self.scheduler.jobs().iter().any(|j| {
            j.is_active() && j.target.provider == provider && verb.is_none_or(|v| j.verb == v)
        })
    }

    pub fn pause(&self, job: &JobId) -> Result<(), RpcError> {
        self.scheduler
            .pause(&asobia_install::JobId(job.0.clone()))
            .map_err(control_error)
    }

    pub fn resume(&self, job: &JobId) -> Result<(), RpcError> {
        self.scheduler
            .resume(&asobia_install::JobId(job.0.clone()))
            .map_err(control_error)
    }

    pub fn cancel(&self, job: &JobId) -> Result<(), RpcError> {
        self.scheduler
            .cancel(&asobia_install::JobId(job.0.clone()))
            .map_err(control_error)
    }

    /// Sets who installed each game (a listing page). A game its engine still has is
    /// installed, whatever its store's own files say: legendary keeps its own list, not
    /// Epic's launcher's (which the library reads), so the window offers "Check files" and
    /// "Delete from disk" for it, and no second Download. One its store does not list as
    /// installed cannot be started yet (the launch through its engine is not built):
    /// `start_later`, so the window does not promise Play.
    pub fn mark(&self, games: &mut [GameSummary]) {
        let owners = self.scheduler.owners();
        if owners.is_empty() {
            return;
        }
        for game in games {
            let owner = owners.iter().find(|o| o.game == game.id.0);
            game.installed_by = owner.map(|o| o.engine.clone());
            let still_there = owner.is_some_and(|o| {
                self.scheduler
                    .engine_disk(&o.engine, &o.target, Verb::Uninstall)
                    .is_some()
            });
            if still_there {
                let startable = game.installed;
                game.installed = true;
                game.install_block = (!startable).then_some(InstallBlock::StartLater);
            }
        }
    }

    /// Whether a job runs: the daemon then stays, with or without a window.
    pub fn busy(&self) -> bool {
        self.scheduler.busy()
    }

    /// The daemon stops: the watch ends, running jobs stop to go on at the next start.
    pub fn shutdown(&self, wait: Duration) -> bool {
        self.stopping.store(true, Ordering::Release);
        let handle = self.watch.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
        self.scheduler.shutdown(wait)
    }

    // ----- inside -------------------------------------------------------------

    /// Whether an engine of Asobia installed the game and still has it (`mark`'s test).
    fn engine_has(&self, game: &GameId) -> bool {
        self.scheduler.owner_of(&game.0).is_some_and(|o| {
            self.scheduler
                .engine_disk(&o.engine, &o.target, Verb::Uninstall)
                .is_some()
        })
    }

    /// The owner of a game for `verb`, and the disk its engine works on.
    fn owned(
        &self,
        game: &GameId,
        verb: Verb,
    ) -> Result<(asobia_install::Installation, String), RpcError> {
        if !self.library.view().games.iter().any(|g| &g.id == game) {
            return Err(RpcError::new(codes::UNKNOWN_GAME));
        }
        let Some(owner) = self.scheduler.owner_of(&game.0) else {
            return Err(RpcError::new(codes::INSTALL_NOT_OURS));
        };
        // The engine that installed it is not there this run (turned off): nobody may.
        let Some(disk) = self
            .scheduler
            .engine_disk(&owner.engine, &owner.target, verb)
        else {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        };
        Ok((owner, disk))
    }

    fn submit(
        &self,
        game: &GameId,
        target: Target,
        verb: Verb,
        engine: String,
        disk: String,
        saves_copy: SavesCopy,
    ) -> Result<InstallStarted, RpcError> {
        if self.file_kept {
            return Err(RpcError::new(codes::INSTALL_QUEUE_UNAVAILABLE));
        }
        let request = Request {
            id: asobia_install::JobId(Uuid::now_v7().to_string()),
            game: game.0.clone(),
            target,
            verb,
            engine,
            disk,
            saves_copy,
        };
        match self.scheduler.submit(request) {
            Ok(Added::New(job)) => {
                self.log
                    .line(&format!("install: a job queued ({})", verb_word(verb)));
                Ok(InstallStarted {
                    job: Some(JobId(job.0)),
                })
            }
            Ok(Added::Existing(job)) => Ok(InstallStarted {
                job: Some(JobId(job.0)),
            }),
            Err(Refused::GameBusy(job)) => {
                Err(RpcError::new(codes::INSTALL_GAME_BUSY).with("job", job.0))
            }
            Err(Refused::NotOurs) => Err(RpcError::new(codes::INSTALL_NOT_OURS)),
        }
    }

    fn read_error(&self, e: Option<asobia_store::StoreError>) -> RpcError {
        match e {
            None => RpcError::new(codes::UNKNOWN_GAME),
            Some(e) => {
                self.log
                    .line(&format!("install: cannot read the library: {}", e.key()));
                RpcError::internal()
            }
        }
    }
}

/// The launches' gate: the queue refuses a game whose files change or were left
/// unfinished, and holds the rest once a launch starts (only while the watch runs, which
/// lets them go on again). Weak: the launcher outlives nothing it should keep alive.
struct Gate {
    installs: Weak<Installs>,
    /// The watch runs: a launch may hold the jobs.
    holds: bool,
}

impl LaunchGate for Gate {
    fn check(&self, game: &GameId) -> Result<(), RpcError> {
        let Some(installs) = self.installs.upgrade() else {
            return Ok(());
        };
        installs
            .scheduler
            .launch_check(&game.0)
            .map_err(|refused| launch_refused(&refused))
    }

    fn starts(&self, game: &GameId) -> Result<(), RpcError> {
        let Some(installs) = self.installs.upgrade() else {
            return Ok(());
        };
        if !self.holds {
            return self.check(game);
        }
        installs
            .scheduler
            .launch_starts(&game.0)
            .map_err(|refused| launch_refused(&refused))
    }

    /// Where an engine of Asobia installed the game: the folder it keeps, when that is a
    /// local absolute folder that is not a root (`trust.rs`).
    fn files_of(&self, game: &GameId) -> EngineFiles {
        let Some(installs) = self.installs.upgrade() else {
            return EngineFiles::NotOurs;
        };
        let Some(owner) = installs.scheduler.owner_of(&game.0) else {
            return EngineFiles::NotOurs;
        };
        let folder = installs
            .scheduler
            .engine_folder(&owner.engine, &owner.target)
            .and_then(|p| p.to_str().map(HostPath::new))
            .filter(|dir| asobia_core::launch::usable_dir(dir, asobia_platform::host_os()));
        match folder {
            Some(dir) => EngineFiles::At(dir),
            None => EngineFiles::Unknown,
        }
    }
}

fn busy(job: &asobia_install::JobId) -> RpcError {
    RpcError::new(codes::INSTALL_GAME_BUSY).with("job", job.0.clone())
}

fn launch_refused(refused: &LaunchRefused) -> RpcError {
    match refused {
        LaunchRefused::Busy(job) => busy(job),
        LaunchRefused::Unfinished => RpcError::new(codes::INSTALL_FILES_UNFINISHED),
    }
}

/// A finished install of a game its store does not list as installed: Asobia cannot start
/// it yet (`InstallJob::start_later`).
fn start_later(library: &Library, job: &Job) -> bool {
    job.verb == Verb::Install
        && job.phase == Phase::Done
        && library
            .view()
            .games
            .iter()
            .find(|g| g.id.0 == job.game)
            .is_some_and(|g| !g.installed)
}

fn control_error(e: NotStoppable) -> RpcError {
    match e {
        NotStoppable::NotActive => RpcError::new(codes::UNKNOWN_JOB),
        NotStoppable::FilesGoing => RpcError::new(codes::INSTALL_FILES_GOING),
    }
}

fn uninstall_copy(copy: SavesCopy) -> UninstallCopy {
    match copy {
        SavesCopy::Required => UninstallCopy::Required,
        SavesCopy::AllowIncomplete => UninstallCopy::AllowIncomplete,
        SavesCopy::Skip => UninstallCopy::Skip,
    }
}

fn verb_word(verb: Verb) -> &'static str {
    match verb {
        Verb::Install => "install",
        Verb::Update => "update",
        Verb::Repair => "repair",
        Verb::Uninstall => "uninstall",
    }
}

/// A job as the protocol shows it; `start_later` as [`start_later`] says,
/// `files_unfinished` as the queue says of its game (Q9).
pub fn wire(job: &Job, start_later: bool, files_unfinished: bool) -> InstallJob {
    InstallJob {
        job: JobId(job.id.0.clone()),
        game: GameId(job.game.clone()),
        verb: match job.verb {
            Verb::Install => InstallVerb::Install,
            Verb::Update => InstallVerb::Update,
            Verb::Repair => InstallVerb::Repair,
            Verb::Uninstall => InstallVerb::Uninstall,
        },
        state: match job.phase {
            Phase::Queued => InstallPhase::Queued,
            Phase::Running => InstallPhase::Running,
            Phase::Paused => InstallPhase::Paused,
            Phase::Held => InstallPhase::Held,
            Phase::Done => InstallPhase::Done,
            Phase::Failed => InstallPhase::Failed,
            Phase::Cancelled => InstallPhase::Cancelled,
        },
        stage: (job.phase == Phase::Running).then_some(match job.stage {
            Stage::Saves => InstallStage::Saves,
            Stage::Work => InstallStage::Work,
        }),
        done_bytes: job.done_bytes,
        total_bytes: job.total_bytes,
        rate_bps: job.rate_bps.filter(|_| job.phase == Phase::Running),
        eta_s: job.eta_s().filter(|_| job.phase == Phase::Running),
        error: job.failure.as_ref().map(failure_error),
        files_going: job.files_going && job.is_active(),
        start_later,
        files_unfinished,
    }
}

/// A job's failure as the protocol's error: the code of its kind (an engine's `install.*`,
/// the copy's `saves.*` or `launch.*`), else `install.failed`. Files left in a folder name
/// it (`params.folder`, for the window only).
pub fn failure_error(failure: &Failure) -> RpcError {
    match codes::ALL.iter().find(|c| c.kind == failure.kind) {
        Some(code) => {
            let mut error = RpcError::new(*code);
            error.retryable = failure.retryable;
            if let Some(folder) = &failure.folder {
                error = error.with("folder", folder.clone());
            }
            error
        }
        None => RpcError::new(codes::INSTALL_FAILED),
    }
}

/// Before a job's engine: the game's launch lock for every job that changes an installed
/// game's files, held until the engine returned; first the copy of the saves before an
/// uninstall (`Launcher::copy_before_uninstall`), unless its files already go.
struct DaemonHooks {
    launcher: Arc<Launcher>,
    /// The scheduler's engines: whether the job's engine still keeps files of the game.
    engines: Vec<Arc<dyn InstallEngine>>,
}

impl DaemonHooks {
    /// What the job's engine keeps of the game: files, unless it surely forgot the game
    /// (`InstallEngine::forgot`: a run whose end the daemon never heard). Then its run
    /// changes no file, so its folder, gone with it, is not asked for: the engine runs and
    /// says how the job ends (an uninstall finished, an update `install.not_installed`).
    /// "Cannot tell" is files.
    fn keeps(&self, job: &Job) -> EngineKeeps {
        let forgot = self
            .engines
            .iter()
            .any(|e| e.id() == job.engine && e.forgot(&job.target));
        if forgot {
            EngineKeeps::Nothing
        } else {
            EngineKeeps::Files
        }
    }
}

impl Hooks for DaemonHooks {
    fn before(&self, job: &Job, owner: Option<&Installation>) -> Result<Option<Guard>, Failure> {
        let game = GameId(job.game.clone());
        let lock = match job.verb {
            // Files of a game that is not installed: nothing to start meanwhile.
            Verb::Install => return Ok(None),
            Verb::Update | Verb::Repair => self.launcher.lock_for_files(&game, self.keeps(job)),
            Verb::Uninstall => {
                let keeps = self.keeps(job);
                // The engine forgot the game, but the folder it last named is still there:
                // its files (and any saves in it) stayed. The engine has nothing to delete
                // and Asobia deletes nothing itself: the job says what stayed, and where,
                // and the owner goes.
                if keeps == EngineKeeps::Nothing
                    && let Some(folder) = owner.and_then(left_behind)
                {
                    return Err(Failure::gone(kinds::FILES_LEFT, Some(folder)));
                }
                // Q8: a restart goes on deleting, with no copy of a half-deleted folder. An
                // engine that keeps nothing of the game deletes nothing: no copy either.
                if job.files_going || keeps == EngineKeeps::Nothing {
                    self.launcher.lock_for_files(&game, keeps)
                } else {
                    self.launcher
                        .copy_before_uninstall(&game, uninstall_copy(job.saves_copy))
                }
            }
        };
        match lock {
            Ok(lock) => Ok(Some(Box::new(lock))),
            Err(e) => Err(Failure::new(&e.kind, e.retryable)),
        }
    }
}

/// The folder the owner's engine last named, when it is a local absolute folder that is
/// not a root and something is still there (never followed: a link there counts too).
fn left_behind(owner: &Installation) -> Option<String> {
    let folder = owner.folder.as_deref()?;
    let usable =
        asobia_core::launch::usable_dir(&HostPath::new(folder), asobia_platform::host_os());
    (usable && std::fs::symlink_metadata(folder).is_ok()).then(|| folder.to_owned())
}

/// The queue's news: `install.changed`, `library.changed` when a job ended done (or its
/// engine let the game go), and the queue's file.
struct BusSink {
    library: Arc<Library>,
    events: Arc<OnceLock<EventBus>>,
    data_dir: PathBuf,
    log: Arc<Log>,
    /// The file could not be written last time (said once in the log, not every second).
    save_failed: AtomicBool,
    /// The file of the last run could be neither read nor put aside: it is not written over.
    keep_file: bool,
}

impl Sink for BusSink {
    fn changed(&self, job: &Job, files_unfinished: bool) {
        let Some(bus) = self.events.get() else {
            return;
        };
        let _ = bus.emit::<InstallChangedEvent>(wire(
            job,
            start_later(&self.library, job),
            files_unfinished,
        ));
        match job.phase {
            // Who installed the game changed: the window lists again.
            Phase::Done => {
                self.log
                    .line(&format!("install: a job done ({})", verb_word(job.verb)));
                let _ = bus.emit::<LibraryChangedEvent>(LibraryChanged {});
            }
            Phase::Failed => {
                self.log.line(&format!(
                    "install: a job failed ({}): {}",
                    verb_word(job.verb),
                    job.failure.as_ref().map_or("?", |f| f.kind.as_str())
                ));
                // Its engine let the game go all the same (files left): its owner went.
                if job.failure.as_ref().is_some_and(|f| f.gone) {
                    let _ = bus.emit::<LibraryChangedEvent>(LibraryChanged {});
                }
            }
            _ => {}
        }
    }

    fn save(&self, saved: &Saved) {
        if self.keep_file {
            return;
        }
        match file::write(&self.data_dir, saved) {
            Ok(()) => self.save_failed.store(false, Ordering::Release),
            Err(kind) => {
                if !self.save_failed.swap(true, Ordering::AcqRel) {
                    self.log.line(&format!(
                        "install: the queue's file could not be written: {kind:?}"
                    ));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every failure kind an engine may give has a protocol error of the same key.
    #[test]
    fn each_engine_failure_is_a_protocol_error_of_its_own() {
        for kind in [
            asobia_install::kinds::NO_SPACE,
            asobia_install::kinds::CANNOT_WRITE,
            asobia_install::kinds::UNREACHABLE,
            asobia_install::kinds::FAILED,
            asobia_install::kinds::SIGNED_OUT,
            asobia_install::kinds::NOT_OWNED,
            asobia_install::kinds::NETWORK_OFF,
            asobia_install::kinds::FILES_LEFT,
            asobia_install::kinds::NOT_INSTALLED,
        ] {
            assert_eq!(failure_error(&Failure::new(kind, false)).kind, kind);
        }
        let saves = failure_error(&Failure::new("saves.scan_incomplete", true));
        assert_eq!(saves.code, codes::SCAN_INCOMPLETE.code);
        assert_eq!(
            failure_error(&Failure::new("odd.kind", false)).kind,
            "install.failed"
        );
    }
}
