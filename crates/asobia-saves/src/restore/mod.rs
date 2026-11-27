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
//!           journal "staging"   ──> folders, drafts next to targets, hash-checked
//!           journal "swapping"  ──> live file to old/<n>, draft into place
//!           check every file    ──> journal "committed"
//!           check again, delete what is proven ──> journal "cleared" ──> done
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
//! [`Vault::recover_restores`] settles every journal left in the vault;
//! [`Vault::abandon_restore`] gives one up that cannot be settled, and
//! [`Vault::forget_abandoned_restore`] lets that journal go when the user
//! says so. Until then its snapshots stay out of retention's reach.

mod journal;
mod plan;
mod work;

#[cfg(test)]
mod cloud_tests;
#[cfg(test)]
pub(crate) mod tests;

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use uuid::Uuid;

pub use plan::{LeftAlone, PlannedFile, RestorePlan};

use crate::error::SavesError;
use crate::fs::{EntryKind, Fs};
use crate::manifest::RootInfo;
use crate::names::{GameKey, RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::placeholders::Placeholders;
use crate::rules::Anchor;
use crate::scan::ScanReport;
use crate::vault::{ManifestRef, Vault};
use journal::{JOURNAL_FORMAT, Journal, State};
use work::Op;

/// The start of the name of every work file and folder of a restore. The
/// scan passes over such names, so they never end up in a snapshot.
pub(crate) const WORK_PREFIX: &str = "~asobia-restore-";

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
    /// Also a restore journal whose steps in `<root>` leave the game's
    /// Steam Cloud folder (D27): no restore writes one.
    #[error("root <{0}> is a store client's or the system's folder")]
    ProtectedRoot(String),
    /// A path inside a folder that belongs to a store client, such as
    /// Steam's `userdata` or Xbox's `wgs` (invariant 12).
    #[error("{0} is inside a store client's folder")]
    StoreClientFolder(String),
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

/// What the caller knows about the store client that owns `<root>`, the
/// one exception to invariant 12 (decision D27): Steam Cloud's folder of
/// the game, `<root>/userdata/<account>/<appid>/remote`, is restored only
/// when the caller checked that Steam is closed. The save engine does not
/// look at processes; the caller does (the daemon, read-only).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StoreClient {
    /// Nobody checked, or `<root>` is not Steam's: `<root>` stays as it is
    /// (`client_owned`), as before D27.
    #[default]
    NotChecked,
    /// `<root>` is Steam's and Steam runs now: the files of the cloud folder
    /// that would change wait (`waiting_for_client`); the rest is restored.
    SteamRunning,
    /// `<root>` is Steam's and Steam is closed now: the cloud folder is
    /// restored like any save folder.
    SteamClosed,
}

/// How a restore treats what is not plain save folders.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RestoreOptions {
    pub store_client: StoreClient,
}

/// A file restore moved aside and could not give back or prove to be in
/// the vault. It stays where it is for a human; nothing deletes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptFile {
    pub root: RootToken,
    /// The save file it belongs to.
    pub path: RelPath,
    /// Where it is now, relative to the root folder
    /// (`~asobia-restore-<op>/old/<n>`, or a draft next to `path`).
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
    /// Snapshot files not put back: the current scan does not cover them.
    pub not_restored: usize,
    /// Files of Steam Cloud's folder that would have changed, left as they
    /// are because Steam runs ([`StoreClient::SteamRunning`]). The same
    /// restore once Steam is closed puts them back.
    pub waiting_for_client: usize,
    pub kept: Vec<KeptFile>,
    /// Moves that had to fall back to check-then-rename, where a file
    /// written at that moment would have been replaced (a file system
    /// without hard links, or a read-only file).
    pub unguarded_moves: usize,
    /// `false` if the files are restored but the clean-up of work files
    /// did not finish. The journal then stays, and
    /// [`Vault::recover_restores`] finishes the clean-up.
    pub cleaned_up: bool,
}

/// How a journal was settled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// The restore had not touched live files yet; its work was cleared.
    Cleared,
    /// The restore was in the middle of the swap; everything was put back.
    RolledBack,
    /// The restore was done; its clean-up was finished.
    Finished,
    /// Only the removal of empty work folders was left.
    CleanedUp,
}

/// One journal [`Vault::recover_restores`] looked at.
#[derive(Debug)]
pub struct Recovered {
    pub game: GameKey,
    pub op: Uuid,
    /// How it was settled, or why it could not be. A journal that could
    /// not be settled stays; [`Vault::abandon_restore`] gives it up.
    pub outcome: Result<Settled, SavesError>,
    pub kept: Vec<KeptFile>,
}

/// A restore whose journal is still in the vault.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingRestore {
    pub game: GameKey,
    pub op: Uuid,
}

/// What [`Vault::abandon_restore`] left behind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Abandoned {
    pub game: GameKey,
    pub op: Uuid,
    /// The snapshot that undoes the restore, if the journal could be read.
    pub pre_restore: Option<Uuid>,
    /// Where leftovers may be, as `<root>/...`: work folders and drafts.
    /// Read from the journal; nothing was looked at or touched.
    pub leftovers: Vec<String>,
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
        self.plan_restore_with(target, current, places, RestoreOptions::default())
    }

    /// [`Vault::plan_restore`] with what the caller knows about Steam (D27).
    pub fn plan_restore_with(
        &self,
        target: &ManifestRef,
        current: &ScanReport,
        places: &Placeholders,
        options: RestoreOptions,
    ) -> Result<RestorePlan, SavesError> {
        let target = self.read_manifest(target)?;
        Ok(self.make_plan(&target, current, places, options)?.shown)
    }

    /// Puts the files of snapshot `target` back. See `docs/spec/restore.md`.
    ///
    /// `pre_restore` must be a complete snapshot of kind `pre_restore`
    /// holding every current file the restore replaces or removes, with
    /// its current content (invariant 3); the usual way is to capture
    /// `current` with that kind right before. Restoring `pre_restore`
    /// later undoes this restore (invariant 5).
    ///
    /// On `Ok`, the files on disk equal the snapshot (invariant 4), except
    /// the files listed as not restored. On `Err`, they are as they were:
    /// put back already, or by [`Vault::recover_restores`] if the putting
    /// back failed too.
    pub fn restore(
        &self,
        target: &ManifestRef,
        pre_restore: &ManifestRef,
        current: &ScanReport,
        places: &Placeholders,
    ) -> Result<RestoreSummary, SavesError> {
        self.restore_with(
            target,
            pre_restore,
            current,
            places,
            RestoreOptions::default(),
        )
    }

    /// [`Vault::restore`] with what the caller knows about Steam (D27). With
    /// [`StoreClient::SteamClosed`] the game's Steam Cloud folder is restored
    /// too, under every rule above: in the `pre_restore` snapshot first,
    /// undoable, checked. The caller checks that Steam is closed right
    /// before; the save engine cannot see it start meanwhile.
    pub fn restore_with(
        &self,
        target: &ManifestRef,
        pre_restore: &ManifestRef,
        current: &ScanReport,
        places: &Placeholders,
        options: RestoreOptions,
    ) -> Result<RestoreSummary, SavesError> {
        if !self.restore_journals_of(&target.game)?.is_empty() {
            return Err(SavesError::RestorePending);
        }
        let target = self.read_manifest(target)?;
        let pre_restore = self.read_manifest(pre_restore)?;
        plan::check_pre_restore(&target, &pre_restore)?;
        let plan = self.make_plan(&target, current, places, options)?;
        self.check_covered(&plan, &pre_restore, places.case())?;

        let mut summary = RestoreSummary {
            op: Uuid::now_v7(),
            replaced: plan.shown.replace.len(),
            added: plan.shown.add.len(),
            removed: plan.shown.remove.len(),
            unchanged: plan.shown.unchanged.len(),
            not_restored: plan.shown.not_restored.len(),
            waiting_for_client: plan.shown.waiting_for_client.len(),
            kept: Vec::new(),
            unguarded_moves: 0,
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
        // Before anything is made, so that recovery knows of everything
        // that may exist.
        op.save(State::Staging)?;
        if let Err(err) = op.run(&plan.checked) {
            return Err(Self::roll_back_after(&mut op, err));
        }
        summary.unguarded_moves = op.unguarded_moves();
        match op.settle() {
            Ok((_, kept)) => {
                summary.kept = kept;
                summary.cleaned_up = op.forget().is_ok();
            }
            Err(_) => summary.cleaned_up = false,
        }
        Ok(summary)
    }

    /// Rolls a failed restore back right away and says what happened. If
    /// the rollback fails too (the disk is gone), the journal stays and
    /// recovery finishes it; the first error is what counts.
    fn roll_back_after(op: &mut Op<'_, F>, err: SavesError) -> SavesError {
        match op.settle() {
            Ok((_, kept)) => {
                let _ = op.forget();
                if kept.is_empty() {
                    err
                } else {
                    SavesError::RestoreRolledBack {
                        cause: Box::new(err),
                        kept,
                    }
                }
            }
            Err(_) => err,
        }
    }

    /// The restores whose journal is still in the vault. While a game has
    /// one, [`Vault::restore`] and [`Vault::capture_scan`] refuse that
    /// game.
    pub fn pending_restores(&self) -> Result<Vec<PendingRestore>, SavesError> {
        Ok(self
            .restore_journals()?
            .into_iter()
            .map(|(game, op)| PendingRestore { game, op })
            .collect())
    }

    /// The snapshots the unfinished restores of `game` still name: the
    /// target and the `pre_restore` snapshot of each pending journal and
    /// of each abandoned one. Retention keeps them, and so garbage
    /// collection keeps their objects: recovery deletes a user's
    /// moved-away file only while this vault holds its content, and the
    /// leftovers of an abandoned restore may still need it. An abandoned
    /// journal holds until [`Vault::forget_abandoned_restore`]. A journal
    /// that cannot be read is an error, because it could name any
    /// snapshot.
    pub(crate) fn snapshots_held_by_restores(
        &self,
        game: &GameKey,
    ) -> Result<BTreeSet<Uuid>, SavesError> {
        let mut journals = Vec::new();
        for op in self.restore_journals_of(game)? {
            journals.push((op, self.read_restore_journal::<Journal>(game, op)?));
        }
        for op in self.abandoned_journals_of(game)? {
            journals.push((op, self.read_abandoned_journal::<Journal>(game, op)?));
        }
        let mut held = BTreeSet::new();
        for (op, journal) in journals {
            if journal.format != JOURNAL_FORMAT {
                return Err(SavesError::BadJournal {
                    op: op.to_string(),
                    reason: format!("format {}", journal.format),
                });
            }
            held.insert(journal.target);
            held.insert(journal.pre_restore);
        }
        Ok(held)
    }

    /// Settles every unfinished restore: rolls back one that crashed in
    /// the middle, finishes the clean-up of one that was done. Call it
    /// right after opening the vault, before anything else touches save
    /// files. It needs the placeholders because journals hold no absolute
    /// paths.
    ///
    /// Each journal gets its own [`Recovered`]; one that cannot be settled
    /// stays, blocks only its own game, and does not stop the others.
    pub fn recover_restores(&self, places: &Placeholders) -> Result<Vec<Recovered>, SavesError> {
        self.recover(self.restore_journals()?, places)
    }

    /// [`Vault::recover_restores`] for one game's journals only, with that
    /// game's placeholders (its `<root>`, `<base>` and ids). The daemon
    /// knows the placeholders game by game, so it settles each game this
    /// way. Other games' journals are not looked at.
    pub fn recover_restores_of(
        &self,
        game: &GameKey,
        places: &Placeholders,
    ) -> Result<Vec<Recovered>, SavesError> {
        let journals = self
            .restore_journals_of(game)?
            .into_iter()
            .map(|op| (game.clone(), op))
            .collect();
        self.recover(journals, places)
    }

    fn recover(
        &self,
        journals: Vec<(GameKey, Uuid)>,
        places: &Placeholders,
    ) -> Result<Vec<Recovered>, SavesError> {
        let mut recovered = Vec::new();
        for (game, op) in journals {
            let (outcome, kept) = match self.recover_one(&game, op, places) {
                Ok((settled, kept)) => (Ok(settled), kept),
                Err(err) => (Err(err), Vec::new()),
            };
            recovered.push(Recovered {
                game,
                op,
                outcome,
                kept,
            });
        }
        Ok(recovered)
    }

    fn recover_one(
        &self,
        game: &GameKey,
        op_id: Uuid,
        places: &Placeholders,
    ) -> Result<(Settled, Vec<KeptFile>), SavesError> {
        let journal: Journal = self.read_restore_journal(game, op_id)?;
        if journal.format != JOURNAL_FORMAT || journal.op != op_id || journal.game != *game {
            return Err(SavesError::BadJournal {
                op: op_id.to_string(),
                reason: format!(
                    "format {}, or its id or game does not match its file",
                    journal.format
                ),
            });
        }
        let mut dirs = BTreeMap::new();
        for (root, info) in &journal.roots {
            let dir = if is_protected_root(root, info) {
                // Only a restore into Steam Cloud's folder (D27) writes a
                // journal with `<root>`; every one of its steps there must
                // stay inside that folder.
                plan::cloud_root_of(&journal, root, places)?
            } else {
                resolve_root(places, root, info)?
            };
            dirs.insert(root.clone(), dir);
        }
        let mut op = Op::new(self, journal, dirs);
        let settled = op.settle()?;
        op.forget()?;
        Ok(settled)
    }

    /// Gives up an unfinished restore that cannot be settled (its work
    /// folder was deleted, its journal is unreadable). Changes no save
    /// file and deletes nothing: work folders and drafts stay where they
    /// are, and the journal is renamed to `<op>.abandoned.json`, so it no
    /// longer blocks the game. The result says which snapshot undoes the
    /// restore and where leftovers may be.
    ///
    /// The abandoned journal still keeps its target and its `pre_restore`
    /// snapshot from retention (or, if it cannot be read, its whole game),
    /// until [`Vault::forget_abandoned_restore`] deletes it.
    pub fn abandon_restore(&self, game: &GameKey, op: Uuid) -> Result<Abandoned, SavesError> {
        if !self.restore_journals_of(game)?.contains(&op) {
            return Err(SavesError::RestoreNotFound(op.to_string()));
        }
        let journal = self.read_restore_journal::<Journal>(game, op).ok();
        self.mark_restore_abandoned(game, op)?;
        Ok(Abandoned {
            game: game.clone(),
            op,
            pre_restore: journal.as_ref().map(|j| j.pre_restore),
            leftovers: journal
                .as_ref()
                .map(work::leftover_places)
                .unwrap_or_default(),
        })
    }

    /// The restores given up with [`Vault::abandon_restore`] whose journal
    /// is still in the vault. Each one keeps its target and its
    /// `pre_restore` snapshot from retention until it is forgotten.
    pub fn abandoned_restores(&self) -> Result<Vec<PendingRestore>, SavesError> {
        Ok(self
            .abandoned_journals()?
            .into_iter()
            .map(|(game, op)| PendingRestore { game, op })
            .collect())
    }

    /// Deletes the journal of an abandoned restore
    /// (`restores/<game>/<op>.abandoned.json`), and nothing else: no save
    /// file, no work folder or draft, no snapshot. Only the user calls
    /// this, once the leftovers of the restore are dealt with. From then
    /// on retention judges the restore's target and `pre_restore`
    /// snapshot by its usual rules. A pending restore cannot be forgotten
    /// this way: settle or abandon it first.
    pub fn forget_abandoned_restore(&self, game: &GameKey, op: Uuid) -> Result<(), SavesError> {
        if !self.abandoned_journals_of(game)?.contains(&op) {
            return Err(SavesError::RestoreNotFound(op.to_string()));
        }
        self.remove_abandoned_journal(game, op)
    }
}

// ----- helpers shared by the files of this module -----------------------

/// Whether a snapshot root is `<root>` or `<winDir>` in the form the scan
/// writes: restore leaves its files as they are (invariant 12).
fn is_protected_root(root: &RootToken, info: &RootInfo) -> bool {
    Anchor::from_name(root.as_str())
        .filter(|anchor| info.resolved == format!("<{}>", anchor.name()))
        .is_some_and(|anchor| matches!(anchor, Anchor::Root | Anchor::WinDir))
}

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
pub(crate) fn shown(root: &RootToken, rel: &RelPath) -> String {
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
pub(crate) fn hash_file<F: Fs>(fs: &F, path: &Path, shown: &str) -> Result<ObjectId, SavesError> {
    let mut reader = fs.open(path).map_err(SavesError::io("open", shown))?;
    let mut hasher = blake3::Hasher::new();
    io::copy(&mut reader, &mut hasher).map_err(SavesError::io("read", shown))?;
    Ok(ObjectId::from_hash(hasher.finalize()))
}
