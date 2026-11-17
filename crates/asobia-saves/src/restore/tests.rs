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
use crate::fs::{DirItem, EntryMeta, SaveDirItem, StdFs};
use crate::manifest::{SkipReason, SnapshotKind, SnapshotManifest};
use crate::names::NameCase;
use crate::rules::SaveRule;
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
        let rules = [SaveRule::parse(rule).unwrap()];
        scan(&StdFs, &self.places, &rules, &ScanOptions::default())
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
        Self { fx, target, pre }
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

/// A file the scan did not see (excluded now) but the restore would
/// replace is not in the undo snapshot either: refused.
#[test]
fn a_file_outside_the_scan_is_never_replaced_without_a_backup() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let report = fx.scan_rule("<home>/Game/same.sav");
    let pre = fx.snapshot(&report, SnapshotKind::PreRestore);
    assert_eq!(
        refusal(fx.vault().restore(&target, &pre, &report, &fx.places)),
        Refusal::NotInPreRestore("<home>/Game/a.sav".into())
    );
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
    // A rule that does not walk into `sub`, so the scan is complete.
    let report = fx.scan_rule("<home>/Game/*.sav");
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
    // A rule that does not name the link, so the scan is complete.
    let report = fx.scan_rule("<home>/Game/x.sav");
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
    let cases = [
        ("root", "<root>", Refusal::ProtectedRoot("root".into())),
        (
            "winDir",
            "<winDir>",
            Refusal::ProtectedRoot("winDir".into()),
        ),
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
    writer
        .skip(
            &home,
            RelPath::new("Game/busy.sav").unwrap(),
            SkipReason::Busy,
        )
        .unwrap();
    writer
        .skip(
            &home,
            RelPath::new("Game/logs").unwrap(),
            SkipReason::Excluded,
        )
        .unwrap();
    let target = manifest_ref(&writer.finish().unwrap());

    fx.set_files(&[
        ("Game/a.sav", b"now"),
        ("Game/busy.sav", b"busy"),
        ("Game/logs/today.log", b"log"),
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
    let plan = vault.plan_restore(&target, &report, &places).unwrap();
    let alone: Vec<_> = plan
        .left_alone
        .iter()
        .map(|(f, why)| (f.path.as_str(), *why))
        .collect();
    assert_eq!(
        alone,
        [
            ("other.sav", LeftAlone::RootNotInSnapshot),
            ("Game/busy.sav", LeftAlone::SkippedInSnapshot),
            ("Game/logs/today.log", LeftAlone::SkippedInSnapshot),
        ]
    );
    assert!(plan.remove.is_empty());
    assert!(!plan.snapshot_complete);
}

// ----- the check after the swap, and recovery --------------------------------

/// The real file system, except that right after a restored file is moved
/// into place, the next read of it returns other bytes once. That is how
/// the test makes the check after the swap fail.
#[derive(Clone, Default)]
struct LyingFs {
    armed: Rc<Cell<bool>>,
}

impl Fs for LyingFs {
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
        let staged = from.to_string_lossy().contains("~asobia-restore-");
        StdFs.rename(from, to)?;
        if staged && to.ends_with("Game/a.sav") {
            self.armed.set(true);
        }
        Ok(())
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
        StdFs.metadata(path)
    }
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        StdFs.canonical(path)
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        StdFs.remove_dir(path)
    }
}

#[test]
fn a_result_that_does_not_match_is_rolled_back() {
    let fx = Fixture::new();
    let target = then_and_now(&fx);
    let (report, pre) = fx.pre_restore();
    let vault = Vault::open_with(LyingFs::default(), fx.vault_dir.path()).unwrap();
    let result = vault.restore(&target, &pre, &report, &fx.places);
    assert!(
        matches!(&result, Err(SavesError::RestoreMismatch(path)) if path == "<home>/Game/a.sav"),
        "{result:?}"
    );
    assert_eq!(fx.files(), as_map(NOW), "everything is put back");
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// The state of the journal the crashed restore left, if any.
pub(crate) fn journal_state(fx: &Fixture) -> Option<State> {
    let vault = fx.vault();
    let op = *vault.pending_restores().unwrap().first()?;
    let journal: Journal = vault.read_restore_journal(op).unwrap();
    Some(journal.state)
}

/// Crashes a restore in the middle of the swap and returns the fixture.
fn crashed_in_the_swap() -> Fixture {
    let template = Ready::new();
    for step in 0..10_000 {
        let ready = template.copy();
        ready.crashed_restore(step);
        if journal_state(&ready.fx) == Some(State::Swapping) && ready.fx.files() != as_map(NOW) {
            return ready.fx;
        }
    }
    panic!("never crashed in the middle of the swap");
}

#[test]
fn a_restore_waits_for_recovery_and_recovery_rolls_back() {
    let fx = crashed_in_the_swap();
    let vault = fx.vault();
    // Refused before the snapshots are even read.
    let any = ManifestRef {
        game: crate::names::GameKey::new("steam-1").unwrap(),
        file_name: "never-read.json".into(),
    };
    assert!(matches!(
        vault.restore(&any, &any, &fx.scan(), &fx.places),
        Err(SavesError::RestorePending)
    ));

    let recovered = vault.recover_restores(&fx.places).unwrap();
    assert_eq!(recovered.len(), 1);
    assert_eq!(recovered[0].settled, Settled::RolledBack);
    assert!(recovered[0].kept.is_empty());
    assert_eq!(fx.files(), as_map(NOW));
    assert!(fx.work_folders().is_empty());
    assert!(vault.pending_restores().unwrap().is_empty());
}

/// The placeholder points at another folder than during the restore: the
/// journal is not applied there.
#[test]
fn recovery_refuses_a_root_that_moved() {
    let fx = crashed_in_the_swap();
    let vault = fx.vault();
    let moved = tempfile::tempdir().unwrap();
    let mut places = fx.places.clone();
    places
        .set_folder(Anchor::Home, moved.path().to_path_buf())
        .unwrap();
    assert!(matches!(
        vault.recover_restores(&places),
        Err(SavesError::WorkFolderMissing { root, .. }) if root == "home"
    ));
    assert_eq!(fs::read_dir(moved.path()).unwrap().count(), 0);
    assert_eq!(
        vault.pending_restores().unwrap().len(),
        1,
        "the journal stays"
    );

    vault.recover_restores(&fx.places).unwrap();
    assert_eq!(fx.files(), as_map(NOW));
}

/// Something wrote into a place the rollback needs: the user's old file is
/// kept in the work folder and reported, never deleted.
#[test]
fn a_file_that_cannot_go_back_is_kept_and_reported() {
    let template = Ready::new();
    // Crash right after `extra.sav` went to `old/` (the first remove).
    let mut step = 0;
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
    // The untouched copy still restores normally.
    let fx = &template.fx;
    fx.vault()
        .restore(&template.target, &template.pre, &fx.scan(), &fx.places)
        .unwrap();
}

#[test]
fn an_unknown_journal_format_blocks_recovery() {
    let fx = Fixture::new();
    let vault = fx.vault();
    let op = Uuid::now_v7();
    let journal = Journal {
        format: JOURNAL_FORMAT + 1,
        op,
        game: crate::names::GameKey::new("steam-1").unwrap(),
        target: Uuid::nil(),
        pre_restore: Uuid::nil(),
        state: State::Swapping,
        roots: BTreeMap::new(),
        steps: vec![Step::MakeDir {
            root: RootToken::new("home").unwrap(),
            path: RelPath::new("Game").unwrap(),
        }],
    };
    vault.write_restore_journal(op, &journal).unwrap();
    assert!(matches!(
        vault.recover_restores(&fx.places),
        Err(SavesError::BadJournal { .. })
    ));
    assert_eq!(vault.pending_restores().unwrap(), vec![op]);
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
