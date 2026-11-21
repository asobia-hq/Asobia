//! Events: what the pipeline tells the world while it runs. One event per
//! state change (`session.state`), plus snapshots and warnings.

use jiff::Timestamp;
use uuid::Uuid;

use super::journal::Note;
use super::types::{GameId, SessionState, SnapshotRef};

/// One event of a launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchEvent {
    pub session: Uuid,
    pub game: GameId,
    /// Wall time when it happened.
    pub at: Timestamp,
    pub kind: EventKind,
}

/// What happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EventKind {
    /// The session moved to this state. The first event of every launch is
    /// `preparing`, the last one a final state.
    State(SessionState),
    /// A snapshot was taken.
    Snapshot(SnapshotRef),
    /// Something the user should know about that does not stop the launch
    /// (play time not recorded, an incomplete "after" snapshot, a launcher
    /// stub that handed over).
    Notice(Note),
}

impl LaunchEvent {
    /// The event's name on the wire.
    pub fn name(&self) -> &'static str {
        match self.kind {
            EventKind::State(_) => "session.state",
            EventKind::Snapshot(_) => "session.snapshot",
            EventKind::Notice(_) => "session.notice",
        }
    }
}
