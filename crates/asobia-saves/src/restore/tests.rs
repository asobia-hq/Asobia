//! Tests of restore: invariants 3, 4, 5, 9 and 12, the refusals, and
//! recovery. The crash tests for invariant 6 are in `crash_tests.rs`.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Cursor, Read};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use uuid::Uuid;

pub(crate) use super::journal::State;
use super::journal::{JOURNAL_FORMAT, Journal, Step};
use super::*;
use crate::capture::ReadOptions;
use crate::fs::{DirItem, EntryMeta, Moved, SaveDirItem, StdFs};
use crate::manifest::{SkipReason, SnapshotKind, SnapshotManifest};
use crate::names::NameCase;
use crate::rules::{Exclusion, SaveRule};
use crate::scan::{ScanOptions, scan};
use crate::test_support::{CrashingFs, link_folder, new_snapshot};
use crate::writer::NewSnapshot;

// ----- fixture -----------------------------------------------------------

/// A game that keeps its saves in `<home>/Game`, and a vault elsewhere.
pub(crate) struct Fixture {
    pub(crate) home: tempfile::TempDir,
    pub(crate) vault_dir: tempfile::TempDir,
    pub(crate) places: Placeholders,
}

impl Fixture {
    pub(crate) fn new() -> Self {
        let fx = Self::bare();
        drop(Vault::open_or_create(fx.vault_dir.path()).unwrap());
        fx
    }

    /// Two empty folders, no vault yet.
    fn bare() -> Self {
        let home = tempfile::tempdir().unwrap();
        let mut places = Placeholders::new(NameCase::Insensitive);
        places
            .set_folder(Anchor::Home, home.path().to_path_buf())
            .unwrap();
        Self {
            home,
            vault_dir: tempfile::tempdir().unwrap(),
            places,
        }
    }

    /// A path in `<home>`, built part by part: `cmd` (which makes
    /// junctions on Windows) reads a `/` as the start of a switch.
    pub(crate) fn path(&self, rel: &str) -> PathBuf {
        let mut path = self.home.path().to_path_buf();
        path.extend(rel.split('/'));
        path
    }

    pub(crate) fn write(&self, rel: &str, content: &[u8]) {
        let path = self.path(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Makes `<home>/Game` hold exactly these files.
    pub(crate) fn set_files(&self, files: &[(&str, &[u8])]) {
        let game = self.path("Game");
        if game.exists() {
            fs::remove_dir_all(&game).unwrap();
        }
        fs::create_dir_all(&game).unwrap();
        for (rel, content) in files {
            self.write(rel, content);
        }
    }

    /// Every file under `<home>`, by relative path, with its content.
    pub(crate) fn files(&self) -> BTreeMap<String, Vec<u8>> {
        let mut out = BTreeMap::new();
        let mut stack = vec![self.home.path().to_path_buf()];
        while let Some(dir) = stack.pop() {
            for item in fs::read_dir(dir).unwrap() {
                let path = item.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let rel = path.strip_prefix(self.home.path()).unwrap();
                    let rel = rel.to_string_lossy().replace('\\', "/");
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        out
    }

    /// Names in `<home>` that look like a restore's work folder.
    pub(crate) fn work_folders(&self) -> Vec<String> {
        fs::read_dir(self.home.path())
            .unwrap()
            .map(|item| item.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with("~asobia-restore-"))
            .collect()
    }

    pub(crate) fn vault(&self) -> Vault {
        Vault::open(self.vault_dir.path()).unwrap()
    }

    pub(crate) fn scan_rule(&self, rule: &str) -> ScanReport {
        self.scan_with(&[rule], &[])
    }

    pub(crate) fn scan_with(&self, rules: &[&str], exclusions: &[&str]) -> ScanReport {
        let rules: Vec<_> = rules.iter().map(|r| SaveRule::parse(r).unwrap()).collect();
        let options = ScanOptions {
            exclusions: exclusions
                .iter()
                .map(|e| Exclusion::parse(e).unwrap())
                .collect(),
            ..ScanOptions::default()
        };
        scan(&StdFs, &self.places, &rules, &options)
    }

    pub(crate) fn scan(&self) -> ScanReport {
        self.scan_rule("<home>/Game")
    }

    /// Takes a snapshot of `report` of the given kind.
    pub(crate) fn snapshot(&self, report: &ScanReport, kind: SnapshotKind) -> ManifestRef {
        let info = NewSnapshot {
            kind,
            roots: BTreeMap::new(),
            ..new_snapshot()
        };
        let quick = ReadOptions {
            attempts: 1,
            pause: Duration::ZERO,
        };
        let manifest = self.vault().capture_scan(info, report, &quick).unwrap();
        assert!(manifest.complete);
        manifest_ref(&manifest)
    }

    /// Scans and takes a `pre_restore` snapshot, as the daemon does.
    pub(crate) fn pre_restore(&self) -> (ScanReport, ManifestRef) {
        let report = self.scan();
        let pre = self.snapshot(&report, SnapshotKind::PreRestore);
        (report, pre)
    }
}

pub(crate) fn manifest_ref(manifest: &SnapshotManifest) -> ManifestRef {
    ManifestRef {
        game: manifest.game.key.clone(),
        file_name: manifest.file_name(),
    }
}

/// The state a snapshot is taken of.
pub(crate) const THEN: &[(&str, &[u8])] = &[
    ("Game/a.sav", b"a, then"),
    ("Game/same.sav", b"same"),
    ("Game/sub/b.sav", b"b, then"),
    ("Game/sub/deeper/c.sav", b"c, then"),
];

/// The state before the restore: one file changed, a folder gone, one
/// file more.
pub(crate) const NOW: &[(&str, &[u8])] = &[
    ("Game/a.sav", b"a, now"),
    ("Game/same.sav", b"same"),
    ("Game/extra.sav", b"extra, now"),
];

pub(crate) fn as_map(files: &[(&str, &[u8])]) -> BTreeMap<String, Vec<u8>> {
    files
        .iter()
        .map(|(path, content)| ((*path).to_owned(), content.to_vec()))
        .collect()
}

/// A snapshot of [`THEN`], and the game folder set to [`NOW`].
pub(crate) fn then_and_now(fx: &Fixture) -> ManifestRef {
    fx.set_files(THEN);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    fx.set_files(NOW);
    target
}

/// A game folder at [`NOW`], with a snapshot of [`THEN`] and a
/// `pre_restore` snapshot of `NOW` in its vault: all a restore needs.
pub(crate) struct Ready {
    pub(crate) fx: Fixture,
    pub(crate) target: ManifestRef,
    pub(crate) pre: ManifestRef,
}

impl Ready {
    pub(crate) fn new() -> Self {
        let fx = Fixture::new();
        let target = then_and_now(&fx);
        let (_, pre) = fx.pre_restore();
        let ready = Self { fx, target, pre };
        // A restore that cannot finish even without a crash would send
        // the crash loops through every step up to their limit; fail fast
        // instead (this also keeps mutation testing quick).
        let probe = ready.copy();
        let scan = probe.fx.scan();
        probe
            .fx
            .vault()
            .restore(&probe.target, &probe.pre, &scan, &probe.fx.places)
            .unwrap();
        assert_eq!(probe.fx.files(), as_map(THEN));
        ready
    }

    /// The same, in new folders. Much faster than taking the snapshots
    /// again, which counts in crash tests that start over for every step.
    pub(crate) fn copy(&self) -> Self {
        let fx = Fixture::bare();
        copy_tree(self.fx.home.path(), fx.home.path());
        copy_tree(self.fx.vault_dir.path(), fx.vault_dir.path());
        Self {
            fx,
            target: self.target.clone(),
            pre: self.pre.clone(),
        }
    }

    /// Restores on a file system that dies after `step` operations (the
    /// scan before it uses the real one). Returns whether it said `Ok`.
    pub(crate) fn crashed_restore(&self, step: usize) -> bool {
        let report = self.fx.scan();
        Vault::open_with(CrashingFs::new(step), self.fx.vault_dir.path())
            .and_then(|vault| vault.restore(&self.target, &self.pre, &report, &self.fx.places))
            .is_ok()
    }
}

/// Copies the files and folders under `from` into `to`.
fn copy_tree(from: &Path, to: &Path) {
    for item in fs::read_dir(from).unwrap() {
        let item = item.unwrap();
        let dest = to.join(item.file_name());
        if item.file_type().unwrap().is_dir() {
            fs::create_dir_all(&dest).unwrap();
            copy_tree(&item.path(), &dest);
        } else {
            fs::copy(item.path(), dest).unwrap();
        }
    }
}

fn names(files: &[PlannedFile]) -> Vec<&str> {
    files.iter().map(|f| f.path.as_str()).collect()
}

fn refusal(result: Result<impl std::fmt::Debug, SavesError>) -> Refusal {
    match result {
        Err(SavesError::RestoreRefused(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

// ----- the plan --------------------------------------------------------------

#[test]
fn a_plan_lists_every_change_and_touches_nothing() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let before = fx.files();
    let plan = fx
        .vault()
        .plan_restore(&target, &fx.scan(), &fx.places)
        .unwrap();
    assert_eq!(fx.files(), before, "a plan changes nothing");
    assert!(fx.work_folders().is_empty());

    assert_eq!(names(&plan.replace), ["Game/a.sav"]);
    assert_eq!(
        names(&plan.add),
        ["Game/sub/b.sav", "Game/sub/deeper/c.sav"]
    );
    assert_eq!(names(&plan.remove), ["Game/extra.sav"]);
    assert_eq!(names(&plan.unchanged), ["Game/same.sav"]);
    assert!(plan.left_alone.is_empty());
    assert!(plan.snapshot_complete);
    assert_eq!(plan.add[0].size, 7, "sizes are the snapshot's");
}

// ----- invariants 4 and 5 ----------------------------------------------------

/// Invariant 4: after a restore the files equal the snapshot. Invariant 5:
/// restoring the `pre_restore` snapshot gives back the state before.
#[test]
fn restore_puts_the_snapshot_back_and_undo_takes_it_back() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();

    let summary = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(THEN), "invariant 4");
    assert_eq!(
        (
            summary.replaced,
            summary.added,
            summary.removed,
            summary.unchanged
        ),
        (1, 2, 1, 1)
    );
    assert!(summary.kept.is_empty());
    assert!(summary.cleaned_up);
    assert_eq!(summary.unguarded_moves, 0, "every move was a hard link");
    assert!(fx.work_folders().is_empty());
    assert!(fx.vault().pending_restores().unwrap().is_empty());

    // Undo: the restore's own `pre_restore` snapshot, restored.
    let (report, pre_undo) = fx.pre_restore();
    fx.vault()
        .restore(&pre, &pre_undo, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(NOW), "invariant 5");
    assert!(fx.work_folders().is_empty());
    assert!(fx.vault().verify().unwrap().is_clean());
}

/// A read-only file cannot be moved by hard link and unlink (Windows
/// refuses to remove its old name), so it is renamed after a check, and
/// the summary counts that move as unguarded. (Found by mutation testing:
/// the count was never looked at.)
#[test]
fn a_read_only_file_is_moved_unguarded_and_counted() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let live = fx.path("Game/a.sav");
    let set_read_only = |path: &Path, on: bool| {
        let mut permissions = fs::metadata(path).unwrap().permissions();
        permissions.set_readonly(on);
        fs::set_permissions(path, permissions).unwrap();
    };
    set_read_only(&live, true);
    let (report, pre) = fx.pre_restore();

    let summary = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(summary.unguarded_moves, 1);
    let mut files = fx.files();
    files.retain(|path, _| !path.contains(WORK_PREFIX));
    assert_eq!(files, as_map(THEN));
    // Where the system kept the old read-only file aside, let the test
    // folder go.
    for kept in &summary.kept {
        set_read_only(&fx.home.path().join(&kept.work_file), false);
    }
}

#[test]
fn restoring_the_state_that_is_there_changes_nothing() {
    let fx = Fixture::new();
    fx.set_files(THEN);
    let (report, pre) = fx.pre_restore();
    let summary = fx.vault().restore(&pre, &pre, &report, &fx.places).unwrap();
    assert_eq!(summary.unchanged, THEN.len());
    assert_eq!(summary.replaced + summary.added + summary.removed, 0);
    assert_eq!(fx.files(), as_map(THEN));
    assert!(fx.work_folders().is_empty());
}

/// A file renamed only in letter case comes back with its old name, on
/// both kinds of file systems.
#[test]
fn a_name_in_other_letters_comes_back_as_it_was() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/save.sav", b"then")]);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    fx.set_files(&[("Game/SAVE.sav", b"now")]);
    let (report, pre) = fx.pre_restore();
    fx.vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(&[("Game/save.sav", b"then")]));

    let (report, pre_undo) = fx.pre_restore();
    fx.vault()
        .restore(&pre, &pre_undo, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(&[("Game/SAVE.sav", b"now")]));
}

// ----- invariant 3: the undo snapshot ---------------------------------------

#[test]
fn restore_needs_a_complete_pre_restore_of_the_same_game() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan();
    let manual = fx.snapshot(&report, SnapshotKind::Manual);
    let vault = fx.vault();
    assert_eq!(
        refusal(vault.restore(&target, &manual, &report, &fx.places)),
        Refusal::NotPreRestore
    );

    let mut info = NewSnapshot {
        kind: SnapshotKind::PreRestore,
        ..new_snapshot()
    };
    let mut writer = vault.begin_snapshot(info.clone()).unwrap();
    writer
        .skip(
            &RootToken::new("winAppData").unwrap(),
            RelPath::new("Game/busy.sav").unwrap(),
            SkipReason::Busy,
        )
        .unwrap();
    let incomplete = manifest_ref(&writer.finish().unwrap());
    assert_eq!(
        refusal(vault.restore(&target, &incomplete, &report, &fx.places)),
        Refusal::PreRestoreIncomplete
    );

    info.game.key = crate::names::GameKey::new("local-other").unwrap();
    let other = manifest_ref(&vault.begin_snapshot(info).unwrap().finish().unwrap());
    assert_eq!(
        refusal(vault.restore(&target, &other, &report, &fx.places)),
        Refusal::OtherGame
    );
    assert_eq!(fx.files(), as_map(NOW), "nothing was touched");
}

/// The game wrote a save after the `pre_restore` snapshot: undo could not
/// bring that save back, so the restore refuses.
#[test]
fn a_file_changed_since_the_pre_restore_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    fx.write("Game/a.sav", b"a, written after the undo snapshot");
    let before = fx.files();
    assert_eq!(
        refusal(fx.vault().restore(&target, &pre, &report, &fx.places)),
        Refusal::NotInPreRestore("<home>/Game/a.sav".into())
    );
    assert_eq!(fx.files(), before);
}

/// Snapshot files the current scan does not cover are not put back, and
/// whatever is at their place now stays: the undo snapshot does not hold
/// it, and undo could not take a restored file away again.
#[test]
fn a_file_outside_the_scan_is_not_restored() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan_rule("<home>/Game/same.sav");
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    let summary = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!((summary.not_restored, summary.unchanged), (3, 1));
    assert_eq!(fx.files(), as_map(NOW));
}

#[test]
fn a_damaged_backup_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let damaged = crate::object_id::ObjectId::of(b"a, now");
    fs::write(
        fx.vault_dir.path().join(damaged.vault_path()),
        zstd::encode_all(&b"rotten"[..], 3).unwrap(),
    )
    .unwrap();
    let result = fx.vault().restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(result, Err(SavesError::ObjectCorrupt(id)) if id == damaged),
        "{result:?}"
    );
    assert_eq!(fx.files(), as_map(NOW));
}

// ----- refusals about places (invariants 9 and 12) --------------------------

#[test]
fn an_incomplete_scan_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let mut report = fx.scan();
    report.stopped_early = true;
    assert_eq!(
        refusal(fx.vault().plan_restore(&target, &report, &fx.places)),
        Refusal::ScanIncomplete
    );
}

#[test]
fn a_link_on_the_way_is_refused_before_any_change() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let elsewhere = tempfile::tempdir().unwrap();
    link_folder(elsewhere.path(), &fx.path("Game/sub"));
    // Rules that reach `sub` only through a wildcard with more rule to
    // come: the scan passes the link over and is complete, and the
    // snapshot's files in `sub` are still covered.
    let report = fx.scan_with(
        &[
            "<home>/Game/*.sav",
            "<home>/Game/*/b.sav",
            "<home>/Game/*/*/c.sav",
        ],
        &[],
    );
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    let before = fx.files();
    assert_eq!(
        refusal(fx.vault().restore(&target, &pre, &report, &fx.places)),
        Refusal::LinkOnTheWay("<home>/Game/sub".into())
    );
    assert_eq!(fx.files(), before);
    assert_eq!(fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    assert!(fx.work_folders().is_empty());
}

#[test]
fn a_file_where_a_folder_goes_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    fx.write("Game/sub", b"a file named like the folder");
    let (report, pre) = fx.pre_restore();
    let before = fx.files();
    assert_eq!(
        refusal(fx.vault().restore(&target, &pre, &report, &fx.places)),
        Refusal::FileOnTheWay("<home>/Game/sub".into())
    );
    assert_eq!(fx.files(), before);
}

#[test]
fn a_folder_where_a_file_goes_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    fs::remove_file(fx.path("Game/a.sav")).unwrap();
    fx.write("Game/a.sav/inside.sav", b"x");
    let (report, pre) = fx.pre_restore();
    let before = fx.files();
    assert_eq!(
        refusal(fx.vault().restore(&target, &pre, &report, &fx.places)),
        Refusal::TargetNotAFile("<home>/Game/a.sav".into())
    );
    assert_eq!(fx.files(), before);
}

#[test]
fn a_link_where_a_file_goes_is_never_replaced() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/a.sav", b"then")]);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    fx.set_files(&[("Game/x.sav", b"x")]);
    let elsewhere = tempfile::tempdir().unwrap();
    link_folder(elsewhere.path(), &fx.path("Game/a.sav"));
    // Any rule that reaches the link makes the scan record it and refuse;
    // so this plays a link that appeared after the scan: the report says
    // `<home>/Game` was covered, without having met the link.
    let mut report = fx.scan_rule("<home>/Game/x.sav");
    report.rules[0].patterns = vec!["<home>/Game".into()];
    assert_eq!(
        refusal(fx.vault().plan_restore(&target, &report, &fx.places)),
        Refusal::TargetNotAFile("<home>/Game/a.sav".into())
    );
}

/// Invariant 12: never `<root>` (a store client's library), never
/// `<winDir>`, and only roots in the form the scan writes.
#[test]
fn store_and_system_folders_and_odd_roots_are_refused() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Root, fx.home.path().to_path_buf())
        .unwrap();
    places
        .set_folder(Anchor::WinDir, fx.home.path().to_path_buf())
        .unwrap();
    // `<root>` and `<winDir>` are not refused: they are left as they are
    // (`files_in_the_stores_folder_are_left_as_they_are`).
    for token in ["root", "winDir"] {
        let info = NewSnapshot {
            roots: BTreeMap::from([(
                RootToken::new(token).unwrap(),
                crate::manifest::RootInfo {
                    resolved: format!("<{token}>"),
                },
            )]),
            ..new_snapshot()
        };
        let target = manifest_ref(&vault.begin_snapshot(info).unwrap().finish().unwrap());
        let plan = vault.plan_restore(&target, &fx.scan(), &places).unwrap();
        assert!(plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty());
    }
    let cases = [
        (
            "steamUser:42",
            "<root>/userdata/<storeUserId>",
            Refusal::RootNotSupported("steamUser:42".into()),
        ),
        (
            "home",
            "<home>/Game",
            Refusal::RootNotSupported("home".into()),
        ),
        (
            "xdgData",
            "<xdgData>",
            Refusal::RootUnknown("xdgData".into()),
        ),
    ];
    for (token, resolved, expected) in cases {
        let info = NewSnapshot {
            roots: BTreeMap::from([(
                RootToken::new(token).unwrap(),
                crate::manifest::RootInfo {
                    resolved: resolved.into(),
                },
            )]),
            ..new_snapshot()
        };
        let target = manifest_ref(&vault.begin_snapshot(info).unwrap().finish().unwrap());
        assert_eq!(
            refusal(vault.plan_restore(&target, &fx.scan(), &places)),
            expected,
            "{token}"
        );
    }
}

/// Invariant 12 without refusing the whole copy: a snapshot with files in
/// `<root>` (Steam's `userdata`, synced by Steam Cloud) restores its other
/// files and never writes, adds or removes a file under `<root>`.
#[test]
fn files_in_the_stores_folder_are_left_as_they_are() {
    let fx = Fixture::new();
    let store = tempfile::tempdir().unwrap();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Root, store.path().to_path_buf())
        .unwrap();
    let remote = store.path().join("userdata").join("1").join("remote");
    fs::create_dir_all(&remote).unwrap();
    fs::write(remote.join("cloud.dat"), "cloud, then").unwrap();
    fx.set_files(&[("Game/a.sav", b"a, then")]);
    let rules: Vec<_> = ["<home>/Game", "<root>/userdata/1/remote"]
        .iter()
        .map(|r| SaveRule::parse(r).unwrap())
        .collect();
    let scan_now = || scan(&StdFs, &places, &rules, &ScanOptions::default());
    let target = fx.snapshot(&scan_now(), SnapshotKind::Manual);

    // Both change; Steam adds a file of its own.
    fx.set_files(&[("Game/a.sav", b"a, now")]);
    fs::write(remote.join("cloud.dat"), "cloud, now").unwrap();
    fs::write(remote.join("new.dat"), "new").unwrap();
    let report = scan_now();
    let plan = fx.vault().plan_restore(&target, &report, &places).unwrap();
    assert_eq!(plan.replace.len(), 1);
    assert_eq!(plan.replace[0].path.as_str(), "Game/a.sav");
    assert!(plan.remove.is_empty(), "nothing under <root> is removed");
    let owned: Vec<&str> = plan.client_owned.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(owned, ["userdata/1/remote/cloud.dat"]);
    assert!(
        plan.left_alone
            .iter()
            .all(|(f, why)| f.root.as_str() == "root" && *why == LeftAlone::StoreClientRoot)
    );
    assert_eq!(plan.left_alone.len(), 2);

    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    fx.vault().restore(&target, &pre, &report, &places).unwrap();
    assert_eq!(fs::read(fx.path("Game/a.sav")).unwrap(), b"a, then");
    assert_eq!(fs::read(remote.join("cloud.dat")).unwrap(), b"cloud, now");
    assert_eq!(fs::read(remote.join("new.dat")).unwrap(), b"new");
}

#[test]
fn a_missing_root_folder_is_refused() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Home, fx.path("not there"))
        .unwrap();
    assert_eq!(
        refusal(fx.vault().plan_restore(&target, &report, &places)),
        Refusal::RootNotAFolder("home".into())
    );
}

#[test]
fn nothing_is_restored_into_the_vault() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Home, fx.vault_dir.path().join("snapshots"))
        .unwrap();
    assert_eq!(
        refusal(fx.vault().plan_restore(&target, &report, &places)),
        Refusal::InsideVault("<home>".into())
    );
}

/// The vault inside a save folder: its files are never removed, even when
/// the scan reports them.
#[test]
fn the_vault_inside_a_save_folder_is_left_alone() {
    let fx = Fixture::new();
    let vault = Vault::open_or_create(&fx.path("Game/Vault")).unwrap();
    let home = RootToken::new("home").unwrap();
    let info = NewSnapshot {
        roots: BTreeMap::from([(
            home.clone(),
            crate::manifest::RootInfo {
                resolved: "<home>".into(),
            },
        )]),
        ..new_snapshot()
    };
    let mut writer = vault.begin_snapshot(info).unwrap();
    writer
        .add_file(
            &home,
            RelPath::new("Game/a.sav").unwrap(),
            &mut &b"then"[..],
            None,
        )
        .unwrap();
    let target = manifest_ref(&writer.finish().unwrap());
    fx.write("Game/a.sav", b"now");

    // The scan was not told to keep out of the vault, so it reports the
    // vault's own files.
    let report = fx.scan();
    assert!(report.files.len() > 1);
    let plan = vault.plan_restore(&target, &report, &fx.places).unwrap();
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    assert!(!plan.left_alone.is_empty());
    assert!(plan.left_alone.iter().all(|(f, why)| {
        *why == LeftAlone::InsideVault && f.path.as_str().starts_with("Game/Vault/")
    }));
    // A restore into the vault itself is refused file by file too.
    let into_vault = NewSnapshot {
        roots: BTreeMap::from([(
            home.clone(),
            crate::manifest::RootInfo {
                resolved: "<home>".into(),
            },
        )]),
        ..new_snapshot()
    };
    let mut writer = vault.begin_snapshot(into_vault).unwrap();
    writer
        .add_file(
            &home,
            RelPath::new("Game/Vault/objects/x").unwrap(),
            &mut &b"evil"[..],
            None,
        )
        .unwrap();
    let evil = manifest_ref(&writer.finish().unwrap());
    assert_eq!(
        refusal(vault.plan_restore(&evil, &report, &fx.places)),
        Refusal::InsideVault("<home>/Game/Vault/objects/x".into())
    );
}

/// Files the snapshot skipped, and files of roots it did not look at, are
/// never removed.
#[test]
fn skipped_paths_and_other_roots_are_left_alone() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/a.sav", b"then"), ("Game/logs/old.log", b"log")]);
    let target = fx.snapshot(
        &fx.scan_with(&["<home>/Game"], &["Game/logs"]),
        SnapshotKind::Manual,
    );
    fx.set_files(&[
        ("Game/a.sav", b"now"),
        ("Game/logs/today.log", b"log"),
        ("Game/logs.sav", b"not under the skipped folder"),
    ]);
    let other = tempfile::tempdir().unwrap();
    fs::write(other.path().join("other.sav"), b"other").unwrap();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::WinAppData, other.path().to_path_buf())
        .unwrap();
    let rules = [
        SaveRule::parse("<home>/Game").unwrap(),
        SaveRule::parse("<winAppData>").unwrap(),
    ];
    let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
    let plan = fx.vault().plan_restore(&target, &report, &places).unwrap();
    let alone: Vec<_> = plan
        .left_alone
        .iter()
        .map(|(f, why)| (f.path.as_str(), *why))
        .collect();
    assert_eq!(
        alone,
        [
            ("other.sav", LeftAlone::RootNotInSnapshot),
            ("Game/logs/today.log", LeftAlone::SkippedInSnapshot),
        ]
    );
    assert_eq!(names(&plan.remove), ["Game/logs.sav"]);
    assert!(plan.snapshot_complete);
}

// ----- finding 1: never remove what the snapshot did not look at ---------

/// A snapshot that lost a root (the folder was missing when it was taken)
/// declares that root with no files. Every file there now must not count
/// as "not in the snapshot": an incomplete snapshot removes nothing.
#[test]
fn finding_1_a_snapshot_that_lost_a_root_removes_nothing() {
    let fx = Fixture::new();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::WinAppData, fx.path("AppData"))
        .unwrap();
    let rules = [
        SaveRule::parse("<home>/Game").unwrap(),
        SaveRule::parse("<winAppData>/Saves").unwrap(),
    ];
    fx.set_files(THEN);
    let lost = scan(&StdFs, &places, &rules, &ScanOptions::default());
    assert!(!lost.lost.is_empty(), "the AppData folder is not there yet");
    let info = NewSnapshot {
        kind: SnapshotKind::Manual,
        roots: BTreeMap::new(),
        ..new_snapshot()
    };
    let quick = ReadOptions {
        attempts: 1,
        pause: Duration::ZERO,
    };
    let manifest = fx.vault().capture_scan(info, &lost, &quick).unwrap();
    assert!(!manifest.complete);
    let target = manifest_ref(&manifest);

    fx.set_files(NOW);
    fx.write("AppData/Saves/s.sav", b"a save the snapshot never saw");
    let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    let plan = fx.vault().plan_restore(&target, &report, &places).unwrap();
    assert!(plan.remove.is_empty(), "{:?}", plan.remove);
    let alone: Vec<_> = plan
        .left_alone
        .iter()
        .map(|(f, why)| (f.path.as_str(), *why))
        .collect();
    assert!(alone.contains(&("Saves/s.sav", LeftAlone::SnapshotIncomplete)));
    assert!(alone.contains(&("Game/extra.sav", LeftAlone::SnapshotIncomplete)));

    fx.vault().restore(&target, &pre, &report, &places).unwrap();
    let files = fx.files();
    assert_eq!(
        files["AppData/Saves/s.sav"],
        b"a save the snapshot never saw"
    );
    assert_eq!(files["Game/extra.sav"], b"extra, now");
    assert_eq!(files["Game/a.sav"], b"a, then", "the rest is restored");
}

/// Removal is limited to what the snapshot's rules covered: not a rule
/// widened since, not a rule that did not resolve then.
#[test]
fn finding_1_files_outside_the_snapshots_rules_are_never_removed() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/a.sav", b"then")]);
    // Then the account was another one (`u0`, no folder on disk). A value
    // placeholder with no value at all would make the snapshot incomplete
    // (and an incomplete snapshot removes nothing), so the rule resolves
    // to a pattern that does not reach what the account is now.
    let mut places_then = fx.places.clone();
    places_then
        .add_value(crate::rules::Var::StoreUserId, "u0")
        .unwrap();
    let rules_then = [
        SaveRule::parse("<home>/Game/*.sav").unwrap(),
        SaveRule::parse("<home>/<storeUserId>/saves").unwrap(),
    ];
    let then = scan(&StdFs, &places_then, &rules_then, &ScanOptions::default());
    let target = fx.snapshot(&then, SnapshotKind::Manual);
    let manifest = fx.vault().read_manifest(&target).unwrap();
    let recorded: Vec<_> = manifest
        .rules
        .iter()
        .flatten()
        .map(|r| (r.rule.as_str(), r.patterns.clone()))
        .collect();
    assert_eq!(
        recorded,
        [
            ("<home>/Game/*.sav", vec!["<home>/Game/*.sav".to_owned()]),
            (
                "<home>/<storeUserId>/saves",
                vec!["<home>/u0/saves".to_owned()]
            ),
        ],
        "the manifest records what the scan covered"
    );

    fx.set_files(&[
        ("Game/a.sav", b"now"),
        ("Game/b.sav", b"covered, so removed"),
        ("Game/notes.txt", b"only the wider rule now takes it"),
    ]);
    fx.write("u1/saves/x.sav", b"the account was another one then");
    let mut places = fx.places.clone();
    places
        .add_value(crate::rules::Var::StoreUserId, "u1")
        .unwrap();
    let rules = [
        SaveRule::parse("<home>/Game").unwrap(),
        SaveRule::parse("<home>/<storeUserId>/saves").unwrap(),
    ];
    let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    let plan = fx.vault().plan_restore(&target, &report, &places).unwrap();
    assert_eq!(names(&plan.remove), ["Game/b.sav"]);
    let alone: Vec<_> = plan
        .left_alone
        .iter()
        .map(|(f, why)| (f.path.as_str(), *why))
        .collect();
    assert_eq!(
        alone,
        [
            ("Game/notes.txt", LeftAlone::NotCovered),
            ("u1/saves/x.sav", LeftAlone::NotCovered),
        ]
    );
    fx.vault().restore(&target, &pre, &report, &places).unwrap();
    assert_eq!(fx.files().len(), 3, "a.sav, notes.txt and x.sav");
}

/// A snapshot written file by file records no rules: it covers nothing,
/// so its restore never removes.
#[test]
fn finding_1_a_snapshot_without_rules_removes_nothing() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let home = RootToken::new("home").unwrap();
    let info = NewSnapshot {
        roots: BTreeMap::from([(
            home.clone(),
            crate::manifest::RootInfo {
                resolved: "<home>".into(),
            },
        )]),
        ..new_snapshot()
    };
    let mut writer = vault.begin_snapshot(info).unwrap();
    writer
        .add_file(
            &home,
            RelPath::new("Game/a.sav").unwrap(),
            &mut &b"then"[..],
            None,
        )
        .unwrap();
    let target = manifest_ref(&writer.finish().unwrap());
    drop(vault);
    fx.set_files(&[("Game/a.sav", b"now"), ("Game/extra.sav", b"extra")]);
    let plan = fx
        .vault()
        .plan_restore(&target, &fx.scan(), &fx.places)
        .unwrap();
    assert!(plan.remove.is_empty());
    assert_eq!(
        plan.left_alone,
        [(
            PlannedFile {
                root: home,
                path: RelPath::new("Game/extra.sav").unwrap(),
                size: 5
            },
            LeftAlone::NotCovered
        )]
    );
}

/// The recorded patterns are checked when a manifest is read.
#[test]
fn finding_1_a_pattern_that_does_not_fit_its_rule_is_rejected() {
    let fx = Fixture::new();
    fx.set_files(THEN);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    let manifest = fx.vault().read_manifest(&target).unwrap();
    for bad in ["<home>/<game>", "<winAppData>/Game", "not a rule"] {
        let mut broken = manifest.clone();
        broken.rules = Some(vec![crate::manifest::CoveredRule {
            rule: "<home>/Game".into(),
            patterns: vec![bad.into()],
        }]);
        assert!(broken.check().is_err(), "{bad}");
    }
    let mut broken = manifest;
    broken.exclusions = Some(vec!["<home>/abs".into()]);
    assert!(broken.check().is_err());
}

// ----- meddling: other programs at work during a restore ----------------

/// What [`MeddlingFs`] does behind the restore's back.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Meddle {
    /// Right after the restored `Game/a.sav` is moved into place, the
    /// next read of it returns other bytes, once: the check after the swap
    /// fails.
    LieAboutA,
    /// Right before a work file (a draft, or a file in `old/`) is moved to
    /// a path ending like this, another program writes a file there.
    WriteBeforeMoveFromWork(&'static str),
    /// Looking at `Game/a.sav` fails with "access denied".
    DenyLookAtA,
    /// Removing a folder whose name starts with this fails with "access
    /// denied".
    DenyRemoveDir(&'static str),
    /// Moving a file from a work file to a path ending like this fails
    /// with "access denied".
    DenyMoveFromWork(&'static str),
}

/// The real file system, plus some meddling.
#[derive(Clone)]
struct MeddlingFs {
    meddles: Vec<Meddle>,
    armed: Rc<Cell<bool>>,
}

impl MeddlingFs {
    fn new(meddles: &[Meddle]) -> Self {
        Self {
            meddles: meddles.to_vec(),
            armed: Rc::default(),
        }
    }

    fn does(&self, meddle: Meddle) -> bool {
        self.meddles.contains(&meddle)
    }
}

impl Fs for MeddlingFs {
    type File = fs::File;
    type Reader = Box<dyn Read>;
    type Lock = fs::File;

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        StdFs.create_dir_all(path)
    }
    fn create_new(&self, path: &Path) -> io::Result<fs::File> {
        StdFs.create_new(path)
    }
    fn open(&self, path: &Path) -> io::Result<Box<dyn Read>> {
        if path.ends_with("Game/a.sav") && self.armed.replace(false) {
            return Ok(Box::new(Cursor::new(b"not what was written".to_vec())));
        }
        Ok(Box::new(StdFs.open(path)?))
    }
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        StdFs.rename(from, to)
    }
    fn exists(&self, path: &Path) -> io::Result<bool> {
        StdFs.exists(path)
    }
    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>> {
        StdFs.list_dir(path)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_file(path)
    }
    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        StdFs.sync_dir(path)
    }
    fn lock_exclusive(&self, path: &Path) -> io::Result<fs::File> {
        StdFs.lock_exclusive(path)
    }
    fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
        StdFs.list_save_dir(path)
    }
    fn metadata(&self, path: &Path) -> io::Result<EntryMeta> {
        if self.does(Meddle::DenyLookAtA) && path.ends_with("Game/a.sav") {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        StdFs.metadata(path)
    }
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        StdFs.canonical(path)
    }
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        for meddle in &self.meddles {
            if let Meddle::DenyRemoveDir(prefix) = meddle
                && name.starts_with(prefix)
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        StdFs.remove_empty_dir(path)
    }
    fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<Moved> {
        let from_work = from.to_string_lossy().contains(WORK_PREFIX);
        for meddle in &self.meddles {
            if let Meddle::WriteBeforeMoveFromWork(suffix) = meddle
                && from_work
                && to.ends_with(suffix)
            {
                fs::write(to, b"foreign")?;
            }
            if let Meddle::DenyMoveFromWork(suffix) = meddle
                && from_work
                && to.ends_with(suffix)
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        let moved = StdFs.move_no_replace(from, to)?;
        if self.does(Meddle::LieAboutA) && from_work && to.ends_with("Game/a.sav") {
            self.armed.set(true);
        }
        Ok(moved)
    }
}

#[test]
fn a_result_that_does_not_match_is_rolled_back() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    // An empty folder the user already has: the restore does not make it,
    // so the rollback must not remove it.
    fs::create_dir_all(fx.path("Game/sub/deeper")).unwrap();
    let (report, pre) = fx.pre_restore();
    let vault =
        Vault::open_with(MeddlingFs::new(&[Meddle::LieAboutA]), fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::RestoreMismatch(path)) if path == "<home>/Game/a.sav"),
        "{result:?}"
    );
    assert_eq!(fx.files(), as_map(NOW), "everything is put back");
    assert!(
        fx.path("Game/sub/deeper").is_dir(),
        "the user's folder stays"
    );
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// Finding 3: a file written at the destination right before a move (by a
/// game or a sync tool) is never replaced. The restore rolls back; the
/// other program's file and the folder holding it stay.
#[test]
fn finding_3_a_move_never_replaces_a_file_written_in_between() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let meddling = MeddlingFs::new(&[Meddle::WriteBeforeMoveFromWork("Game/sub/b.sav")]);
    let vault = Vault::open_with(meddling, fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::AlreadyExists(path)) if path == "<home>/Game/sub/b.sav"),
        "{result:?}"
    );
    let mut expected = as_map(NOW);
    expected.insert("Game/sub/b.sav".into(), b"foreign".to_vec());
    assert_eq!(fx.files(), expected);
    assert!(
        !fx.path("Game/sub/deeper").exists(),
        "an empty made folder goes"
    );
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// A move that fails for another reason than "a file is there" is
/// reported as what it is, not as a file in the way, and the restore
/// rolls back. (Found by mutation testing.)
#[test]
fn a_move_that_fails_otherwise_is_reported_as_it_is_and_rolled_back() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let meddling = MeddlingFs::new(&[Meddle::DenyMoveFromWork("Game/sub/b.sav")]);
    let vault = Vault::open_with(meddling, fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::Io { op: "move", path, source })
            if path == "<home>/Game/sub/b.sav"
                && source.kind() == io::ErrorKind::PermissionDenied),
        "{result:?}"
    );
    assert_eq!(fx.files(), as_map(NOW), "everything is put back");
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// A rollback that cannot move the user's file back (other than "a file
/// is there") fails instead of passing over it: the journal stays, and
/// recovery puts the file back later. (Found by mutation testing: such a
/// failure was taken for "a file is there" and the file left aside.)
#[test]
fn a_file_that_cannot_be_moved_back_keeps_the_journal_for_recovery() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let meddling = MeddlingFs::new(&[Meddle::DenyMoveFromWork("Game/a.sav")]);
    let vault = Vault::open_with(meddling, fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::Io { op: "move", path, .. }) if path == "<home>/Game/a.sav"),
        "{result:?}"
    );
    assert_eq!(vault.pending_restores().unwrap().len(), 1);
    assert!(!fx.path("Game/a.sav").exists(), "still aside, not lost");
    drop(vault);

    let recovered = fx.vault().recover_restores(&fx.places).unwrap();
    assert!(matches!(recovered[0].outcome, Ok(Settled::RolledBack)));
    assert_eq!(fx.files(), as_map(NOW));
    assert!(fx.work_folders().is_empty());
}

/// Finding 7: a rollback that has to keep a file says so in its error.
#[test]
fn finding_7_a_rollback_that_keeps_files_says_so() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let meddling = MeddlingFs::new(&[
        Meddle::LieAboutA,
        Meddle::WriteBeforeMoveFromWork("Game/extra.sav"),
    ]);
    let vault = Vault::open_with(meddling, fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    let Err(SavesError::RestoreRolledBack { cause, kept }) = result else {
        panic!("{result:?}");
    };
    assert!(
        matches!(*cause, SavesError::RestoreMismatch(_)),
        "{cause:?}"
    );
    assert_eq!(kept.len(), 1);
    assert_eq!(kept[0].path.as_str(), "Game/extra.sav");
    let kept_file = fx.home.path().join(&kept[0].work_file);
    assert_eq!(fs::read(kept_file).unwrap(), b"extra, now");
    assert_eq!(fs::read(fx.path("Game/extra.sav")).unwrap(), b"foreign");
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// Found by mutation testing: a rollback that fails part way (a folder it
/// made, or its work folder, cannot be removed) keeps its journal, and
/// recovery finishes the job later.
#[test]
fn a_rollback_that_cannot_finish_leaves_its_journal_for_recovery() {
    for blocked in ["deeper", "~asobia-restore-"] {
        let fx = Fixture::new();
        let target = then_and_now(&fx);
        let (report, pre) = fx.pre_restore();
        let meddling = MeddlingFs::new(&[Meddle::LieAboutA, Meddle::DenyRemoveDir(blocked)]);
        let vault = Vault::open_with(meddling, fx.vault_dir.path()).unwrap();
        let result = vault.restore(&target, &pre, &report, &fx.places);
        assert!(
            matches!(result, Err(SavesError::RestoreMismatch(_))),
            "{blocked}: {result:?}"
        );
        assert_eq!(vault.pending_restores().unwrap().len(), 1, "{blocked}");
        drop(vault);

        let recovered = fx.vault().recover_restores(&fx.places).unwrap();
        assert!(recovered[0].outcome.is_ok(), "{blocked}: {recovered:?}");
        assert_eq!(fx.files(), as_map(NOW), "{blocked}");
        assert!(!fx.path("Game/sub").exists(), "{blocked}");
        assert!(fx.work_folders().is_empty(), "{blocked}");
    }
}

/// Found by mutation testing: a file that cannot even be looked at is an
/// error, never "nothing is there" (which would plan to add over it).
#[test]
fn a_file_that_cannot_be_looked_at_stops_the_plan() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan();
    let vault =
        Vault::open_with(MeddlingFs::new(&[Meddle::DenyLookAtA]), fx.vault_dir.path()).unwrap();
    let result = vault.plan_restore(&target, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::Io { op: "look at", path, .. }) if path == "<home>/Game/a.sav"),
        "{result:?}"
    );
}

// ----- crashes and recovery ----------------------------------------------

/// The pending restore of a fixture, if any.
fn pending(fx: &Fixture) -> Option<(crate::names::GameKey, Uuid)> {
    let first = fx.vault().pending_restores().unwrap().into_iter().next()?;
    Some((first.game, first.op))
}

fn read_journal(fx: &Fixture) -> Journal {
    let (game, op) = pending(fx).unwrap();
    fx.vault().read_restore_journal(&game, op).unwrap()
}

/// The state of the journal the crashed restore left, if any.
pub(crate) fn journal_state(fx: &Fixture) -> Option<State> {
    pending(fx)?;
    Some(read_journal(fx).state)
}

/// How far a restore that crashes at `step` gets: 0 no journal yet,
/// 1 staging, 2 swapping, 3 committed (or cleared), 4 finished.
pub(crate) fn progress(template: &Ready, step: usize) -> u8 {
    let ready = template.copy();
    let finished = ready.crashed_restore(step);
    match journal_state(&ready.fx) {
        None if finished => 4,
        None => 0,
        Some(State::Staging) => 1,
        Some(State::Swapping | State::RolledBack) => 2,
        Some(State::Committed | State::Cleared) => 3,
    }
}

/// The first crash step at which a restore gets at least to `rank` (see
/// [`progress`]). Progress only grows with the step, so this bisects.
pub(crate) fn first_step_with(template: &Ready, rank: u8) -> usize {
    let (mut low, mut high) = (0, 10_000);
    while low < high {
        let mid = low + (high - low) / 2;
        if progress(template, mid) >= rank {
            high = mid;
        } else {
            low = mid + 1;
        }
    }
    low
}

/// Crashes a restore in the middle of the swap and returns it.
fn crashed_in_the_swap() -> Ready {
    let template = Ready::new();
    let (first, after) = (first_step_with(&template, 2), first_step_with(&template, 3));
    let ready = template.copy();
    ready.crashed_restore((first + after) / 2);
    assert_eq!(journal_state(&ready.fx), Some(State::Swapping));
    assert_ne!(ready.fx.files(), as_map(NOW));
    ready
}

#[test]
fn a_restore_waits_for_recovery_and_recovery_rolls_back() {
    let fx = crashed_in_the_swap().fx;
    let vault = fx.vault();
    // Refused before the snapshots are even read.
    let any = ManifestRef {
        game: crate::test_support::game().key,
        file_name: "never-read.json".into(),
    };
    assert!(matches!(
        vault.restore(&any, &any, &fx.scan(), &fx.places),
        Err(SavesError::RestorePending)
    ));

    let recovered = vault.recover_restores(&fx.places).unwrap();
    assert_eq!(recovered.len(), 1);
    assert!(matches!(recovered[0].outcome, Ok(Settled::RolledBack)));
    assert!(recovered[0].kept.is_empty());
    assert_eq!(fx.files(), as_map(NOW));
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// Found by mutation testing: recovery deletes only files it made. A file
/// in the work folder that no step of the journal names stays, and so
/// does the folder.
#[test]
fn a_strangers_file_in_a_work_folder_is_never_deleted() {
    let fx = crashed_in_the_swap().fx;
    let journal = read_journal(&fx);
    let old = fx
        .home
        .path()
        .join(format!("{WORK_PREFIX}{}", journal.op))
        .join("old");
    // Named like the step after the last one, and not like a step at all.
    let stray = [journal.steps.len().to_string(), "notes.txt".to_owned()];
    for name in &stray {
        fs::write(old.join(name), b"not the restore's").unwrap();
    }
    let vault = fx.vault();
    vault.recover_restores(&fx.places).unwrap();
    assert_eq!(fx.files().len(), NOW.len() + stray.len());
    for name in &stray {
        assert_eq!(fs::read(old.join(name)).unwrap(), b"not the restore's");
    }
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// Finding 7: the placeholder points at another folder than during the
/// restore. The journal is not applied there and is never deleted, in
/// every state where the work folder must exist.
#[test]
fn finding_7_a_journal_whose_work_folder_is_missing_is_never_deleted() {
    let fx = crashed_in_the_swap().fx;
    let moved = tempfile::tempdir().unwrap();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Home, moved.path().to_path_buf())
        .unwrap();
    let before = fx.files();
    for state in [State::Swapping, State::RolledBack, State::Committed] {
        let mut journal = read_journal(&fx);
        journal.state = state;
        let vault = fx.vault();
        vault
            .write_restore_journal(&journal.game, journal.op, &journal)
            .unwrap();
        let recovered = vault.recover_restores(&places).unwrap();
        assert!(
            matches!(&recovered[0].outcome, Err(SavesError::WorkFolderMissing { root, .. }) if root == "home"),
            "{state:?}: {recovered:?}"
        );
        assert_eq!(fs::read_dir(moved.path()).unwrap().count(), 0);
        assert_eq!(vault.pending_restores().unwrap().len(), 1, "{state:?}");
        assert_eq!(fx.files(), before, "{state:?}: nothing touched");
    }

    // Back as it was: the right folder settles it.
    let mut journal = read_journal(&fx);
    journal.state = State::Swapping;
    fx.vault()
        .write_restore_journal(&journal.game, journal.op, &journal)
        .unwrap();
    fx.vault().recover_restores(&fx.places).unwrap();
    assert_eq!(fx.files(), as_map(NOW));
}

/// Something wrote into a place the rollback needs: the user's old file is
/// kept in the work folder and reported, never deleted.
#[test]
fn a_file_that_cannot_go_back_is_kept_and_reported() {
    let template = Ready::new();
    // Crash right after `extra.sav` went to `old/` (the first remove).
    let mut step = first_step_with(&template, 2);
    loop {
        let ready = template.copy();
        let fx_try = &ready.fx;
        ready.crashed_restore(step);
        if !fx_try.path("Game/extra.sav").exists() {
            fx_try.write("Game/extra.sav", b"written meanwhile");
            let recovered = fx_try.vault().recover_restores(&fx_try.places).unwrap();
            let kept = &recovered[0].kept;
            assert_eq!(kept.len(), 1, "{recovered:?}");
            assert_eq!(kept[0].path.as_str(), "Game/extra.sav");
            let kept_file = fx_try.home.path().join(&kept[0].work_file);
            assert_eq!(fs::read(kept_file).unwrap(), b"extra, now");
            assert_eq!(
                fs::read(fx_try.path("Game/extra.sav")).unwrap(),
                b"written meanwhile"
            );
            assert!(fx_try.vault().pending_restores().unwrap().is_empty());
            break;
        }
        step += 1;
        assert!(step < 10_000);
    }
}

/// Finding 2: after `committed`, recovery checks the disk, not the
/// journal. A power cut on Windows can lose a move although the journal
/// says `committed`; then the user's old file and the draft both stay.
#[test]
fn finding_2_committed_recovery_checks_the_disk_not_the_journal() {
    let template = Ready::new();
    let step = first_step_with(&template, 3);
    let ready = template.copy();
    let fx = &ready.fx;
    ready.crashed_restore(step);
    assert_eq!(journal_state(fx), Some(State::Committed));
    let journal = read_journal(fx);
    let n = journal
        .steps
        .iter()
        .position(|s| matches!(s, Step::Replace { path, .. } if path.as_str() == "Game/a.sav"))
        .unwrap();
    // The move of the draft into place is lost: the draft is back under
    // its own name, and nothing is at the live path.
    let draft = fx.path(&format!("Game/{WORK_PREFIX}{}-{n}.part", journal.op));
    fs::rename(fx.path("Game/a.sav"), &draft).unwrap();

    let recovered = fx.vault().recover_restores(&fx.places).unwrap();
    assert!(matches!(recovered[0].outcome, Ok(Settled::Finished)));
    let kept = &recovered[0].kept;
    assert!(
        kept.iter().all(|k| k.path.as_str() == "Game/a.sav"),
        "{kept:?}"
    );
    let contents: std::collections::BTreeSet<Vec<u8>> = kept
        .iter()
        .map(|k| fs::read(fx.home.path().join(&k.work_file)).unwrap())
        .collect();
    let both = [b"a, then".to_vec(), b"a, now".to_vec()];
    assert_eq!(contents, both.into_iter().collect(), "both copies stay");
    assert!(
        draft.exists(),
        "a draft of a committed restore is never deleted"
    );
}

/// Finding 2, the other half: the `old` object must be intact in this
/// vault before the user's old file is deleted.
#[test]
fn finding_2_an_old_file_is_kept_when_this_vault_lacks_its_object() {
    let template = Ready::new();
    let step = first_step_with(&template, 3);
    let ready = template.copy();
    let fx = &ready.fx;
    ready.crashed_restore(step);
    let gone = crate::object_id::ObjectId::of(b"extra, now");
    fs::remove_file(fx.vault_dir.path().join(gone.vault_path())).unwrap();

    let recovered = fx.vault().recover_restores(&fx.places).unwrap();
    assert!(matches!(recovered[0].outcome, Ok(Settled::Finished)));
    let kept = &recovered[0].kept;
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].path.as_str(), "Game/extra.sav");
    assert_eq!(
        fs::read(fx.home.path().join(&kept[0].work_file)).unwrap(),
        b"extra, now"
    );
    let mut rest = fx.files();
    rest.retain(|path, _| !path.contains(WORK_PREFIX));
    assert_eq!(rest, as_map(THEN), "the restore itself stands");
}

/// Finding 5: drafts are made next to their targets (so they get that
/// folder's permissions), the scan never takes them, and no snapshot of
/// the game can be taken while its restore is unfinished.
#[test]
fn finding_5_drafts_sit_next_to_their_targets_and_are_never_scanned() {
    let template = Ready::new();
    let ready = template.copy();
    let fx = &ready.fx;
    ready.crashed_restore(first_step_with(&template, 2) - 1);
    assert_eq!(journal_state(fx), Some(State::Staging));
    let journal = read_journal(fx);
    for (n, step) in journal.steps.iter().enumerate() {
        if let Step::Add { path, .. } | Step::Replace { path, .. } = step {
            let folder = path.as_str().rsplit_once('/').unwrap().0;
            let draft = format!("{folder}/{WORK_PREFIX}{}-{n}.part", journal.op);
            assert!(fx.path(&draft).is_file(), "{draft}");
        }
    }
    let report = fx.scan();
    assert!(
        report
            .files
            .iter()
            .all(|f| !f.path.as_str().contains(WORK_PREFIX))
    );
    assert!(report.looks_complete());

    let quick = ReadOptions {
        attempts: 1,
        pause: Duration::ZERO,
    };
    let info = || NewSnapshot {
        kind: SnapshotKind::Manual,
        roots: BTreeMap::new(),
        ..new_snapshot()
    };
    assert!(matches!(
        fx.vault().capture_scan(info(), &report, &quick),
        Err(SavesError::RestorePending)
    ));
    let mut other = info();
    other.game.key = crate::names::GameKey::new("local-other").unwrap();
    fx.vault().capture_scan(other, &report, &quick).unwrap();

    fx.vault().recover_restores(&fx.places).unwrap();
    assert_eq!(fx.files(), as_map(NOW));
    assert!(!fx.path("Game/sub").exists());
}

/// Finding 6: a journal that cannot be settled blocks its own game only,
/// and can be given up without touching anything; then undo works.
#[test]
fn finding_6_a_stuck_journal_blocks_only_its_game_and_can_be_abandoned() {
    let ready = crashed_in_the_swap();
    let fx = &ready.fx;
    let journal = read_journal(fx);
    // An antivirus took the work folder.
    fs::remove_dir_all(fx.home.path().join(format!("{WORK_PREFIX}{}", journal.op))).unwrap();
    let recovered = fx.vault().recover_restores(&fx.places).unwrap();
    assert!(matches!(
        recovered[0].outcome,
        Err(SavesError::WorkFolderMissing { .. })
    ));

    let quick = ReadOptions {
        attempts: 1,
        pause: Duration::ZERO,
    };
    let mut other = NewSnapshot {
        kind: SnapshotKind::Manual,
        roots: BTreeMap::new(),
        ..new_snapshot()
    };
    other.game.key = crate::names::GameKey::new("local-other").unwrap();
    fx.vault().capture_scan(other, &fx.scan(), &quick).unwrap();

    let before = fx.files();
    let vault = fx.vault();
    let abandoned = vault.abandon_restore(&journal.game, journal.op).unwrap();
    assert_eq!(fx.files(), before, "abandoning touches no file");
    let pre_id = vault.read_manifest(&ready.pre).unwrap().id;
    assert_eq!(abandoned.pre_restore, Some(pre_id));
    assert!(
        abandoned
            .leftovers
            .contains(&format!("<home>/{WORK_PREFIX}{}", journal.op))
    );
    // Drafts sit next to their targets, so their folders are listed too
    // (found by mutation testing).
    let draft_in = |folder: &str| {
        let start = format!("<home>/{folder}/{WORK_PREFIX}{}-", journal.op);
        abandoned
            .leftovers
            .iter()
            .any(|place| place.starts_with(&start) && place.ends_with(".part"))
    };
    assert!(draft_in("Game"), "{:?}", abandoned.leftovers);
    assert!(draft_in("Game/sub/deeper"), "{:?}", abandoned.leftovers);
    assert!(vault.pending_restores().unwrap().is_empty());
    assert!(matches!(
        vault.abandon_restore(&journal.game, journal.op),
        Err(SavesError::RestoreNotFound(_))
    ));
    drop(vault);

    // Undo through the `pre_restore` snapshot.
    let (report, pre_undo) = fx.pre_restore();
    fx.vault()
        .restore(&ready.pre, &pre_undo, &report, &fx.places)
        .unwrap();
    let mut files = fx.files();
    files.retain(|path, _| !path.contains(WORK_PREFIX));
    assert_eq!(files, as_map(NOW));
}

#[test]
fn an_unknown_journal_format_blocks_recovery() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let op = Uuid::now_v7();
    let game = crate::test_support::game().key;
    let journal = Journal {
        format: JOURNAL_FORMAT + 1,
        op,
        game: game.clone(),
        target: Uuid::nil(),
        pre_restore: Uuid::nil(),
        state: State::Swapping,
        roots: BTreeMap::from([(
            RootToken::new("home").unwrap(),
            crate::manifest::RootInfo {
                resolved: "<home>".into(),
            },
        )]),
        steps: vec![Step::MakeDir {
            root: RootToken::new("home").unwrap(),
            path: RelPath::new("Game").unwrap(),
        }],
    };
    vault.write_restore_journal(&game, op, &journal).unwrap();
    let recovered = vault.recover_restores(&fx.places).unwrap();
    assert!(matches!(
        recovered[0].outcome,
        Err(SavesError::BadJournal { .. })
    ));
    assert_eq!(vault.pending_restores().unwrap().len(), 1);

    // Found by mutation testing: a journal under another restore's name
    // (a copy made by hand or by a sync tool) is not trusted either.
    let copied = Journal {
        format: JOURNAL_FORMAT,
        op: Uuid::now_v7(),
        ..journal
    };
    vault.write_restore_journal(&game, op, &copied).unwrap();
    let recovered = vault.recover_restores(&fx.places).unwrap();
    assert!(matches!(
        recovered[0].outcome,
        Err(SavesError::BadJournal { .. })
    ));
    assert_eq!(vault.pending_restores().unwrap().len(), 1);
}

// ----- finding 4: store client folders -----------------------------------

/// Client folders are refused whichever placeholder a path comes through:
/// here `<home>`, for Xbox's `wgs` under `<winLocalAppData>` and for
/// Steam's `userdata`.
#[test]
fn finding_4_store_client_folders_are_refused_whatever_the_placeholder() {
    for (inside, shown) in [
        (
            "AppData/Local/Packages/Game_8wekyb3d8bbwe/SystemAppData/wgs/1.dat",
            "<home>/AppData/Local/Packages/Game_8wekyb3d8bbwe/SystemAppData/wgs/1.dat",
        ),
        (
            ".steam/steam/userdata/42/7/remote/save.dat",
            "<home>/.steam/steam/userdata/42/7/remote/save.dat",
        ),
    ] {
        let fx = Fixture::new();
        let mut places = fx.places.clone();
        places
            .set_folder(Anchor::WinLocalAppData, fx.path("AppData/Local"))
            .unwrap();
        fx.write(inside, b"then");
        let report = scan(
            &StdFs,
            &places,
            &[SaveRule::parse("<home>/**/*.dat").unwrap()],
            &ScanOptions::default(),
        );
        let target = fx.snapshot(&report, SnapshotKind::Manual);
        fx.write(inside, b"now");
        let report = scan(
            &StdFs,
            &places,
            &[SaveRule::parse("<home>/**/*.dat").unwrap()],
            &ScanOptions::default(),
        );
        assert_eq!(
            refusal(fx.vault().plan_restore(&target, &report, &places)),
            Refusal::StoreClientFolder(shown.into())
        );
    }
}

// ----- finding 8 -----------------------------------------------------------

/// A snapshot file whose path the current rules exclude is not put back:
/// the next scan could not see it, and undo could not take it away.
#[test]
fn finding_8_an_excluded_snapshot_file_is_not_restored_so_undo_can_take_it_back() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let scan_now = || fx.scan_with(&["<home>/Game"], &["**/deeper"]);
    let report = scan_now();
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    let summary = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(summary.not_restored, 1);
    let mut expected = as_map(THEN);
    expected.remove("Game/sub/deeper/c.sav");
    assert_eq!(fx.files(), expected);

    let report = scan_now();
    let pre_undo = fx.snapshot(&report, SnapshotKind::PreRestore);
    fx.vault()
        .restore(&pre, &pre_undo, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(NOW), "invariant 5");
}

/// An unchanged file is not touched, so it keeps the name it has, also
/// where that differs from the snapshot's in letter case (the spec and the
/// code agree on this now).
#[test]
fn finding_8_an_unchanged_file_keeps_its_own_name() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/save.sav", b"same")]);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    fx.set_files(&[("Game/SAVE.sav", b"same")]);
    if !fx.path("Game/save.sav").exists() {
        return; // letter case counts here: two different files
    }
    let (report, pre) = fx.pre_restore();
    let summary = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(summary.unchanged, 1);
    assert_eq!(fx.files(), as_map(&[("Game/SAVE.sav", b"same")]));
}

/// Found by mutation testing: a name that is "the same" by the computer's
/// rule (`case_key` joins `ſ` and `s`) but another file on disk (NTFS
/// keeps the two apart) is two files: one added, one removed, and undo
/// gives both back.
#[test]
fn a_file_with_a_name_the_rule_joins_but_the_disk_does_not_is_another_file() {
    let fx = Fixture::new();
    fx.set_files(&[("Game/save.sav", b"then")]);
    let target = fx.snapshot(&fx.scan(), SnapshotKind::Manual);
    fx.set_files(&[("Game/\u{17f}ave.sav", b"now")]);
    let (report, pre) = fx.pre_restore();
    let plan = fx
        .vault()
        .plan_restore(&target, &report, &fx.places)
        .unwrap();
    assert_eq!(names(&plan.add), ["Game/save.sav"]);
    assert_eq!(names(&plan.remove), ["Game/\u{17f}ave.sav"]);

    fx.vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(&[("Game/save.sav", b"then")]));
    let (report, pre_undo) = fx.pre_restore();
    fx.vault()
        .restore(&pre, &pre_undo, &report, &fx.places)
        .unwrap();
    assert_eq!(fx.files(), as_map(&[("Game/\u{17f}ave.sav", b"now")]));
}

#[test]
fn messages_never_show_absolute_paths() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    fx.write("Game/sub", b"x");
    let (report, pre) = fx.pre_restore();
    let err = fx
        .vault()
        .restore(&target, &pre, &report, &fx.places)
        .unwrap_err();
    let plan = fx
        .vault()
        .plan_restore(&target, &fx.scan_rule("<home>/Game/*.sav"), &fx.places);
    let shown = format!("{err} {err:?} {plan:?}");
    let home = fx.home.path().to_string_lossy().into_owned();
    assert!(!shown.contains(&home), "{shown}");
}

/// The daemon settles game by game, with each game's own placeholders:
/// `recover_restores_of` rolls back that game's journal and leaves other
/// games' journals alone.
#[test]
fn recovery_of_one_game_touches_only_its_journals() {
    let ready = crashed_in_the_swap();
    let fx = &ready.fx;
    let other = GameKey::new("steam-2").unwrap();
    let vault = fx.vault();
    assert!(
        vault
            .recover_restores_of(&other, &fx.places)
            .unwrap()
            .is_empty()
    );
    assert_eq!(vault.pending_restores().unwrap().len(), 1);
    let game = vault.pending_restores().unwrap()[0].game.clone();
    let recovered = vault.recover_restores_of(&game, &fx.places).unwrap();
    assert_eq!(recovered.len(), 1);
    assert!(matches!(recovered[0].outcome, Ok(Settled::RolledBack)));
    assert!(vault.pending_restores().unwrap().is_empty());
    assert_eq!(fx.files(), as_map(NOW));
}
