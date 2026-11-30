//! The fake daemon's `game.launch` and `jobs.cancel` (protocol 1.4): made-up sessions
//! that start nothing, with the real daemon's answers and events (`docs/spec/ipc.md`,
//! "Launching"), so the smoke test walks the window's Play through every turn.
//!
//! | Game (fake library) | What Play gets |
//! |---|---|
//! | not installed | `launch.not_launchable` at once |
//! | protection `unknown_paths` (Quiet Orbit) | `launch.unknown_save_paths` at once, unless `skip` |
//! | protection `partial` (Saltwind Harbor) | a job that fails `launch.pre_snapshot_incomplete` (`missing` = [`INCOMPLETE_MISSING`]), unless `allow_incomplete` or `skip` |
//! | protection `off` (the user said it has no saves, `fake_daemon.rs`) | a session without a copy, whatever the demand: the choice skips the question too |
//! | any other | a session: `launching` for [`LAUNCHING`], `running` for [`RUNNING`], `exiting` for [`EXITING`], then `idle` with [`SESSION_S`] more play time |
//!
//! Every state of a session says whether the launch takes copies (`copy`, protocol 1.6):
//! not for a game whose saves nobody knows and for one the user said has none.
//!
//! A game launched already is `launch.already_running`. `jobs.cancel` ends a session at
//! once (`cancelled`, the time so far counted: none). Sessions live as long as the
//! process: a second connection sees the same play states and times.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use asobia_rpc::error::codes;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{
    GameStateChanged, GameStateEvent, JobProgress, JobProgressEvent, JobState,
};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::launch::{GameLaunchParams, LaunchResult, PreSnapshotPolicy};
use asobia_rpc::methods::library::{GameSummary, PlayState, Protection};
use asobia_rpc::{EventBus, RpcError};
use jiff::Timestamp;

/// How long each state of a made-up session lasts.
pub const LAUNCHING: Duration = Duration::from_millis(500);
pub const RUNNING: Duration = Duration::from_millis(1500);
pub const EXITING: Duration = Duration::from_millis(500);
/// The play time a made-up session adds: 25 minutes.
pub const SESSION_S: u64 = 25 * 60;
/// How many items the incomplete copy of [`Protection::Partial`] games would miss.
pub const INCOMPLETE_MISSING: u64 = 2;

/// The made-up launches of one fake daemon.
#[derive(Default)]
pub struct FakeLaunches {
    games: Mutex<HashMap<GameId, Play>>,
}

#[derive(Default)]
struct Play {
    state: PlayState,
    job: Option<(JobId, Arc<AtomicBool>)>,
    /// Whether the session takes copies of the saves (`copy` of its states).
    copies: bool,
    /// The play time the listing has for the game.
    base_s: u64,
    extra_s: u64,
    last_played: Option<Timestamp>,
}

impl FakeLaunches {
    /// `game.launch` of `game` (as the fake library lists it, before [`FakeLaunches::apply`]).
    pub fn launch(
        self: &Arc<Self>,
        game: &GameSummary,
        params: &GameLaunchParams,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let policy = params.pre_snapshot;
        if policy == PreSnapshotPolicy::Unknown {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        }
        if !game.installed {
            return Err(RpcError::new(codes::LAUNCH_NOT_LAUNCHABLE));
        }
        if game.protection == Protection::UnknownPaths && policy != PreSnapshotPolicy::Skip {
            return Err(RpcError::new(codes::LAUNCH_UNKNOWN_SAVE_PATHS));
        }
        // The user's word that the game has no saves: no copy and no question, as
        // the real daemon does (`game.set_no_saves`, protocol 1.6).
        let takes_no_copy = game.protection == Protection::UnknownPaths
            || game.protection == Protection::Off;
        let incomplete =
            game.protection == Protection::Partial && policy == PreSnapshotPolicy::Required;
        let job = JobId(format!("fake-job-{}", uuid_like()));
        let cancel = Arc::new(AtomicBool::new(false));
        {
            let mut games = self.games();
            let play = games.entry(game.id.clone()).or_default();
            if play.state != PlayState::Idle {
                return Err(RpcError::new(codes::LAUNCH_ALREADY_RUNNING));
            }
            play.state = PlayState::Launching;
            play.job = Some((job.clone(), Arc::clone(&cancel)));
            play.copies = !takes_no_copy;
            play.base_s = game.playtime_s;
        }
        let session = format!("fake-session-{}", uuid_like());
        self.state(bus, &game.id, PlayState::Launching, Some(&session));
        progress(bus, &job, &game.id, JobState::Running, None, None);
        let (me, bus, id, ticket) = (Arc::clone(self), bus.clone(), game.id.clone(), job.clone());
        std::thread::Builder::new()
            .name("fake launch".into())
            .spawn(move || me.session(&bus, &id, &ticket, &session, &cancel, incomplete))
            .map_err(|_| RpcError::internal())?;
        Ok(JobTicket { job })
    }

    /// `jobs.cancel`: true when the job was one of these.
    pub fn cancel(&self, job: &JobId) -> bool {
        let games = self.games();
        let found = games
            .values()
            .filter_map(|p| p.job.as_ref())
            .find(|(id, _)| id == job);
        if let Some((_, flag)) = found {
            flag.store(true, Ordering::Release);
        }
        found.is_some()
    }

    /// A listed game as these launches left it: its play state, its time.
    pub fn apply(&self, game: &mut GameSummary) {
        if let Some(play) = self.games().get(&game.id) {
            game.state = play.state;
            game.playtime_s = game.playtime_s.saturating_add(play.extra_s);
            if play.last_played.is_some() {
                game.last_played = play.last_played;
            }
        }
    }

    fn games(&self) -> MutexGuard<'_, HashMap<GameId, Play>> {
        self.games.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// One made-up session, on its own thread.
    fn session(
        &self,
        bus: &EventBus,
        game: &GameId,
        job: &JobId,
        session: &str,
        cancel: &AtomicBool,
        incomplete: bool,
    ) {
        let waited = |time: Duration| {
            let start = Instant::now();
            while start.elapsed() < time {
                if cancel.load(Ordering::Acquire) {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            true
        };
        if !waited(LAUNCHING) {
            return self.end(bus, game, job, JobState::Cancelled, None, None);
        }
        if incomplete {
            let error = RpcError::new(codes::LAUNCH_PRE_SNAPSHOT_INCOMPLETE)
                .with("missing", INCOMPLETE_MISSING)
                .with("too_many", false);
            return self.end(bus, game, job, JobState::Failed, None, Some(error));
        }
        self.state(bus, game, PlayState::Running, Some(session));
        if !waited(RUNNING) {
            return self.end(bus, game, job, JobState::Cancelled, None, None);
        }
        self.state(bus, game, PlayState::Exiting, Some(session));
        std::thread::sleep(EXITING);
        {
            let mut games = self.games();
            let play = games.entry(game.clone()).or_default();
            play.extra_s = play.extra_s.saturating_add(SESSION_S);
            play.last_played = Some(Timestamp::now());
        }
        let result = LaunchResult {
            session: session.to_owned(),
            played_s: SESSION_S,
            playtime_s: 0,
            game_may_still_run: false,
            after_complete: Some(true),
        };
        self.end(bus, game, job, JobState::Done, Some(result), None);
    }

    /// The end: idle with the play time, then the job's last event.
    fn end(
        &self,
        bus: &EventBus,
        game: &GameId,
        job: &JobId,
        state: JobState,
        result: Option<LaunchResult>,
        error: Option<RpcError>,
    ) {
        // The listing's own time plus this process's sessions, as the daemon sends it.
        let (playtime_s, last_played) = {
            let mut games = self.games();
            let play = games.entry(game.clone()).or_default();
            play.state = PlayState::Idle;
            play.job = None;
            (play.base_s.saturating_add(play.extra_s), play.last_played)
        };
        let _ = bus.emit::<GameStateEvent>(GameStateChanged {
            game: game.clone(),
            state: PlayState::Idle,
            session: None,
            since: Timestamp::now(),
            playtime_s: Some(playtime_s),
            last_played,
            copy: None,
        });
        let result = result
            .map(|r| LaunchResult { playtime_s, ..r })
            .and_then(|r| serde_json::to_value(r).ok());
        progress(bus, job, game, state, result, error);
    }

    fn state(&self, bus: &EventBus, game: &GameId, state: PlayState, session: Option<&str>) {
        let copies = self.games().get_mut(game).map(|play| {
            play.state = state;
            play.copies
        });
        let _ = bus.emit::<GameStateEvent>(GameStateChanged {
            game: game.clone(),
            state,
            session: session.map(str::to_owned),
            since: Timestamp::now(),
            playtime_s: None,
            last_played: None,
            copy: copies,
        });
    }
}

fn progress(
    bus: &EventBus,
    job: &JobId,
    game: &GameId,
    state: JobState,
    result: Option<serde_json::Value>,
    error: Option<RpcError>,
) {
    let _ = bus.emit::<JobProgressEvent>(JobProgress {
        job: job.clone(),
        operation: "game.launch".into(),
        game: Some(game.clone()),
        state,
        done: 0,
        total: None,
        result,
        error,
    });
}

/// A number unique in this process, for made-up ids.
fn uuid_like() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
