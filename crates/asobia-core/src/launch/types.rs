//! The words of the launch pipeline: games, states, stages, snapshots,
//! options and the final report.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use uuid::Uuid;

use super::error::LaunchError;
use super::journal::JournalEntry;
use super::ports::Playtime;

/// A game as the vault names it (`local-mygame`, `steam-1245620`). The
/// core does not check the spelling; the adapters that turn it into a
/// vault game key do.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GameId(pub String);

impl fmt::Display for GameId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Where a play session is (architecture plan, section 8.1).
///
/// The main road is `preparing -> starting -> waiting_process -> running
/// -> exiting -> finalizing -> finished`. Side roads: `exiting -> running`
/// (the game restarted within the grace period), `running ->
/// waiting_process` (a launcher stub handed over), `waiting_process ->
/// finalizing` (a program we started left nothing to follow), and
/// `failed` or `cancelled` from any state before `finalizing` (only
/// `failed` from there). The table is [`SessionState::may_become`];
/// `docs/spec/launch.md` says when each move happens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionState {
    /// Checks, the comparison with the last snapshot, the "before"
    /// snapshot.
    Preparing,
    /// The session row is opened and the step runs.
    Starting,
    /// Started; no game process seen yet (a store client may show a
    /// dialog), or a launcher stub handed over and the game has not shown
    /// up in its folder yet.
    WaitingProcess,
    /// A game process runs. Play time counts only here.
    Running,
    /// No game process right now, for less than the grace period.
    Exiting,
    /// The game has exited: waiting for the save files to settle, then
    /// the "after" snapshot.
    Finalizing,
    /// Done.
    Finished,
    /// Stopped by an error; the report says which.
    Failed,
    /// Stopped on the user's request.
    Cancelled,
}

impl SessionState {
    /// The machine word, as in events and the protocol.
    pub fn as_str(self) -> &'static str {
        match self {
            SessionState::Preparing => "preparing",
            SessionState::Starting => "starting",
            SessionState::WaitingProcess => "waiting_process",
            SessionState::Running => "running",
            SessionState::Exiting => "exiting",
            SessionState::Finalizing => "finalizing",
            SessionState::Finished => "finished",
            SessionState::Failed => "failed",
            SessionState::Cancelled => "cancelled",
        }
    }

    /// `finished`, `failed` or `cancelled`: nothing comes after.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            SessionState::Finished | SessionState::Failed | SessionState::Cancelled
        )
    }

    /// Whether the pipeline may move from `self` to `next`. Every event
    /// sequence of the tests is checked against this table.
    pub fn may_become(self, next: SessionState) -> bool {
        use SessionState::*;
        match (self, next) {
            (Preparing, Starting | Failed | Cancelled) => true,
            (Starting, WaitingProcess | Failed | Cancelled) => true,
            // Waiting ends when the game shows up, when it never does
            // (failed), or, for a game we started ourselves whose stub
            // vanished without a trace, with the "after" snapshot.
            (WaitingProcess, Running | Finalizing | Failed | Cancelled) => true,
            // Back to waiting only once: a launcher stub handed over.
            (Running, Exiting | WaitingProcess | Failed | Cancelled) => true,
            // Back to running: the game restarted within the grace period.
            (Exiting, Running | Finalizing | Failed | Cancelled) => true,
            (Finalizing, Finished | Failed) => true,
            _ => false,
        }
    }
}

impl fmt::Display for SessionState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The stages of a launch (architecture plan, section 8.1). Each journal
/// entry names the stage it was written in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Stage {
    /// The game's lock, the plan, "is it running already", stale sessions.
    Preflight,
    /// The comparison with the last snapshot and the "before" snapshot.
    SavesPre,
    /// The session row and the plan's step.
    Spawn,
    /// Waiting for the game, following it, counting play time.
    Track,
    /// Waiting for the files to settle, the "after" snapshot.
    SavesPost,
    /// The final state and the play time totals.
    Notify,
}

impl Stage {
    pub fn as_str(self) -> &'static str {
        match self {
            Stage::Preflight => "preflight",
            Stage::SavesPre => "saves_pre",
            Stage::Spawn => "spawn",
            Stage::Track => "track",
            Stage::SavesPost => "saves_post",
            Stage::Notify => "notify",
        }
    }
}

/// The kinds of snapshot the pipeline takes. They have the same names in
/// the vault (`docs/spec/vault-format.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SnapshotKind {
    /// The state right before a session.
    PreLaunch,
    /// The state right after a session.
    PostExit,
    /// Taken before a launch instead of `PreLaunch` when the files changed
    /// since the last state Asobia knows, without Asobia (a cloud sync,
    /// another computer, a hand edit, a launch outside Asobia).
    ExternalChange,
}

impl SnapshotKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SnapshotKind::PreLaunch => "pre_launch",
            SnapshotKind::PostExit => "post_exit",
            SnapshotKind::ExternalChange => "external_change",
        }
    }
}

/// A snapshot the pipeline took.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotRef {
    /// The manifest id.
    pub id: Uuid,
    pub kind: SnapshotKind,
    /// `false` if the snapshot itself says it missed files.
    pub complete: bool,
}

/// What the pipeline demands of the "before" snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreSnapshot {
    /// A complete snapshot, or no launch. The default.
    #[default]
    Required,
    /// A snapshot, even one that says it is incomplete (the user was told
    /// what it lacks and said yes).
    AllowIncomplete,
    /// No snapshot at all: "launch without a snapshot", on the user's
    /// explicit request only. The journal says so.
    Skip,
}

/// How long the pipeline waits for things. The defaults are the plan's
/// numbers; tests drive them with a fake clock, so they never shrink them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timings {
    /// How often the game's processes are looked at.
    pub poll: Duration,
    /// How often the session row gets its heartbeat (`last_seen_at`).
    pub heartbeat: Duration,
    /// How long no game process may run before the game counts as exited.
    /// Kept within 3 to 5 s ([`Timings::exit_grace`]).
    pub exit_grace: Duration,
    /// A process we started that exits this soon, leaving no process in
    /// its tree, is a launcher stub: tracking moves to the install folder.
    pub stub_window: Duration,
    /// How long to watch the folders for the game a launcher stub handed
    /// over to, once nothing at all is left in our tree. A program that
    /// simply exited is then taken as exited (not a sure exit).
    pub handoff_wait: Duration,
    /// How long the game may take to show up in its folders once the store
    /// client said it started it (never more than the plan's start
    /// timeout).
    pub after_client_started: Duration,
    /// The most a question of the store client in its own window (a launch
    /// option, an agreement, a cloud conflict) holds the start timeout.
    pub client_question_hold: Duration,
    /// The most the first wait for the game lasts from the step, whatever
    /// the store client says (its words restart the start timeout).
    pub start_ceiling: Duration,
    /// How often the processes are looked at while the game is gone for
    /// less than the grace period: its end (or its return) is told sooner.
    pub exit_poll: Duration,
    /// How long a busy vault (another `asobia` command holds it) is waited
    /// for before a snapshot fails.
    pub vault_busy_wait: Duration,
    /// How often the save files are looked at while they settle.
    pub settle_step: Duration,
    /// How long the files must stay the same to count as settled.
    pub settle_quiet: Duration,
    /// The most the pipeline waits for the files to settle.
    pub settle_max: Duration,
    /// How long looking at processes may keep failing before the pipeline
    /// gives up following the game.
    pub tracking_give_up: Duration,
    /// An interval between two polls longer than `poll` plus this was not
    /// played: the computer slept or hibernated (Playnite's rule).
    pub sleep_slack: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(2),
            heartbeat: Duration::from_secs(60),
            exit_grace: Duration::from_secs(4),
            stub_window: Duration::from_secs(10),
            handoff_wait: Self::HANDOFF_WAIT,
            after_client_started: Duration::from_secs(60),
            client_question_hold: Duration::from_secs(30 * 60),
            start_ceiling: Duration::from_secs(60 * 60),
            exit_poll: Duration::from_millis(500),
            vault_busy_wait: Self::VAULT_BUSY_WAIT,
            settle_step: Duration::from_secs(1),
            settle_quiet: Duration::from_secs(2),
            settle_max: Duration::from_secs(30),
            tracking_give_up: Duration::from_secs(300),
            sleep_slack: Duration::from_secs(30),
        }
    }
}

impl Timings {
    /// The default [`Timings::handoff_wait`]: a hand-over through an update
    /// check, a UAC prompt or a store client starting up may take a while.
    pub const HANDOFF_WAIT: Duration = Duration::from_secs(60);

    /// The default [`Timings::vault_busy_wait`].
    pub const VAULT_BUSY_WAIT: Duration = Duration::from_secs(120);

    /// The shortest and the longest grace period the plan allows.
    pub const GRACE_RANGE: (Duration, Duration) = (Duration::from_secs(3), Duration::from_secs(5));

    /// The grace period, kept within [`Timings::GRACE_RANGE`]: shorter
    /// would end a session while a game restarts itself, longer would let
    /// the "after" snapshot lag.
    pub fn exit_grace(&self) -> Duration {
        self.exit_grace
            .clamp(Self::GRACE_RANGE.0, Self::GRACE_RANGE.1)
    }

    /// The poll interval, never zero (a zero would spin).
    pub fn poll(&self) -> Duration {
        self.poll.max(Duration::from_millis(100))
    }

    /// The settle step, never zero.
    pub fn settle_step(&self) -> Duration {
        self.settle_step.max(Duration::from_millis(100))
    }

    /// The poll interval while the game is gone for less than the grace
    /// period: at least 100 ms, never longer than the usual poll.
    pub fn exit_poll(&self) -> Duration {
        self.exit_poll
            .clamp(Duration::from_millis(100), self.poll())
    }
}

/// Everything a launch may be told besides what to launch.
#[derive(Debug, Clone, Default)]
pub struct LaunchOptions {
    pub pre_snapshot: PreSnapshot,
    pub timings: Timings,
}

/// Asks a running launch to stop. Cheap to clone; every clone is the same
/// flag. What stopping means in each state is in `docs/spec/launch.md`,
/// "Cancelling": the game is never ended by it.
#[derive(Debug, Clone, Default)]
pub struct CancelFlag(Arc<AtomicBool>);

impl CancelFlag {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// How a launch ended, and everything it did on the way.
#[derive(Debug, Clone)]
pub struct LaunchReport {
    pub session: Uuid,
    pub game: GameId,
    /// `finished`, `failed` or `cancelled`.
    pub state: SessionState,
    /// Why it failed, for `failed`.
    pub error: Option<LaunchError>,
    /// The "before" snapshot (`pre_launch` or `external_change`).
    pub before: Option<SnapshotRef>,
    /// The "after" snapshot (`post_exit`).
    pub after: Option<SnapshotRef>,
    /// Play time this session counted (sleep left out).
    pub played: Duration,
    /// The game's play time totals after this session, if they could be
    /// read. Show [`Playtime::shown_seconds`].
    pub playtime: Option<Playtime>,
    /// The pipeline cannot be sure the game is gone: cancelled while it
    /// ran, tracking lost, a store game that never showed up (the client
    /// may still start it), or a launcher stub whose hand-over never
    /// showed up (the "after" snapshot was taken, but the game may still
    /// come). The next launch's comparison catches what changed.
    pub game_may_still_run: bool,
    /// What happened, in order.
    pub journal: Vec<JournalEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_grace_stays_within_three_to_five_seconds() {
        let with = |secs| Timings {
            exit_grace: Duration::from_secs(secs),
            ..Timings::default()
        };
        assert_eq!(with(0).exit_grace(), Duration::from_secs(3));
        assert_eq!(with(4).exit_grace(), Duration::from_secs(4));
        assert_eq!(with(60).exit_grace(), Duration::from_secs(5));
        let zero = Timings {
            poll: Duration::ZERO,
            settle_step: Duration::ZERO,
            ..Timings::default()
        };
        assert!(!zero.poll().is_zero() && !zero.settle_step().is_zero());
    }

    #[test]
    fn nothing_comes_after_a_final_state() {
        use SessionState::*;
        let all = [
            Preparing,
            Starting,
            WaitingProcess,
            Running,
            Exiting,
            Finalizing,
            Finished,
            Failed,
            Cancelled,
        ];
        for from in all.iter().filter(|s| s.is_final()) {
            assert!(all.iter().all(|to| !from.may_become(*to)), "{from}");
        }
        // Once the game has exited, the launch can no longer be cancelled.
        assert!(!Finalizing.may_become(Cancelled));
        // Every state before finalizing can fail or be cancelled.
        for from in [Preparing, Starting, WaitingProcess, Running, Exiting] {
            assert!(
                from.may_become(Failed) && from.may_become(Cancelled),
                "{from}"
            );
        }
    }
}
