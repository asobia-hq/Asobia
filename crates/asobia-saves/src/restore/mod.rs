//! Restore: putting a snapshot's files back into the save folders, and
//! taking a restore back after a crash.
//!
//! This is the code where a bug destroys the user's current saves. Its one
//! rule: at every moment, every byte the user had is either still in place
//! or provably in the vault. The full design, with the reasons, is in
//! `docs/spec/restore.md`; read it before changing anything here.
//!
//! ```text
//! scan of the current files ──> plan_restore ──> the user says yes
//!     ──> capture_scan(kind pre_restore) ──> restore
//!
//! restore:  refusals, plan, pre_restore checks       (nothing changed yet)
//!           journal "staging"  ──> stage/<n> files, hash-checked
//!           journal "swapping" ──> live file to old/<n>, stage/<n> into place
//!           check every file   ──> journal "committed" ──> clean up
//! ```
//!
//! | File | What it does |
//! |---|---|
//! | `mod.rs` | the public calls, refusals and results |
//! | `plan.rs` | works out the steps and every refusal, touching nothing |
//! | `journal.rs` | the journal: steps and state, as stored in the vault |
//! | `work.rs` | carries the steps out, checks them, and settles a journal (finish or roll back) |
//!
//! Undo is a restore of the `pre_restore` snapshot. After a crash,
//! [`Vault::recover_restores`] settles every journal left in the vault.

mod journal;
mod plan;
mod work;

#[cfg(test)]
pub(crate) mod tests;

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use uuid::Uuid;

pub use plan::{LeftAlone, PlannedFile, RestorePlan};

use crate::error::SavesError;
use crate::fs::{EntryKind, Fs};
use crate::manifest::RootInfo;
use crate::names::{RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::placeholders::Placeholders;
use crate::rules::Anchor;
use crate::scan::ScanReport;
use crate::vault::{ManifestRef, Vault};
use journal::{JOURNAL_FORMAT, Journal, State};
use work::Op;

/// Why a restore was refused. Always before anything was changed. Paths
/// are shown as `<root>/<path>`, never absolute.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Refusal {
    #[error("the undo snapshot is not of kind pre_restore")]
    NotPreRestore,
    #[error("the undo snapshot is not complete")]
    PreRestoreIncomplete,
    #[error("the undo snapshot belongs to another game")]
    OtherGame,
    /// A file the restore would replace or remove is not in the undo
    /// snapshot with its current content, so undo could not bring it back.
    #[error("{0} would be changed, but the undo snapshot does not hold its current content")]
    NotInPreRestore(String),
    /// The scan of the current files missed something (busy, unreadable,
    /// a lost root) or stopped early.
    #[error("the scan of the current files is not complete")]
    ScanIncomplete,
    /// The root is not a folder placeholder alone (`<winAppData>`), the
    /// only form the scan writes. Anything else would be a guess.
    #[error("root <{0}> is not a plain folder placeholder")]
    RootNotSupported(String),
    /// `<root>` (a store client's library) or `<winDir>` (invariant 12).
    #[error("root <{0}> is a store client's or the system's folder")]
    ProtectedRoot(String),
    #[error("the folder of root <{0}> is not known on this computer")]
    RootUnknown(String),
    /// Missing, a link, or a file.
    #[error("the folder of root <{0}> is missing or is not a plain folder")]
    RootNotAFolder(String),
    #[error("{0}: a folder on the way is a link")]
    LinkOnTheWay(String),
    #[error("{0}: a folder on the way is a file")]
    FileOnTheWay(String),
    /// A folder or a link sits where a snapshot file goes.
    #[error("{0} is a folder or a link, not a file")]
    TargetNotAFile(String),
    #[error("{0} is inside the vault")]
    InsideVault(String),
    #[error("{0} and another file are the same file on this computer")]
    SameFileTwice(String),
    /// A file of the scan is no longer a plain file.
    #[error("{0} changed since the scan")]
    ChangedSinceScan(String),
    /// A path that would leave its root folder. [`RelPath`] makes this
    /// impossible; the check exists so a future mistake fails safe.
    #[error("{0} would be outside its root folder")]
    OutsideRoot(String),
}

/// A file restore moved aside and could not give back or prove to be in
/// the vault. It stays in the work folder for a human; nothing deletes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptFile {
    pub root: RootToken,
    /// Where the file was.
    pub path: RelPath,
    /// Where it is now, relative to the root folder
    /// (`~asobia-restore-<op>/old/<n>`).
    pub work_file: String,
}

/// What a finished restore did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreSummary {
    /// The id of the restore, also the name of its journal.
    pub op: Uuid,
    pub replaced: usize,
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
    pub kept: Vec<KeptFile>,
    /// `false` if the files are restored but the clean-up of work folders
    /// did not finish. The journal then stays, and
    /// [`Vault::recover_restores`] finishes the clean-up.
    pub cleaned_up: bool,
}

/// How recovery settled one journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// The restore had not touched live files yet; its work was cleared.
    Cleared,
    /// The restore was in the middle of the swap; everything was put back.
    RolledBack,
    /// The restore was done; its clean-up was finished.
    Finished,
}

/// One journal [`Vault::recover_restores`] settled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Recovered {
    pub op: Uuid,
    pub settled: Settled,
    pub kept: Vec<KeptFile>,
}

impl<F: Fs> Vault<F> {
    /// What restoring `target` would do to the current files, found by
    /// `current` (a fresh scan with the game's rules). Changes nothing; it
    /// lists folders and reads files to compare them. Every refusal the
    /// restore itself would make about the files shows up here already.
    pub fn plan_restore(
        &self,
        target: &ManifestRef,
        current: &ScanReport,
        places: &Placeholders,
    ) -> Result<RestorePlan, SavesError> {
        let target = self.read_manifest(target)?;
        Ok(self.make_plan(&target, current, places)?.shown)
    }

    /// Puts the files of snapshot `target` back. See `docs/spec/restore.md`.
    ///
    /// `pre_restore` must be a complete snapshot of kind `pre_restore`
    /// holding every current file the restore replaces or removes, with
    /// its current content (invariant 3); the usual way is to capture
    /// `current` with that kind right before. Restoring `pre_restore`
    /// later undoes this restore (invariant 5).
    ///
    /// On `Ok`, the files on disk equal the snapshot (invariant 4). On
    /// `Err`, they are as they were: put back already, or by
    /// [`Vault::recover_restores`] if the putting back failed too.
    pub fn restore(
        &self,
        target: &ManifestRef,
        pre_restore: &ManifestRef,
        current: &ScanReport,
        places: &Placeholders,
    ) -> Result<RestoreSummary, SavesError> {
        if !self.restore_journals()?.is_empty() {
            return Err(SavesError::RestorePending);
        }
        let target = self.read_manifest(target)?;
        let pre_restore = self.read_manifest(pre_restore)?;
        plan::check_pre_restore(&target, &pre_restore)?;
        let plan = self.make_plan(&target, current, places)?;
        self.check_covered(&plan, &pre_restore, places.case())?;

        let mut summary = RestoreSummary {
            op: Uuid::now_v7(),
            replaced: plan.shown.replace.len(),
            added: plan.shown.add.len(),
            removed: plan.shown.remove.len(),
            unchanged: plan.shown.unchanged.len(),
            kept: Vec::new(),
            cleaned_up: true,
        };
        if plan.steps.is_empty() {
            return Ok(summary); // every file is as in the snapshot already
        }
        let roots_with_steps: BTreeMap<RootToken, RootInfo> = target
            .roots
            .iter()
            .filter(|(root, _)| plan.steps.iter().any(|s| s.root() == *root))
            .map(|(root, info)| (root.clone(), info.clone()))
            .collect();
        let journal = Journal {
            format: JOURNAL_FORMAT,
            op: summary.op,
            game: target.game.key.clone(),
            target: target.id,
            pre_restore: pre_restore.id,
            state: State::Staging,
            roots: roots_with_steps,
            steps: plan.steps,
        };
        let mut op = Op::new(self, journal, plan.roots);
        // Before anything is made, so that recovery knows of every work
        // folder that may exist.
        op.save(State::Staging)?;
        if let Err(err) = op.run(&target) {
            // Puts everything back. If that fails too (the disk is gone),
            // the journal stays and recovery finishes it.
            if op.settle().is_ok() {
                let _ = op.forget();
            }
            return Err(err);
        }
        match op.settle() {
            Ok((_, kept)) => {
                summary.kept = kept;
                summary.cleaned_up = op.forget().is_ok();
            }
            Err(_) => summary.cleaned_up = false,
        }
        Ok(summary)
    }

    /// The ids of restores whose journal is still in the vault. While there
    /// is one, [`Vault::restore`] refuses to start.
    pub fn pending_restores(&self) -> Result<Vec<Uuid>, SavesError> {
        self.restore_journals()
    }

    /// Settles every unfinished restore: rolls back one that crashed in
    /// the middle, finishes the clean-up of one that was done. Call it
    /// right after opening the vault, before anything else touches save
    /// files. It needs the placeholders because journals hold no absolute
    /// paths.
    ///
    /// Stops at the first journal it cannot settle and leaves that journal
    /// (and the ones after it) in place.
    pub fn recover_restores(&self, places: &Placeholders) -> Result<Vec<Recovered>, SavesError> {
        let mut recovered = Vec::new();
        for op_id in self.restore_journals()? {
            let journal: Journal = self.read_restore_journal(op_id)?;
            if journal.format != JOURNAL_FORMAT || journal.op != op_id {
                return Err(SavesError::BadJournal {
                    op: op_id.to_string(),
                    reason: format!("format {} or id does not match", journal.format),
                });
            }
            let mut dirs = BTreeMap::new();
            for (root, info) in &journal.roots {
                dirs.insert(root.clone(), resolve_root(places, root, info)?);
            }
            let mut op = Op::new(self, journal, dirs);
            let (settled, kept) = op.settle()?;
            op.forget()?;
            recovered.push(Recovered {
                op: op_id,
                settled,
                kept,
            });
        }
        Ok(recovered)
    }
}

// ----- helpers shared by the files of this module -----------------------

/// The folder a snapshot root stands for on this computer, or why restore
/// does not write there. Only `<anchor>` alone is accepted (see
/// [`Refusal::RootNotSupported`]), and never `<root>` or `<winDir>`.
fn resolve_root(
    places: &Placeholders,
    root: &RootToken,
    info: &RootInfo,
) -> Result<PathBuf, Refusal> {
    let anchor = Anchor::from_name(root.as_str())
        .filter(|anchor| info.resolved == format!("<{}>", anchor.name()))
        .ok_or_else(|| Refusal::RootNotSupported(root.to_string()))?;
    if matches!(anchor, Anchor::Root | Anchor::WinDir) {
        return Err(Refusal::ProtectedRoot(root.to_string()));
    }
    places
        .folder(anchor)
        .map(Path::to_path_buf)
        .ok_or_else(|| Refusal::RootUnknown(root.to_string()))
}

/// `rel` inside the root folder `dir`. [`RelPath::under`] cannot leave
/// `dir`; the check says so once more, because a mistake here would write
/// outside the save folders (invariant 9).
fn under_root(dir: &Path, root: &RootToken, rel: &RelPath) -> Result<PathBuf, SavesError> {
    let path = rel.under(dir);
    if path.starts_with(dir) {
        Ok(path)
    } else {
        Err(Refusal::OutsideRoot(shown(root, rel)).into())
    }
}

/// How a path is shown in errors and results: `<root>/<path>`.
fn shown(root: &RootToken, rel: &RelPath) -> String {
    format!("<{root}>/{rel}")
}

/// What is at `path` (not following links), or `None` if nothing is.
fn kind_of<F: Fs>(fs: &F, path: &Path, shown: &str) -> Result<Option<EntryKind>, SavesError> {
    match fs.metadata(path) {
        Ok(meta) => Ok(Some(meta.kind)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(SavesError::io("look at", shown)(e)),
    }
}

/// The object id the content of the file at `path` would have.
fn hash_file<F: Fs>(fs: &F, path: &Path, shown: &str) -> Result<ObjectId, SavesError> {
    let mut reader = fs.open(path).map_err(SavesError::io("open", shown))?;
    let mut hasher = blake3::Hasher::new();
    io::copy(&mut reader, &mut hasher).map_err(SavesError::io("read", shown))?;
    Ok(ObjectId::from_hash(hasher.finalize()))
}
