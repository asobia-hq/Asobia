//! The pipeline against fake ports and a fake clock. Deterministic: the
//! clock only moves when the pipeline sleeps, and "the computer" (game
//! processes, save files, the database) is a script over that clock.
//!
//! Every run is checked for the rules that hold for all launches
//! ([`Outcome::check_always`]): the events follow the state machine, the
//! launch lock is given back, an opened session is closed, and nothing is
//! started after a failure before the step.

mod cancel;
mod client;
mod fakes;
mod preflight;
mod redteam_plugin_plans;
mod saves_rules;
mod sessions;
mod tracking;

use std::time::Duration;

use asobia_api::{
    AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HostPath, InstallState, Installation,
    LaunchExpectations, LaunchPlan, LaunchStep, ProviderError, SaveRoots, TrackingHint,
};
use uuid::Uuid;

use super::{
    CancelFlag, EventKind, GameId, LaunchEvent, LaunchOptions, LaunchReport, LaunchRequest, Note,
    Ports, SessionState, launch,
};
use fakes::{FakeProvider, Recorder, World};

pub(super) const GAME_DIR: &str = r"C:\Games\Fake";
pub(super) const SESSION: Uuid = Uuid::from_u128(0x0193_0000_0000_7000_8000_0000_0000_0001);

pub(super) fn secs(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The copy every test launches.
pub(super) fn copy() -> CopyRecord {
    CopyRecord {
        external_id: ExternalId("fake".to_owned()),
        account: None,
        title: Some("Fake Game".to_owned()),
        kind: AppKind::Game,
        install: InstallState::Installed(Installation {
            library: HostPath::new(GAME_DIR),
            dir: HostPath::new(GAME_DIR),
            size_bytes: None,
            build: None,
        }),
        save_roots: SaveRoots::default(),
        local_assets: Vec::new(),
        remote_assets: Vec::new(),
        store_page: None,
        store_art: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    }
}

/// A game we start ourselves, followed by its tree.
pub(super) fn spawn_plan() -> LaunchPlan {
    LaunchPlan {
        steps: vec![LaunchStep::Spawn {
            exe: HostPath::new(format!(r"{GAME_DIR}\game.exe")),
            args: Vec::new(),
            cwd: None,
        }],
        tracking: TrackingHint::ProcessTree,
        expect: LaunchExpectations {
            start_timeout_secs: 60,
            client_may_prompt: false,
        },
    }
}

/// A game a store client starts, followed by its folder.
pub(super) fn client_plan() -> LaunchPlan {
    LaunchPlan {
        steps: vec![LaunchStep::ClientCommand {
            client: HostPath::new(r"C:\Steam\steam.exe"),
            args: vec!["-silent".to_owned(), "steam://rungameid/10".to_owned()],
        }],
        tracking: TrackingHint::InstallDir {
            dirs: vec![HostPath::new(GAME_DIR)],
            exclude: Vec::new(),
        },
        expect: LaunchExpectations {
            start_timeout_secs: 300,
            client_may_prompt: true,
        },
    }
}

/// One launch to run against a [`World`].
pub(super) struct Launch {
    pub world: World,
    pub copy: CopyRecord,
    pub plan: Result<LaunchPlan, ProviderError>,
    pub options: LaunchOptions,
    pub cancel: CancelFlag,
    /// What the store client says, by look (see `FakeProvider`).
    pub words: Vec<(u64, asobia_api::ClientSays)>,
    /// How many reads of those words fail first (see `FakeProvider`).
    pub failing_reads: u32,
    /// The plan gate (see `FakeGate`).
    pub gate: fakes::FakeGate,
}

impl Launch {
    pub fn new(world: World, plan: LaunchPlan) -> Self {
        let cancel = world.clock.cancel_flag();
        Self {
            world,
            copy: copy(),
            plan: Ok(plan),
            options: LaunchOptions::default(),
            cancel,
            words: Vec::new(),
            failing_reads: 0,
            gate: fakes::FakeGate::default(),
        }
    }

    pub fn run(self) -> Outcome {
        // A world may be launched more than once; count this launch only.
        self.world.game.borrow_mut().started = 0;
        let mut processes = self.world.processes();
        let mut saves = self.world.saves();
        let mut sessions = self.world.sessions();
        let mut events = Recorder::default();
        let provider = FakeProvider {
            plan: self.plan,
            words: self.words,
            failing_reads: std::sync::atomic::AtomicU32::new(self.failing_reads),
        };
        let host = asobia_api::fake_host::FakeHost::new(asobia_api::HostOs::Windows);
        let ports = Ports {
            clock: &self.world.clock,
            processes: &mut processes,
            saves: &mut saves,
            sessions: &mut sessions,
            events: &mut events,
            provider: &provider,
            host: &host,
            plans: &self.gate,
        };
        let request = LaunchRequest {
            game: GameId("local-fake".to_owned()),
            session: SESSION,
            copy: self.copy,
            options: self.options,
            cancel: self.cancel,
        };
        let report = launch(ports, request);
        let outcome = Outcome {
            report,
            events: events.events,
            world: self.world,
        };
        outcome.check_always();
        outcome
    }
}

/// What a launch did.
pub(super) struct Outcome {
    pub report: LaunchReport,
    pub events: Vec<LaunchEvent>,
    pub world: World,
}

impl Outcome {
    /// The states the session went through, in order.
    pub fn states(&self) -> Vec<SessionState> {
        self.events
            .iter()
            .filter_map(|e| match e.kind {
                EventKind::State(state) => Some(state),
                _ => None,
            })
            .collect()
    }

    pub fn has_note(&self, wanted: impl Fn(&Note) -> bool) -> bool {
        self.report.journal.iter().any(|e| wanted(&e.note))
    }

    pub fn error_key(&self) -> Option<&'static str> {
        self.report.error.as_ref().map(|e| e.key())
    }

    /// The rules every launch keeps, whatever happened.
    fn check_always(&self) {
        let states = self.states();
        assert_eq!(states.first(), Some(&SessionState::Preparing), "{states:?}");
        for pair in states.windows(2) {
            assert!(
                pair[0].may_become(pair[1]),
                "{} -> {} is not allowed: {states:?}",
                pair[0],
                pair[1]
            );
        }
        let last = states.last().copied();
        assert_eq!(last, Some(self.report.state), "{states:?}");
        assert!(self.report.state.is_final());
        assert_eq!(states.iter().filter(|s| s.is_final()).count(), 1);
        assert_eq!(
            matches!(self.report.state, SessionState::Failed),
            self.report.error.is_some()
        );
        // The journal holds the same state changes, in the same order.
        let journal_states: Vec<SessionState> = self
            .report
            .journal
            .iter()
            .filter_map(|e| match e.note {
                Note::State(s) => Some(s),
                _ => None,
            })
            .collect();
        assert_eq!(journal_states, states);

        let db = self.world.db.borrow();
        assert!(!db.held, "the launch lock was not given back");
        for row in &db.rows {
            assert!(row.ended.is_some(), "a session row was left open");
            assert!(row.ended >= Some(row.started));
        }
        // Nothing was started unless the launch got to its step.
        let started = self.world.game.borrow().started;
        let got_to_the_step = states.contains(&SessionState::WaitingProcess);
        assert_eq!(started > 0, got_to_the_step, "{states:?}");
        assert!(started <= 1, "the step ran {started} times");
        // A snapshot that failed left nothing behind.
        let vault = self.world.vault.borrow();
        assert!(vault.snapshots.iter().all(|s| s.whole));
        // Every snapshot names the session it belongs to, and the report
        // tells the truth about the ones of this launch.
        assert!(vault.snapshots.iter().all(|s| s.session == SESSION));
        for taken in [self.report.before, self.report.after]
            .into_iter()
            .flatten()
        {
            let stored = vault.snapshots.iter().find(|s| s.id == taken.id);
            assert_eq!(
                stored.map(|s| (s.kind, s.complete)),
                Some((taken.kind, taken.complete))
            );
        }
    }
}
