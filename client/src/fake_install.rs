//! Asobia's own downloads in the fake daemon (protocol 1.16, feature `installs`): the real
//! queue (`asobia-install`'s scheduler) with its fake engine, which downloads nothing.
//!
//! Zinnia Falls (Epic, owned, not installed) is the game it downloads: a few seconds of
//! made-up bytes ([`STEPS`] steps of [`tick`]), then the listing says it is installed and
//! who installed it. Its "check files" (repair) fails as a store that does not answer
//! (`install.unreachable`), so the window shows a failure in its own words. An uninstall
//! pretends to copy the saves for a moment, then removes the game. Zephyr Vale stays
//! without Download, as a daemon with no engine for it shows it (protocol 1.15).
//!
//! The Download dialog's questions (draft, feature `install_plan`): two made-up disks, D
//! ("Games", room enough) and C ("System", 2.5 GB free, too little), the folder
//! `Games\Zinnia Falls`; "Change" picks, in turn, a folder of Windows (refused: `system`)
//! and the first one again. Nothing is read from the real disks.
//!
//! The games' own network switch (`installs.download`, D11): while it is off, a download, an
//! update or a check of files fails at its start as the real engine's do
//! (`install.network_off`, retryable). A download already running goes on (the fake
//! engine does not look at the network).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;

use asobia_install::{
    Added, Failure, FakeEngine, FakeGame, Guard, Hooks, InstallEngine, Installation, Job,
    NotStoppable, Phase, Queue, Refused, Request, Saved, SavesCopy, Scheduler, Sink, Stage, Target,
    Timing, Verb, kinds,
};
use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{LibraryChanged, LibraryChangedEvent};
use asobia_rpc::methods::install_plan::{InstallPlan, PlanDisk, PlanParams, PlanSaves};
use asobia_rpc::methods::installs::{
    InstallChangedEvent, InstallJob, InstallPhase, InstallStage, InstallStarted, InstallVerb,
    InstallsListResult, UninstallParams,
};
use asobia_rpc::methods::jobs::JobId;
use asobia_rpc::methods::launch::PreSnapshotPolicy;
use asobia_rpc::methods::library::{GameSummary, Protection};
use asobia_rpc::{EventBus, RpcError};

/// The made-up Epic game the fake engine downloads.
pub const ZINNIA_ID: &str = "epic-zinniafalls-7a2c9e14b3d05f68";
/// Its id in its store.
const ZINNIA_APP: &str = "ZinniaFalls";
/// The engine's id, as `installed_by` names it.
pub const ENGINE: &str = "fake";
/// Steps of a download.
const STEPS: u32 = 40;
/// Bytes of the game.
const SIZE: u64 = 3_400_000_000;
/// What it takes on the disk once installed.
const ON_DISK: u64 = 4_100_000_000;
/// The made-up disks of the Download dialog: (id, name, free, total).
const DISKS: [(&str, &str, u64, u64); 2] = [
    ("C", "System", 2_500_000_000, 255_000_000_000),
    ("D", "Games", 128_000_000_000, 1_000_000_000_000),
];

/// How long one step takes: `ASOBIA_FAKE_INSTALL_TICK_MS`, else 100 ms (4 s a download).
fn tick() -> Duration {
    let ms = std::env::var("ASOBIA_FAKE_INSTALL_TICK_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(100);
    Duration::from_millis(ms.min(5_000))
}

/// The queue of one fake daemon.
pub struct FakeInstalls {
    scheduler: Scheduler,
    events: Arc<OnceLock<EventBus>>,
    /// Installs and uninstalls that ended done: the listing's version moves with them.
    changes: Arc<AtomicU64>,
    /// "Change" in the Download dialog, pressed so many times: odd, a folder of Windows.
    picks: AtomicU64,
    /// The disk each game's last download was started on (`installs.start`): a download
    /// started again (`game.install` after it waited, `installs.plan` without a disk) goes on
    /// there, where what was downloaded stays (the draft contract, `install_plan.rs`).
    disks: Mutex<HashMap<String, String>>,
}

impl FakeInstalls {
    pub fn new() -> Arc<Self> {
        Self::with_tick(tick())
    }

    fn with_tick(tick: Duration) -> Arc<Self> {
        let events = Arc::new(OnceLock::new());
        let engine = FakeEngine::new(ENGINE, &["epic"])
            .with_tick(tick)
            .with_game(
                ZINNIA_APP,
                FakeGame {
                    size: SIZE,
                    steps: STEPS,
                    disk: "D".into(),
                    fail: None,
                },
            );
        let changes = Arc::new(AtomicU64::new(0));
        let sink = Arc::new(BusSink {
            events: Arc::clone(&events),
            changes: Arc::clone(&changes),
        });
        let scheduler = Scheduler::new(
            Queue::new(1),
            vec![Arc::new(engine) as Arc<dyn InstallEngine>],
            Arc::new(FakeHooks {
                downloads_on: Arc::new(crate::fake_daemon::game_downloads_on),
            }),
            sink,
            Timing::default(),
        );
        Arc::new(Self {
            scheduler,
            events,
            changes,
            picks: AtomicU64::new(0),
            disks: Mutex::new(HashMap::new()),
        })
    }

    /// `installs.plan` of a game the fake engine downloads: the made-up disks, the folder,
    /// what it takes. Refused as `game.install` would be.
    pub fn plan(&self, game: &GameSummary, params: &PlanParams) -> Result<InstallPlan, RpcError> {
        if game.installed || game.install_block.is_some() || game.provider != "epic" {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        }
        if let Some(job) = self.scheduler.active_of(&game.id.0) {
            return Err(RpcError::new(codes::INSTALL_GAME_BUSY).with("job", job.id.0));
        }
        let picks = if params.pick_folder {
            self.picks.fetch_add(1, Ordering::AcqRel) + 1
        } else {
            self.picks.load(Ordering::Acquire)
        };
        let windows = picks % 2 == 1;
        let earlier = self.disk_of(&game.id.0);
        let disk = params
            .disk
            .as_deref()
            .filter(|d| DISKS.iter().any(|(id, ..)| id == d))
            .unwrap_or(earlier.as_str());
        Ok(InstallPlan {
            plan: format!("fake-plan-{disk}-{}", u8::from(windows)),
            download_bytes: Some(SIZE),
            disk_bytes: Some(ON_DISK),
            disks: DISKS
                .iter()
                .map(|&(id, name, free, total)| PlanDisk {
                    id: id.into(),
                    name: name.into(),
                    free_bytes: free,
                    total_bytes: total,
                })
                .collect(),
            disk: disk.into(),
            folder: format!(
                "{}\\{}",
                if windows { "Windows" } else { "Games" },
                game.title
            ),
            folder_refused: windows.then(|| "system".into()),
            can_pick_folder: true,
            saves: if game.protection == Protection::UnknownPaths {
                PlanSaves::Later
            } else {
                PlanSaves::Known
            },
            windows_parts: game.id.0 == ZINNIA_ID,
            accounts: Vec::new(),
        })
    }

    /// `installs.start`: the plan's token names the disk and whether the folder was refused.
    pub fn start(&self, game: &GameSummary, plan: &str) -> Result<InstallStarted, RpcError> {
        let disk = plan
            .strip_prefix("fake-plan-")
            .and_then(|rest| rest.split('-').next())
            .unwrap_or("");
        let Some(&(_, _, free, _)) = DISKS.iter().find(|(id, ..)| *id == disk) else {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        };
        if plan.ends_with("-1") {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        }
        if free < ON_DISK {
            return Err(RpcError::new(codes::INSTALL_NO_SPACE));
        }
        if let Ok(mut disks) = self.disks.lock() {
            disks.insert(game.id.0.clone(), disk.to_owned());
        }
        self.install(game)
    }

    /// The disk of the game's last download, else the made-up games' disk D.
    fn disk_of(&self, game: &str) -> String {
        self.disks
            .lock()
            .ok()
            .and_then(|disks| disks.get(game).cloned())
            .unwrap_or_else(|| "D".into())
    }

    pub fn set_events(&self, events: EventBus) {
        let _ = self.events.set(events);
    }

    /// The games with what the queue did: installed by the fake engine, or not.
    pub fn apply(&self, games: &mut [GameSummary]) {
        let owners = self.scheduler.owners();
        for game in games.iter_mut().filter(|g| g.provider == "epic") {
            if owners.iter().any(|o| o.game == game.id.0) {
                game.installed = true;
                game.installed_by = Some(ENGINE.into());
                game.install_block = None;
            } else if game.id.0 == ZINNIA_ID {
                game.installed = false;
                game.installed_by = None;
            }
        }
    }

    /// How many times the games changed (an install or an uninstall ended): the listing's
    /// version moves with it. Counted as they end, not from the jobs listed (only the
    /// last few stay listed, so that count would stop moving).
    pub fn revision(&self) -> u64 {
        self.changes.load(Ordering::Acquire)
    }

    /// `game.install` of a game the fake engine downloads.
    pub fn install(&self, game: &GameSummary) -> Result<InstallStarted, RpcError> {
        if game.installed || game.install_block.is_some() || game.provider != "epic" {
            return Err(RpcError::new(codes::NOT_INSTALLABLE));
        }
        let target = target_of(game);
        self.submit(game, target, Verb::Install, SavesCopy::Required)
    }

    /// `game.update`, `game.repair`.
    pub fn update(&self, game: &GameSummary, verb: Verb) -> Result<InstallStarted, RpcError> {
        let owner = self
            .scheduler
            .owner_of(&game.id.0)
            .ok_or_else(|| RpcError::new(codes::INSTALL_NOT_OURS))?;
        self.submit(game, owner.target, verb, SavesCopy::Required)
    }

    /// `game.uninstall`, with the daemon's checks that answer at once.
    pub fn uninstall(
        &self,
        game: &GameSummary,
        params: &UninstallParams,
    ) -> Result<InstallStarted, RpcError> {
        let copy = match params.pre_snapshot {
            PreSnapshotPolicy::Required => SavesCopy::Required,
            PreSnapshotPolicy::AllowIncomplete => SavesCopy::AllowIncomplete,
            PreSnapshotPolicy::Skip => SavesCopy::Skip,
            PreSnapshotPolicy::Unknown => return Err(RpcError::new(codes::INVALID_PARAMS)),
        };
        let owner = self
            .scheduler
            .owner_of(&game.id.0)
            .ok_or_else(|| RpcError::new(codes::INSTALL_NOT_OURS))?;
        let wants_copy = copy != SavesCopy::Skip && game.protection != Protection::Off;
        if wants_copy && game.protection == Protection::UnknownPaths {
            return Err(RpcError::new(codes::UNKNOWN_PATHS));
        }
        self.submit(game, owner.target, Verb::Uninstall, copy)
    }

    pub fn list(&self, bus: &EventBus) -> InstallsListResult {
        let state_seq = bus.state_seq();
        InstallsListResult {
            jobs: self
                .scheduler
                .jobs_and_marks()
                .iter()
                .map(|(job, unfinished)| wire(job, *unfinished))
                .collect(),
            state_seq,
        }
    }

    pub fn control(&self, action: &str, job: &JobId) -> Result<(), RpcError> {
        let id = asobia_install::JobId(job.0.clone());
        match action {
            "pause" => self.scheduler.pause(&id),
            "resume" => self.scheduler.resume(&id),
            _ => self.scheduler.cancel(&id),
        }
        .map_err(|e| match e {
            NotStoppable::NotActive => RpcError::new(codes::UNKNOWN_JOB),
            NotStoppable::FilesGoing => RpcError::new(codes::INSTALL_FILES_GOING),
        })
    }

    fn submit(
        &self,
        game: &GameSummary,
        target: Target,
        verb: Verb,
        saves_copy: SavesCopy,
    ) -> Result<InstallStarted, RpcError> {
        let request = Request {
            id: asobia_install::JobId(format!("fake-job-{}", uuid_like())),
            game: game.id.0.clone(),
            target,
            verb,
            engine: ENGINE.into(),
            disk: self.disk_of(&game.id.0),
            saves_copy,
        };
        match self.scheduler.submit(request) {
            Ok(Added::New(job) | Added::Existing(job)) => Ok(InstallStarted {
                job: Some(JobId(job.0)),
            }),
            Err(Refused::GameBusy(job)) => {
                Err(RpcError::new(codes::INSTALL_GAME_BUSY).with("job", job.0))
            }
            Err(Refused::NotOurs) => Err(RpcError::new(codes::INSTALL_NOT_OURS)),
        }
    }
}

/// A job id of its own: a counter, enough for one process.
fn uuid_like() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn target_of(game: &GameSummary) -> Target {
    Target {
        provider: game.provider.clone(),
        external_id: if game.id.0 == ZINNIA_ID {
            ZINNIA_APP.into()
        } else {
            game.id.0.clone()
        },
    }
}

/// An uninstall copies the saves for a moment; a repair of Zinnia Falls fails as a store
/// that does not answer; with the games' switch off, what would go online fails at once.
struct FakeHooks {
    downloads_on: Arc<dyn Fn() -> bool + Send + Sync>,
}

impl Hooks for FakeHooks {
    fn before(&self, job: &Job, _owner: Option<&Installation>) -> Result<Option<Guard>, Failure> {
        if job.verb != Verb::Uninstall && !(self.downloads_on)() {
            return Err(Failure::new(kinds::NETWORK_OFF, true));
        }
        match job.verb {
            Verb::Repair => Err(Failure::new(kinds::UNREACHABLE, true)),
            Verb::Uninstall if job.stage == Stage::Saves => {
                thread::sleep(Duration::from_millis(600));
                Ok(None)
            }
            _ => Ok(None),
        }
    }
}

struct BusSink {
    events: Arc<OnceLock<EventBus>>,
    changes: Arc<AtomicU64>,
}

impl Sink for BusSink {
    fn changed(&self, job: &Job, files_unfinished: bool) {
        // Counted before the news goes out: a window that lists on it sees the new version.
        if job.phase == Phase::Done && matches!(job.verb, Verb::Install | Verb::Uninstall) {
            self.changes.fetch_add(1, Ordering::AcqRel);
        }
        let Some(bus) = self.events.get() else {
            return;
        };
        let _ = bus.emit::<InstallChangedEvent>(wire(job, files_unfinished));
        if job.phase == Phase::Done {
            let _ = bus.emit::<LibraryChangedEvent>(LibraryChanged {});
        }
    }

    fn save(&self, _saved: &Saved) {}
}

fn wire(job: &Job, files_unfinished: bool) -> InstallJob {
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
        error: job.failure.as_ref().map(|f| {
            let code = codes::ALL
                .iter()
                .find(|c| c.kind == f.kind)
                .copied()
                .unwrap_or(codes::INSTALL_FAILED);
            RpcError::new(code)
        }),
        files_going: job.files_going && job.is_active(),
        start_later: false,
        files_unfinished,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zinnia_downloads_installs_and_its_repair_fails_in_words() {
        let installs = FakeInstalls::with_tick(Duration::from_millis(1));
        let mut games = crate::fake_daemon::fake_games();
        let zinnia = games.iter().find(|g| g.id.0 == ZINNIA_ID).cloned().unwrap();
        assert!(!zinnia.installed && zinnia.install_block.is_none());
        let job = installs.install(&zinnia).unwrap().job.unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while installs
            .scheduler
            .job(&asobia_install::JobId(job.0.clone()))
            .is_none_or(|j| j.phase != Phase::Done)
        {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        installs.apply(&mut games);
        let now = games.iter().find(|g| g.id.0 == ZINNIA_ID).unwrap();
        assert!(now.installed && now.installed_by.as_deref() == Some(ENGINE));
        let repair = installs.update(now, Verb::Repair).unwrap().job.unwrap();
        while installs
            .scheduler
            .job(&asobia_install::JobId(repair.0.clone()))
            .is_none_or(|j| j.phase != Phase::Failed)
        {
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(5));
        }
        let failed = installs
            .scheduler
            .job(&asobia_install::JobId(repair.0))
            .map(|j| wire(&j, false));
        assert_eq!(
            failed.and_then(|j| j.error).map(|e| e.kind),
            Some("install.unreachable".to_owned())
        );
    }

    #[test]
    fn a_plan_lists_both_disks_and_starts_only_where_it_fits() {
        let installs = FakeInstalls::with_tick(Duration::from_millis(1));
        let games = crate::fake_daemon::fake_games();
        let zinnia = games.iter().find(|g| g.id.0 == ZINNIA_ID).cloned().unwrap();
        let ask = |disk: Option<&str>, pick_folder| PlanParams {
            game: zinnia.id.clone(),
            disk: disk.map(str::to_owned),
            pick_folder,
        };
        let plan = installs.plan(&zinnia, &ask(None, false)).unwrap();
        assert_eq!((plan.disk.as_str(), plan.disks.len()), ("D", 2));
        assert!(plan.folder_refused.is_none() && plan.windows_parts);
        let on_c = installs.plan(&zinnia, &ask(Some("C"), false)).unwrap();
        assert_eq!(
            installs.start(&zinnia, &on_c.plan).unwrap_err().kind,
            "install.no_space"
        );
        let refused = installs.plan(&zinnia, &ask(Some("D"), true)).unwrap();
        assert_eq!(refused.folder_refused.as_deref(), Some("system"));
        assert!(installs.start(&zinnia, &refused.plan).is_err());
        let again = installs.plan(&zinnia, &ask(Some("D"), true)).unwrap();
        assert!(again.folder_refused.is_none());
        assert!(installs.start(&zinnia, &again.plan).unwrap().job.is_some());
        assert_eq!(
            installs.plan(&zinnia, &ask(None, false)).unwrap_err().kind,
            "install.game_busy",
            "on its way already"
        );
    }

    #[test]
    fn the_listing_version_keeps_moving_past_the_jobs_it_lists() {
        let installs = FakeInstalls::with_tick(Duration::from_millis(1));
        let games = crate::fake_daemon::fake_games();
        let zinnia = games.iter().find(|g| g.id.0 == ZINNIA_ID).cloned().unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let rounds = asobia_install::Queue::KEEP_FINISHED as u64 + 2;
        for round in 1..=rounds {
            let mut game = zinnia.clone();
            installs.apply(std::slice::from_mut(&mut game));
            let job = if game.installed {
                let params = UninstallParams {
                    game: game.id.clone(),
                    pre_snapshot: PreSnapshotPolicy::Skip,
                };
                installs.uninstall(&game, &params)
            } else {
                installs.install(&game)
            };
            let job = asobia_install::JobId(job.unwrap().job.unwrap().0);
            while installs
                .scheduler
                .job(&job)
                .is_none_or(|j| j.phase != Phase::Done)
            {
                assert!(std::time::Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            }
            assert_eq!(installs.revision(), round);
        }
    }
}
