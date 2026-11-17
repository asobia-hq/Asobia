//! Carrying out a planned restore, and settling its journal: finishing it
//! or rolling it back. The same code settles a journal right after an
//! error and after a crash, so the two can never drift apart.
//!
//! The steps and the rules for deleting are in `docs/spec/restore.md`,
//! "The steps of `restore`", "Rollback" and "What is deleted, and when".

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};

use super::journal::{Journal, State, Step};
use super::{KeptFile, Settled, hash_file, kind_of, shown, under_root};
use crate::error::SavesError;
use crate::fs::{EntryKind, Fs, NewFile};
use crate::manifest::SnapshotManifest;
use crate::names::{RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::vault::Vault;

const STAGE: &str = "stage";
const OLD: &str = "old";

/// One restore, with its journal and the folders of its roots.
pub(crate) struct Op<'v, F: Fs> {
    vault: &'v Vault<F>,
    journal: Journal,
    /// The folder of every root the restore touches or checks. Absolute,
    /// so `Op` has no `Debug`.
    dirs: BTreeMap<RootToken, PathBuf>,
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
        }
    }

    fn fs(&self) -> &F {
        self.vault.fs()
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

    /// `~asobia-restore-<op>`, right in the root folder: the same volume
    /// as every target, so every move is a rename.
    fn work_name(&self) -> String {
        format!("~asobia-restore-{}", self.journal.op)
    }

    fn work_dir(&self, root: &RootToken) -> Result<PathBuf, SavesError> {
        Ok(self.root_dir(root)?.join(self.work_name()))
    }

    /// `stage/<n>` or `old/<n>` of step `n`.
    fn work_file(&self, root: &RootToken, folder: &str, n: usize) -> Result<PathBuf, SavesError> {
        Ok(self.work_dir(root)?.join(folder).join(n.to_string()))
    }

    fn shown_work_file(&self, folder: &str, n: usize) -> String {
        format!("{}/{folder}/{n}", self.work_name())
    }

    // ----- the journal ----------------------------------------------------

    /// Writes the journal with a new state. The state in memory changes
    /// only once the journal on disk says so.
    pub(crate) fn save(&mut self, state: State) -> Result<(), SavesError> {
        let mut next = self.journal.clone();
        next.state = state;
        self.vault.write_restore_journal(next.op, &next)?;
        self.journal = next;
        Ok(())
    }

    /// Deletes the journal of a settled restore.
    pub(crate) fn forget(&self) -> Result<(), SavesError> {
        self.vault.remove_restore_journal(self.journal.op)
    }

    // ----- forward --------------------------------------------------------

    /// From a journal in state `staging` to `committed`: work folders,
    /// staging, swap, check. On `Err`, call [`Op::settle`] to roll back.
    pub(crate) fn run(&mut self, target: &SnapshotManifest) -> Result<(), SavesError> {
        self.make_work_folders()?;
        self.stage()?;
        self.save(State::Swapping)?;
        self.swap()?;
        self.check(target)?;
        self.save(State::Committed)
    }

    fn make_work_folders(&self) -> Result<(), SavesError> {
        for root in self.journal.roots.keys() {
            let work = self.work_dir(root)?;
            let shown_work = format!("<{root}>/{}", self.work_name());
            if self
                .fs()
                .exists(&work)
                .map_err(SavesError::io("check", shown_work.clone()))?
            {
                return Err(SavesError::AlreadyExists(shown_work));
            }
            for folder in [STAGE, OLD] {
                self.fs()
                    .create_dir_all(&work.join(folder))
                    .map_err(SavesError::io("create folder", shown_work.clone()))?;
            }
        }
        Ok(())
    }

    /// Lays out every new file from the vault into `stage/<n>`, synced,
    /// and reads it back to check its hash.
    fn stage(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate() {
            if let Some(new) = step.new_object() {
                self.stage_one(step.root(), n, new)?;
            }
        }
        Ok(())
    }

    fn stage_one(&self, root: &RootToken, n: usize, new: ObjectId) -> Result<(), SavesError> {
        let path = self.work_file(root, STAGE, n)?;
        let shown_file = self.shown_work_file(STAGE, n);
        let mut file = self
            .fs()
            .create_new(&path)
            .map_err(SavesError::io("create", shown_file.clone()))?;
        let written = self.vault.read_object(new, &mut file).and_then(|_| {
            file.sync()
                .map_err(SavesError::io("sync", shown_file.clone()))
        });
        drop(file); // Windows cannot rename a file that is still open
        written?;
        if hash_file(self.fs(), &path, &shown_file)? != new {
            return Err(SavesError::RestoreMismatch(shown_file));
        }
        Ok(())
    }

    /// Changes the live files, step by step, in journal order.
    fn swap(&self) -> Result<(), SavesError> {
        let mut touched = BTreeSet::new();
        for (n, step) in self.journal.steps.iter().enumerate() {
            match step {
                Step::MakeDir { root, path } => {
                    self.fs()
                        .create_dir_all(&self.live(root, path)?)
                        .map_err(SavesError::io("create folder", shown(root, path)))?;
                }
                Step::Remove { root, live, .. } => {
                    self.move_file(&self.live(root, live)?, &self.work_file(root, OLD, n)?)?;
                }
                Step::Replace {
                    root, live, path, ..
                } => {
                    self.move_file(&self.live(root, live)?, &self.work_file(root, OLD, n)?)?;
                    self.move_file(&self.work_file(root, STAGE, n)?, &self.live(root, path)?)?;
                }
                Step::Add { root, path, .. } => {
                    self.move_file(&self.work_file(root, STAGE, n)?, &self.live(root, path)?)?;
                }
            }
            if let Some(parent) = self.live_of(step)?.parent() {
                touched.insert(parent.to_path_buf());
            }
        }
        // Make the renames durable before the journal says "committed".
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

    /// Renames a file, but never over another one: the destination is
    /// checked to be free right before.
    fn move_file(&self, from: &Path, to: &Path) -> Result<(), SavesError> {
        let shown_to = self.shown_path(to);
        if self
            .fs()
            .exists(to)
            .map_err(SavesError::io("check", shown_to.clone()))?
        {
            return Err(SavesError::AlreadyExists(shown_to));
        }
        self.fs()
            .rename(from, to)
            .map_err(SavesError::io("move", shown_to))
    }

    /// A path of this restore as `<root>/...`, for errors.
    fn shown_path(&self, path: &Path) -> String {
        for (root, dir) in &self.dirs {
            if let Ok(rest) = path.strip_prefix(dir) {
                return format!("<{root}>/{}", rest.to_string_lossy().replace('\\', "/"));
            }
        }
        "a restore path".into()
    }

    /// Invariant 4: every snapshot file is in place with its content, and
    /// every removed file is gone.
    fn check(&self, target: &SnapshotManifest) -> Result<(), SavesError> {
        for entry in &target.entries {
            let shown_path = shown(&entry.root, &entry.path);
            let path = self.live(&entry.root, &entry.path)?;
            let right = kind_of(self.fs(), &path, &shown_path)? == Some(EntryKind::File)
                && hash_file(self.fs(), &path, &shown_path)? == entry.object;
            if !right {
                return Err(SavesError::RestoreMismatch(shown_path));
            }
        }
        for step in &self.journal.steps {
            if let Step::Remove { root, live, .. } = step {
                let shown_path = shown(root, live);
                if kind_of(self.fs(), &self.live(root, live)?, &shown_path)?.is_some() {
                    return Err(SavesError::RestoreMismatch(shown_path));
                }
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
            State::Staging => Settled::Cleared,
            State::Swapping => {
                self.check_work_folders_are_there()?;
                self.undo()?;
                self.save(State::RolledBack)?;
                Settled::RolledBack
            }
            State::RolledBack => Settled::RolledBack,
            State::Committed => {
                self.delete_proven_old_files()?;
                Settled::Finished
            }
        };
        Ok((settled, self.clear_work_folders()?))
    }

    /// While swapping, every work folder exists: they are made before the
    /// journal says `swapping`, and cleared only after it says
    /// `rolled_back` or `committed`. A missing one means the placeholder
    /// now points elsewhere: moving files there would be moving them in
    /// the wrong folder.
    fn check_work_folders_are_there(&self) -> Result<(), SavesError> {
        for root in self.journal.roots.keys() {
            let shown_work = format!("<{root}>/{}", self.work_name());
            if kind_of(self.fs(), &self.work_dir(root)?, &shown_work)? != Some(EntryKind::Dir) {
                return Err(SavesError::WorkFolderMissing {
                    op: self.journal.op.to_string(),
                    root: root.to_string(),
                });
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
                let staged = self.work_file(root, STAGE, n)?;
                let placed = self.live(root, path)?;
                // Moved into place already, and still our content.
                if !self.is_there(&staged)? && self.holds(&placed, *new)? {
                    self.delete(&placed)?;
                }
                Ok(())
            }
            Step::Replace {
                root,
                live,
                path,
                new,
                ..
            } => {
                let old = self.work_file(root, OLD, n)?;
                if !self.is_there(&old)? {
                    return Ok(()); // the live file was never moved
                }
                let placed = self.live(root, path)?;
                if self.holds(&placed, *new)? {
                    self.delete(&placed)?;
                }
                self.put_back(&old, &self.live(root, live)?)
            }
            Step::Remove { root, live, .. } => {
                let old = self.work_file(root, OLD, n)?;
                if !self.is_there(&old)? {
                    return Ok(());
                }
                self.put_back(&old, &self.live(root, live)?)
            }
        }
    }

    /// Moves `old/<n>` back, if its place is free. If not (something wrote
    /// there in the meantime), it stays in `old/` and is reported as kept.
    fn put_back(&self, old: &Path, live: &Path) -> Result<(), SavesError> {
        if self.is_there(live)? {
            return Ok(());
        }
        self.fs()
            .rename(old, live)
            .map_err(SavesError::io("move back", self.shown_path(live)))
    }

    /// Removes a folder the restore made, if it is still an empty folder.
    fn remove_made_dir(&self, root: &RootToken, path: &RelPath) -> Result<(), SavesError> {
        let dir = self.live(root, path)?;
        let shown_dir = shown(root, path);
        if kind_of(self.fs(), &dir, &shown_dir)? != Some(EntryKind::Dir) {
            return Ok(());
        }
        match self.fs().remove_dir(&dir) {
            Ok(()) => Ok(()),
            // Someone put a file there; the folder is theirs now.
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(e) => Err(SavesError::io("remove folder", shown_dir)(e)),
        }
    }

    /// After commit: deletes each `old/<n>` whose content still hashes to
    /// the object the undo snapshot holds. Anything else stays (kept).
    fn delete_proven_old_files(&self) -> Result<(), SavesError> {
        for (n, step) in self.journal.steps.iter().enumerate() {
            let Some((_, old)) = step.old_file() else {
                continue;
            };
            let path = self.work_file(step.root(), OLD, n)?;
            if self.holds(&path, old)? {
                self.delete(&path)?;
            }
        }
        Ok(())
    }

    /// Deletes the staged files (all made by this restore) and the empty
    /// work folders. Files left in `old/` are reported as kept, and their
    /// work folder stays.
    fn clear_work_folders(&self) -> Result<Vec<KeptFile>, SavesError> {
        let mut kept = Vec::new();
        for root in self.journal.roots.keys() {
            let work = self.work_dir(root)?;
            if !self.is_there(&work)? {
                continue; // never made, or cleared before a crash
            }
            let stage = work.join(STAGE);
            for n in self.step_files(&stage)? {
                self.delete(&stage.join(n.to_string()))?;
            }
            self.remove_empty_dir(&stage)?;
            let old = work.join(OLD);
            let left = self.step_files(&old)?;
            if left.is_empty() {
                self.remove_empty_dir(&old)?;
                self.remove_empty_dir(&work)?;
            }
            for n in left {
                if let Some((live, _)) = self.journal.steps.get(n).and_then(Step::old_file) {
                    kept.push(KeptFile {
                        root: root.clone(),
                        path: live.clone(),
                        work_file: self.shown_work_file(OLD, n),
                    });
                }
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

    /// Removes a work folder if it is there and empty.
    fn remove_empty_dir(&self, dir: &Path) -> Result<(), SavesError> {
        match self.fs().remove_dir(dir) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(e) => Err(SavesError::io("remove folder", self.shown_path(dir))(e)),
        }
    }

    // ----- small disk questions -----------------------------------------

    fn is_there(&self, path: &Path) -> Result<bool, SavesError> {
        self.fs()
            .exists(path)
            .map_err(SavesError::io("check", self.shown_path(path)))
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
