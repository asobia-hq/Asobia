//! Crash tests for the vault (invariant 6).
//!
//! Each test runs a vault operation on a file system that "dies" after N
//! operations, for every N until the operation finishes on its own. After
//! every crash the vault is reopened with the real file system and must:
//!
//! - open without errors (leftover drafts are cleared);
//! - pass `verify` with no problems;
//! - still hold everything that was there before;
//! - hold the new snapshot in full if the operation said `Ok`.
//!
//! What this does not cover is said in `docs/spec/saves-invariants.md`.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use uuid::Uuid;

use crate::capture::ReadOptions;
use crate::error::SavesError;
use crate::fs::{Fs, StdFs};
use crate::names::NameCase;
use crate::names::RelPath;
use crate::placeholders::Placeholders;
use crate::rules::{Anchor, SaveRule};
use crate::scan::{ScanOptions, scan};
use crate::test_support::{CrashingFs, app_data, new_snapshot};
use crate::vault::Vault;
use crate::writer::NewSnapshot;

/// Safety stop, far above what the scenarios need.
const MAX_STEPS: usize = 10_000;

fn files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("Game/slot1.sav", b"slot one".to_vec()),
        ("Game/slot2.sav", vec![7u8; 200_000]),
        ("Game/copy.sav", b"slot one".to_vec()), // same content as slot1
        ("Game/empty.cfg", Vec::new()),
    ]
}

/// Writes one snapshot of [`files`] through `vault`.
fn take_snapshot<F: Fs>(vault: &Vault<F>) -> Result<Uuid, SavesError> {
    let mut writer = vault.begin_snapshot(new_snapshot())?;
    for (path, content) in files() {
        writer.add_file(&app_data(), RelPath::new(path)?, &mut &content[..], None)?;
    }
    Ok(writer.finish()?.id)
}

/// Checks the vault after a crash and returns the ids of its snapshots.
fn check_after_crash(dir: &Path, step: usize) -> Vec<Uuid> {
    let vault = Vault::open_with(StdFs, dir)
        .unwrap_or_else(|e| panic!("step {step}: vault does not open: {e}"));
    let report = vault.verify().unwrap();
    assert!(report.is_clean(), "step {step}: {report:?}");
    let drafts = std::fs::read_dir(dir.join("tmp")).unwrap().count();
    assert_eq!(drafts, 0, "step {step}: drafts left after open");
    vault
        .list_manifests()
        .unwrap()
        .iter()
        .map(|r| vault.read_manifest(r).unwrap().id)
        .collect()
}

#[test]
fn a_crash_while_creating_the_vault_never_leaves_a_broken_one() {
    for step in 0..MAX_STEPS {
        let dir = tempfile::tempdir().unwrap();
        let finished = Vault::open_or_create_with(CrashingFs::new(step), dir.path()).is_ok();
        // The crashed vault is dropped here, which releases its lock.
        if dir.path().join("VAULT").exists() {
            check_after_crash(dir.path(), step);
        }
        // Whatever the crash left, creating again must work.
        Vault::open_or_create(dir.path())
            .unwrap_or_else(|e| panic!("step {step}: cannot create after crash: {e}"));
        if finished {
            assert!(
                step > 10,
                "finished after only {step} steps; is the crashing fs wired in?"
            );
            return;
        }
    }
    panic!("create never finished within {MAX_STEPS} steps");
}

#[test]
fn a_crash_while_taking_a_snapshot_keeps_old_and_new_consistent() {
    for step in 0..MAX_STEPS {
        let dir = tempfile::tempdir().unwrap();
        // One finished snapshot already exists before the crash.
        let before = take_snapshot(&Vault::open_or_create(dir.path()).unwrap()).unwrap();

        let result = Vault::open_with(CrashingFs::new(step), dir.path())
            .and_then(|vault| take_snapshot(&vault));

        let ids = check_after_crash(dir.path(), step);
        assert!(
            ids.contains(&before),
            "step {step}: the older snapshot is gone"
        );
        assert!(ids.len() <= 2, "step {step}: unexpected snapshots {ids:?}");
        if let Ok(new_id) = result {
            assert!(
                ids.contains(&new_id),
                "step {step}: Ok but the snapshot is not there"
            );
            // Proof that the crash points were real: a snapshot of four
            // files takes dozens of file system operations.
            assert!(
                step > 30,
                "finished after only {step} steps; is the crashing fs wired in?"
            );
            eprintln!("snapshot crash test: {step} crash points checked");
            return;
        }
        // A failed run may still have left its manifest if the crash hit
        // after the final rename; then it must be whole, which verify
        // already checked above.
    }
    panic!("the snapshot never finished within {MAX_STEPS} steps");
}

#[test]
fn a_crash_while_exporting_never_touches_the_vault() {
    let dir = tempfile::tempdir().unwrap();
    let (manifest_ref, id) = {
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let id = take_snapshot(&vault).unwrap();
        (vault.list_manifests().unwrap().remove(0), id)
    };
    for step in 0..MAX_STEPS {
        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("export");
        let result = Vault::open_with(CrashingFs::new(step), dir.path())
            .and_then(|vault| vault.export_snapshot(&manifest_ref, &target));
        assert_eq!(check_after_crash(dir.path(), step), vec![id], "step {step}");
        if result.is_ok() {
            assert!(!target.join(crate::export::IN_PROGRESS_FILE).exists());
            return;
        }
        // An unfinished export says so.
        if target.exists() && std::fs::read_dir(&target).unwrap().count() > 0 {
            assert!(
                target.join(crate::export::IN_PROGRESS_FILE).exists(),
                "step {step}: an unfinished export does not say so"
            );
        }
    }
    panic!("export never finished within {MAX_STEPS} steps");
}

#[test]
fn a_crash_while_snapshotting_a_scan_keeps_old_and_new_consistent() {
    // The game folder, scanned once with the real file system.
    let game = tempfile::tempdir().unwrap();
    for (path, content) in files() {
        let path = game.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }
    let mut places = Placeholders::new(NameCase::Insensitive);
    places
        .set_folder(Anchor::Home, game.path().to_path_buf())
        .unwrap();
    let rules = [SaveRule::parse("<home>/Game").unwrap()];
    let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
    assert_eq!(report.files.len(), files().len());
    let once = ReadOptions {
        attempts: 1,
        pause: Duration::ZERO,
    };

    for step in 0..MAX_STEPS {
        let dir = tempfile::tempdir().unwrap();
        let before = take_snapshot(&Vault::open_or_create(dir.path()).unwrap()).unwrap();

        // The crashing file system serves the game files too, so a crash
        // can also hit while a game file is being read.
        let result = Vault::open_with(CrashingFs::new(step), dir.path()).and_then(|vault| {
            let info = NewSnapshot {
                roots: BTreeMap::new(),
                ..new_snapshot()
            };
            vault.capture_scan(info, &report, &once)
        });

        let ids = check_after_crash(dir.path(), step);
        assert!(
            ids.contains(&before),
            "step {step}: the older snapshot is gone"
        );
        assert!(ids.len() <= 2, "step {step}: unexpected snapshots {ids:?}");
        if let Ok(manifest) = result {
            // After a crash nothing works any more, so a snapshot that
            // finished saw no crash, and must be whole.
            assert!(manifest.complete, "step {step}: Ok but incomplete");
            assert!(ids.contains(&manifest.id), "step {step}: Ok but not there");
            assert!(
                step > 30,
                "finished after only {step} steps; is the crashing fs wired in?"
            );
            eprintln!("scan snapshot crash test: {step} crash points checked");
            return;
        }
    }
    panic!("the snapshot never finished within {MAX_STEPS} steps");
}

// ----- retention and garbage collection (invariants 7 and 8) -----------------
//
// Same idea, one more step: after each crash the vault must not only open
// and verify, it must also finish the job when the operation is run again
// with the real file system, and end exactly where one uninterrupted run
// ends. Every step starts from a copy of one prepared vault.

mod shrinking {
    use std::collections::BTreeSet;
    use std::path::Path;

    use crate::manifest::SnapshotKind;
    use crate::object_id::ObjectId;
    use crate::retention::RetentionPolicy;
    use crate::test_support::{CrashingFs, at, copy_tree, files_under, snapshot_at};
    use crate::vault::Vault;

    use super::{MAX_STEPS, check_after_crash};

    /// The device the test snapshots come from (see `new_snapshot`).
    const DEVICE: uuid::Uuid = uuid::Uuid::from_u128(0xd1a9);
    /// The prepared vault's first GC makes a batch at T0, its second run
    /// at T1 dates the batch as first seen, and at LATER it is due.
    const T0: &str = "2026-11-01T12:00:00Z";
    const T1: &str = "2026-11-02T12:00:00Z";
    const LATER: &str = "2026-11-09T12:00:00Z";

    /// Objects in `objects/` and in the quarantine, by id.
    fn objects(dir: &Path) -> (BTreeSet<ObjectId>, BTreeSet<ObjectId>) {
        let vault = Vault::open(dir).unwrap();
        let stored = vault
            .objects_in(Path::new(""))
            .unwrap()
            .into_iter()
            .collect();
        let mut trashed = BTreeSet::new();
        for batch in std::fs::read_dir(dir.join("trash")).into_iter().flatten() {
            let batch = Path::new("trash").join(batch.unwrap().file_name());
            trashed.extend(vault.objects_in(&batch).unwrap());
        }
        (stored, trashed)
    }

    /// The one quarantine batch of a prepared vault.
    fn only_batch(template: &Path) -> std::ffi::OsString {
        let mut batches: Vec<_> = std::fs::read_dir(template.join("trash"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(batches.len(), 1);
        batches.remove(0)
    }

    /// Whether a GC run did all its work: deleting from an expired batch
    /// is best effort (a file that cannot be deleted now stays for the
    /// next run), so `Ok` alone does not say the batch is gone.
    fn gc_finished(
        vault: &mut Vault<CrashingFs>,
        deleted: usize,
        batch: &std::ffi::OsString,
    ) -> bool {
        let done = vault
            .collect_garbage(at(LATER), DEVICE)
            .is_ok_and(|report| report.deleted_from_trash == deleted);
        done && !vault.dir().join("trash").join(batch).exists()
    }

    /// Runs `operation` on a copy of `template` with the file system dying
    /// after every possible step, and hands each crashed vault to `check`.
    /// `operation` says whether it did all its work. Returns how many crash
    /// points there were.
    fn crash_everywhere(
        template: &Path,
        operation: impl Fn(&mut Vault<CrashingFs>) -> bool,
        check: impl Fn(&Path, usize),
    ) -> usize {
        for step in 0..MAX_STEPS {
            let dir = tempfile::tempdir().unwrap();
            copy_tree(template, dir.path());
            let finished = Vault::open_with(CrashingFs::new(step), dir.path())
                .is_ok_and(|mut vault| operation(&mut vault));
            check(dir.path(), step);
            if finished {
                return step;
            }
        }
        panic!("the operation never finished within {MAX_STEPS} steps");
    }

    /// Garbage collection that sweeps, and empties an expired batch which
    /// also holds a copy of an object a later snapshot stored again.
    #[test]
    fn a_crash_during_gc_never_loses_an_object_in_use() {
        let template = tempfile::tempdir().unwrap();
        let (kept, swept, expired) = {
            let mut vault = Vault::open_or_create(template.path()).unwrap();
            snapshot_at(
                &vault,
                T0,
                SnapshotKind::PreLaunch,
                &[("a", b"in use a"), ("b", b"in use b")],
            );
            let again = vault.put_object(&mut &b"stored again"[..]).unwrap().id;
            let gone = vault.put_object(&mut &b"gone for good"[..]).unwrap().id;
            vault.collect_garbage(at(T0), DEVICE).unwrap(); // both into the quarantine
            vault.collect_garbage(at(T1), DEVICE).unwrap(); // first seen
            snapshot_at(
                &vault,
                "2026-11-02T00:00:00Z",
                SnapshotKind::PostExit,
                &[("c", b"stored again")],
            );
            let late1 = vault.put_object(&mut &b"unused later 1"[..]).unwrap().id;
            let late2 = vault.put_object(&mut &b"unused later 2"[..]).unwrap().id;
            let kept =
                BTreeSet::from([ObjectId::of(b"in use a"), ObjectId::of(b"in use b"), again]);
            (kept, BTreeSet::from([late1, late2]), gone)
        };
        let manifests = files_under(&template.path().join("snapshots"));
        let expired_batch = only_batch(template.path());

        let steps = crash_everywhere(
            template.path(),
            |vault| gc_finished(vault, 2, &expired_batch),
            |dir, step| {
                check_after_crash(dir, step);
                assert_eq!(
                    files_under(&dir.join("snapshots")),
                    manifests,
                    "step {step}"
                );
                // Run it again with the real file system: it must finish
                // and end where one clean run ends.
                Vault::open(dir)
                    .unwrap()
                    .collect_garbage(at(LATER), DEVICE)
                    .unwrap_or_else(|e| panic!("step {step}: GC after the crash: {e}"));
                let (stored, trashed) = objects(dir);
                assert_eq!(stored, kept, "step {step}");
                assert_eq!(trashed, swept, "step {step}");
                assert!(!trashed.contains(&expired), "step {step}");
                check_after_crash(dir, step);
            },
        );
        assert!(steps > 20, "finished after only {steps} steps");
        eprintln!("gc crash test: {steps} crash points checked");
    }

    /// Garbage collection that has to bring objects back from an expired
    /// batch, because their manifest was put back by hand.
    #[test]
    fn a_crash_while_rescuing_never_loses_the_rescued_objects() {
        let template = tempfile::tempdir().unwrap();
        let needed = BTreeSet::from([ObjectId::of(b"rescue a"), ObjectId::of(b"rescue b")]);
        {
            let mut vault = Vault::open_or_create(template.path()).unwrap();
            let snapshot = snapshot_at(
                &vault,
                T0,
                SnapshotKind::PreLaunch,
                &[("a", b"rescue a"), ("b", b"rescue b")],
            );
            vault.put_object(&mut &b"really unused"[..]).unwrap();
            let manifest = template.path().join(snapshot.vault_path());
            let aside = template.path().join("aside.json");
            std::fs::rename(&manifest, &aside).unwrap();
            vault.collect_garbage(at(T0), DEVICE).unwrap();
            vault.collect_garbage(at(T1), DEVICE).unwrap(); // first seen
            std::fs::rename(&aside, &manifest).unwrap();
        }
        let expired_batch = only_batch(template.path());

        let steps = crash_everywhere(
            template.path(),
            |vault| gc_finished(vault, 1, &expired_batch),
            |dir, step| {
                // Not clean yet (the objects may still be in the
                // quarantine), but every needed object is somewhere.
                let (stored, trashed) = objects(dir);
                for id in &needed {
                    assert!(
                        stored.contains(id) || trashed.contains(id),
                        "step {step}: {id} is gone"
                    );
                }
                Vault::open(dir)
                    .unwrap()
                    .collect_garbage(at(LATER), DEVICE)
                    .unwrap_or_else(|e| panic!("step {step}: GC after the crash: {e}"));
                let (stored, trashed) = objects(dir);
                assert_eq!(stored, needed, "step {step}");
                assert!(trashed.is_empty(), "step {step}: {trashed:?}");
                check_after_crash(dir, step);
            },
        );
        assert!(steps > 10, "finished after only {steps} steps");
        eprintln!("gc rescue crash test: {steps} crash points checked");
    }

    /// Retention that drops eight of twelve snapshots, one of the kept ones
    /// pinned.
    #[test]
    fn a_crash_during_retention_never_drops_a_kept_snapshot() {
        let template = tempfile::tempdir().unwrap();
        let policy = RetentionPolicy {
            keep_last: 3,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };
        let now = at("2026-11-20T00:00:00Z");
        let (all, kept) = {
            let vault = Vault::open_or_create(template.path()).unwrap();
            let mut all = Vec::new();
            for day in 1..=12 {
                let time = format!("2026-11-{day:02}T08:00:00Z");
                let content = format!("day {day}");
                all.push(snapshot_at(
                    &vault,
                    &time,
                    SnapshotKind::PreLaunch,
                    &[("shared", b"same every day"), ("slot", content.as_bytes())],
                ));
            }
            vault.pin(&all[0], now).unwrap();
            let plan = vault.plan_retention(&policy, now).unwrap();
            let kept: Vec<_> = plan.keep.into_iter().map(|(r, _)| r).collect();
            assert_eq!(kept.len(), 4);
            assert_eq!(plan.drop.len(), 8);
            (all, kept)
        };

        let names = |refs: &[crate::vault::ManifestRef]| -> BTreeSet<String> {
            refs.iter().map(|r| r.file_name.clone()).collect()
        };
        let trashed_names = |dir: &Path| -> BTreeSet<String> {
            files_under(&dir.join("trash"))
                .into_iter()
                .filter(|p| p.contains("/snapshots/"))
                .map(|p| p.rsplit('/').next().unwrap().to_string())
                .collect()
        };

        let steps = crash_everywhere(
            template.path(),
            // A crash while reading makes retention skip the game (it
            // cannot read a manifest) and still return `Ok`; that run did
            // not do its work.
            |vault| {
                vault
                    .apply_retention(&policy, now)
                    .is_ok_and(|plan| plan.skipped_games.is_empty())
            },
            |dir, step| {
                check_after_crash(dir, step);
                let present = names(&Vault::open(dir).unwrap().list_manifests().unwrap());
                assert!(
                    names(&kept).is_subset(&present),
                    "step {step}: a kept one moved"
                );
                // Nothing is lost: every snapshot is in place or quarantined.
                let mut everywhere = present.clone();
                everywhere.extend(trashed_names(dir));
                assert_eq!(everywhere, names(&all), "step {step}");

                Vault::open(dir)
                    .unwrap()
                    .apply_retention(&policy, now)
                    .unwrap_or_else(|e| panic!("step {step}: retention after the crash: {e}"));
                let present = names(&Vault::open(dir).unwrap().list_manifests().unwrap());
                assert_eq!(present, names(&kept), "step {step}");
                check_after_crash(dir, step);
            },
        );
        assert!(steps > 20, "finished after only {steps} steps");
        eprintln!("retention crash test: {steps} crash points checked");
    }
}

// ----- restore (restore/) ------------------------------------------------
//
// The same idea for restore, where the stakes are the user's live save
// files: after a crash at any point and a recovery with the real file
// system, the game folder holds exactly the state before the restore or
// exactly the snapshot (invariant 6), and no work file is left. The crash
// can also fall between the two halves of a move (hard link, then unlink).

use crate::restore::tests::{Fixture, NOW, Ready, THEN, as_map, first_step_with, progress};

/// Recovers with the real file system, as at the next start, and checks
/// what a crash may leave. Returns the files of the game folder.
fn recover_and_check(fx: &Fixture, step: usize) -> std::collections::BTreeMap<String, Vec<u8>> {
    let vault = Vault::open(fx.vault_dir.path())
        .unwrap_or_else(|e| panic!("step {step}: vault does not open: {e}"));
    for recovered in vault.recover_restores(&fx.places).unwrap() {
        if let Err(e) = &recovered.outcome {
            panic!("step {step}: recovery failed: {e}");
        }
        assert!(recovered.kept.is_empty(), "step {step}: {recovered:?}");
    }
    assert!(vault.pending_restores().unwrap().is_empty(), "step {step}");
    assert!(vault.verify().unwrap().is_clean(), "step {step}");
    assert!(
        fx.work_folders().is_empty(),
        "step {step}: work folder left"
    );
    let files = fx.files();
    assert!(
        files == as_map(NOW) || files == as_map(THEN),
        "step {step}: half restored: {:?}",
        files.keys().collect::<Vec<_>>()
    );
    files
}

#[test]
fn a_crash_while_restoring_leaves_the_old_or_the_new_state() {
    let template = Ready::new();
    for step in 0..MAX_STEPS {
        let ready = template.copy();
        let finished = ready.crashed_restore(step);
        // Past the commit a crash leaves the clean-up undone while the
        // restore still says Ok; only a restore that left no journal ran
        // to its very end.
        let to_the_end = finished && ready.fx.vault().pending_restores().unwrap().is_empty();
        let files = recover_and_check(&ready.fx, step);
        if finished {
            assert_eq!(files, as_map(THEN), "step {step}: Ok but not restored");
        }
        if to_the_end {
            assert!(
                step > 50,
                "finished after only {step} steps; is the crashing fs wired in?"
            );
            eprintln!("restore crash test: {step} crash points checked");
            return;
        }
    }
    panic!("the restore never finished within {MAX_STEPS} steps");
}

/// A crash in the middle of the swap, then a crash at every point of the
/// recovery itself: the next recovery still rolls everything back.
#[test]
fn a_crash_while_recovering_still_rolls_back() {
    let template = Ready::new();
    // The crash points in the middle of the swap form one range.
    let first = first_step_with(&template, 2);
    let after = first_step_with(&template, 3);
    assert!(after - first > 3, "too few swap points: {first}..{after}");
    // The middle of the swap and its very end: every point of the
    // recovery itself is what this test is about.
    for restore_step in [(first + after) / 2, after - 1] {
        assert_eq!(progress(&template, restore_step), 2);
        for recover_step in 0..MAX_STEPS {
            let ready = template.copy();
            let fx = &ready.fx;
            ready.crashed_restore(restore_step);
            let recovered = Vault::open_with(CrashingFs::new(recover_step), fx.vault_dir.path())
                .and_then(|vault| vault.recover_restores(&fx.places));
            let settled = recovered.is_ok_and(|all| all.iter().all(|r| r.outcome.is_ok()));
            let files = recover_and_check(fx, recover_step);
            assert_eq!(
                files,
                as_map(NOW),
                "restore step {restore_step}, recovery step {recover_step}: not rolled back"
            );
            if settled {
                break;
            }
        }
    }
}
