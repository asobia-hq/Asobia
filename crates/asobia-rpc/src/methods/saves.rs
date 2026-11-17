//! `saves.*`: snapshots, restore and undo.
//!
//! Snapshot, restore and undo can take seconds, so they answer at once with
//! a job ticket and report through `job.progress` events. A restore is
//! always two steps: `saves.restore.plan` shows what would change and
//! returns a plan token; `saves.restore` runs only if the files still match
//! that plan (otherwise `saves.plan_changed`, and the window plans again).

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::jobs::JobTicket;
use super::{GameId, GameRef, SnapshotId};
use crate::method::Method;

pub struct SavesList;

impl Method for SavesList {
    const NAME: &'static str = "saves.list";
    type Params = GameRef;
    type Result = SavesListResult;
}

pub struct SavesSnapshot;

impl Method for SavesSnapshot {
    const NAME: &'static str = "saves.snapshot";
    type Params = SnapshotParams;
    type Result = JobTicket;
}

pub struct SavesRestorePlan;

impl Method for SavesRestorePlan {
    const NAME: &'static str = "saves.restore.plan";
    type Params = RestoreTarget;
    type Result = RestorePlan;
}

pub struct SavesRestore;

impl Method for SavesRestore {
    const NAME: &'static str = "saves.restore";
    type Params = RestoreParams;
    type Result = JobTicket;
}

pub struct SavesUndo;

impl Method for SavesUndo {
    const NAME: &'static str = "saves.undo";
    type Params = GameRef;
    type Result = JobTicket;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavesListResult {
    /// Newest first.
    pub snapshots: Vec<SnapshotSummary>,
    pub state_seq: u64,
}

/// One snapshot as the timeline shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotSummary {
    pub id: SnapshotId,
    pub kind: SnapshotKind,
    pub created_at: Timestamp,
    #[serde(default)]
    pub label: Option<String>,
    /// Retention never drops a pinned snapshot.
    #[serde(default)]
    pub pinned: bool,
    /// False when some files could not be read (the manifest says which).
    pub complete: bool,
    pub files: u64,
    /// Total size of the files, before compression.
    pub bytes: u64,
}

/// Why the snapshot was taken (the `kind` of the vault manifest).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    PreLaunch,
    PostExit,
    /// Taken right before a restore; restoring it is "undo".
    PreRestore,
    Manual,
    /// The files changed while Asobia was not looking (cloud, another PC).
    ExternalChange,
    Baseline,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotParams {
    pub game: GameId,
    /// Shown in the timeline instead of the kind.
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreTarget {
    pub game: GameId,
    pub snapshot: SnapshotId,
}

/// What a restore would do. Nothing has changed yet.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestorePlan {
    pub game: GameId,
    pub snapshot: SnapshotId,
    /// Pass back to `saves.restore`. Opaque: a digest of the files the plan
    /// was made from.
    pub plan: PlanToken,
    pub totals: PlanTotals,
    /// The files that change. Unchanged files are only counted.
    pub changes: Vec<PlannedChange>,
    /// Things the user should read before saying yes (cloud sync, files
    /// that will be set aside, ...).
    #[serde(default)]
    pub warnings: Vec<Notice>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct PlanToken(pub String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlanTotals {
    pub replace: u64,
    pub add: u64,
    pub remove: u64,
    pub unchanged: u64,
}

/// One file a restore changes. A path is a placeholder root and a relative
/// path, never an absolute one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedChange {
    /// A placeholder name, such as `winAppData`.
    pub root: String,
    /// Relative to the root, with `/`.
    pub path: String,
    pub action: ChangeAction,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChangeAction {
    /// The file exists and gets the snapshot's content.
    Replace,
    /// The file is missing and comes back from the snapshot.
    Add,
    /// The file is not in the snapshot and goes (it stays in the undo
    /// snapshot, so nothing is lost).
    Remove,
    #[serde(other)]
    Unknown,
}

/// A machine-readable remark: a kind (translated by the window) and its
/// values. Same rules as error params: no absolute paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Notice {
    pub kind: String,
    #[serde(default)]
    pub params: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RestoreParams {
    pub game: GameId,
    pub snapshot: SnapshotId,
    pub plan: PlanToken,
}
