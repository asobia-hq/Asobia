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

// ----- 1.6: where the saves are, the copies of every game, pins -------------

/// `saves.locations` (1.6): where a game's saves are and who said so.
pub struct SavesLocations;

impl Method for SavesLocations {
    const NAME: &'static str = "saves.locations";
    type Params = GameRef;
    type Result = SaveLocations;
}

/// `saves.overview` (1.6): every game with copies in the vault.
pub struct SavesOverview;

impl Method for SavesOverview {
    const NAME: &'static str = "saves.overview";
    type Params = crate::method::NoParams;
    type Result = SavesOverviewResult;
}

/// `saves.pin` (1.6): keep a copy whatever retention says, or let it go again.
pub struct SavesPin;

impl Method for SavesPin {
    const NAME: &'static str = "saves.pin";
    type Params = PinParams;
    type Result = crate::method::NoResult;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SaveLocations {
    pub game: GameId,
    /// Whose rules these are: the user's own, or the guessed layers.
    pub from: LocationsFrom,
    /// The rules in placeholder form (`<winDocuments>/My Games/Game`), never an
    /// absolute path.
    pub rules: Vec<SaveLocation>,
    /// Steam Cloud lists files that gave no rule: a copy may miss some.
    #[serde(default)]
    pub steam_partial: bool,
    /// Where the ludusavi manifest is now.
    pub manifest: ManifestState,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationsFrom {
    User,
    Guessed,
    /// Nobody knows.
    None,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SaveLocation {
    pub rule: String,
    /// Every layer that gave the rule, in the order of `save-paths.md`.
    pub sources: Vec<LocationSource>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LocationSource {
    User,
    SteamCloud,
    Ludusavi,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ManifestState {
    Loading,
    Ready,
    Unavailable,
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavesOverviewResult {
    /// Games with at least one copy, the newest copy first.
    pub games: Vec<GameCopies>,
    /// The files of the newest copy of every game together (before
    /// compression; the vault keeps each content once).
    pub bytes: u64,
}

/// One game's copies, in short.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameCopies {
    pub game: GameId,
    /// As the library shows it; the game key when the library no longer has it.
    pub title: String,
    pub copies: u32,
    pub pinned: u32,
    pub last_at: Timestamp,
    /// The files of the newest copy, before compression.
    pub bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PinParams {
    pub game: GameId,
    pub snapshot: SnapshotId,
    pub pinned: bool,
}
