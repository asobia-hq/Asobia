//! Asobia's own downloads (protocol 1.15, feature `installs`): installs, updates, repairs
//! and uninstalls of games whose store Asobia downloads itself (every store but Steam,
//! whose own client must download: `game.install` still opens Steam's dialog for a Steam
//! game). The rules are in `docs/spec/install.md`.
//!
//! ```text
//! game.install {game}                     -> {job?}   (no job: Steam's own dialog opened)
//! game.update / game.repair {game}        -> {job}
//! game.uninstall {game, pre_snapshot?}    -> {job}    (a copy of the saves first)
//! installs.list {}                        -> {jobs, state_seq}
//! installs.pause / resume / cancel {job}  -> {}
//! install.changed  InstallJob: queued -> running (stage saves, then work) -> done | failed | cancelled
//!                  paused (by the user), held (a game runs; goes on by itself)
//! ```

use serde::{Deserialize, Serialize};

use super::jobs::{JobId, JobRef};
use super::launch::PreSnapshotPolicy;
use super::{GameId, GameRef};
use crate::error::RpcError;
use crate::method::{Event, Method, NoParams, NoResult};

/// What `game.install` (1.15), `game.update`, `game.repair` and `game.uninstall` answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallStarted {
    /// The job that does it. `None` from `game.install` when the store's own client was
    /// opened instead (Steam), and from daemons before 1.15 (whose answer is `{}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
}

/// Updates a game an engine of Asobia installed. Refused: `library.unknown_game`,
/// `install.not_ours` (its store's own launcher installed it), `install.game_busy`.
pub struct GameUpdate;

impl Method for GameUpdate {
    const NAME: &'static str = "game.update";
    type Params = GameRef;
    type Result = InstallStarted;
}

/// Checks a game's files and fetches what is broken; as [`GameUpdate`].
pub struct GameRepair;

impl Method for GameRepair {
    const NAME: &'static str = "game.repair";
    type Params = GameRef;
    type Result = InstallStarted;
}

/// Removes a game's files from the disk, after a copy of its saves. The window asks the
/// user first. Refused at once as [`GameUpdate`], and: `saves.game_running` (the game
/// runs), `saves.unknown_paths` (nobody knows where its saves are and `pre_snapshot` is
/// not `skip`). The copy's own failures end the job failed with the saves' error, and the
/// files stay.
pub struct GameUninstall;

impl Method for GameUninstall {
    const NAME: &'static str = "game.uninstall";
    type Params = UninstallParams;
    type Result = InstallStarted;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UninstallParams {
    pub game: GameId,
    /// The copy of the saves before the files go, as for a launch. Missing: `required`.
    #[serde(default, skip_serializing_if = "PreSnapshotPolicy::is_required")]
    pub pre_snapshot: PreSnapshotPolicy,
}

/// Every job of the queue: the active ones and the last few that ended.
pub struct InstallsList;

impl Method for InstallsList {
    const NAME: &'static str = "installs.list";
    type Params = NoParams;
    type Result = InstallsListResult;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallsListResult {
    /// In the order they came.
    pub jobs: Vec<InstallJob>,
    /// The event number the list was taken at: apply only `install.changed` with a higher
    /// `seq`.
    pub state_seq: u64,
}

/// Pauses a job: one that waits stops waiting, one that runs stops soon. `jobs.unknown_job`
/// for a job that ended or never was.
pub struct InstallsPause;

impl Method for InstallsPause {
    const NAME: &'static str = "installs.pause";
    type Params = JobRef;
    type Result = NoResult;
}

/// Lets a paused job go on (it waits for its turn). As [`InstallsPause`].
pub struct InstallsResume;

impl Method for InstallsResume {
    const NAME: &'static str = "installs.resume";
    type Params = JobRef;
    type Result = NoResult;
}

/// Cancels a job. What it downloaded stays for the next try. As [`InstallsPause`].
pub struct InstallsCancel;

impl Method for InstallsCancel {
    const NAME: &'static str = "installs.cancel";
    type Params = JobRef;
    type Result = NoResult;
}

/// A job changed: its state, its stage or its progress (at most a few times a second).
pub struct InstallChangedEvent;

impl Event for InstallChangedEvent {
    const NAME: &'static str = "install.changed";
    type Payload = InstallJob;
}

/// One job, as the window shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstallJob {
    pub job: JobId,
    pub game: GameId,
    pub verb: InstallVerb,
    pub state: InstallPhase,
    /// While it runs: `saves` (the copy before an uninstall), then `work`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stage: Option<InstallStage>,
    #[serde(default)]
    pub done_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// Bytes a second, measured while it runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_bps: Option<u64>,
    /// Seconds left at that rate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eta_s: Option<u64>,
    /// With `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// An uninstall whose files already go: it can no longer be paused or cancelled
    /// (`install.files_going`). Sent only when true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub files_going: bool,
    /// (1.16) A finished install of a game Asobia cannot start yet (the launch through its
    /// engine is not built; the game's store does not list it as installed): the window
    /// says so instead of "have fun". Sent only when true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub start_later: bool,
    /// (1.16) The game's files may be half done now (an update, a repair or an uninstall
    /// of it began and did not finish; `install.files_unfinished` refuses its launch): a
    /// cancelled update or check says "check the files" only with this. Not after a job
    /// whose engine failed before it touched a file. Sent only when true.
    #[serde(default, skip_serializing_if = "is_false")]
    pub files_unfinished: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallVerb {
    Install,
    Update,
    Repair,
    Uninstall,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    /// Waits for its turn (another job runs on its disk).
    Queued,
    Running,
    /// The user paused it.
    Paused,
    /// A game runs: it goes on by itself once no game runs.
    Held,
    Done,
    Failed,
    Cancelled,
    /// A state of a newer daemon: read as final, list again.
    #[serde(other)]
    Unknown,
}

impl InstallPhase {
    /// True for a job that will not change any more (and for a state this client does
    /// not know).
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Cancelled | Self::Unknown
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallStage {
    /// The copy of the saves before an uninstall.
    Saves,
    Work,
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_daemons_empty_answer_reads_as_no_job_and_odd_words_as_unknown() {
        let started: InstallStarted = serde_json::from_str("{}").unwrap();
        assert_eq!(started.job, None);
        let job: InstallJob = serde_json::from_str(
            r#"{"job":"j","game":"g","verb":"move","state":"verifying","stage":"x","seq":3}"#,
        )
        .unwrap();
        assert_eq!(
            (job.verb, job.state, job.stage),
            (
                InstallVerb::Unknown,
                InstallPhase::Unknown,
                Some(InstallStage::Unknown)
            )
        );
        assert!(job.state.is_final() && !InstallPhase::Held.is_final());
    }

    #[test]
    fn a_plain_uninstall_keeps_the_default_copy_off_the_wire() {
        let params = UninstallParams {
            game: GameId("epic-x".into()),
            pre_snapshot: PreSnapshotPolicy::Required,
        };
        assert_eq!(
            serde_json::to_string(&params).unwrap(),
            r#"{"game":"epic-x"}"#
        );
    }
}
