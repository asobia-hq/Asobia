//! `game.launch` (protocol 1.4, feature `launch`): start a game through the daemon's
//! launch pipeline (`docs/spec/launch.md`) and follow it.
//!
//! ```text
//! game.launch {game, pre_snapshot?}  ->  {job}          (or an error at once)
//! job.progress  operation "game.launch": running ... done | failed | cancelled
//! game.state    launching -> running -> exiting -> idle (with the play time)
//! jobs.cancel {job}  ->  stops following the game; never ends it
//! ```
//!
//! Refused at once: `library.unknown_game`, `launch.already_running` (the daemon follows a
//! launch of it already), `launch.not_launchable` (no installed copy of a store this
//! daemon launches), `launch.unknown_save_paths` (nobody knows where its saves are, and
//! `pre_snapshot` is not `skip`), `launch.busy` (another Asobia program holds the game: a
//! restore, a launch from the command line). Everything else ends the job `failed` with
//! the error of the pipeline (3xxx, see [`crate::error::codes`]).

use serde::{Deserialize, Serialize};

use super::GameId;
use super::jobs::JobTicket;
use crate::method::Method;

pub struct GameLaunch;

impl Method for GameLaunch {
    const NAME: &'static str = "game.launch";
    type Params = GameLaunchParams;
    type Result = JobTicket;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameLaunchParams {
    pub game: GameId,
    /// What the copy of the saves before the game starts must be. Missing: `required`.
    #[serde(default, skip_serializing_if = "PreSnapshotPolicy::is_required")]
    pub pre_snapshot: PreSnapshotPolicy,
}

/// The "before" snapshot a launch demands (the pipeline's `PreSnapshot`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreSnapshotPolicy {
    /// A complete copy, or no launch.
    #[default]
    Required,
    /// A copy, even one that misses files: the user was told what it misses and said yes.
    AllowIncomplete,
    /// No copy at all: the user said "launch without a copy".
    Skip,
    /// A value this daemon does not know: refused as invalid params, never read as a
    /// weaker demand.
    #[serde(other)]
    Unknown,
}

impl PreSnapshotPolicy {
    pub fn is_required(&self) -> bool {
        *self == Self::Required
    }
}

/// `result` of a `game.launch` job that ended `done`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchResult {
    /// The play session (a UUID).
    pub session: String,
    /// Seconds this session counted (sleep left out).
    pub played_s: u64,
    /// The game's play time after it, as the library shows it.
    #[serde(default)]
    pub playtime_s: u64,
    /// The pipeline cannot be sure the game is gone (see `docs/spec/launch.md`).
    #[serde(default)]
    pub game_may_still_run: bool,
    /// The copy after the game: `None` when none was taken (no save rules); its
    /// `complete` otherwise.
    #[serde(default)]
    pub after_complete: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_demand_stays_off_the_wire_and_odd_ones_read_as_unknown() {
        let params = GameLaunchParams {
            game: GameId("steam-10".into()),
            pre_snapshot: PreSnapshotPolicy::Required,
        };
        assert_eq!(
            serde_json::to_string(&params).unwrap(),
            r#"{"game":"steam-10"}"#
        );
        let read: GameLaunchParams =
            serde_json::from_str(r#"{"game":"g","pre_snapshot":"allow_incomplete"}"#).unwrap();
        assert_eq!(read.pre_snapshot, PreSnapshotPolicy::AllowIncomplete);
        let odd: GameLaunchParams =
            serde_json::from_str(r#"{"game":"g","pre_snapshot":"whatever"}"#).unwrap();
        assert_eq!(odd.pre_snapshot, PreSnapshotPolicy::Unknown);
    }
}
