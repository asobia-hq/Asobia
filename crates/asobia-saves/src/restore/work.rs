//! Carrying out a planned restore, and settling its journal: finishing it
//! or rolling it back. The same code settles a journal right after an
//! error and after a crash, so the two can never drift apart.
//!
//! The steps and the rules for deleting are in `docs/spec/restore.md`,
//! "Where the work happens", "The steps of `restore`", "Rollback" and
//! "What is deleted, and when".

use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::journal::{Journal, State, Step};
use super::{KeptFile, Settled, WORK_PREFIX, hash_file, kind_of, shown, under_root};
use crate::error::SavesError;
use crate::fs::{EntryKind, Fs, Moved, NewFile};
use crate::manifest::Entry;
use crate::names::{RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::vault::Vault;

/// The folder inside a work folder that holds the user's moved files.
const OLD: &str = "old";

/// `~asobia-restore-<op>`: the work folder in each root folder.
fn work_name(op: Uuid) -> String {
    format!("{WORK_PREFIX}{op}")
}

/// `~asobia-restore-<op>-<n>.part`: the draft of step `n`, next to its
/// target. A fixed-length name, so a long file name does not push it over
/// the 255-byte limit.
fn draft_name(op: Uuid, n: usize) -> String {
    format!("{WORK_PREFIX}{op}-{n}.part")
}

/// The folder part of a relative path, as `<root>/...` text.
fn shown_folder_of(root: &RootToken, rel: &RelPath) -> String {
    match rel.as_str().rsplit_once('/') {
        Some((folder, _)) => format!("<{root}>/{folder}"),
        None => format!("<{root}>"),
    }
}

/// Where the leftovers of a restore may be, from its journal alone: the
/// work folders and the drafts, as `<root>/...` text. For a restore that
/// is given up (`Vault::abandon_restore`); nothing is looked at.
pub(crate) fn leftover_places(journal: &Journal) -> Vec<String> {
    let mut places: Vec<String> = journal
        .roots
        .keys()
        .map(|root| format!("<{root}>/{}", work_name(journal.op)))
        .collect();
    for (n, step) in journal.steps.iter().enumerate() {
        if let Step::Replace { root, path, .. } | Step::Add { root, path, .. } = step {
            let folder = shown_folder_of(root, path);
            places.push(format!("{folder}/{}", draft_name(journal.op, n)));
        }
    }
    places
}

/// One restore, with its journal and the folders of its roots.
pub(crate) struct Op<'v, F: Fs> {
    vault: &'v Vault<F>,
    journal: Journal,
    /// The folder of every root the restore touches or checks. Absolute,
    /// so `Op` has no `Debug`.
    dirs: BTreeMap<RootToken, PathBuf>,
    /// Moves that had to fall back to check-then-rename.
    unguarded: Cell<usize>,
}

impl<'v, F: Fs> Op<'v, F> {
    pub(crate) fn new(
        vault: &'v Vault<F>,
        journal: Journal,
        dirs: BTreeMap<RootToken, PathBuf>,
    ) -> Self {
        Self {
            vault,
            journal,
            dirs,
            unguarded: Cell::new(0),
        }
    }

    fn fs(&self) -> &F {
        self.vault.fs()
    }

    /// How many moves had no protection against a file appearing at the
    /// destination (see [`Moved::Renamed`]).
    pub(crate) fn unguarded_moves(&self) -> usize {
        self.unguarded.get()
    }

    // ----- where things are ---------------------------------------------

    fn root_dir(&self, root: &RootToken) -> Result<&Path, SavesError> {
        self.dirs
            .get(root)
            .map(PathBuf::as_path)
            .ok_or_else(|| SavesError::BadJournal {
                op: self.journal.op.to_string(),
                reason: format!("a step uses root {root}, which the journal does not declare"),
            })
    }

    /// A live path: the file or folder the user sees.
    fn live(&self, root: &RootToken, rel: &RelPath) -> Result<PathBuf, SavesError> {
        under_root(self.root_dir(root)?, root, rel)
    }

    fn work_dir(&self, root: &RootToken) -> Result<PathBuf, SavesError> {
        Ok(self.root_dir(root)?.join(work_name(self.journal.op)))
    }

    /// `old/<n>`: where step `n` puts the user's current file.
    fn old_file(&self, root: &RootToken, n: usize) -> Result<PathBuf, SavesError> {
        Ok(self.work_dir(root)?.join(OLD).join(n.to_string()))
    }

    /// The draft of step `n`, in the folder of its target `path`, so that
    /// it gets that folder's permissions.
    fn draft(&self, root: &RootToken, path: &RelPath, n: usize) -> Result<PathBuf, SavesError> {
        let target = self.live(root, path)?;
        Ok(target.with_file_name(draft_name(self.journal.op, n)))
    }

    /// The draft of step `n`, if the step has one.
    fn draft_of(&self, n: usize, step: &Step) -> Result<Option<PathBuf>, SavesError> {
        match step {
            Step::Replace { root, path, .. } | Step::Add { root, path, .. } => {
                self.draft(root, path, n).map(Some)
            }
            Step::MakeDir { .. } | Step::Remove { .. } => Ok(None),
        }
    }

    /// A path of this restore as `<root>/...`, for errors and results.
    fn shown_path(&self, path: &Path) -> String {
        for (root, dir) in &self.dirs {
            if let Ok(rest) = path.strip_prefix(dir) {
                return format!("<{root}>/{}", rest.to_string_lossy().replace('\\', "/"));
            }
        }
        "a restore path".into()
    }

    // ----- the journal ----------------------------------------------------

    /// Writes the journal with a new state. The state in memory changes
    /// only once the journal on disk says so.
    pub(crate) fn save(&mut self, state: State) -> Result<(), SavesError> {
        let mut next = self.journal.clone();
        next.state = state;
        self.vault
            .write_restore_journal(&next.game, next.op, &next)?;
        self.journal = next;
        Ok(())
    }

    /// Deletes the journal of a settled restore.
    pub(crate) fn forget(&self) -> Result<(), SavesError> {
        self.vault
            .remove_restore_journal(&self.journal.game, self.journal.op)
    }

    // ----- forward --------------------------------------------------------

    /// From a journal in state `staging` to `committed`: work folders,
    /// folders, drafts, swap, check. `checked` are the snapshot files that
    /// must be on disk afterwards. On `Err`, call [`Op::settle`] to roll
    /// back.
    pub(crate) fn run(&mut self, checked: &[Entry]) -> Result<(), SavesError> {
        self.make_work_folders()?;
        self.make_folders()?;
        self.stage()?;
        self.save(State::Swapping)?;
        self.swap()?;
        self.check(checked)?;
        self.save(State::Committed)
    }

    fn make_work_folders(&self) -> Result<(), SavesError> {
        for root in self.journal.roots.keys() {
            let work = self.work_dir(root)?;
            let shown_work = self.shown_path(&work);
            if kind_of(self.fs(), &work, &shown_work)?.is_some() {
                return Err(SavesError::AlreadyExists(shown_work));
            }
            self.fs()
                .create_dir_all(&work.join(OLD))
                .map_err(SavesError::io("create folder", shown_work))?;
        }
        Ok(())
    }

    /// Makes the folders of the `make_dir` steps, parents first. Drafts go
    /// next to their targets, so the folders must be there before staging.
    fn make_folders(&self) -> Result<(), SavesError> {
        for step in &self.journal.steps {
            if let Step::MakeDir { root, path } = step {
                self.fs()
                    .create_dir_all(&self.live(root, path)?)
                    .map_err(SavesError::io("create folder", shown(root, path)))?;
            }
        }
        Ok(())
    }

    /// Lays out every new file from the vault into its draft, synced, and
    /// reads it back to check its hash.
    fn stage(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate() {
            if let (Some(draft), Some(new)) = (self.draft_of(n, step)?, step.new_object()) {
                self.stage_one(&draft, new)?;
            }
        }
        Ok(())
    }

    fn stage_one(&self, draft: &Path, new: ObjectId) -> Result<(), SavesError> {
        let shown_draft = self.shown_path(draft);
        let mut file = self
            .fs()
            .create_new(draft)
            .map_err(SavesError::io("create", shown_draft.clone()))?;
        let written = self.vault.read_object(new, &mut file).and_then(|_| {
            file.sync()
                .map_err(SavesError::io("sync", shown_draft.clone()))
        });
        drop(file); // Windows cannot move a file that is still open
        written?;
        if hash_file(self.fs(), draft, &shown_draft)? != new {
            return Err(SavesError::RestoreMismatch(shown_draft));
        }
        Ok(())
    }

    /// Changes the live files, step by step, in journal order.
    fn swap(&self) -> Result<(), SavesError> {
        let mut touched = BTreeSet::new();
        for (n, step) in self.journal.steps.iter().enumerate() {
            match step {
                Step::MakeDir { .. } => continue, // made while staging
                Step::Remove { root, live, .. } => {
                    self.move_file(&self.live(root, live)?, &self.old_file(root, n)?)?;
                }
                Step::Replace {
                    root, live, path, ..
                } => {
                    self.move_file(&self.live(root, live)?, &self.old_file(root, n)?)?;
                    self.move_file(&self.draft(root, path, n)?, &self.live(root, path)?)?;
                }
                Step::Add { root, path, .. } => {
                    self.move_file(&self.draft(root, path, n)?, &self.live(root, path)?)?;
                }
            }
            if let Some(parent) = self.live_of(step)?.parent() {
                touched.insert(parent.to_path_buf());
            }
        }
        // Make the moves durable before the journal says "committed".
        // Best effort, like every folder sync in the vault.
        for folder in touched {
            let _ = self.fs().sync_dir(&folder);
        }
        Ok(())
    }

    /// The live path a step changes.
    fn live_of(&self, step: &Step) -> Result<PathBuf, SavesError> {
        match step {
            Step::MakeDir { root, path } | Step::Add { root, path, .. } => self.live(root, path),
            Step::Remove { root, live, .. } | Step::Replace { root, live, .. } => {
                self.live(root, live)
            }
        }
    }

    /// Moves a file, never over another one (see [`Fs::move_no_replace`]).
    fn move_file(&self, from: &Path, to: &Path) -> Result<(), SavesError> {
        let shown_to = self.shown_path(to);
        match self.fs().move_no_replace(from, to) {
            Ok(moved) => {
                self.count(moved);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                Err(SavesError::AlreadyExists(shown_to))
            }
            Err(e) => Err(SavesError::io("move", shown_to)(e)),
        }
    }

    fn count(&self, moved: Moved) {
        if moved == Moved::Renamed {
            self.unguarded.set(self.unguarded.get() + 1);
        }
    }

    /// Invariant 4: every snapshot file the plan restores or found
    /// unchanged is in place with its content, and every removed file is
    /// gone.
    fn check(&self, checked: &[Entry]) -> Result<(), SavesError> {
        for entry in checked {
            if !self.holds(&self.live(&entry.root, &entry.path)?, entry.object)? {
                return Err(SavesError::RestoreMismatch(shown(&entry.root, &entry.path)));
            }
        }
        for step in &self.journal.steps {
            if let Step::Remove { root, live, .. } = step
                && self.is_there(&self.live(root, live)?)?
            {
                return Err(SavesError::RestoreMismatch(shown(root, live)));
            }
        }
        Ok(())
    }

    // ----- settling: finish or roll back --------------------------------

    /// Brings the restore to an end from whatever state its journal is
    /// in, looking at the disk rather than trusting how far it got. Safe to
    /// run again after a crash in the middle of it. Does not delete the
    /// journal; [`Op::forget`] does, once this returned `Ok`.
    pub(crate) fn settle(&mut self) -> Result<(Settled, Vec<KeptFile>), SavesError> {
        let settled = match self.journal.state {
            State::Staging => {
                self.delete_drafts()?;
                self.undo_made_folders()?;
                Settled::Cleared
            }
            State::Swapping => {
                self.check_work_folders_are_there()?;
                self.delete_drafts()?;
                self.undo()?;
                self.save(State::RolledBack)?;
                Settled::RolledBack
            }
            State::RolledBack => {
                self.check_work_folders_are_there()?;
                self.delete_drafts()?;
                Settled::RolledBack
            }
            State::Committed => {
                self.check_work_folders_are_there()?;
                self.delete_proven_old_files()?;
                Settled::Finished
            }
            State::Cleared => Settled::CleanedUp,
        };
        let kept = self.kept_files()?;
        if self.journal.state != State::Cleared {
            self.save(State::Cleared)?;
        }
        self.remove_empty_work_folders()?;
        Ok((settled, kept))
    }

    /// Every root with steps has its work folder from before `swapping`
    /// until after `cleared`. A missing one means the placeholder points
    /// elsewhere now, or someone deleted the folder: touching anything
    /// could move files in the wrong place or lose kept ones.
    fn check_work_folders_are_there(&self) -> Result<(), SavesError> {
        for root in self.journal.roots.keys() {
            let work = self.work_dir(root)?;
            if kind_of(self.fs(), &work, &self.shown_path(&work))? != Some(EntryKind::Dir) {
                return Err(SavesError::WorkFolderMissing {
                    op: self.journal.op.to_string(),
                    root: root.to_string(),
                });
            }
        }
        Ok(())
    }

    /// Deletes every draft of this restore that is still there. Drafts are
    /// made by this restore and are copies of vault objects. Never called
    /// after `committed`: a draft then means a lost move (see
    /// [`Op::kept_files`]).
    fn delete_drafts(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate() {
            if let Some(draft) = self.draft_of(n, step)?
                && self.is_there(&draft)?
            {
                self.delete(&draft)?;
            }
        }
        Ok(())
    }

    /// Removes the folders the restore made, children first, where empty.
    fn undo_made_folders(&self) -> Result<(), SavesError> {
        for step in self.journal.steps.iter().rev() {
            if let Step::MakeDir { root, path } = step {
                self.remove_made_dir(root, path)?;
            }
        }
        Ok(())
    }

    /// Undoes every step, last first.
    fn undo(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate().rev() {
            self.undo_step(n, step)?;
        }
        Ok(())
    }

    fn undo_step(&self, n: usize, step: &Step) -> Result<(), SavesError> {
        match step {
            Step::MakeDir { root, path } => self.remove_made_dir(root, path),
            Step::Add { root, path, new } => {
                // The restored file: its content is a vault object.
                let placed = self.live(root, path)?;
                if self.holds(&placed, *new)? {
                    self.delete(&placed)?;
                }
                Ok(())
            }
            Step::Replace {
                root,
                live,
                path,
                old,
                new,
            } => {
                let moved = self.old_file(root, n)?;
                if !self.is_there(&moved)? {
                    return Ok(()); // the live file was never moved
                }
                let placed = self.live(root, path)?;
                if self.holds(&placed, *new)? {
                    self.delete(&placed)?;
                }
                self.put_back(&moved, &self.live(root, live)?, *old)
            }
            Step::Remove { root, live, old } => {
                let moved = self.old_file(root, n)?;
                if !self.is_there(&moved)? {
                    return Ok(());
                }
                self.put_back(&moved, &self.live(root, live)?, *old)
            }
        }
    }

    /// Moves `old/<n>` back to the live path. If the live path is taken by
    /// a file with the same content (a crash between the link and the
    /// unlink of the move out), `old/<n>` is only a second name and goes.
    /// If it is taken by anything else, `old/<n>` stays and is reported as
    /// kept.
    fn put_back(&self, moved: &Path, live: &Path, old: ObjectId) -> Result<(), SavesError> {
        match self.fs().move_no_replace(moved, live) {
            Ok(how) => {
                self.count(how);
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                if self.holds(live, old)? {
                    self.delete(moved)?;
                }
                Ok(())
            }
            Err(e) => Err(SavesError::io("move back", self.shown_path(live))(e)),
        }
    }

    /// Removes a folder the restore made, if it is still an empty folder.
    fn remove_made_dir(&self, root: &RootToken, path: &RelPath) -> Result<(), SavesError> {
        let dir = self.live(root, path)?;
        let shown_dir = shown(root, path);
        if kind_of(self.fs(), &dir, &shown_dir)? != Some(EntryKind::Dir) {
            return Ok(());
        }
        match self.fs().remove_empty_dir(&dir) {
            Ok(()) => Ok(()),
            // Someone put a file there; the folder is theirs now.
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(e) => Err(SavesError::io("remove folder", shown_dir)(e)),
        }
    }

    /// After `committed`: deletes `old/<n>` only with proof that nothing is
    /// lost: the live side of the step is as the restore left it (the
    /// journal alone is not trusted: on Windows a lost rename can survive a
    /// power cut), this vault holds the `old` object intact, and the file
    /// hashes to it. On any doubt it stays (kept).
    fn delete_proven_old_files(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate() {
            let (root, live_is_right, old) = match step {
                Step::Replace {
                    root,
                    path,
                    old,
                    new,
                    ..
                } => (root, self.holds(&self.live(root, path)?, *new)?, *old),
                Step::Remove { root, live, old } => {
                    (root, !self.is_there(&self.live(root, live)?)?, *old)
                }
                Step::MakeDir { .. } | Step::Add { .. } => continue,
            };
            let moved = self.old_file(root, n)?;
            if live_is_right
                && self.is_there(&moved)?
                && self.vault.check_object(old).is_ok()
                && self.holds(&moved, old)?
            {
                self.delete(&moved)?;
            }
        }
        Ok(())
    }

    /// The files of this restore that are still in its work places: files
    /// in `old/` (not put back, or not proven), and drafts (only after
    /// `committed`, where they mean a lost move). They stay, and are
    /// reported.
    fn kept_files(&self) -> Result<Vec<KeptFile>, SavesError> {
        let mut kept = Vec::new();
        for root in self.journal.roots.keys() {
            let old = self.work_dir(root)?.join(OLD);
            for n in self.step_files(&old)? {
                if let Some((live, _)) = self.journal.steps.get(n).and_then(Step::old_file) {
                    kept.push(KeptFile {
                        root: root.clone(),
                        path: live.clone(),
                        work_file: format!("{}/{OLD}/{n}", work_name(self.journal.op)),
                    });
                }
            }
        }
        for (n, step) in self.journal.steps.iter().enumerate() {
            let (Some(draft), Step::Replace { root, path, .. } | Step::Add { root, path, .. }) =
                (self.draft_of(n, step)?, step)
            else {
                continue;
            };
            if self.is_there(&draft)? {
                let folder = path.as_str().rsplit_once('/').map(|(folder, _)| folder);
                kept.push(KeptFile {
                    root: root.clone(),
                    path: path.clone(),
                    work_file: match folder {
                        Some(folder) => format!("{folder}/{}", draft_name(self.journal.op, n)),
                        None => draft_name(self.journal.op, n),
                    },
                });
            }
        }
        Ok(kept)
    }

    /// The step numbers of the files in a work folder. Other names are not
    /// ours and are left alone (then the folder stays too).
    fn step_files(&self, folder: &Path) -> Result<Vec<usize>, SavesError> {
        let items = self
            .fs()
            .list_dir(folder)
            .map_err(SavesError::io("list", self.shown_path(folder)))?;
        Ok(items
            .iter()
            .filter(|item| !item.is_dir)
            .filter_map(|item| item.name.parse::<usize>().ok())
            .filter(|n| *n < self.journal.steps.len())
            .collect())
    }

    /// Removes the work folders that are empty. One with kept files (or
    /// anything not ours) stays.
    fn remove_empty_work_folders(&self) -> Result<(), SavesError> {
        for root in self.journal.roots.keys() {
            let work = self.work_dir(root)?;
            self.remove_empty_dir(&work.join(OLD))?;
            self.remove_empty_dir(&work)?;
        }
        Ok(())
    }

    /// Removes a folder if it is there and empty.
    fn remove_empty_dir(&self, dir: &Path) -> Result<(), SavesError> {
        match self.fs().remove_empty_dir(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(e) => Err(SavesError::io("remove folder", self.shown_path(dir))(e)),
        }
    }

    // ----- small disk questions -----------------------------------------

    /// Whether anything is at `path`, links not followed: a dangling link
    /// counts.
    fn is_there(&self, path: &Path) -> Result<bool, SavesError> {
        Ok(kind_of(self.fs(), path, &self.shown_path(path))?.is_some())
    }

    /// Whether `path` is a plain file whose content hashes to `object`.
    /// This is the proof that deleting it loses nothing.
    fn holds(&self, path: &Path, object: ObjectId) -> Result<bool, SavesError> {
        let shown_path = self.shown_path(path);
        Ok(
            kind_of(self.fs(), path, &shown_path)? == Some(EntryKind::File)
                && hash_file(self.fs(), path, &shown_path)? == object,
        )
    }

    fn delete(&self, path: &Path) -> Result<(), SavesError> {
        self.fs()
            .remove_file(path)
            .map_err(SavesError::io("remove", self.shown_path(path)))
    }
}
