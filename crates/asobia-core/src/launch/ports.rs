//! The ports: everything the pipeline needs from the outside world, as
//! traits. The core never touches the OS, the vault or the database
//! itself; adapters do (`asobia-launch-host`, for the command line and the
//! daemon), and the tests use fakes with a fake clock.
//!
//! | Port | What it answers | Real adapter |
//! |---|---|---|
//! | [`Clock`] | monotonic time, wall time, sleeping | `Instant`, `jiff::Timestamp::now`, `thread::sleep` |
//! | [`Processes`], [`Tracker`] | is the game running; start the step; follow it | `asobia-platform::processes` |
//! | [`Saves`] | compare with the last snapshot; take a snapshot; have the files settled | `asobia-saves` |
//! | [`Sessions`] | the game's launch lock; session rows; play time totals | a lock file and `asobia-store` |
//! | [`Events`] | where state changes go | the daemon's events to the window, the CLI's output |
//! | [`PlanGate`] | which step a plan may run, built by the caller | `asobia-launch-host`'s plan gate |
//!
//! Adapters must keep paths out of every [`PortError`] message: messages
//! end up in the journal, events and logs.

use std::time::Duration;

use asobia_api::{CopyRecord, HostPath, LaunchStep};
use jiff::Timestamp;
use uuid::Uuid;

use super::events::LaunchEvent;
use super::types::{GameId, SnapshotKind, SnapshotRef};

/// Why a port could not answer.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{message}")]
pub struct PortError {
    pub kind: PortErrorKind,
    /// For a human; never holds a path.
    pub message: String,
}

/// The few kinds of port failure the pipeline treats differently.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortErrorKind {
    /// Someone else holds it: the game's launch lock, the vault.
    Busy,
    /// The thing is not there.
    NotFound,
    /// The program asks for administrator rights, and a tracked start
    /// cannot give them.
    NeedsElevation,
    /// Anything else.
    Failed,
}

impl PortError {
    pub fn new(kind: PortErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    pub fn failed(message: impl Into<String>) -> Self {
        Self::new(PortErrorKind::Failed, message)
    }
}

/// Which step of a provider's plan may run, and in which form.
///
/// A plan is the provider's answer, and a provider may be a plugin in
/// another process: its word is not enough to start a program with the
/// user's rights. The caller decides, with the file system rather than the
/// spelling of paths, and hands back the step to run: for a store client,
/// one it builds itself (its own program path, its own arguments), so
/// nothing of the plan's text reaches the command line but what it checked.
pub trait PlanGate {
    /// The step to run for `step` of a plan for `copy`, or the part that
    /// is refused (`"exe"`, `"client"`), which becomes
    /// [`LaunchError::PlanInvalid`](super::LaunchError::PlanInvalid).
    fn admit(&self, step: &LaunchStep, copy: &CopyRecord) -> Result<LaunchStep, &'static str>;

    /// The folders to follow the game by, when the caller read them itself together
    /// with what it admits (one reading of the store's files, for the command and the
    /// folder alike). `None`: the plan's own `InstallDir` folders are followed, as
    /// checked by the core. Only used for an `InstallDir` plan.
    fn tracking_dirs(&self, copy: &CopyRecord) -> Option<Vec<HostPath>> {
        let _ = copy;
        None
    }

    /// Asked right before the step runs, after the "before" snapshot: whether what was
    /// admitted still holds (the caller reads the store's files again and compares).
    /// `Err` names what changed; nothing is started then
    /// ([`LaunchError::PlanChanged`](super::LaunchError::PlanChanged)).
    fn still_holds(&self, copy: &CopyRecord) -> Result<(), &'static str> {
        let _ = copy;
        Ok(())
    }
}

/// Time, and waiting.
///
/// Two clocks, on purpose: play time is measured on the monotonic one, and
/// the wall clock only dates rows. Comparing both over each poll interval
/// tells sleep and hibernation apart from play (see `playtime.rs`).
pub trait Clock {
    /// Monotonic time since some fixed moment. Never goes back. Whether it
    /// runs during sleep depends on the system; the pipeline does not rely
    /// on either.
    fn monotonic(&self) -> Duration;
    /// The wall clock. May jump either way (a sync, the user).
    fn wall(&self) -> Timestamp;
    /// Waits about `duration`.
    fn sleep(&self, duration: Duration);
}

/// Which processes are the game's: the folders they run from, and exe
/// names that never count (crash reporters, store clients, installers).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Watch {
    pub dirs: Vec<HostPath>,
    pub exclude: Vec<String>,
}

/// One look at the game's processes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Sample {
    /// The tree we started, for a [`LaunchStep::Spawn`]; `None` for a
    /// store client's command, whose tree is never the game.
    pub tree: Option<TreeSample>,
    /// Processes from the watched folders that are not in the tree, not
    /// counting excluded names.
    pub in_dirs: usize,
}

/// The process tree we started, at one look.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TreeSample {
    /// Live processes of the tree, not counting excluded names. A process
    /// whose name is not known yet counts.
    pub live: usize,
    /// Live processes of the tree, excluded names too (a store client a
    /// launcher stub started). While any lives, a hand-over is still
    /// going on.
    pub all_live: usize,
    /// The first process has exited.
    pub root_exited: bool,
}

/// Follows what one step started.
pub trait Tracker {
    /// Looks at the processes now. A failure is not an absence: the
    /// pipeline skips the look instead of counting it as "nothing runs".
    fn sample(&mut self) -> Result<Sample, PortError>;

    /// Waits about `most` while the game runs, or less: a tracker that can
    /// tell when a process of the game ends (a handle to wait on) may come
    /// back at once, so the next look comes sooner. Only a hint for when to
    /// look: the looks alone decide what runs. The default sleeps on
    /// `clock`.
    fn wait(&mut self, clock: &dyn Clock, most: Duration) {
        clock.sleep(most);
    }
}

/// The OS's processes.
pub trait Processes {
    /// Whether a process from `watch` runs now (before a launch: "is the
    /// game already running"). An empty `watch.dirs` matches nothing.
    fn running_in(&mut self, watch: &Watch) -> Result<bool, PortError>;

    /// Runs `step` and starts following it. For [`LaunchStep::Spawn`] the
    /// tracker follows the started tree and `watch`; for
    /// [`LaunchStep::ClientCommand`] only `watch`. Never ends anything it
    /// started.
    fn start(&mut self, step: &LaunchStep, watch: &Watch) -> Result<Box<dyn Tracker>, PortError>;
}

/// The state of the save files against the last state Asobia knows of
/// them: the newest snapshot, or, when that is a `pre_restore`, the
/// snapshot that restore put back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LastState {
    /// Asobia does not know where the game keeps its saves.
    NoRules,
    /// The game has no snapshot yet.
    NoSnapshot,
    /// The files are the ones of that snapshot.
    Same { snapshot: Uuid },
    /// The files differ from that snapshot.
    Changed {
        snapshot: Uuid,
        changed: usize,
        added: usize,
        gone: usize,
    },
    /// The comparison could not be made (a manifest that cannot be read,
    /// a file that cannot be read). The message never holds a path.
    Unknown { why: String },
}

/// What [`Saves::snapshot`] is asked to take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRequest {
    pub game: GameId,
    pub kind: SnapshotKind,
    /// The play session the snapshot belongs to (written into the
    /// manifest).
    pub session: Uuid,
    /// Whether to keep a snapshot the scan already says would be
    /// incomplete. When `false`, such a scan writes nothing and answers
    /// [`Taken::RefusedIncomplete`].
    pub allow_incomplete: bool,
}

/// What [`Saves::snapshot`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Taken {
    /// A snapshot was written whole (it may still say it is incomplete:
    /// a file was busy while it was read).
    Snapshot(SnapshotRef),
    /// The scan said the snapshot would be incomplete and incomplete was
    /// not allowed: nothing was written.
    RefusedIncomplete,
    /// Asobia does not know where the game keeps its saves: nothing was
    /// written.
    NoRules,
}

/// The game's save files and the vault.
///
/// A failed call never leaves half a snapshot behind: the vault writes a
/// snapshot's files first and its manifest last
/// (`docs/spec/vault-format.md`), so a snapshot exists whole or not at
/// all. Adapters open the vault per call and do not hold it between calls.
pub trait Saves {
    /// The files now, compared with the last state Asobia knows. Read-only.
    fn compare_with_last(&mut self, game: &GameId) -> Result<LastState, PortError>;
    /// Scans and takes one snapshot.
    fn snapshot(&mut self, request: &SnapshotRequest) -> Result<Taken, PortError>;
    /// A value that changes when a save file is added, removed, resized or
    /// written. Read-only and cheap (no file is read).
    fn fingerprint(&mut self, game: &GameId) -> Result<u64, PortError>;
    /// Whether Asobia knows where the game keeps its saves at all. When
    /// not, the pipeline neither waits for the files to settle nor tries
    /// an "after" snapshot. The default says it does (the snapshot then
    /// answers [`Taken::NoRules`] itself).
    fn knows_paths(&mut self, game: &GameId) -> bool {
        let _ = game;
        true
    }
}

/// A game's play time totals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Playtime {
    /// Seconds Asobia's own sessions counted.
    pub own_seconds: u64,
    /// Seconds the stores count (Steam's `localconfig.vdf`).
    pub imported_seconds: u64,
}

impl Playtime {
    /// What to show: the larger count, never the sum. A store counts the
    /// same launches Asobia does (architecture plan, section 8.4).
    pub fn shown_seconds(&self) -> u64 {
        self.own_seconds.max(self.imported_seconds)
    }
}

/// Play sessions and the game's launch lock.
pub trait Sessions {
    /// Takes the game's launch lock: at most one launch of a game runs at
    /// a time, in any process. [`PortErrorKind::Busy`] if another holds it.
    /// The lock also proves that an open session of the game is stale.
    fn lock_game(&mut self, game: &GameId) -> Result<(), PortError>;
    /// Gives the lock back. Called on every way out after a successful
    /// [`Sessions::lock_game`].
    fn unlock_game(&mut self, game: &GameId);
    /// Closes the game's open sessions at their last heartbeat: they were
    /// left by a launch that died (the lock says none runs). Returns how
    /// many.
    fn close_stale(&mut self, game: &GameId) -> Result<u64, PortError>;
    /// Opens a session at `at`.
    fn start(&mut self, session: Uuid, game: &GameId, at: Timestamp) -> Result<(), PortError>;
    /// The heartbeat: the session was seen running at `at`, with
    /// `played_s` seconds of play so far.
    fn touch(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError>;
    /// Closes the session at `at` with `played_s` seconds of play.
    fn end(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError>;
    /// The game's play time totals.
    fn playtime(&mut self, game: &GameId) -> Result<Playtime, PortError>;
}

/// Where events go. Cannot fail: an event nobody hears is not an error of
/// the launch.
pub trait Events {
    fn emit(&mut self, event: &LaunchEvent);
}
