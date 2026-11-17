//! Rebuilding the snapshot index from the vault (invariants 1, 2 and 7 of
//! `docs/spec/store.md`): a rebuilt index equals the one the normal path
//! wrote, and a sync repairs any drift.

use asobia_saves::{GameKey, SnapshotKind, SnapshotManifest};
use asobia_store::{Game, SnapshotRow, SyncReport, VaultIndex};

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
            let stored = manifest.clone();
            s.write(move |w| w.record_snapshot(&stored, now()));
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
            updated: 0,
            removed: 0,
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
    s.write(move |w| w.record_snapshot(&stray, now()));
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
    assert_eq!(index.unreadable, ["snapshots/local-mygame/broken.json"]);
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
