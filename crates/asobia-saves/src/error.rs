//! Errors of the save engine.
//!
//! Paths in errors are always relative (to the vault or to an export
//! folder), never absolute: absolute paths carry the user's name and end up
//! in logs and bug reports.

use std::io;

use crate::names::InvalidName;
use crate::object_id::ObjectId;
use crate::restore::{KeptFile, Refusal};

#[derive(Debug, thiserror::Error)]
pub enum SavesError {
    // ----- the vault as a whole --------------------------------------------
    #[error("the folder is not a vault and is not empty")]
    NotAVault,

    #[error("vault format {found} is not supported; this build reads format {supported}")]
    UnsupportedFormat { found: u32, supported: u32 },

    #[error("the VAULT marker is unreadable: {0}")]
    BadMarker(String),

    /// Another process (or another `Vault` value) has the vault open.
    #[error("the vault is in use by another process")]
    VaultBusy,

    // ----- objects -----------------------------------------------------------
    #[error("object {0} is missing")]
    ObjectMissing(ObjectId),

    #[error("object {0} is corrupt: its content does not match its hash")]
    ObjectCorrupt(ObjectId),

    /// Reading the file that was being stored failed (for example, the game
    /// holds it open). The vault itself is fine; the caller should record
    /// the file as skipped and go on.
    #[error("reading the file to store failed")]
    SourceRead(#[source] io::Error),

    /// Writing an object's content to the caller's destination failed. The
    /// object itself is fine.
    #[error("writing an object's content out failed")]
    OutputWrite(#[source] io::Error),

    // ----- manifests and other vault files -----------------------------------
    #[error("manifest {path} is invalid: {reason}")]
    BadManifest { path: String, reason: String },

    /// A file the vault never replaces (a manifest, the marker) is already
    /// there.
    #[error("{0} already exists")]
    AlreadyExists(String),

    #[error("{path} could not be turned into JSON: {reason}")]
    Serialize { path: String, reason: String },

    // ----- building a snapshot -------------------------------------------------
    #[error("root {0} is not declared in this snapshot")]
    UnknownRoot(String),

    /// The file would land on the same name as another one on Windows
    /// (or the same name twice).
    #[error("{0}")]
    PathClash(String),

    /// Two roots that Windows would see as the same folder.
    #[error("{0}")]
    RootsClash(String),

    #[error(transparent)]
    InvalidName(#[from] InvalidName),

    /// The scan stopped at its file limit, so a snapshot from it would
    /// miss files. Scan again with a higher limit.
    #[error("the scan stopped early and cannot become a snapshot")]
    ScanStoppedEarly,

    // ----- export ----------------------------------------------------------------
    #[error("the export folder is not empty")]
    ExportTargetNotEmpty,

    #[error("the export folder is inside the vault")]
    ExportInsideVault,

    // ----- restore (restore/) ------------------------------------------------------
    /// Refused before anything was changed. The reason says why.
    #[error("restore refused: {0}")]
    RestoreRefused(#[from] Refusal),

    /// A restore journal is still in the vault: call
    /// `Vault::recover_restores` first.
    #[error("an unfinished restore must be recovered first")]
    RestorePending,

    /// After the swap (or while staging), a file did not match the
    /// snapshot. The restore is rolled back: right away, or by
    /// `Vault::recover_restores` if that failed too. The path is
    /// `<root>/<path>`.
    #[error("{0} did not match the snapshot; the restore was rolled back")]
    RestoreMismatch(String),

    /// A restore failed and was rolled back, but the rollback had to keep
    /// files (their place was taken in the meantime): they are listed.
    #[error("{cause}; the rollback kept {} file(s) aside", .kept.len())]
    RestoreRolledBack {
        cause: Box<SavesError>,
        kept: Vec<KeptFile>,
    },

    #[error("restore journal {op} is unreadable: {reason}")]
    BadJournal { op: String, reason: String },

    /// `abandon_restore` was given a restore that has no pending journal,
    /// or `forget_abandoned_restore` one that has no abandoned journal.
    #[error("no unfinished restore {0} for this game")]
    RestoreNotFound(String),

    /// An unfinished restore's work folder is not in the folder the
    /// placeholder stands for now (the folder may have moved). Nothing was
    /// touched; the journal stays.
    #[error("the work folder of restore {op} is missing from <{root}>")]
    WorkFolderMissing { op: String, root: String },

    // ----- the ludusavi manifest ----------------------------------------------------
    /// The manifest is not YAML or does not have the manifest's shape. The
    /// text says where (line and column) and what was expected.
    #[error("the ludusavi manifest is invalid: {0}")]
    BadLudusavi(String),

    #[error("the ludusavi manifest is larger than {limit} bytes")]
    LudusaviTooLarge { limit: usize },

    /// Reading the manifest from the caller's reader failed.
    #[error("reading the ludusavi manifest failed")]
    LudusaviRead(#[source] io::Error),

    // ----- pins, retention and garbage collection ---------------------------------
    /// The snapshot is not in the vault, or the name given is not a
    /// manifest file name.
    #[error("snapshot {0} is not in the vault")]
    SnapshotNotFound(String),

    // ----- the disk ----------------------------------------------------------------
    #[error("{op} failed on {path}")]
    Io {
        op: &'static str,
        /// Relative to the vault or the export folder.
        path: String,
        #[source]
        source: io::Error,
    },
}

impl SavesError {
    /// Builds an I/O error for `op` on a relative `path`, for `map_err`.
    pub(crate) fn io(op: &'static str, path: impl Into<String>) -> impl FnOnce(io::Error) -> Self {
        let path = path.into();
        move |source| SavesError::Io { op, path, source }
    }
}
