//! The journal every stage of a launch writes to: what happened, in
//! order, with the stage and the time. It goes into the report; the
//! window shows it as the session's story, and tests read it.
//!
//! Entries are typed notes, not free text, so nothing in them can hold a
//! path except port messages, which adapters keep free of paths.

use std::time::Duration;

use asobia_api::ClientSays;

use super::error::LaunchError;
use super::types::{SessionState, SnapshotRef, Stage};

/// One thing that happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JournalEntry {
    pub stage: Stage,
    /// Monotonic time since the launch began.
    pub after: Duration,
    pub note: Note,
}

/// What a journal entry says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Note {
    /// The session moved to a new state.
    State(SessionState),
    /// Open sessions of the game left by a launch that died were closed at
    /// their last heartbeat.
    StaleSessionsClosed(u64),
    /// The files were compared with the last state Asobia knows.
    Compared(Comparison),
    /// The comparison could not be made; a `pre_launch` snapshot is taken.
    CompareFailed { message: String },
    /// A snapshot was taken.
    SnapshotTaken(SnapshotRef),
    /// A snapshot says it missed files (a busy file, a link).
    SnapshotIncomplete(SnapshotRef),
    /// The user asked to launch without a "before" snapshot.
    PreSnapshotSkipped,
    /// No save rules: the "after" snapshot was not taken either.
    NoSavePaths,
    /// The session row was opened.
    SessionOpened,
    /// The step ran.
    Started { tracking: Tracking },
    /// The store client said something new about the launch (written when
    /// its word changes; a question is also a notice: the user may have to
    /// answer it in the client's window).
    Client(ClientSays),
    /// A launcher stub exited within seconds and left nothing in its tree:
    /// the game is followed by its install folder from now on.
    SwitchedToInstallDir,
    /// The game came back within the grace period (it restarted itself).
    CameBack,
    /// An interval between two polls was longer than the poll period plus
    /// the slack on one of the clocks: the computer slept. Not counted.
    SleepGap { monotonic: Duration, wall_secs: i64 },
    /// Looking at the processes failed; that look was skipped, not counted
    /// as "nothing runs". Written once per run of failures.
    PollFailed { message: String },
    /// A heartbeat could not be written; the next one tries again.
    HeartbeatFailed { message: String },
    /// No game process for the whole grace period.
    Exited,
    /// A launcher stub handed over, but nothing showed up in the game's
    /// folders within the wait (or a program of ours left nothing to
    /// follow). Taken as an exit, not a sure one: the game may still come.
    HandOverNotSeen,
    /// The vault was busy (another `asobia` command holds it); the
    /// pipeline waits and tries again.
    VaultBusy { message: String },
    /// The save files stopped changing.
    Settled,
    /// The save files kept changing until the limit; the snapshot was
    /// taken anyway (it says itself which files changed while read).
    SettleTimedOut,
    /// The files could not be looked at while settling; the snapshot was
    /// taken right away.
    SettleFailed { message: String },
    /// The session row was closed.
    SessionEnded { played_s: u64 },
    /// The session row could not be closed; the next launch closes it at
    /// its last heartbeat.
    SessionEndFailed { message: String },
    /// The user asked to stop.
    CancelRequested,
    /// The request to stop came after the game had exited: it only cut the
    /// wait for the files to settle, and the "after" snapshot was taken.
    CancelAfterExit,
    /// The play time totals could not be read.
    PlaytimeUnreadable { message: String },
    /// The launch failed.
    Failed(LaunchError),
}

/// How the files compared with the last state Asobia knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Comparison {
    /// No snapshot yet.
    NoSnapshot,
    Same,
    Changed {
        changed: usize,
        added: usize,
        gone: usize,
    },
}

/// How the started step is followed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tracking {
    /// The process tree we started, with the install folder as a fallback.
    ProcessTree,
    /// Processes in the install folder.
    InstallDir,
}

/// The shared journal of one launch.
#[derive(Debug, Clone, Default)]
pub struct Journal {
    entries: Vec<JournalEntry>,
}

impl Journal {
    pub fn push(&mut self, stage: Stage, after: Duration, note: Note) {
        self.entries.push(JournalEntry { stage, after, note });
    }

    pub fn entries(&self) -> &[JournalEntry] {
        &self.entries
    }

    pub fn into_entries(self) -> Vec<JournalEntry> {
        self.entries
    }
}
