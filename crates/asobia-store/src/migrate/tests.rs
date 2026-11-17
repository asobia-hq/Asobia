//! Migration tests: invariants of the runner, and every released schema
//! version migrating to the current one.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use tempfile::TempDir;

use super::*;
use crate::connection::open_writer;
use crate::store::Store;

/// Data in the shape of each released version (`migrations/fixtures/`).
/// A new migration N+1 comes with `v<N+1>.sql`.
const FIXTURES: &[(i64, &str)] = &[(1, include_str!("../../migrations/fixtures/v1.sql"))];

/// BLAKE3 of each migration that shipped. A migration is never edited
/// after it shipped: change the schema with a new migration instead.
const PINNED: &[(i64, &str)] = &[(
    1,
    "74c9d8e19c29131efb4c468a69f76ac5f57965b79d8661d0f59d32e11bfa9f11",
)];

fn temp_db() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("asobia.db");
    (dir, path)
}

fn table_names(conn: &Connection) -> Vec<String> {
    let mut stmt = conn
        .prepare("SELECT name FROM sqlite_schema WHERE type = 'table' ORDER BY name")
        .unwrap();
    stmt.query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<_>>()
        .unwrap()
}

fn files_in(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Migration 2 for tests: adds a table. Not part of the product.
const FAKE_V2: Migration = Migration {
    version: 2,
    sql: "CREATE TABLE extra (x INTEGER) STRICT;",
};

#[test]
fn versions_are_numbered_one_by_one_and_end_at_the_schema_version() {
    for (i, m) in MIGRATIONS.iter().enumerate() {
        assert_eq!(m.version, i as i64 + 1);
    }
    assert_eq!(MIGRATIONS.last().map(|m| m.version), Some(SCHEMA_VERSION));
}

#[test]
fn shipped_migrations_are_never_edited() {
    for (version, hash) in PINNED {
        let migration = MIGRATIONS.iter().find(|m| m.version == *version).unwrap();
        // Hash with LF line ends, whatever the checkout did to them.
        let text = migration.sql.replace("\r\n", "\n");
        let actual = blake3::hash(text.as_bytes()).to_hex().to_string();
        assert_eq!(&actual, hash, "migration {version} was edited");
    }
}

#[test]
fn an_empty_file_becomes_the_current_schema() {
    let (_dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    let migrated = migrate(&mut conn, &path).unwrap();
    assert_eq!(
        migrated,
        Some(Migrated {
            from: 0,
            to: SCHEMA_VERSION,
            backup_file: None
        })
    );
    assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
    let app_id: i64 = conn
        .pragma_query_value(None, "application_id", |r| r.get(0))
        .unwrap();
    assert_eq!(app_id, APPLICATION_ID);
    let tables = table_names(&conn);
    for table in [
        "account",
        "game",
        "game_copy",
        "game_ext_id",
        "meta",
        "play_session",
        "playtime_import",
        "restore_op",
        "save_config",
        "save_rule",
        "setting",
        "snapshot",
    ] {
        assert!(tables.contains(&table.to_owned()), "{table} missing");
    }
    // Nothing to copy when the file was new.
    assert_eq!(
        files_in(path.parent().unwrap())
            .iter()
            .filter(|f| f.ends_with(".bak"))
            .count(),
        0
    );
}

#[test]
fn opening_again_does_not_migrate() {
    let (_dir, path) = temp_db();
    drop(Store::open(&path).unwrap());
    let store = Store::open(&path).unwrap();
    assert_eq!(store.migrated(), None);
}

#[test]
fn every_released_version_has_a_fixture() {
    for version in 1..=SCHEMA_VERSION {
        assert!(
            FIXTURES.iter().any(|(v, _)| *v == version),
            "no fixture for version {version}"
        );
    }
}

#[test]
fn every_released_version_migrates_to_the_current_one() {
    for (version, data) in FIXTURES {
        let (_dir, path) = temp_db();
        {
            let mut conn = open_writer(&path).unwrap();
            let upto: Vec<Migration> = MIGRATIONS
                .iter()
                .copied()
                .filter(|m| m.version <= *version)
                .collect();
            migrate_with(&mut conn, &path, &upto).unwrap();
            conn.execute_batch(data).unwrap();
        }
        let store = Store::open(&path).unwrap();
        let health = store.check().unwrap();
        assert!(health.is_ok(), "version {version}: {health:?}");
        // The data reads back through the current code.
        let games = store.read(|r| r.games()).unwrap();
        assert!(!games.is_empty(), "version {version}");
        for game in &games {
            store.read(|r| r.copies_of_game(&game.key)).unwrap();
            store.read(|r| r.snapshots_of_game(&game.key)).unwrap();
            store.read(|r| r.sessions_of_game(&game.key)).unwrap();
            store.read(|r| r.save_config(&game.key)).unwrap();
            store.read(|r| r.playtime(&game.key)).unwrap();
        }
    }
}

#[test]
fn a_newer_file_is_refused_and_left_alone() {
    let (_dir, path) = temp_db();
    {
        let conn = open_writer(&path).unwrap();
        conn.pragma_update(None, "application_id", APPLICATION_ID)
            .unwrap();
        conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let err = Store::open(&path).err().unwrap();
    assert!(
        matches!(err, StoreError::NewerSchema { found, known }
            if found == SCHEMA_VERSION + 1 && known == SCHEMA_VERSION),
        "{err}"
    );
    assert_eq!(std::fs::read(&path).unwrap(), before);
}

#[test]
fn a_database_that_is_not_ours_is_refused() {
    // Someone else's tables at version 0.
    let (_dir, path) = temp_db();
    {
        let conn = open_writer(&path).unwrap();
        conn.execute_batch("CREATE TABLE photos (id INTEGER)")
            .unwrap();
    }
    assert!(matches!(Store::open(&path), Err(StoreError::NotAsobia)));

    // A versioned file with another application id.
    let (_dir, path) = temp_db();
    {
        let conn = open_writer(&path).unwrap();
        conn.pragma_update(None, "application_id", 42).unwrap();
        conn.pragma_update(None, "user_version", 1).unwrap();
    }
    assert!(matches!(Store::open(&path), Err(StoreError::NotAsobia)));
}

#[test]
fn a_file_is_copied_before_it_is_migrated() {
    let (dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();
    conn.execute_batch(FIXTURES[0].1).unwrap();

    let mut with_v2 = MIGRATIONS.to_vec();
    with_v2.push(FAKE_V2);
    let migrated = migrate_with(&mut conn, &path, &with_v2).unwrap().unwrap();
    assert_eq!((migrated.from, migrated.to), (1, 2));
    let backup = migrated.backup_file.unwrap();
    assert!(
        backup.starts_with("asobia.db.v1-") && backup.ends_with(".bak"),
        "{backup}"
    );

    // The copy is the file as it was: version 1, with its data.
    let copy = Connection::open(dir.path().join(&backup)).unwrap();
    assert_eq!(user_version(&copy).unwrap(), 1);
    let games: i64 = copy
        .query_row("SELECT count(*) FROM game", [], |r| r.get(0))
        .unwrap();
    assert_eq!(games, 2);
    assert!(!table_names(&copy).contains(&"extra".to_owned()));
    assert!(table_names(&conn).contains(&"extra".to_owned()));
}

#[test]
fn a_failing_migration_leaves_the_previous_version() {
    let (_dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();

    // The first statement works, the second fails: neither may stay.
    let broken = Migration {
        version: 2,
        sql: "CREATE TABLE half (x INTEGER) STRICT; INSERT INTO no_such_table VALUES (1);",
    };
    let mut with_v2 = MIGRATIONS.to_vec();
    with_v2.push(broken);
    let err = migrate_with(&mut conn, &path, &with_v2).err().unwrap();
    assert!(matches!(err, StoreError::Migration { to: 2, .. }), "{err}");
    assert_eq!(user_version(&conn).unwrap(), 1);
    assert!(!table_names(&conn).contains(&"half".to_owned()));
}

#[test]
fn a_migration_another_process_already_ran_is_skipped() {
    let (_dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();
    // The version moved on under our feet (another process migrated).
    conn.pragma_update(None, "user_version", 2).unwrap();
    apply(&mut conn, &FAKE_V2).unwrap();
    assert!(!table_names(&conn).contains(&"extra".to_owned()));
}
