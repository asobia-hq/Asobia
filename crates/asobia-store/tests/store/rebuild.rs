//! Rebuilding the snapshot index from the vault (invariants 1, 2 and 7 of
//! `docs/spec/store.md`): a rebuilt index equals the one the normal path
//! wrote, and a sync repairs any drift.

use asobia_saves::{GameKey, ManifestRef, SnapshotKind, SnapshotManifest};
use asobia_store::{
    Game, IndexProblem, ProblemKind, SnapshotRow, StoreError, SyncReport, VaultIndex,
};

use crate::support::*;

/// A game as the vault can give it back: key, title, external ids.
type VaultGame = (GameKey, String, Vec<(String, String)>);

/// What a rebuild must reproduce: every snapshot row, and each game's
/// key, title and external ids.
fn index_of(s: &TempStore) -> (Vec<SnapshotRow>, Vec<VaultGame>) {
    let rows = s.read(|r| r.all_snapshots());
    let games = s
        .read(|r| r.games())
        .into_iter()
        .map(|g: Game| (g.key, g.title, g.ext.into_iter().collect()))
        .collect();
    (rows, games)
}

/// Two games with three snapshots each, one incomplete, one pinned, all
/// indexed by the normal path (manifest first, then the row).
fn vault_with_history(s: &TempStore) -> (TempVault, Vec<SnapshotManifest>) {
    let v = TempVault::new();
    // The daemon syncs at start; this ties the index to the vault.
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    let mut manifests = Vec::new();
    for (k, title) in [("steam-1245620", "ELDEN RING"), ("local-mygame", "My Game")] {
        let game = game_info(k, title);
        let times = [
            "2026-11-16T10:00:00.5Z",
            "2026-11-16T12:00:00.000000001Z",
            "2026-11-17T09:30:00Z",
        ];
        let kinds = [
            SnapshotKind::Baseline,
            SnapshotKind::PreLaunch,
            SnapshotKind::PostExit,
        ];
        for (i, (time, kind)) in times.iter().zip(kinds).enumerate() {
            let content = format!("{k} save {i}");
            let busy: &[&str] = if i == 1 { &["locked.sav"] } else { &[] };
            let manifest = v.snapshot(
                &game,
                at(time),
                kind,
                &[("save.sav", content.as_bytes())],
                busy,
            );
            v.record(s, &manifest);
            manifests.push(manifest);
        }
    }
    let pinned = manifests[0].clone();
    let manifest_ref = SnapshotRow::from_manifest(&pinned, true).manifest_ref();
    v.vault.pin(&manifest_ref, now()).unwrap();
    s.write(move |w| w.set_snapshot_pinned(pinned.id, true));
    (v, manifests)
}

#[test]
fn a_rebuilt_index_equals_the_one_the_normal_path_wrote() {
    let original = TempStore::new();
    let (v, manifests) = vault_with_history(&original);
    let expected = index_of(&original);
    assert_eq!(expected.0.len(), manifests.len());

    // The database is lost; a new one is rebuilt from the vault alone.
    let rebuilt = TempStore::new();
    let (report, index) = rebuilt.store.sync_with_vault(&v.vault, now()).unwrap();
    assert!(index.unreadable.is_empty());
    assert_eq!(
        report,
        SyncReport {
            vault_changed: true,
            games_added: 2,
            added: 6,
            ..SyncReport::default()
        }
    );
    assert_eq!(index_of(&rebuilt), expected);
    assert_eq!(rebuilt.read(|r| r.indexed_vault()), Some(v.vault.id()));
    assert!(rebuilt.store.check().unwrap().is_ok());

    // A sync of an index that already matches changes nothing.
    let (again, _) = original.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(again, SyncReport::default());
}

#[test]
fn a_sync_repairs_a_drifted_index_and_keeps_what_only_the_database_knows() {
    let s = TempStore::new();
    let (v, manifests) = vault_with_history(&s);
    let expected = index_of(&s);

    // Drift: a row lost (crash between manifest and row), a row whose
    // manifest is gone, a pin the index missed, and a verified time.
    let lost = manifests[1].id;
    s.write(move |w| w.forget_snapshot(lost));
    let mut stray = manifests[2].clone();
    stray.id = uuid::Uuid::now_v7();
    v.record(&s, &stray);
    let pinned = manifests[0].id;
    s.write(move |w| w.set_snapshot_pinned(pinned, false));
    let verified = manifests[3].id;
    s.write(move |w| w.set_snapshot_verified(verified, now()));

    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!((report.added, report.updated, report.removed), (1, 1, 1));
    assert!(!report.vault_changed);

    let (rows, games) = index_of(&s);
    assert_eq!(games, expected.1);
    // Equal to the vault, and the verified time survived.
    let without_verified: Vec<SnapshotRow> = rows
        .iter()
        .cloned()
        .map(|r| SnapshotRow {
            verified_at: None,
            ..r
        })
        .collect();
    assert_eq!(without_verified, expected.0);
    let row = rows.iter().find(|r| r.id == verified).unwrap();
    assert_eq!(row.verified_at, Some(now()));
}

#[test]
fn a_user_title_survives_a_sync() {
    let s = TempStore::new();
    let (v, _) = vault_with_history(&s);
    let mut game = s.read(|r| r.game(&key("local-mygame"))).unwrap();
    game.title = "Renamed By Me".into();
    game.title_by_user = true;
    s.write(move |w| w.put_game(&game));
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    let game = s.read(|r| r.game(&key("local-mygame"))).unwrap();
    assert_eq!(game.title, "Renamed By Me");
}

#[test]
fn an_unreadable_manifest_is_reported_and_left_in_the_vault() {
    let s = TempStore::new();
    let (v, manifests) = vault_with_history(&s);
    let folder = v.dir.path().join("vault/snapshots/local-mygame");
    let broken = folder.join("broken.json");
    std::fs::write(&broken, b"{ not json").unwrap();

    let (report, index) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    let broken_ref = ManifestRef {
        game: key("local-mygame"),
        file_name: "broken.json".into(),
    };
    assert_eq!(index.unreadable, std::slice::from_ref(&broken_ref));
    assert_eq!(
        index.problems,
        [IndexProblem {
            manifest: broken_ref,
            kind: ProblemKind::Unreadable
        }]
    );
    assert_eq!(report, SyncReport::default());
    assert_eq!(s.read(|r| r.all_snapshots()).len(), manifests.len());
    assert!(broken.exists());
}

#[test]
fn rows_of_another_vault_are_replaced() {
    let s = TempStore::new();
    let (_first, _) = vault_with_history(&s);
    let second = TempVault::new();
    let manifest = second.snapshot(
        &game_info("steam-7", "Seven"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"a")],
        &[],
    );
    let (report, _) = s.store.sync_with_vault(&second.vault, now()).unwrap();
    assert!(report.vault_changed);
    assert_eq!(report.added, 1);
    let rows = s.read(|r| r.all_snapshots());
    assert_eq!(rows, [SnapshotRow::from_manifest(&manifest, false)]);
    assert_eq!(s.read(|r| r.indexed_vault()), Some(second.vault.id()));
}

#[test]
fn reading_the_vault_takes_titles_from_the_newest_manifest() {
    let v = TempVault::new();
    let mut game = game_info("steam-1", "Old Title");
    v.snapshot(
        &game,
        at("2026-01-01T00:00:00Z"),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    game.title = "New Title".into();
    v.snapshot(
        &game,
        at("2026-02-01T00:00:00Z"),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );
    let index = VaultIndex::read(&v.vault).unwrap();
    assert_eq!(index.games.len(), 1);
    assert_eq!(index.games[0].title, "New Title");
    assert_eq!(index.snapshots.len(), 2);
}

// ----- one manifest never blocks the rest -------------------------------------

#[test]
fn a_manifest_without_a_title_is_indexed_under_its_key() {
    let v = TempVault::new();
    v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    v.snapshot(
        &game_info("local-x", ""),
        now(),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );
    v.snapshot(
        &game_info("local-y", "   "),
        now(),
        SnapshotKind::Manual,
        &[("a", b"3")],
        &[],
    );
    let s = TempStore::new();
    let (report, index) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert!(index.problems.is_empty() && report.problems.is_empty());
    assert_eq!(report.added, 3);
    assert_eq!(
        s.read(|r| r.game(&key("local-x"))).unwrap().title,
        "local-x"
    );
    assert_eq!(
        s.read(|r| r.game(&key("local-y"))).unwrap().title,
        "local-y"
    );
}

#[test]
fn a_manifest_from_after_2262_is_reported_and_the_rest_is_indexed() {
    let v = TempVault::new();
    v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let future = v.snapshot(
        &game_info("steam-2", "Future"),
        at("2300-01-01T00:00:00Z"),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );
    let s = TempStore::new();
    let (report, index) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(
        index.problems,
        [IndexProblem {
            manifest: SnapshotRow::from_manifest(&future, false).manifest_ref(),
            kind: ProblemKind::TimeOutOfRange,
        }]
    );
    // No game card for a game whose only snapshot cannot be indexed.
    assert!(!s.read(|r| r.has_game(&key("steam-2"))));
}

// ----- a sync never undoes a snapshot recorded while it read -------------------

#[test]
fn a_snapshot_recorded_while_the_vault_was_read_survives_the_sync() {
    let v = TempVault::new();
    let game = game_info("steam-1", "Good");
    v.snapshot(&game, now(), SnapshotKind::Manual, &[("a", b"1")], &[]);
    let s = TempStore::new();
    s.store.sync_with_vault(&v.vault, now()).unwrap();

    // A sync starts: where the index is, then the vault...
    let since = s.read(|r| r.snapshot_generation());
    let stale = VaultIndex::read(&v.vault).unwrap();
    // ...meanwhile a snapshot is taken and indexed, and an older one is
    // pinned...
    let fresh = v.snapshot(
        &game,
        at("2026-11-18T12:05:00Z"),
        SnapshotKind::PreLaunch,
        &[("a", b"2")],
        &[],
    );
    v.record(&s, &fresh);
    let first = stale.snapshots[0].id;
    v.vault
        .pin(&stale.snapshots[0].manifest_ref(), now())
        .unwrap();
    s.write(move |w| w.set_snapshot_pinned(first, true));
    // ...and the sync writes what it read.
    let report = s.write(move |w| w.sync_snapshot_index(&stale, since, now()));
    assert_eq!(report.removed, 0);
    assert_eq!(report.kept_newer, 2);
    let fresh_id = fresh.id;
    assert!(s.read(move |r| r.snapshot(fresh_id)).is_some());
    assert!(s.read(move |r| r.snapshot(first)).unwrap().pinned);

    // The next sync sees both in the vault and changes nothing.
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report, SyncReport::default());
}

#[test]
fn a_snapshot_dropped_while_the_vault_was_read_is_not_added_back() {
    let v = TempVault::new();
    let game = game_info("steam-1", "Good");
    let dropped = v.snapshot(&game, now(), SnapshotKind::Manual, &[("a", b"1")], &[]);
    v.snapshot(
        &game,
        at("2026-11-18T13:00:00Z"),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );
    let s = TempStore::new();
    s.store.sync_with_vault(&v.vault, now()).unwrap();

    // A sync reads the vault...
    let since = s.read(|r| r.snapshot_generation());
    let stale = VaultIndex::read(&v.vault).unwrap();
    // ...retention drops a snapshot meanwhile...
    let manifest = v.dir.path().join("vault").join(
        SnapshotRow::from_manifest(&dropped, false)
            .manifest_ref()
            .vault_path(),
    );
    std::fs::remove_file(manifest).unwrap();
    let id = dropped.id;
    s.write(move |w| w.forget_snapshot(id));
    assert_eq!(s.read(|r| r.tombstone_count()), 1);
    // ...and the stale sync must not bring it back.
    let report = s.write(move |w| w.sync_snapshot_index(&stale, since, now()));
    assert_eq!((report.added, report.kept_forgotten), (0, 1));
    assert!(s.read(move |r| r.snapshot(id)).is_none());

    // A later sync, with no older sync running, prunes the tombstone.
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report, SyncReport::default());
    assert_eq!(s.read(|r| r.tombstone_count()), 0);
}

#[test]
fn a_manifest_moved_back_from_the_quarantine_is_indexed_again() {
    // A tombstone only stops syncs that read before the forgetting.
    let v = TempVault::new();
    let m = v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let s = TempStore::new();
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    let id = m.id;
    s.write(move |w| w.forget_snapshot(id));
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report.added, 1);
    assert!(s.read(move |r| r.snapshot(id)).is_some());
    assert_eq!(s.read(|r| r.tombstone_count()), 0);
}

#[test]
fn a_generation_of_another_database_is_refused() {
    let v = TempVault::new();
    v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let a = TempStore::new();
    let b = TempStore::new();
    let from_a = a.read(|r| r.snapshot_generation());
    let index = VaultIndex::read(&v.vault).unwrap();
    let err = b
        .store
        .write(move |w| w.sync_snapshot_index(&index, from_a, now()))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::OtherDatabase), "{err}");
    assert_eq!(err.code(), 1121);
    let err = b
        .store
        .write(move |w| w.prune_tombstones(from_a))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::OtherDatabase), "{err}");
    // Its own generation works, and is the same after reopening the file.
    let own = b.read(|r| r.snapshot_generation());
    let path = b.db_path();
    b.store.clone().close().unwrap();
    let reopened = asobia_store::Store::open(&path).unwrap();
    assert_eq!(reopened.read(|r| r.snapshot_generation()).unwrap(), own);
}

#[test]
fn a_game_with_an_empty_namespace_is_reported_with_its_own_key() {
    let v = TempVault::new();
    let mut odd = game_info("steam-2", "Odd");
    odd.ext.insert(String::new(), "x".into());
    let manifest = v.snapshot(&odd, now(), SnapshotKind::Manual, &[("a", b"2")], &[]);
    v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let s = TempStore::new();
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(
        report.problems,
        [IndexProblem {
            manifest: SnapshotRow::from_manifest(&manifest, false).manifest_ref(),
            kind: ProblemKind::GameNotStored {
                error: "store.bad_external_id"
            },
        }]
    );
    // Writing such a game directly gives the same typed error.
    let game = Game::from_vault(&odd, now());
    let err = s.store.write(move |w| w.put_game(&game)).err().unwrap();
    assert!(matches!(err, StoreError::BadExternalId), "{err}");
}

// ----- a manifest that is there but unreadable is not a deletion ---------------

#[test]
fn an_unreadable_manifest_keeps_its_row_and_only_a_missing_one_loses_it() {
    let v = TempVault::new();
    let game = game_info("steam-1", "Good");
    let m = v.snapshot(&game, now(), SnapshotKind::Manual, &[("a", b"1")], &[]);
    let s = TempStore::new();
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    let id = m.id;
    s.write(move |w| w.set_snapshot_verified(id, now()));

    // Damaged for a while (a sync tool writing it, a disk error). A file
    // another program holds open fails the same way.
    let path = v.dir.path().join("vault").join(
        SnapshotRow::from_manifest(&m, false)
            .manifest_ref()
            .vault_path(),
    );
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"{ half written").unwrap();
    let later = at("2026-11-18T14:00:00Z");
    let (report, index) = s.store.sync_with_vault(&v.vault, later).unwrap();
    assert_eq!((report.removed, report.kept_unreadable), (0, 1));
    assert_eq!(index.unreadable.len(), 1);
    let row = s.read(move |r| r.snapshot(id)).unwrap();
    assert_eq!(row.verified_at, Some(now()));
    assert_eq!(row.unreadable_at, Some(later));

    // Readable again: the mark goes, the verified time stays.
    std::fs::write(&path, good).unwrap();
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    let row = s.read(move |r| r.snapshot(id)).unwrap();
    assert_eq!((row.verified_at, row.unreadable_at), (Some(now()), None));

    // Really gone: the row goes.
    std::fs::remove_file(&path).unwrap();
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(report.removed, 1);
    assert!(s.read(move |r| r.snapshot(id)).is_none());
}

#[test]
fn a_game_whose_pins_cannot_be_read_keeps_its_rows_and_others_sync() {
    let v = TempVault::new();
    let one = v.snapshot(
        &game_info("steam-1", "One"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let s = TempStore::new();
    s.store.sync_with_vault(&v.vault, now()).unwrap();
    // pins/steam-1 is a file where a folder should be.
    let pins = v.dir.path().join("vault/pins");
    std::fs::create_dir_all(&pins).unwrap();
    std::fs::write(pins.join("steam-1"), b"not a folder").unwrap();
    let two = v.snapshot(
        &game_info("steam-2", "Two"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );

    let (report, index) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!(
        (report.added, report.removed, report.kept_unreadable),
        (1, 0, 1)
    );
    assert_eq!(index.problems.len(), 1);
    assert_eq!(index.problems[0].kind, ProblemKind::PinsUnreadable);
    let (one, two) = (one.id, two.id);
    assert!(s.read(move |r| r.snapshot(one)).is_some());
    assert!(s.read(move |r| r.snapshot(two)).is_some());
}

// ----- two manifests with one id -----------------------------------------------

#[test]
fn two_manifests_with_one_id_index_the_older_and_stay_still() {
    let v = TempVault::new();
    let m = v.snapshot(
        &game_info("steam-1", "Good"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    // A copy with the same id but another time, as a sync tool or a hand
    // edit could leave.
    let vault_dir = v.dir.path().join("vault");
    let original = vault_dir.join(
        SnapshotRow::from_manifest(&m, false)
            .manifest_ref()
            .vault_path(),
    );
    let mut json: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&original).unwrap()).unwrap();
    json["created_at"] = serde_json::Value::String("2026-11-18T13:00:00Z".into());
    let mut copy = m.clone();
    copy.created_at = at("2026-11-18T13:00:00Z");
    let copy_ref = SnapshotRow::from_manifest(&copy, false).manifest_ref();
    std::fs::write(
        vault_dir.join(copy_ref.vault_path()),
        serde_json::to_vec(&json).unwrap(),
    )
    .unwrap();

    let s = TempStore::new();
    for round in 0..3 {
        let (report, index) = s.store.sync_with_vault(&v.vault, now()).unwrap();
        assert_eq!(
            index.problems,
            [IndexProblem {
                manifest: copy_ref.clone(),
                kind: ProblemKind::DuplicateId {
                    kept: m.file_name()
                },
            }],
            "round {round}"
        );
        let changes = (report.added, report.updated, report.removed);
        assert_eq!(
            changes,
            if round == 0 { (1, 0, 0) } else { (0, 0, 0) },
            "round {round}"
        );
    }
    let id = m.id;
    assert_eq!(
        s.read(move |r| r.snapshot(id)).unwrap().file_name,
        m.file_name()
    );
}

// ----- one index, one vault ------------------------------------------------------

#[test]
fn a_snapshot_of_another_vault_is_refused() {
    let s = TempStore::new();
    let first = TempVault::new();
    let m = first.snapshot(
        &game_info("steam-1", "One"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    first.record(&s, &m);
    assert_eq!(s.read(|r| r.indexed_vault()), Some(first.vault.id()));

    let second = TempVault::new();
    let other = second.snapshot(
        &game_info("steam-1", "One"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"2")],
        &[],
    );
    let vault = second.vault.id();
    let err = s
        .store
        .write(move |w| w.record_snapshot(vault, &other, now()))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::OtherVault), "{err}");
    assert_eq!(err.code(), 1119);
}

#[test]
fn rows_recorded_before_the_first_sync_keep_their_verified_time() {
    let s = TempStore::new();
    let v = TempVault::new();
    let m = v.snapshot(
        &game_info("steam-1", "One"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    v.record(&s, &m);
    let id = m.id;
    s.write(move |w| w.set_snapshot_verified(id, now()));
    let (report, _) = s.store.sync_with_vault(&v.vault, now()).unwrap();
    assert_eq!((report.added, report.removed), (0, 0));
    assert_eq!(
        s.read(move |r| r.snapshot(id)).unwrap().verified_at,
        Some(now())
    );
}
