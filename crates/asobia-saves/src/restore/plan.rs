//! The plan: what a restore would replace, add and remove, and every
//! reason to refuse, worked out before anything is touched. Making a plan
//! only lists folders, looks at entries and reads files.
//!
//! The rules are in `docs/spec/restore.md`, "What a snapshot covered",
//! "The plan" and "What is refused".

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use uuid::Uuid;

use super::journal::{Journal, Step};
use super::{
    Refusal, RestoreOptions, StoreClient, hash_file, is_protected_root, kind_of, resolve_root,
    shown, under_root,
};
use crate::error::SavesError;
use crate::fs::{EntryKind, Fs};
use crate::glob::path_matches;
use crate::manifest::{CoveredRule, Entry, SnapshotKind, SnapshotManifest};
use crate::names::{NameCase, RelPath, RootToken};
use crate::placeholders::{Placeholders, RootPattern};
use crate::rules::{Anchor, Exclusion, SaveRule};
use crate::scan::{FoundFile, ScanReport};
use crate::steam_cloud::REMOTE_RULE;
use crate::vault::Vault;

/// Folders that belong to a store client, by the placeholder they are
/// under (invariant 12). Restore never writes or removes anything inside
/// them, whichever placeholder a path comes through. The table in
/// `docs/spec/restore.md` explains each.
const CLIENT_FOLDERS: &[(Anchor, &str)] = &[
    (Anchor::WinLocalAppData, "Packages/*/SystemAppData/wgs"),
    (Anchor::WinLocalAppData, "EpicGamesLauncher"),
    (Anchor::Home, ".steam/steam/userdata"),
    (Anchor::Home, ".steam/root/userdata"),
    (Anchor::Home, ".local/share/Steam/userdata"),
    (
        Anchor::Home,
        ".var/app/com.valvesoftware.Steam/.local/share/Steam/userdata",
    ),
    (Anchor::XdgData, "Steam/userdata"),
];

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
    /// The snapshot is not complete: it may have lost a root or missed
    /// files, so a restore of it removes nothing.
    SnapshotIncomplete,
    /// No pattern of the snapshot covers the file: a rule added or widened
    /// since, a rule that did not resolve then, or a snapshot that does
    /// not record its rules.
    NotCovered,
    /// Its root is not one the snapshot looked at.
    RootNotInSnapshot,
    /// The snapshot recorded this path (or a folder above it) as skipped,
    /// so it does not know what was there.
    SkippedInSnapshot,
    /// It is a file of the vault itself.
    InsideVault,
    /// It lies in `<root>` or `<winDir>`, the store's or the system's own
    /// folder, which restore never changes (invariant 12), outside the
    /// game's Steam Cloud folder (D27).
    StoreClientRoot,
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
    /// Snapshot files the current scan does not cover (excluded now, or no
    /// current rule reaches them). They are not put back: undo could not
    /// take them away again.
    pub not_restored: Vec<PlannedFile>,
    /// Snapshot files in `<root>` or `<winDir>` that are not put back:
    /// restore never writes there (invariant 12); the store's own cloud
    /// keeps them. With Steam closed ([`StoreClient::SteamClosed`]) the
    /// game's Steam Cloud folder is restored instead and not listed here.
    pub client_owned: Vec<PlannedFile>,
    /// Files of the game's Steam Cloud folder the restore would replace,
    /// add or remove, left as they are because Steam runs
    /// ([`StoreClient::SteamRunning`]).
    pub waiting_for_client: Vec<PlannedFile>,
}

/// A plan with what the restore itself needs. It holds absolute folders,
/// so it has no `Debug` and never leaves the crate.
pub(crate) struct Plan {
    pub(crate) shown: RestorePlan,
    /// The folder of every root of the snapshot.
    pub(crate) roots: BTreeMap<RootToken, PathBuf>,
    /// In order: folders (parents first), removes, replaces, adds.
    pub(crate) steps: Vec<Step>,
    /// The snapshot files that must be on disk afterwards: the ones added,
    /// replaced or found unchanged.
    pub(crate) checked: Vec<Entry>,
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
        options: RestoreOptions,
    ) -> Result<Plan, SavesError> {
        if !current.looks_complete() {
            return Err(Refusal::ScanIncomplete.into());
        }
        let mut planner = Planner::new(self, target, current, places, options);
        for (root, info) in &target.roots {
            if is_protected_root(root, info) {
                match planner.open_cloud_root(root, places)? {
                    Some(dir) => planner.add_root(root, dir)?,
                    None => {
                        planner.protected.insert(root.clone());
                    }
                }
                continue;
            }
            let dir = resolve_root(places, root, info)?;
            planner.add_root(root, dir)?;
        }
        let mut live = planner.index_scan(current)?;
        let mut leftovers = Vec::new();
        for entry in &target.entries {
            if planner.protected.contains(&entry.root)
                || planner.outside_cloud(&entry.root, &entry.path)
                || !planner.cloud_app_folder_there(&entry.root, &entry.path)?
            {
                planner.shown.client_owned.push(PlannedFile {
                    root: entry.root.clone(),
                    path: entry.path.clone(),
                    size: entry.size,
                });
                continue;
            }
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

/// What a scan covered: its patterns, rooted at placeholders, and its
/// exclusions. A path is covered when a pattern matches it (or a folder
/// above it) and no exclusion does, the way the scan walks.
struct Coverage {
    patterns: Vec<RootPattern>,
    exclusions: Vec<Exclusion>,
}

impl Coverage {
    /// From recorded rules. A pattern this computer cannot place (its
    /// folder is unknown here) covers nothing: less coverage only ever
    /// means fewer changes.
    fn new(rules: &[CoveredRule], exclusions: Vec<Exclusion>, places: &Placeholders) -> Self {
        let patterns = rules
            .iter()
            .flat_map(|rule| &rule.patterns)
            .filter_map(|text| SaveRule::parse(text).ok())
            .filter_map(|rule| places.expand(&rule).ok())
            .flatten()
            .collect();
        Self {
            patterns,
            exclusions,
        }
    }

    /// Covers nothing: a snapshot that does not record its rules.
    fn nothing() -> Self {
        Self {
            patterns: Vec::new(),
            exclusions: Vec::new(),
        }
    }

    /// What a snapshot covered, from its manifest.
    fn of_snapshot(target: &SnapshotManifest, places: &Placeholders) -> Self {
        let Some(rules) = &target.rules else {
            return Self::nothing();
        };
        let exclusions = target
            .exclusions
            .iter()
            .flatten()
            .filter_map(|text| Exclusion::parse(text).ok())
            .collect();
        Self::new(rules, exclusions, places)
    }

    fn covers(&self, root: &RootToken, rel: &RelPath, case: NameCase) -> bool {
        let parts: Vec<&str> = rel.parts().collect();
        let matched = self
            .patterns
            .iter()
            .any(|pattern| pattern.root == *root && path_matches(&pattern.parts, &parts, case));
        matched
            && !self
                .exclusions
                .iter()
                .any(|exclusion| path_matches(exclusion.parts(), &parts, case))
    }
}

/// The client folders of [`CLIENT_FOLDERS`] on this computer: each as the
/// real folder of its placeholder (path parts, ignoring case) and the
/// pattern below it.
struct ClientFolders(Vec<(Vec<String>, Exclusion)>);

impl ClientFolders {
    fn new(places: &Placeholders) -> Self {
        let folders = CLIENT_FOLDERS
            .iter()
            .filter_map(|(anchor, pattern)| {
                let dir = places.folder(*anchor)?;
                let pattern = Exclusion::parse(pattern).ok()?;
                Some((NameCase::Insensitive.path_parts(dir), pattern))
            })
            .collect();
        Self(folders)
    }

    /// Whether a real path (path parts, ignoring case) is inside a client
    /// folder.
    fn contain(&self, place: &[String]) -> bool {
        self.0.iter().any(|(dir, pattern)| {
            place.strip_prefix(dir.as_slice()).is_some_and(|rest| {
                let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
                path_matches(pattern.parts(), &rest, NameCase::Insensitive)
            })
        })
    }
}

/// Steam Cloud's folder of the game under `<root>` (D27): the patterns of
/// [`REMOTE_RULE`] with this computer's account ids (`<storeUserId>`) and
/// the game's app id (`<storeGameId>`). Without either value there is no
/// cloud folder, and `<root>` stays the client's.
pub(crate) struct CloudFolder(Vec<RootPattern>);

impl CloudFolder {
    pub(crate) fn new(places: &Placeholders) -> Self {
        let patterns = SaveRule::parse(REMOTE_RULE)
            .ok()
            .and_then(|rule| places.expand(&rule).ok())
            .unwrap_or_default();
        Self(patterns)
    }

    fn is_known(&self) -> bool {
        !self.0.is_empty()
    }

    /// How many path parts deeper than the cloud folder `rel` is: `None`
    /// when it is not at or inside it, `Some(0)` for the folder itself.
    fn depth_in(&self, rel: &RelPath, case: NameCase) -> Option<usize> {
        let parts: Vec<&str> = rel.parts().collect();
        self.0.iter().find_map(|pattern| {
            let base = pattern.parts.len();
            (parts.len() >= base && path_matches(&pattern.parts, &parts[..base], case))
                .then(|| parts.len() - base)
        })
    }

    /// Whether a file `rel` of `<root>` lies inside the cloud folder.
    pub(crate) fn holds_file(&self, rel: &RelPath, case: NameCase) -> bool {
        self.depth_in(rel, case).is_some_and(|depth| depth > 0)
    }

    /// Whether a folder `rel` of `<root>` is the cloud folder or inside it.
    pub(crate) fn holds_folder(&self, rel: &RelPath, case: NameCase) -> bool {
        self.depth_in(rel, case).is_some()
    }
}

/// The folder of `<root>` for the recovery of a journal that has steps
/// there: only a restore into Steam Cloud's folder writes such a journal
/// (D27), so every step must stay inside that folder (folders it made: the
/// folder itself or below). Anything else is refused, and the journal
/// stays for a human.
pub(crate) fn cloud_root_of(
    journal: &Journal,
    root: &RootToken,
    places: &Placeholders,
) -> Result<PathBuf, Refusal> {
    let refused = || Refusal::ProtectedRoot(root.to_string());
    if root.as_str() != Anchor::Root.name() {
        return Err(refused());
    }
    let cloud = CloudFolder::new(places);
    let case = places.case();
    let inside = journal
        .steps
        .iter()
        .filter(|step| step.root() == root)
        .all(|step| match step {
            Step::MakeDir { path, .. } => cloud.holds_folder(path, case),
            Step::Remove { live, .. } => cloud.holds_file(live, case),
            Step::Replace { live, path, .. } => {
                cloud.holds_file(live, case) && cloud.holds_file(path, case)
            }
            Step::Add { path, .. } => cloud.holds_file(path, case),
        });
    if !inside {
        return Err(refused());
    }
    places
        .folder(Anchor::Root)
        .map(Path::to_path_buf)
        .ok_or_else(|| Refusal::RootUnknown(root.to_string()))
}

/// A root folder and where it is.
struct Root {
    dir: PathBuf,
    /// The real place of the folder (links and short names resolved),
    /// as path parts ignoring case, to compare with the vault's place.
    place: Vec<String>,
    /// The folder as given, as path parts ignoring case, to compare with
    /// the client folders (which are given the same way).
    given: Vec<String>,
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
    /// What the target snapshot covered: only those files are removed.
    target_covers: Coverage,
    /// What the current scan covers: only those snapshot files are put
    /// back, so that undo can take them away again.
    current_covers: Coverage,
    clients: ClientFolders,
    /// What the caller knows about Steam (D27).
    client: StoreClient,
    /// The game's Steam Cloud folder under `<root>`.
    cloud: CloudFolder,
    /// `<root>` is planned like a save folder, but only inside `cloud`.
    cloud_open: bool,
    /// Where the vault really is, as path parts ignoring case.
    vault_place: Vec<String>,
    /// The snapshot's roots restore never changes (`<root>`, `<winDir>`).
    protected: BTreeSet<RootToken>,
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
    checked: Vec<Entry>,
    shown: RestorePlan,
}

impl<'a, F: Fs> Planner<'a, F> {
    fn new(
        vault: &'a Vault<F>,
        target: &'a SnapshotManifest,
        current: &ScanReport,
        places: &Placeholders,
        options: RestoreOptions,
    ) -> Self {
        let mut planner = Self {
            vault,
            target,
            case: places.case(),
            target_covers: Coverage::of_snapshot(target, places),
            current_covers: Coverage::new(&current.rules, current.exclusions.clone(), places),
            clients: ClientFolders::new(places),
            client: options.store_client,
            cloud: CloudFolder::new(places),
            cloud_open: false,
            vault_place: Vec::new(),
            protected: BTreeSet::new(),
            roots: BTreeMap::new(),
            folders: BTreeMap::new(),
            make_dirs: BTreeSet::new(),
            taken: BTreeSet::new(),
            removes: Vec::new(),
            replaces: Vec::new(),
            adds: Vec::new(),
            checked: Vec::new(),
            shown: RestorePlan {
                snapshot: target.id,
                snapshot_complete: target.complete,
                replace: Vec::new(),
                add: Vec::new(),
                remove: Vec::new(),
                unchanged: Vec::new(),
                left_alone: Vec::new(),
                not_restored: Vec::new(),
                client_owned: Vec::new(),
                waiting_for_client: Vec::new(),
            },
        };
        planner.vault_place = planner.place_of(vault.dir());
        planner
    }

    fn fs(&self) -> &F {
        self.vault.fs()
    }

    /// The folder of `<root>` when the game's Steam Cloud folder is to be
    /// planned (D27): the caller checked Steam, the cloud folder is known
    /// and `<root>` is a plain folder here. `None` leaves `<root>` alone, as
    /// before D27 (also `<winDir>`, always).
    fn open_cloud_root(
        &mut self,
        root: &RootToken,
        places: &Placeholders,
    ) -> Result<Option<PathBuf>, SavesError> {
        if root.as_str() != Anchor::Root.name()
            || self.client == StoreClient::NotChecked
            || !self.cloud.is_known()
        {
            return Ok(None);
        }
        let Some(dir) = places.folder(Anchor::Root) else {
            return Ok(None);
        };
        if kind_of(self.fs(), dir, "<root>")? != Some(EntryKind::Dir) {
            return Ok(None);
        }
        self.cloud_open = true;
        Ok(Some(dir.to_path_buf()))
    }

    fn is_cloud_root(&self, root: &RootToken) -> bool {
        self.cloud_open && root.as_str() == Anchor::Root.name()
    }

    /// A path of `<root>` outside the game's Steam Cloud folder: the
    /// client's, never touched.
    fn outside_cloud(&self, root: &RootToken, rel: &RelPath) -> bool {
        self.is_cloud_root(root) && !self.cloud.holds_file(rel, self.case)
    }

    /// For a file of the cloud folder: whether Steam has set up the game's
    /// folder of that account (`userdata/<account>/<appid>`). Restore makes
    /// the cloud folder and below if needed, never Steam's own folders
    /// above it. `true` for every other path.
    fn cloud_app_folder_there(&self, root: &RootToken, rel: &RelPath) -> Result<bool, SavesError> {
        if !self.is_cloud_root(root) {
            return Ok(true);
        }
        let parts: Vec<&str> = rel.parts().collect();
        // `holds_file` made it at least `userdata/<account>/<appid>/remote/<name>`.
        let Some(app) = parts.get(..3) else {
            return Ok(false);
        };
        let app = RelPath::new(app.join("/"))?;
        let path = under_root(&self.root(root)?.dir, root, &app)?;
        Ok(kind_of(self.fs(), &path, &shown(root, &app))? == Some(EntryKind::Dir))
    }

    /// Where a path really is: links and short names resolved if it
    /// exists, else as written. Compared ignoring case, which errs towards
    /// "inside the vault" (a refusal) rather than away from it.
    fn place_of(&self, path: &Path) -> Vec<String> {
        let real = self.fs().canonical(path);
        NameCase::Insensitive.path_parts(real.as_deref().unwrap_or(path))
    }

    /// `base` with the names of `rel` added, ignoring case.
    fn with_names(base: &[String], rel: &RelPath) -> Vec<String> {
        let mut place = base.to_vec();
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

    /// Refuses a path inside the vault or inside a store client's folder:
    /// nothing is ever written to or removed from either.
    fn refuse_protected(&self, root: &RootToken, rel: &RelPath) -> Result<(), SavesError> {
        let found = self.root(root)?;
        if Self::with_names(&found.place, rel).starts_with(&self.vault_place) {
            return Err(Refusal::InsideVault(shown(root, rel)).into());
        }
        // The game's Steam Cloud folder through `<root>` is the one way into
        // a client folder (D27; on Linux Steam's `userdata` is one of them).
        let cloud = self.is_cloud_root(root) && self.cloud.holds_file(rel, self.case);
        if !cloud && self.clients.contain(&Self::with_names(&found.given, rel)) {
            return Err(Refusal::StoreClientFolder(shown(root, rel)).into());
        }
        Ok(())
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
        let given = NameCase::Insensitive.path_parts(&dir);
        self.roots.insert(root.clone(), Root { dir, place, given });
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
            if self.protected.contains(&file.root) || self.outside_cloud(&file.root, &file.path) {
                self.left_alone(file, LeftAlone::StoreClientRoot);
                continue;
            }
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
        let file = PlannedFile {
            root: entry.root.clone(),
            path: entry.path.clone(),
            size: entry.size,
        };
        if !self
            .current_covers
            .covers(&entry.root, &entry.path, self.case)
        {
            self.shown.not_restored.push(file);
            return Ok(found);
        }
        let shown_path = shown(&entry.root, &entry.path);
        self.refuse_protected(&entry.root, &entry.path)?;
        let (dest, place) = {
            let root = self.root(&entry.root)?;
            (
                under_root(&root.dir, &entry.root, &entry.path)?,
                Self::with_names(&root.place, &entry.path),
            )
        };
        if !self.taken.insert(place) {
            return Err(Refusal::SameFileTwice(shown_path).into());
        }
        self.check_folders_on_the_way(&entry.root, &entry.path)?;
        let (found, other_file) = match found {
            Some(f) if f.path != entry.path && !self.same_file(&dest, &f.real) => (None, Some(f)),
            found => (found, None),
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
                    // Not touched, so it keeps the name it has, also where
                    // that differs from the snapshot's in letter case.
                    self.shown.unchanged.push(file);
                } else {
                    // The name as it is on disk, when the scan saw the
                    // file. A file the scan did not report keeps the
                    // snapshot's name; the undo check will refuse it unless
                    // the undo snapshot holds it anyway.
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
            }
            Some(_) => return Err(Refusal::TargetNotAFile(shown_path).into()),
        }
        self.checked.push(entry.clone());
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

    /// Plans a current file the snapshot does not hold: removed only when
    /// the snapshot is complete and covered it; otherwise left alone.
    fn plan_leftover(&mut self, file: &FoundFile) -> Result<(), SavesError> {
        let inside_vault = {
            let root = self.root(&file.root)?;
            Self::with_names(&root.place, &file.path).starts_with(&self.vault_place)
        };
        let why = if inside_vault {
            Some(LeftAlone::InsideVault)
        } else if !self.target.complete {
            Some(LeftAlone::SnapshotIncomplete)
        } else if self.under_a_skip(&file.root, &file.path) {
            Some(LeftAlone::SkippedInSnapshot)
        } else if !self.target_covers.covers(&file.root, &file.path, self.case) {
            Some(LeftAlone::NotCovered)
        } else {
            None
        };
        if let Some(why) = why {
            self.left_alone(file, why);
            return Ok(());
        }
        self.refuse_protected(&file.root, &file.path)?;
        let shown_path = shown(&file.root, &file.path);
        let path = under_root(&self.root(&file.root)?.dir, &file.root, &file.path)?;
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

    /// While Steam runs, nothing in its folder changes: the cloud folder's
    /// steps are taken out of the plan and its changes listed as waiting.
    fn hold_cloud_while_steam_runs(&mut self) {
        if !self.cloud_open || self.client != StoreClient::SteamRunning {
            return;
        }
        let root = Anchor::Root.root_token();
        let mut waiting = Vec::new();
        for list in [
            &mut self.shown.replace,
            &mut self.shown.add,
            &mut self.shown.remove,
        ] {
            let (held, kept): (Vec<_>, Vec<_>) = list.drain(..).partition(|f| f.root == root);
            *list = kept;
            waiting.extend(held);
        }
        self.shown.waiting_for_client = waiting;
        for steps in [&mut self.removes, &mut self.replaces, &mut self.adds] {
            steps.retain(|step| *step.root() != root);
        }
        self.make_dirs.retain(|(r, _)| *r != root);
        // An unchanged file is not checked either: Steam may write it now.
        self.checked.retain(|entry| entry.root != root);
    }

    fn finish(mut self) -> Plan {
        self.hold_cloud_while_steam_runs();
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
            checked: self.checked,
        }
    }
}
