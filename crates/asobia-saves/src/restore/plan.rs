//! The plan: what a restore would replace, add and remove, and every
//! reason to refuse, worked out before anything is touched. Making a plan
//! only lists folders, looks at entries and reads files.
//!
//! The rules are in `docs/spec/restore.md`, "The plan" and "What is
//! refused".

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::journal::Step;
use super::{Refusal, hash_file, kind_of, resolve_root, shown, under_root};
use crate::error::SavesError;
use crate::fs::{EntryKind, Fs};
use crate::manifest::{Entry, SnapshotKind, SnapshotManifest};
use crate::names::{NameCase, RelPath, RootToken};
use crate::placeholders::Placeholders;
use crate::scan::{FoundFile, ScanReport};
use crate::vault::Vault;

/// One file in a plan, as the user sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedFile {
    pub root: RootToken,
    pub path: RelPath,
    /// The size it will have (or has, for files that stay or go).
    pub size: u64,
}

/// Why a current file stays as it is although the snapshot does not hold
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeftAlone {
    /// Its root is not one the snapshot looked at.
    RootNotInSnapshot,
    /// The snapshot recorded this path (or a folder above it) as skipped,
    /// so it does not know what was there.
    SkippedInSnapshot,
    /// It is a file of the vault itself.
    InsideVault,
}

/// What a restore would do. Made by [`Vault::plan_restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestorePlan {
    /// The id of the snapshot to restore.
    pub snapshot: Uuid,
    /// `false` if the snapshot itself missed files; the user should know.
    pub snapshot_complete: bool,
    pub replace: Vec<PlannedFile>,
    pub add: Vec<PlannedFile>,
    pub remove: Vec<PlannedFile>,
    pub unchanged: Vec<PlannedFile>,
    pub left_alone: Vec<(PlannedFile, LeftAlone)>,
}

/// A plan with what the restore itself needs. It holds absolute folders,
/// so it has no `Debug` and never leaves the crate.
pub(crate) struct Plan {
    pub(crate) shown: RestorePlan,
    /// The folder of every root of the snapshot.
    pub(crate) roots: BTreeMap<RootToken, PathBuf>,
    /// In order: folders (parents first), removes, replaces, adds.
    pub(crate) steps: Vec<Step>,
}

/// The undo snapshot must be a complete `pre_restore` of the same game
/// (invariant 3).
pub(crate) fn check_pre_restore(
    target: &SnapshotManifest,
    pre_restore: &SnapshotManifest,
) -> Result<(), Refusal> {
    if pre_restore.kind != SnapshotKind::PreRestore {
        return Err(Refusal::NotPreRestore);
    }
    if !pre_restore.complete {
        return Err(Refusal::PreRestoreIncomplete);
    }
    if pre_restore.game.key != target.game.key {
        return Err(Refusal::OtherGame);
    }
    Ok(())
}

impl<F: Fs> Vault<F> {
    /// Works out the steps of restoring `target` over the files `current`
    /// found. See the module docs.
    pub(crate) fn make_plan(
        &self,
        target: &SnapshotManifest,
        current: &ScanReport,
        places: &Placeholders,
    ) -> Result<Plan, SavesError> {
        if !current.looks_complete() {
            return Err(Refusal::ScanIncomplete.into());
        }
        let mut planner = Planner::new(self, target, places.case());
        for (root, info) in &target.roots {
            let dir = resolve_root(places, root, info)?;
            planner.add_root(root, dir)?;
        }
        let mut live = planner.index_scan(current)?;
        let mut leftovers = Vec::new();
        for entry in &target.entries {
            let found = live.remove(&planner.key(&entry.root, &entry.path));
            leftovers.extend(planner.plan_entry(entry, found)?);
        }
        leftovers.extend(live.into_values());
        for file in leftovers {
            planner.plan_leftover(file)?;
        }
        Ok(planner.finish())
    }

    /// Every file the plan replaces or removes must be in the undo
    /// snapshot with exactly its current content, and that content must be
    /// intact in the vault (invariants 3 and 5).
    pub(crate) fn check_covered(
        &self,
        plan: &Plan,
        pre_restore: &SnapshotManifest,
        case: NameCase,
    ) -> Result<(), SavesError> {
        let held: BTreeMap<_, _> = pre_restore
            .entries
            .iter()
            .map(|e| ((e.root.clone(), case.key(e.path.as_str())), e.object))
            .collect();
        let mut objects = BTreeSet::new();
        for step in &plan.steps {
            let Some((live, old)) = step.old_file() else {
                continue;
            };
            let key = (step.root().clone(), case.key(live.as_str()));
            if held.get(&key) != Some(&old) {
                return Err(Refusal::NotInPreRestore(shown(step.root(), live)).into());
            }
            objects.insert(old);
        }
        for object in objects {
            self.check_object(object)?;
        }
        Ok(())
    }
}

/// A root folder and where it really is.
struct Root {
    dir: PathBuf,
    /// The real place of the folder (links and short names resolved),
    /// as path parts ignoring case, to compare with the vault's place.
    place: Vec<String>,
}

/// A folder on the way to a target file: there already, or to be made.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Folder {
    There,
    ToMake,
}

/// The state of one plan being worked out.
struct Planner<'a, F: Fs> {
    vault: &'a Vault<F>,
    target: &'a SnapshotManifest,
    case: NameCase,
    /// Where the vault really is, as path parts ignoring case.
    vault_place: Vec<String>,
    roots: BTreeMap<RootToken, Root>,
    /// Folders looked at so far, by root and case key.
    folders: BTreeMap<(RootToken, String), Folder>,
    /// Folders to make, parents first (a path sorts before its children).
    make_dirs: BTreeSet<(RootToken, RelPath)>,
    /// Real places of target files so far, to refuse two on one.
    taken: BTreeSet<Vec<String>>,
    removes: Vec<Step>,
    replaces: Vec<Step>,
    adds: Vec<Step>,
    shown: RestorePlan,
}

impl<'a, F: Fs> Planner<'a, F> {
    fn new(vault: &'a Vault<F>, target: &'a SnapshotManifest, case: NameCase) -> Self {
        let mut planner = Self {
            vault,
            target,
            case,
            vault_place: Vec::new(),
            roots: BTreeMap::new(),
            folders: BTreeMap::new(),
            make_dirs: BTreeSet::new(),
            taken: BTreeSet::new(),
            removes: Vec::new(),
            replaces: Vec::new(),
            adds: Vec::new(),
            shown: RestorePlan {
                snapshot: target.id,
                snapshot_complete: target.complete,
                replace: Vec::new(),
                add: Vec::new(),
                remove: Vec::new(),
                unchanged: Vec::new(),
                left_alone: Vec::new(),
            },
        };
        planner.vault_place = planner.place_of(vault.dir());
        planner
    }

    fn fs(&self) -> &F {
        self.vault.fs()
    }

    /// Where a path really is: links and short names resolved if it
    /// exists, else as written. Compared ignoring case, which errs towards
    /// "inside the vault" (a refusal) rather than away from it.
    fn place_of(&self, path: &Path) -> Vec<String> {
        let real = self.fs().canonical(path);
        NameCase::Insensitive.path_parts(real.as_deref().unwrap_or(path))
    }

    /// The real place of a path inside a root. No link is on the way (that
    /// is checked), so it is the root's place plus the names.
    fn place_in(&self, root: &Root, rel: &RelPath) -> Vec<String> {
        let mut place = root.place.clone();
        place.extend(rel.parts().map(|part| NameCase::Insensitive.key(part)));
        place
    }

    fn key(&self, root: &RootToken, rel: &RelPath) -> (RootToken, String) {
        (root.clone(), self.case.key(rel.as_str()))
    }

    fn root(&self, root: &RootToken) -> Result<&Root, SavesError> {
        // `SnapshotManifest::check` makes every entry's root declared.
        self.roots
            .get(root)
            .ok_or_else(|| SavesError::UnknownRoot(root.to_string()))
    }

    /// Checks a root folder: a plain folder, not inside the vault.
    fn add_root(&mut self, root: &RootToken, dir: PathBuf) -> Result<(), SavesError> {
        let shown_root = format!("<{root}>");
        if kind_of(self.fs(), &dir, &shown_root)? != Some(EntryKind::Dir) {
            return Err(Refusal::RootNotAFolder(root.to_string()).into());
        }
        let place = self.place_of(&dir);
        if place.starts_with(&self.vault_place) {
            return Err(Refusal::InsideVault(shown_root).into());
        }
        self.roots.insert(root.clone(), Root { dir, place });
        Ok(())
    }

    /// The scan's files in the snapshot's roots, by case key. Files in
    /// other roots are left alone right away.
    fn index_scan(
        &mut self,
        current: &'a ScanReport,
    ) -> Result<BTreeMap<(RootToken, String), &'a FoundFile>, SavesError> {
        let mut live = BTreeMap::new();
        for file in &current.files {
            if !self.roots.contains_key(&file.root) {
                self.left_alone(file, LeftAlone::RootNotInSnapshot);
                continue;
            }
            // Two names that are one file here: which one would be
            // replaced is not clear, so refuse.
            if live
                .insert(self.key(&file.root, &file.path), file)
                .is_some()
            {
                return Err(Refusal::SameFileTwice(shown(&file.root, &file.path)).into());
            }
        }
        Ok(live)
    }

    /// Plans one snapshot file. `found` is the scan's file with the same
    /// name (letter case aside), if any. It is given back when it turns out
    /// to be another file: a name in other letters, in a folder where
    /// letter case counts. Then it is planned like any other leftover.
    fn plan_entry<'f>(
        &mut self,
        entry: &Entry,
        found: Option<&'f FoundFile>,
    ) -> Result<Option<&'f FoundFile>, SavesError> {
        let shown_path = shown(&entry.root, &entry.path);
        let root = self.root(&entry.root)?;
        let dest = under_root(&root.dir, &entry.root, &entry.path)?;
        let place = self.place_in(root, &entry.path);
        if place.starts_with(&self.vault_place) {
            return Err(Refusal::InsideVault(shown_path).into());
        }
        if !self.taken.insert(place) {
            return Err(Refusal::SameFileTwice(shown_path).into());
        }
        self.check_folders_on_the_way(&entry.root, &entry.path)?;
        let (found, other_file) = match found {
            Some(f) if f.path != entry.path && !self.same_file(&dest, &f.real) => (None, Some(f)),
            found => (found, None),
        };
        let file = PlannedFile {
            root: entry.root.clone(),
            path: entry.path.clone(),
            size: entry.size,
        };
        match kind_of(self.fs(), &dest, &shown_path)? {
            None => {
                self.adds.push(Step::Add {
                    root: entry.root.clone(),
                    path: entry.path.clone(),
                    new: entry.object,
                });
                self.shown.add.push(file);
            }
            Some(EntryKind::File) => {
                let now = hash_file(self.fs(), &dest, &shown_path)?;
                if now == entry.object {
                    self.shown.unchanged.push(file);
                    return Ok(other_file);
                }
                // The name as it is on disk, when the scan saw the file.
                // A file the scan did not report keeps the snapshot's name;
                // the undo check will refuse it unless the undo snapshot
                // holds it anyway.
                let live = found.map_or_else(|| entry.path.clone(), |f| f.path.clone());
                self.replaces.push(Step::Replace {
                    root: entry.root.clone(),
                    live,
                    path: entry.path.clone(),
                    old: now,
                    new: entry.object,
                });
                self.shown.replace.push(file);
            }
            Some(_) => return Err(Refusal::TargetNotAFile(shown_path).into()),
        }
        Ok(other_file)
    }

    /// Whether two paths that differ only in letter case are one file here:
    /// both exist and resolve to the same real path. If they were one file
    /// and this still said no, the file would get two steps; the second
    /// would find it gone and the restore would roll back.
    fn same_file(&self, a: &Path, b: &Path) -> bool {
        match (self.fs().canonical(a), self.fs().canonical(b)) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
    }

    /// Every folder between the root and a target file must be a plain
    /// folder, or missing (then it is made, with everything below it).
    fn check_folders_on_the_way(
        &mut self,
        root: &RootToken,
        rel: &RelPath,
    ) -> Result<(), SavesError> {
        let parts: Vec<&str> = rel.parts().collect();
        let mut missing = false;
        for depth in 1..parts.len() {
            // A first part of a checked path is a checked path.
            let folder = RelPath::new(parts[..depth].join("/"))?;
            let key = self.key(root, &folder);
            if !missing {
                missing = match self.folders.get(&key) {
                    Some(seen) => *seen == Folder::ToMake,
                    None => self.look_at_folder(root, &folder)? == Folder::ToMake,
                };
            }
            if missing && self.folders.insert(key, Folder::ToMake).is_none() {
                self.make_dirs.insert((root.clone(), folder));
            }
        }
        Ok(())
    }

    /// Looks at one folder on the way, remembers what it is, and refuses
    /// a file or a link.
    fn look_at_folder(&mut self, root: &RootToken, folder: &RelPath) -> Result<Folder, SavesError> {
        let shown_folder = shown(root, folder);
        let path = under_root(&self.root(root)?.dir, root, folder)?;
        let found = match kind_of(self.fs(), &path, &shown_folder)? {
            Some(EntryKind::Dir) => Folder::There,
            None => Folder::ToMake,
            Some(EntryKind::File) => return Err(Refusal::FileOnTheWay(shown_folder).into()),
            Some(EntryKind::NotAFile) => return Err(Refusal::LinkOnTheWay(shown_folder).into()),
        };
        // Only "there" is remembered here; `check_folders_on_the_way`
        // records folders to make together with the step that makes them.
        if found == Folder::There {
            self.folders.insert(self.key(root, folder), found);
        }
        Ok(found)
    }

    /// Plans a current file the snapshot does not hold: removed, unless it
    /// is to be left alone.
    fn plan_leftover(&mut self, file: &FoundFile) -> Result<(), SavesError> {
        if self.under_a_skip(&file.root, &file.path) {
            self.left_alone(file, LeftAlone::SkippedInSnapshot);
            return Ok(());
        }
        let (path, inside_vault) = {
            let root = self.root(&file.root)?;
            let place = self.place_in(root, &file.path);
            (
                under_root(&root.dir, &file.root, &file.path)?,
                place.starts_with(&self.vault_place),
            )
        };
        if inside_vault {
            self.left_alone(file, LeftAlone::InsideVault);
            return Ok(());
        }
        let shown_path = shown(&file.root, &file.path);
        match kind_of(self.fs(), &path, &shown_path)? {
            None => {} // gone since the scan: nothing to remove
            Some(EntryKind::File) => {
                let old = hash_file(self.fs(), &path, &shown_path)?;
                self.removes.push(Step::Remove {
                    root: file.root.clone(),
                    live: file.path.clone(),
                    old,
                });
                self.shown.remove.push(PlannedFile {
                    root: file.root.clone(),
                    path: file.path.clone(),
                    size: file.size,
                });
            }
            Some(_) => return Err(Refusal::ChangedSinceScan(shown_path).into()),
        }
        Ok(())
    }

    /// Whether the snapshot recorded this path, or a folder above it, as
    /// skipped.
    fn under_a_skip(&self, root: &RootToken, rel: &RelPath) -> bool {
        let key = self.case.key(rel.as_str());
        self.target
            .skipped
            .iter()
            .filter(|skip| skip.root == *root)
            .map(|skip| self.case.key(skip.path.as_str()))
            .any(|skip| key == skip || key.starts_with(&format!("{skip}/")))
    }

    fn left_alone(&mut self, file: &FoundFile, why: LeftAlone) {
        let planned = PlannedFile {
            root: file.root.clone(),
            path: file.path.clone(),
            size: file.size,
        };
        self.shown.left_alone.push((planned, why));
    }

    fn finish(self) -> Plan {
        let mut steps: Vec<Step> = self
            .make_dirs
            .into_iter()
            .map(|(root, path)| Step::MakeDir { root, path })
            .collect();
        steps.extend(self.removes);
        steps.extend(self.replaces);
        steps.extend(self.adds);
        Plan {
            shown: self.shown,
            roots: self
                .roots
                .into_iter()
                .map(|(token, root)| (token, root.dir))
                .collect(),
            steps,
        }
    }
}
