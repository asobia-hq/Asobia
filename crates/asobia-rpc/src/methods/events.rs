//! Events the daemon pushes: `job.progress`, `game.state` and `library.changed`.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::GameId;
use super::jobs::JobId;
use super::library::PlayState;
use crate::error::RpcError;
use crate::method::Event;

pub struct JobProgressEvent;

impl Event for JobProgressEvent {
    const NAME: &'static str = "job.progress";
    type Payload = JobProgress;
}

pub struct GameStateEvent;

impl Event for GameStateEvent {
    const NAME: &'static str = "game.state";
    type Payload = GameStateChanged;
}

/// The library's games changed without the window asking (protocol 1.11, feature
/// `live_library`): a scan found a game installed, removed or moved, or a new account.
pub struct LibraryChangedEvent;

impl Event for LibraryChangedEvent {
    const NAME: &'static str = "library.changed";
    type Payload = LibraryChanged;
}

/// Where a job is. Sent when it starts, now and then while it runs (at most
/// a few times a second), and once at the end.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobProgress {
    pub job: JobId,
    /// The method that started it, such as `saves.snapshot`.
    pub operation: String,
    #[serde(default)]
    pub game: Option<GameId>,
    pub state: JobState,
    /// Units done so far (files for save jobs).
    #[serde(default)]
    pub done: u64,
    /// Units in all, when known.
    #[serde(default)]
    pub total: Option<u64>,
    /// Only with state `done`. Per operation:
    /// `saves.snapshot` gives `{"snapshot": SnapshotSummary}` (or
    /// `{"snapshot": null}` when nothing changed since the last one);
    /// `saves.restore` and `saves.undo` give `{"undo": SnapshotId}`;
    /// `game.launch` gives a [`LaunchResult`](super::launch::LaunchResult).
    #[serde(default)]
    pub result: Option<Value>,
    /// Only with state `failed`.
    #[serde(default)]
    pub error: Option<RpcError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Queued,
    Running,
    Done,
    Failed,
    Cancelled,
    #[serde(other)]
    Unknown,
}

impl JobState {
    /// True for the last event of a job. A state this client does not know
    /// (from a newer daemon) counts as final too: stop waiting and read the
    /// state again, rather than wait for an end that may never be told.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Cancelled | Self::Unknown
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_changed_is_an_object_with_the_seq_beside_nothing_else() {
        let line = serde_json::to_string(&crate::method::EventEnvelope {
            seq: 7,
            payload: LibraryChanged {},
        })
        .unwrap();
        assert_eq!(line, r#"{"seq":7}"#);
    }

    #[test]
    fn an_unknown_state_is_final() {
        let state: JobState = serde_json::from_str(r#""paused""#).unwrap();
        assert_eq!(state, JobState::Unknown);
        assert!(state.is_final());
        assert!(!JobState::Running.is_final() && !JobState::Queued.is_final());
    }

    #[test]
    fn times_with_an_offset_are_read_as_the_same_instant() {
        let at: GameStateChanged = serde_json::from_str(
            r#"{"game":"g","state":"running","since":"2026-11-17T18:04:11+04:00"}"#,
        )
        .unwrap();
        assert_eq!(at.since.to_string(), "2026-11-17T14:04:11Z");
    }
}

/// What `library.changed` says: nothing but that it happened. A window lists again
/// (`library.list`), which is the one way to the new state.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryChanged {}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameStateChanged {
    pub game: GameId,
    pub state: PlayState,
    /// The play session, while there is one.
    #[serde(default)]
    pub session: Option<String>,
    pub since: Timestamp,
    /// With `idle` after a session (protocol 1.4): the game's play time now, as the
    /// library shows it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playtime_s: Option<u64>,
    /// With `idle` after a session (1.4): when it was last played.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<Timestamp>,
    /// With `launching`, `running` and `exiting` (protocol 1.6): whether this launch takes
    /// copies of the saves. `false` when it runs without (nobody knows where the saves
    /// are): then `exiting` is no copy being made, only the end of the launch. Missing
    /// from a daemon before 1.6: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub copy: Option<bool>,
}
