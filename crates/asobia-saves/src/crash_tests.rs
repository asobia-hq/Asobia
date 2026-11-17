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
