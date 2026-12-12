//! `game.launch` and `jobs.cancel` (protocol 1.4): the core's launch pipeline
//! (`asobia_core::launch`, rules in `docs/spec/launch.md`) run by the daemon, one
//! thread per launch, at most one launch per game.
//!
//! ```text
//! game.launch -> Launcher::start: the game is listed, not followed already, has an
//!                installed copy of a provider in the registry, has save rules (or the
//!                caller said "skip"), and its launch lock is free -> {job}
//!   thread "launch": the pipeline with the shared adapters (asobia-launch-host)
//!     events: game.state launching / running / exiting (BusEvents)
//!   end: the library is read again (play time), the game's slot is freed,
//!        game.state idle with the play time, job.progress done | failed | cancelled
//!        (a launch that panics on the way is caught: its slot is freed, it failed)
//! jobs.cancel -> the launch's CancelFlag: stops following, never ends the game
//! ```
//!
//! | Port | Here |
//! |---|---|
//! | clock, processes | [`LaunchWorld`] (the system's; tests hand in fakes) |
//! | saves | `asobia_launch_host::VaultSaves` with [`home::DaemonHome`] |
//! | sessions | `asobia_launch_host::StoreSessions` on the daemon's open store, with the lock taken at the answer |
//! | events | [`BusEvents`]: the protocol's event bus |
//! | provider, host | the [`Providers`] registry and the daemon's `LocalHost` |
//!
//! # Map of the module
//!
//! | File | What it holds |
//! |---|---|
//! | `mod.rs` | [`Launcher`]: start, follow, cancel, the play state of each game |
//! | `providers.rs` | [`Providers`]: which provider launches a copy |
//! | `home.rs` | where the saves are (the user's rules, else `save_sources`), the restores, the device id |
//! | `errors.rs` | the pipeline's errors as protocol errors |

mod copies;
mod errors;
mod home;
mod providers;

use std::collections::HashMap;
use std::fs::File;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::{
    CopyRecord, HostApi, HostPath, InstallState, LaunchStep, LibraryProvider, ProviderId,
};
use asobia_core::launch::{
    CancelFlag, Clock, EventKind, Events, GameId as CoreGameId, LaunchEvent, LaunchOptions,
    LaunchReport, LaunchRequest, Ports, PreSnapshot, Processes, SessionState, Timings, launch,
};
use asobia_launch_host::{
    GameSaves, Gap, LockRefused, OsPlanGate, OsProcesses, StoreSessions, SystemClock, VaultSaves,
    take_game_lock,
};
use asobia_rpc::EventBus;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{
    GameStateChanged, GameStateEvent, JobProgress, JobProgressEvent, JobState,
};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::launch::{GameLaunchParams, LaunchResult, PreSnapshotPolicy};
use asobia_rpc::methods::library::{GameSummary, PlayState};
use asobia_saves::GameKey;
use asobia_store::{Store, StoredCopy};
use jiff::Timestamp;
use uuid::Uuid;

use crate::library::Library;
use crate::log::Log;
use crate::trust::TrustedRoots;

pub use copies::UninstallCopy;
pub use home::locate;
pub use providers::Providers;

use crate::save_sources::SaveSources;
use home::PlaceholderValues;

/// How long a launch waits for the first scan of the daemon (it brings the guessed save
/// rules and the account ids).
const FIRST_SCAN_WAIT: Duration = Duration::from_secs(5);

/// The method name a launch's jobs carry in `job.progress`.
pub const OPERATION: &str = "game.launch";

/// What a launch reaches outside the daemon: the clocks and the OS's processes, and how
/// long the pipeline waits for things. Tests hand in a fake clock that runs as fast as
/// the pipeline sleeps and processes that start nothing.
#[derive(Clone)]
pub struct LaunchWorld {
    pub clock: Arc<dyn Clock + Send + Sync>,
    /// Makes the processes port of one launch.
    pub processes: Arc<dyn Fn() -> Box<dyn Processes + Send> + Send + Sync>,
    /// Whether Steam runs now, given its folder: a restore into Steam Cloud's folder waits
    /// while it does (decision D27, `docs/spec/restore.md`). Read-only, never ends Steam.
    pub steam_running: SteamCheck,
    pub timings: Timings,
}

/// See [`LaunchWorld::steam_running`]. An error reads as "runs".
pub type SteamCheck = Arc<dyn Fn(&HostPath) -> Result<bool, String> + Send + Sync>;

/// The names of Steam's programs, for [`LaunchWorld::steam_running`]: also seen where the OS
/// hides a process's path, or when Steam runs from another folder.
pub const STEAM_PROGRAMS: &[&str] = &["steam.exe", "steamwebhelper.exe", "steam", "steamwebhelper"];

impl LaunchWorld {
    /// The real ones: the system's clocks and processes, the pipeline's own timings.
    pub fn system() -> Self {
        Self {
            clock: Arc::new(SystemClock::new()),
            processes: Arc::new(|| Box::new(OsProcesses)),
            steam_running: Arc::new(|dir| {
                asobia_launch_host::processes::client_running(dir, STEAM_PROGRAMS)
            }),
            timings: Timings::default(),
        }
    }
}

/// Where the launcher keeps what it needs from the rest of the daemon.
pub struct LaunchSetup {
    pub store: Store,
    pub library: Arc<Library>,
    pub host: Arc<dyn HostApi>,
    pub providers: Providers,
    pub data_dir: PathBuf,
    pub vault_dir: PathBuf,
    pub world: LaunchWorld,
    pub log: Arc<Log>,
    /// Where the saves of games without rules of the user's are (Steam Cloud, ludusavi).
    pub sources: Arc<SaveSources>,
    /// What the plans of each provider may run (`plugins.rs`): the core asks before it
    /// starts what a plan names.
    pub plan_gates: PlanGates,
    /// Which save roots of a copy the daemon takes (`trust.rs`).
    pub save_roots: TrustedRoots,
}

/// The plan gate for one copy of one provider, made when its launch starts (the store
/// client, and for Epic the launch URL, are looked up then, by the daemon itself).
pub type PlanGates = Arc<dyn Fn(&ProviderId, &CopyRecord) -> Admission + Send + Sync>;

/// What the daemon admits for one launch (`plugins.rs`): the gate of the step, and, for
/// a store whose command, folder and save roots all come from one reading of the
/// game's files (Epic's manifest), that reading, so the launch uses it for all three
/// and checks it again right before the start.
pub struct Admission {
    pub gate: OsPlanGate,
    pub bound: Option<Bound>,
}

/// One reading of a game's files: the step admitted from it, the folder to follow the
/// game by, the save roots, and how to read them again.
pub struct Bound {
    /// The folders the game is followed by (`PlanGate::tracking_dirs`).
    pub dirs: Vec<HostPath>,
    /// The save roots of the same reading: they replace the trusted roots' own reading.
    pub roots: asobia_api::SaveRoots,
    /// What was read, as text to compare (paths and the command); never logged.
    pub read: Vec<String>,
    /// Reads the game's files again, the same way.
    pub again: Box<dyn Fn() -> Option<Vec<String>> + Send + Sync>,
}

impl Admission {
    /// A gate with nothing bound (Steam, games added by hand, unknown providers).
    pub fn plain(gate: OsPlanGate) -> Self {
        Self { gate, bound: None }
    }
}

impl asobia_core::launch::PlanGate for Admission {
    fn admit(&self, step: &LaunchStep, copy: &CopyRecord) -> Result<LaunchStep, &'static str> {
        self.gate.admit(step, copy)
    }

    fn tracking_dirs(&self, _copy: &CopyRecord) -> Option<Vec<HostPath>> {
        self.bound.as_ref().map(|b| b.dirs.clone())
    }

    fn still_holds(&self, _copy: &CopyRecord) -> Result<(), &'static str> {
        match &self.bound {
            None => Ok(()),
            Some(bound) if (bound.again)().as_ref() == Some(&bound.read) => Ok(()),
            Some(_) => Err("command"),
        }
    }
}

/// What a launch asks the downloads (`install/`), with the slots held: a game whose files
/// an update, a repair or an uninstall changes is refused, and once the launch is sure to
/// start every other job is held at once.
pub trait LaunchGate: Send + Sync {
    /// Before the game's launch lock is taken: a job that holds that lock is named
    /// (`install.game_busy`) instead of `launch.busy`.
    fn check(&self, game: &GameId) -> Result<(), RpcError>;
    /// Right before the launch takes its slot: the same check again, and the hold.
    fn starts(&self, game: &GameId) -> Result<(), RpcError>;
    /// Where the files of a game an install engine of Asobia installed are. Not one by
    /// default.
    fn files_of(&self, _game: &GameId) -> EngineFiles {
        EngineFiles::NotOurs
    }
}

/// What the downloads know of where a game's files are (`install/`): the copies of its
/// saves take `<base>` from it, and the check that no program runs from the game's folder
/// looks there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineFiles {
    /// No install engine of Asobia installed it: its store's own files say where it is.
    NotOurs,
    /// An engine installed it in this folder (checked: local, absolute, not a root).
    At(HostPath),
    /// An engine installed it, but does not say where (or not in a folder that passes the
    /// checks): only the store's own folder is left, and with none, what needs the folder
    /// is refused (nobody can tell whether a program runs from it).
    Unknown,
}

/// What the engine of a job that changes a game's files still keeps of the game
/// ([`Launcher::lock_for_files`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineKeeps {
    /// Its files: no program may run from their folder, and a folder nobody knows is
    /// refused.
    Files,
    /// Nothing, for sure (`InstallEngine::forgot`: a run whose end the daemon never
    /// heard). Its run changes no file; it only says how the job ends.
    Nothing,
}

/// The daemon's launches; see the module docs.
pub struct Launcher {
    setup: LaunchSetup,
    /// The games launched or followed now, by id.
    running: Mutex<HashMap<GameId, Running>>,
    /// Told whenever a launch ends.
    ended: Condvar,
    gate: OnceLock<Arc<dyn LaunchGate>>,
}

/// One launch while it runs.
struct Running {
    job: JobId,
    cancel: CancelFlag,
    state: PlayState,
}

/// Everything a launch thread takes along.
struct Prepared {
    game: GameId,
    key: GameKey,
    title: String,
    job: JobId,
    session: Uuid,
    cancel: CancelFlag,
    pre_snapshot: PreSnapshot,
    copy: StoredCopy,
    provider: Arc<dyn LibraryProvider>,
    saves: Option<GameSaves>,
    /// Whether the launch takes copies of the saves (it has save rules).
    copies: bool,
    values: PlaceholderValues,
    lock: File,
}

impl Launcher {
    pub fn new(setup: LaunchSetup) -> Self {
        Self {
            setup,
            running: Mutex::new(HashMap::new()),
            ended: Condvar::new(),
            gate: OnceLock::new(),
        }
    }

    /// See [`LaunchGate`]; set once.
    pub fn set_gate(&self, gate: Arc<dyn LaunchGate>) {
        let _ = self.gate.set(gate);
    }

    /// See [`EngineFiles`]: what the downloads know of the game's folder.
    fn engine_files(&self, game: &GameId) -> EngineFiles {
        self.gate
            .get()
            .map_or(EngineFiles::NotOurs, |gate| gate.files_of(game))
    }

    /// `game.launch`: the checks that answer at once, then the launch on its own thread.
    pub fn start(
        self: &Arc<Self>,
        params: &GameLaunchParams,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let pre_snapshot = match params.pre_snapshot {
            PreSnapshotPolicy::Required => PreSnapshot::Required,
            PreSnapshotPolicy::AllowIncomplete => PreSnapshot::AllowIncomplete,
            PreSnapshotPolicy::Skip => PreSnapshot::Skip,
            PreSnapshotPolicy::Unknown => return Err(RpcError::new(codes::INVALID_PARAMS)),
        };
        let game = params.game.clone();
        let Some(listed) = self
            .setup
            .library
            .view()
            .games
            .iter()
            .find(|g| g.id == game)
            .cloned()
        else {
            return Err(RpcError::new(codes::UNKNOWN_GAME));
        };
        let key = GameKey::new(game.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        if self.slots().contains_key(&game) {
            return Err(RpcError::new(codes::LAUNCH_ALREADY_RUNNING));
        }
        let (copy, provider) = self.copy_to_launch(&key)?;
        // The guessed rules and the account ids come with the first scan: a launch
        // right after the daemon started waits for it a little.
        self.setup.library.wait_ready(FIRST_SCAN_WAIT, || false);
        let sources = &self.setup.sources;
        let located = home::save_rules(&self.setup.store, &self.setup.data_dir, &key, sources)
            .map_err(|m| {
                self.setup
                    .log
                    .line(&format!("launch: save rules unreadable: {m}"));
                RpcError::new(codes::LAUNCH_PREFLIGHT_FAILED)
            })?;
        // The user's word that this game keeps no saves (`game.set_no_saves`): as
        // far as this launch is concerned, nobody knows where they are, whatever
        // the rules say. A read that fails counts as "has saves": copying is the
        // side that may not be skipped by a mistake.
        let no_saves = self
            .setup
            .store
            .read(|r| r.game(&key))
            .ok()
            .flatten()
            .is_some_and(|game| game.no_save);
        let located = if no_saves { None } else { located };
        // A game played only with others keeps no saves as far as anyone knows: it starts
        // without a copy and without the question (the author, 27.11.2026). So does a game
        // the user said has none.
        let online_only = copy.provider.0 == asobia_provider_steam::STEAM_PROVIDER_ID
            && sources.online_only(&copy.record.external_id.0);
        let pre_snapshot = if located.is_none() && (online_only || no_saves) {
            PreSnapshot::Skip
        } else {
            pre_snapshot
        };
        if located.is_none() && pre_snapshot != PreSnapshot::Skip {
            return Err(RpcError::new(codes::LAUNCH_UNKNOWN_SAVE_PATHS));
        }
        let (saves, game_values) = match located {
            Some((saves, values)) => (Some(saves), values),
            None => (None, Vec::new()),
        };
        let values = PlaceholderValues {
            store_user_ids: sources.store_user_ids(&copy.provider.0),
            game: game_values,
        };
        let job = JobId(Uuid::now_v7().to_string());
        let cancel = CancelFlag::new();
        // Checked again with the slots held: two calls at once get one launch.
        let lock = {
            let mut slots = self.slots();
            if slots.contains_key(&game) {
                return Err(RpcError::new(codes::LAUNCH_ALREADY_RUNNING));
            }
            if let Some(gate) = self.gate.get() {
                gate.check(&game)?;
            }
            let lock = match take_game_lock(&self.setup.data_dir, &key) {
                Ok(lock) => lock,
                Err(LockRefused::Busy) => return Err(RpcError::new(codes::LAUNCH_BUSY)),
                Err(LockRefused::Failed(message)) => {
                    self.setup.log.line(&format!("launch: {message}"));
                    return Err(RpcError::new(codes::LAUNCH_PREFLIGHT_FAILED));
                }
            };
            // Last, so a launch refused here holds no download for nothing.
            if let Some(gate) = self.gate.get() {
                gate.starts(&game)?;
            }
            slots.insert(
                game.clone(),
                Running {
                    job: job.clone(),
                    cancel: cancel.clone(),
                    state: PlayState::Launching,
                },
            );
            lock
        };
        let session = Uuid::now_v7();
        // Without save rules no copy is taken, before or after: the window must not say so.
        let copies = saves.is_some();
        emit_state(
            bus,
            &game,
            PlayState::Launching,
            Some((session, copies)),
            Timestamp::now(),
        );
        emit_job(bus, &job, &game, JobState::Running, None, None);
        self.setup.log.line("launch: started");
        let prepared = Prepared {
            game: game.clone(),
            key,
            title: listed.title,
            job: job.clone(),
            session,
            cancel,
            pre_snapshot,
            copy,
            provider,
            saves,
            copies,
            values,
            lock,
        };
        let launcher = Arc::clone(self);
        let thread_bus = bus.clone();
        let spawned = thread::Builder::new().name("launch".into()).spawn(move || {
            let (game, job) = (prepared.game.clone(), prepared.job.clone());
            // A bug that panics must not keep the game's slot (it could never be
            // launched again, and the daemon would never leave).
            let ran = panic::catch_unwind(AssertUnwindSafe(|| {
                Arc::clone(&launcher).run(prepared, &thread_bus);
            }));
            if ran.is_err() {
                launcher
                    .setup
                    .log
                    .line("launch: the launch broke off (a bug)");
                launcher.free(&game);
                emit_state(&thread_bus, &game, PlayState::Idle, None, Timestamp::now());
                let error = RpcError::internal();
                emit_job(
                    &thread_bus,
                    &job,
                    &game,
                    JobState::Failed,
                    None,
                    Some(error),
                );
            }
        });
        if spawned.is_err() {
            self.setup.log.line("launch: the thread could not start");
            self.free(&game);
            emit_state(bus, &game, PlayState::Idle, None, Timestamp::now());
            let error = RpcError::internal();
            emit_job(
                bus,
                &job,
                &game,
                JobState::Failed,
                None,
                Some(error.clone()),
            );
            return Err(error);
        }
        Ok(JobTicket { job })
    }

    /// `jobs.cancel` of a launch: stop following. The game is never ended.
    pub fn cancel(&self, job: &JobId) -> Result<(), RpcError> {
        let slots = self.slots();
        match slots.values().find(|r| &r.job == job) {
            Some(running) => {
                running.cancel.cancel();
                Ok(())
            }
            None => Err(RpcError::new(codes::UNKNOWN_JOB)),
        }
    }

    /// What the daemon does with a game now.
    pub fn state_of(&self, game: &GameId) -> PlayState {
        self.slots().get(game).map_or(PlayState::Idle, |r| r.state)
    }

    /// Sets each game's play state (a listing page).
    pub fn mark(&self, games: &mut [GameSummary]) {
        let slots = self.slots();
        if slots.is_empty() {
            return;
        }
        for game in games {
            game.state = slots.get(&game.id).map_or(PlayState::Idle, |r| r.state);
        }
    }

    /// Whether any launch runs: the daemon then stays, with or without a window.
    pub fn busy(&self) -> bool {
        !self.slots().is_empty()
    }

    /// Runs `f` with whether any launch runs, the slots held meanwhile: no launch starts
    /// or ends between the look and what `f` does with it.
    pub fn with_busy<R>(&self, f: impl FnOnce(bool) -> R) -> R {
        let slots = self.slots();
        f(!slots.is_empty())
    }

    /// How many games run now (`running`, not just starting or ending): what keeps
    /// Steam's helpers quiet.
    pub fn running_games(&self) -> usize {
        self.slots()
            .values()
            .filter(|r| r.state == PlayState::Running)
            .count()
    }

    /// Asks every launch to stop following its game and waits up to `wait` for them to
    /// end (they close their sessions on the way out). True when none is left.
    pub fn stop_all(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut slots = self.slots();
        for running in slots.values() {
            running.cancel.cancel();
        }
        while !slots.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            slots = match self.ended.wait_timeout(slots, left) {
                Ok((slots, _)) => slots,
                Err(_) => return false,
            };
        }
        true
    }

    // ----- inside -------------------------------------------------------------

    fn slots(&self) -> MutexGuard<'_, HashMap<GameId, Running>> {
        match self.running.lock() {
            Ok(slots) => slots,
            Err(poisoned) => poisoned.into_inner(),
        }
    }

    fn free(&self, game: &GameId) {
        self.slots().remove(game);
        self.ended.notify_all();
    }

    /// The copy to launch: one the last scan still saw, playable and installed, of a
    /// provider in the registry (installed ones first, as the card shows them).
    fn copy_to_launch(
        &self,
        key: &GameKey,
    ) -> Result<(StoredCopy, Arc<dyn LibraryProvider>), RpcError> {
        let owned = key.clone();
        let copies = self
            .setup
            .store
            .read(move |r| r.copies_of_game(&owned))
            .map_err(|e| {
                self.setup
                    .log
                    .line(&format!("launch: cannot read the library: {}", e.key()));
                RpcError::new(codes::LAUNCH_PREFLIGHT_FAILED)
            })?;
        copies
            .into_iter()
            .filter(|c| {
                c.removed_at.is_none()
                    && c.record.kind.is_playable()
                    && matches!(c.record.install, InstallState::Installed(_))
            })
            .find_map(|c| self.setup.providers.get(&c.provider).map(|p| (c, p)))
            .ok_or_else(|| RpcError::new(codes::LAUNCH_NOT_LAUNCHABLE))
    }

    /// The launch thread: the pipeline to its end, then the news.
    fn run(self: Arc<Self>, launch_of: Prepared, bus: &EventBus) {
        let setup = &self.setup;
        // One reading of the store's files for the step, the folder to follow and the
        // save roots, when the store's gate has one (Epic); checked again right before
        // the start.
        let gate = (setup.plan_gates)(&launch_of.copy.provider, &launch_of.copy.record);
        // The roots the daemon checked, not the ones the provider said.
        let mut checked = launch_of.copy.record.clone();
        checked.save_roots = match &gate.bound {
            Some(bound) => bound.roots.clone(),
            None => (setup.save_roots)(&launch_of.copy.provider, &checked),
        };
        let home = home::DaemonHome::new(
            setup.store.clone(),
            &setup.data_dir,
            &setup.vault_dir,
            Some(&checked),
            &launch_of.values,
        );
        let mut saves = VaultSaves::new(&home, launch_of.saves);
        let mut sessions =
            StoreSessions::new(&setup.data_dir, launch_of.key.clone(), launch_of.title)
                .with_store(setup.store.clone())
                .with_lock(launch_of.lock);
        let mut processes = (setup.world.processes)();
        let mut events = BusEvents {
            launcher: &self,
            bus,
            game: launch_of.game.clone(),
            copies: launch_of.copies,
        };
        let ports = Ports {
            clock: setup.world.clock.as_ref(),
            processes: &mut *processes,
            saves: &mut saves,
            sessions: &mut sessions,
            events: &mut events,
            provider: launch_of.provider.as_ref(),
            host: setup.host.as_ref(),
            plans: &gate,
        };
        let request = LaunchRequest {
            game: CoreGameId(launch_of.key.as_str().to_owned()),
            session: launch_of.session,
            copy: launch_of.copy.record,
            options: LaunchOptions {
                pre_snapshot: launch_of.pre_snapshot,
                timings: setup.world.timings,
            },
            cancel: launch_of.cancel,
        };
        let report = launch(ports, request);
        let gap = saves.last_gap();
        self.finish(&launch_of.game, &launch_of.job, bus, &report, gap);
    }

    /// The end of a launch: the play time read again, the slot freed, the news sent.
    fn finish(
        &self,
        game: &GameId,
        job: &JobId,
        bus: &EventBus,
        report: &LaunchReport,
        gap: Option<Gap>,
    ) {
        let log = &self.setup.log;
        if let Err(e) = self.setup.library.refresh() {
            log.line(&format!("launch: cannot read the library: {}", e.key()));
        }
        let listed = self
            .setup
            .library
            .view()
            .games
            .iter()
            .find(|g| &g.id == game)
            .map(|g| (g.playtime_s, g.last_played));
        let (playtime_s, last_played) =
            listed.unwrap_or((report.playtime.map_or(0, |p| p.shown_seconds()), None));
        self.free(game);
        let _ = bus.emit::<GameStateEvent>(GameStateChanged {
            game: game.clone(),
            state: PlayState::Idle,
            session: None,
            since: Timestamp::now(),
            playtime_s: Some(playtime_s),
            last_played,
            copy: None,
        });
        let played_s = report.played.as_secs();
        match (report.state, &report.error) {
            (SessionState::Finished, _) => {
                let result = LaunchResult {
                    session: report.session.to_string(),
                    played_s,
                    playtime_s,
                    game_may_still_run: report.game_may_still_run,
                    after_complete: report.after.map(|a| a.complete),
                };
                emit_job(
                    bus,
                    job,
                    game,
                    JobState::Done,
                    serde_json::to_value(result).ok(),
                    None,
                );
            }
            (SessionState::Cancelled, _) => {
                emit_job(bus, job, game, JobState::Cancelled, None, None);
            }
            (_, error) => {
                let error = error
                    .as_ref()
                    .map_or_else(RpcError::internal, |e| errors::rpc_error(e, gap));
                emit_job(bus, job, game, JobState::Failed, None, Some(error));
            }
        }
        log.line(&format!(
            "launch: ended {}{}, played {played_s} s{}",
            report.state,
            report
                .error
                .as_ref()
                .map(|e| format!(" ({})", e.key()))
                .unwrap_or_default(),
            if report.game_may_still_run {
                ", the game may still run"
            } else {
                ""
            }
        ));
    }

    /// Records a new play state; true when it changed.
    fn set_state(&self, game: &GameId, state: PlayState) -> bool {
        let mut slots = self.slots();
        match slots.get_mut(game) {
            Some(running) if running.state != state => {
                running.state = state;
                true
            }
            _ => false,
        }
    }
}

/// The pipeline's events, as the protocol's: a play state that changed becomes
/// `game.state`; snapshots and notices go to the log (by kind, never their text).
struct BusEvents<'a> {
    launcher: &'a Launcher,
    bus: &'a EventBus,
    game: GameId,
    /// Sent with each state (`copy`, protocol 1.6).
    copies: bool,
}

impl Events for BusEvents<'_> {
    fn emit(&mut self, event: &LaunchEvent) {
        match &event.kind {
            EventKind::State(state) => {
                let Some(play) = play_state(*state) else {
                    // The end is told once the launch is done (`Launcher::finish`).
                    return;
                };
                if self.launcher.set_state(&self.game, play) {
                    let session = Some((event.session, self.copies));
                    emit_state(self.bus, &self.game, play, session, event.at);
                }
            }
            EventKind::Snapshot(taken) => self.launcher.setup.log.line(&format!(
                "launch: copy {} taken{}",
                taken.kind.as_str(),
                if taken.complete { "" } else { ", incomplete" }
            )),
            EventKind::Notice(note) => {
                let text = format!("{note:?}");
                let name = text
                    .split(|c: char| !c.is_ascii_alphanumeric())
                    .next()
                    .unwrap_or("");
                self.launcher
                    .setup
                    .log
                    .line(&format!("launch: notice {name}"));
            }
        }
    }
}

/// What the window shows for a state of the pipeline; `None` for the final ones.
fn play_state(state: SessionState) -> Option<PlayState> {
    match state {
        SessionState::Preparing | SessionState::Starting | SessionState::WaitingProcess => {
            Some(PlayState::Launching)
        }
        // Gone for less than the grace period: it may come back, and it still counts.
        SessionState::Running | SessionState::Exiting => Some(PlayState::Running),
        SessionState::Finalizing => Some(PlayState::Exiting),
        SessionState::Finished | SessionState::Failed | SessionState::Cancelled => None,
    }
}

/// A `game.state`; `session`: the play session and whether its launch takes copies of the
/// saves, while there is one.
fn emit_state(
    bus: &EventBus,
    game: &GameId,
    state: PlayState,
    session: Option<(Uuid, bool)>,
    at: Timestamp,
) {
    let _ = bus.emit::<GameStateEvent>(GameStateChanged {
        game: game.clone(),
        state,
        session: session.map(|(s, _)| s.to_string()),
        since: at,
        playtime_s: None,
        last_played: None,
        copy: session.map(|(_, copies)| copies),
    });
}

fn emit_job(
    bus: &EventBus,
    job: &JobId,
    game: &GameId,
    state: JobState,
    result: Option<serde_json::Value>,
    error: Option<RpcError>,
) {
    let _ = bus.emit::<JobProgressEvent>(JobProgress {
        job: job.clone(),
        operation: OPERATION.to_owned(),
        game: Some(game.clone()),
        state,
        done: 0,
        total: None,
        result,
        error,
    });
}

/// The vault of a data folder when nothing else is said (`ASOBIA_VAULT`): `vault` in it,
/// as for the command line.
pub fn default_vault_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("vault")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_window_sees_three_play_states_and_idle() {
        use SessionState::*;
        let seen: Vec<Option<PlayState>> = [
            Preparing,
            Starting,
            WaitingProcess,
            Running,
            Exiting,
            Finalizing,
            Finished,
            Failed,
            Cancelled,
        ]
        .into_iter()
        .map(play_state)
        .collect();
        use PlayState as P;
        assert_eq!(
            seen,
            [
                Some(P::Launching),
                Some(P::Launching),
                Some(P::Launching),
                Some(P::Running),
                Some(P::Running),
                Some(P::Exiting),
                None,
                None,
                None
            ]
        );
    }
}
