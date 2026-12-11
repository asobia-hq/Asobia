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
const FIXTURES: &[(i64, &str)] = &[
    (1, include_str!("../../migrations/fixtures/v1.sql")),
    (2, include_str!("../../migrations/fixtures/v2.sql")),
    (3, include_str!("../../migrations/fixtures/v3.sql")),
    (4, include_str!("../../migrations/fixtures/v4.sql")),
    (5, include_str!("../../migrations/fixtures/v5.sql")),
    (6, include_str!("../../migrations/fixtures/v6.sql")),
];

/// BLAKE3 of each migration that shipped. A migration is never edited
/// after it shipped: change the schema with a new migration instead.
const PINNED: &[(i64, &str)] = &[
    (
        1,
        "e8e22608537885acb43fb672128019e31b25c299a5c5543cf5daa3159578c9b7",
    ),
    (
        2,
        "fced4c59f130713774d176e282a07ed0601efc0e743706c6baaedbd444facc05",
    ),
    (
        3,
        "f16ac53beced571619e90f944739cec09102b09a5e1ef040c961180939603fce",
    ),
];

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

/// Migration 7 for tests: adds a table. Not part of the product.
const FAKE_V7: Migration = Migration {
    version: 7,
    sql: "CREATE TABLE extra (x INTEGER) STRICT;",
    rebuilds_tables: false,
};

/// Migration 7 for tests: rebuilds `game` the way SQLite changes a
/// column (new table, copy, drop, rename), adding a column.
const REBUILD_GAME_V7: Migration = Migration {
    version: 7,
    sql: "CREATE TABLE game_new (
              key TEXT PRIMARY KEY CHECK (key <> ''), title TEXT NOT NULL CHECK (title <> ''),
              sort_title TEXT NOT NULL,
              title_by_user INTEGER NOT NULL DEFAULT 0, favorite INTEGER NOT NULL DEFAULT 0,
              hidden INTEGER NOT NULL DEFAULT 0, no_save INTEGER NOT NULL DEFAULT 0,
              added_at INTEGER NOT NULL, note TEXT) STRICT;
          INSERT INTO game_new (key, title, sort_title, title_by_user, favorite, hidden,
                                no_save, added_at)
              SELECT key, title, sort_title, title_by_user, favorite, hidden, no_save,
                     added_at FROM game;
          DROP TABLE game;
          ALTER TABLE game_new RENAME TO game;",
    rebuilds_tables: true,
};

fn count(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

/// Rows of every table that hangs on `game`.
fn children(conn: &Connection) -> Vec<i64> {
    [
        "game",
        "game_ext_id",
        "game_copy",
        "save_config",
        "save_rule",
        "snapshot",
        "play_session",
        "playtime_import",
        "restore_op",
    ]
    .iter()
    .map(|t| count(conn, t))
    .collect()
}

/// A database at version 1 with the fixture's data.
fn v1_with_data() -> (TempDir, PathBuf, Connection) {
    let (dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();
    conn.execute_batch(FIXTURES[0].1).unwrap();
    (dir, path, conn)
}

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
        store
            .read(|r| r.accounts(&asobia_api::ProviderId("steam".into())))
            .unwrap();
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

    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(FAKE_V7);
    let migrated = migrate_with(&mut conn, &path, &with_v7).unwrap().unwrap();
    assert_eq!((migrated.from, migrated.to), (6, 7));
    let backup = migrated.backup_file.unwrap();
    assert!(
        backup.starts_with("asobia.db.v6-") && backup.ends_with(".bak"),
        "{backup}"
    );

    // The copy is the file as it was: the current version, with its data.
    let copy = Connection::open(dir.path().join(&backup)).unwrap();
    assert_eq!(user_version(&copy).unwrap(), SCHEMA_VERSION);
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
        version: 7,
        sql: "CREATE TABLE half (x INTEGER) STRICT; INSERT INTO no_such_table VALUES (1);",
        rebuilds_tables: false,
    };
    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(broken);
    let err = migrate_with(&mut conn, &path, &with_v7).err().unwrap();
    assert!(matches!(err, StoreError::Migration { to: 7, .. }), "{err}");
    assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
    assert!(!table_names(&conn).contains(&"half".to_owned()));
}

#[test]
fn a_migration_another_process_already_ran_is_skipped() {
    let (_dir, path) = temp_db();
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();
    // The version moved on under our feet (another process migrated).
    conn.pragma_update(None, "user_version", SCHEMA_VERSION + 1)
        .unwrap();
    assert!(!apply(&mut conn, &FAKE_V7).unwrap());
    assert!(!table_names(&conn).contains(&"extra".to_owned()));
}

#[test]
fn a_table_rebuild_keeps_every_child_row() {
    let (_dir, path, mut conn) = v1_with_data();
    let before = children(&conn);
    assert!(
        before.iter().all(|n| *n > 0),
        "the fixture fills every table: {before:?}"
    );

    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(REBUILD_GAME_V7);
    migrate_with(&mut conn, &path, &with_v7).unwrap();

    assert_eq!(children(&conn), before);
    assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION + 1);
    let fk: bool = conn
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert!(fk, "foreign keys are back on");
    let broken: i64 = conn
        .query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(broken, 0);
    // The new table still refuses a game with snapshots being deleted.
    assert!(
        conn.execute("DELETE FROM game WHERE key = 'steam-1245620'", [])
            .is_err()
    );
}

#[test]
fn a_table_rebuild_that_breaks_foreign_keys_is_rolled_back() {
    let (_dir, path, mut conn) = v1_with_data();
    let before = children(&conn);
    // Forgets to copy one game: its children would point at nothing.
    let lossy = Migration {
        sql: "CREATE TABLE game_new (key TEXT PRIMARY KEY, title TEXT NOT NULL,
                  sort_title TEXT NOT NULL, title_by_user INTEGER NOT NULL DEFAULT 0,
                  favorite INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0,
                  no_save INTEGER NOT NULL DEFAULT 0, added_at INTEGER NOT NULL) STRICT;
              INSERT INTO game_new SELECT key, title, sort_title, title_by_user, favorite,
                  hidden, no_save, added_at FROM game WHERE key <> 'steam-1245620';
              DROP TABLE game;
              ALTER TABLE game_new RENAME TO game;",
        ..REBUILD_GAME_V7
    };
    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(lossy);
    let err = migrate_with(&mut conn, &path, &with_v7).err().unwrap();
    assert!(
        matches!(err, StoreError::MigrationBrokeKeys { to: 7 }),
        "{err}"
    );
    assert_eq!(err.code(), 1120);
    assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION);
    assert_eq!(children(&conn), before);
    let fk: bool = conn
        .pragma_query_value(None, "foreign_keys", |r| r.get(0))
        .unwrap();
    assert!(fk, "foreign keys are back on after a failure too");
}

#[test]
fn only_the_newest_copies_of_a_version_are_kept() {
    let (dir, path, conn) = v1_with_data();
    let mut made = Vec::new();
    for second in 0..5 {
        let at = Timestamp::from_second(1_763_000_000 + second).unwrap();
        made.push(backup(&conn, &path, 1, at).unwrap());
    }
    // A copy of another version and a stranger's file are left alone.
    std::fs::write(
        dir.path()
            .join("asobia.db.v4-20260101T000000000000000Z.bak"),
        b"x",
    )
    .unwrap();
    std::fs::write(dir.path().join("asobia.db.v1-notes.bak"), b"x").unwrap();
    let left: Vec<String> = files_in(dir.path())
        .into_iter()
        .filter(|f| f.ends_with(".bak"))
        .collect();
    let mut expected = made[2..].to_vec();
    expected.push("asobia.db.v1-notes.bak".into());
    expected.push("asobia.db.v4-20260101T000000000000000Z.bak".into());
    expected.sort();
    assert_eq!(left, expected);
    assert!(
        !files_in(dir.path())
            .iter()
            .any(|f| f.ends_with(".bak-draft"))
    );
}

#[test]
fn backup_names_sort_by_time_to_the_nanosecond() {
    let early = Timestamp::from_nanosecond(1_763_000_000_000_000_001).unwrap();
    let late = Timestamp::from_nanosecond(1_763_000_000_100_000_000).unwrap();
    let a = backup_name("asobia.db", 1, early);
    let b = backup_name("asobia.db", 1, late);
    assert_eq!(a, "asobia.db.v1-20251113T021320000000001Z.bak");
    assert!(a < b);
    assert!(is_backup_name(&a, "asobia.db", 1));
    assert!(!is_backup_name(&a, "asobia.db", 2));
    assert!(!is_backup_name(&a, "other.db", 1));
    assert!(!is_backup_name(
        "asobia.db.v1-2025111XT020320000000001Z.bak",
        "asobia.db",
        1
    ));
    assert!(!is_backup_name(
        "asobia.db.v1-20251113T02032000000000Z.bak",
        "asobia.db",
        1
    ));
}

#[test]
fn a_copy_is_made_in_a_folder_with_any_letters() {
    let dir = tempfile::tempdir().unwrap();
    let sub = dir
        .path()
        .join("\u{041F}\u{043E}\u{043B}\u{044C}\u{0437} \u{00F1} \u{904A}\u{3073}");
    std::fs::create_dir(&sub).unwrap();
    let path = sub.join("asobia.db");
    let mut conn = open_writer(&path).unwrap();
    migrate(&mut conn, &path).unwrap();
    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(FAKE_V7);
    let migrated = migrate_with(&mut conn, &path, &with_v7).unwrap().unwrap();
    let backup = migrated.backup_file.unwrap();
    assert!(sub.join(&backup).exists(), "{backup}");
}

// ----- refusing a file that is not ours, without touching it ---------------

#[test]
fn a_foreign_database_is_refused_and_not_changed_at_all() {
    let (dir, _) = temp_db();
    let path = dir.path().join("photos.db");
    {
        let c = Connection::open(&path).unwrap();
        c.execute_batch("CREATE TABLE photos (id INTEGER); INSERT INTO photos VALUES (1);")
            .unwrap();
    }
    let before = std::fs::read(&path).unwrap();
    let err = Store::open(&path).err().unwrap();
    assert!(matches!(err, StoreError::NotAsobia), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), before);
    // Still in its own journal mode, and no WAL files next to it.
    assert_eq!(files_in(dir.path()), ["photos.db"]);
}

#[test]
fn a_file_that_is_not_sqlite_is_not_ours() {
    let (dir, path) = temp_db();
    let text = b"this is a text file, not sqlite at all, long enough to be a header....";
    std::fs::write(&path, text).unwrap();
    let err = Store::open(&path).err().unwrap();
    assert!(matches!(err, StoreError::NotAsobia), "{err}");
    assert_eq!(std::fs::read(&path).unwrap(), text);
    assert_eq!(files_in(dir.path()), ["asobia.db"]);
}

#[test]
fn a_version_zero_file_with_another_application_id_is_not_ours() {
    let (_dir, path) = temp_db();
    {
        let c = Connection::open(&path).unwrap();
        c.pragma_update(None, "application_id", 7).unwrap();
    }
    assert!(matches!(Store::open(&path), Err(StoreError::NotAsobia)));
}

#[test]
fn a_damaged_file_of_ours_is_a_database_error_not_a_stranger() {
    let (_dir, path) = temp_db();
    drop(Store::open(&path).unwrap());
    // Keep the 100-byte header (version, application id), break the
    // schema page behind it.
    let mut bytes = std::fs::read(&path).unwrap();
    for b in bytes.iter_mut().take(4096).skip(100) {
        *b = 0xA5;
    }
    std::fs::write(&path, bytes).unwrap();
    let err = Store::open(&path).err().unwrap();
    assert_eq!(err.code(), 1101, "{err}");
}

#[test]
fn an_empty_file_becomes_ours() {
    let (_dir, path) = temp_db();
    std::fs::write(&path, b"").unwrap();
    let store = Store::open(&path).unwrap();
    assert_eq!(store.migrated().map(|m| m.to), Some(SCHEMA_VERSION));
}

#[test]
fn several_first_opens_at_once_all_succeed() {
    use std::sync::{Arc, Barrier};
    for _ in 0..30 {
        let (_dir, path) = temp_db();
        let barrier = Arc::new(Barrier::new(4));
        let openers: Vec<_> = (0..4)
            .map(|_| {
                let path = path.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    Store::open(&path).map(|s| s.migrated().is_some())
                })
            })
            .collect();
        let mut migrated = 0;
        for opener in openers {
            match opener.join().unwrap() {
                Ok(did) => migrated += usize::from(did),
                Err(e) => panic!("a first open failed: {} {e}", e.code()),
            }
        }
        assert_eq!(migrated, 1, "exactly one opener migrates");
    }
}

#[test]
fn a_table_rebuild_is_not_blamed_for_orphans_that_were_already_there() {
    let (_dir, path, mut conn) = v1_with_data();
    // An orphan written with keys off (an old bug): an id of a game that
    // does not exist.
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    conn.execute(
        "INSERT INTO game_ext_id (game_key, namespace, value) VALUES ('local-gone', 'steam', '1')",
        [],
    )
    .unwrap();
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    let before = children(&conn);

    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(REBUILD_GAME_V7);
    migrate_with(&mut conn, &path, &with_v7).unwrap();
    assert_eq!(user_version(&conn).unwrap(), SCHEMA_VERSION + 1);
    assert_eq!(children(&conn), before);

    // A rebuild that adds an orphan of its own is still refused.
    let (_dir, path, mut conn) = v1_with_data();
    conn.pragma_update(None, "foreign_keys", false).unwrap();
    conn.execute(
        "INSERT INTO game_ext_id (game_key, namespace, value) VALUES ('local-gone', 'steam', '1')",
        [],
    )
    .unwrap();
    conn.pragma_update(None, "foreign_keys", true).unwrap();
    let lossy = Migration {
        sql: "CREATE TABLE game_new (key TEXT PRIMARY KEY, title TEXT NOT NULL,
                  sort_title TEXT NOT NULL, title_by_user INTEGER NOT NULL DEFAULT 0,
                  favorite INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0,
                  no_save INTEGER NOT NULL DEFAULT 0, added_at INTEGER NOT NULL) STRICT;
              INSERT INTO game_new SELECT key, title, sort_title, title_by_user, favorite,
                  hidden, no_save, added_at FROM game WHERE key <> 'steam-1245620';
              DROP TABLE game;
              ALTER TABLE game_new RENAME TO game;",
        ..REBUILD_GAME_V7
    };
    let mut with_v7 = MIGRATIONS.to_vec();
    with_v7.push(lossy);
    let err = migrate_with(&mut conn, &path, &with_v7).err().unwrap();
    assert!(
        matches!(err, StoreError::MigrationBrokeKeys { to: 7 }),
        "{err}"
    );
}

fn draft_made_at(dir: &Path, seconds: u64) -> String {
    let made = Uuid::new_v7(uuid::Timestamp::from_unix(uuid::NoContext, seconds, 0));
    let name = format!("asobia.db.v1-{made}.bak-draft");
    std::fs::write(dir.join(&name), b"half a copy").unwrap();
    name
}

#[test]
fn old_draft_copies_are_removed_on_open_and_young_ones_kept() {
    let (dir, path) = temp_db();
    drop(Store::open(&path).unwrap());
    let now_s = u64::try_from(Timestamp::now().as_second()).unwrap();
    let old = draft_made_at(dir.path(), now_s - DRAFT_AGE_SECONDS - 60);
    let young = draft_made_at(dir.path(), now_s - 60);
    let other_db = format!(
        "other.db.v1-{}.bak-draft",
        Uuid::new_v7(uuid::Timestamp::from_unix(uuid::NoContext, 1, 0))
    );
    std::fs::write(dir.path().join(&other_db), b"x").unwrap();
    std::fs::write(dir.path().join("asobia.db.v1-notauuid.bak-draft"), b"x").unwrap();

    drop(Store::open(&path).unwrap());
    let files = files_in(dir.path());
    assert!(!files.contains(&old), "{files:?}");
    assert!(files.contains(&young), "{files:?}");
    assert!(files.contains(&other_db), "{files:?}");
    assert!(files.contains(&"asobia.db.v1-notauuid.bak-draft".to_owned()));
}

#[test]
fn every_file_gets_its_own_instance_id_once() {
    let (_dir, a) = temp_db();
    let (_dir2, b) = temp_db();
    let id = |path: &Path| -> String {
        let store = Store::open(path).unwrap();
        store.read(|r| r.meta("instance_id")).unwrap().unwrap()
    };
    let first = id(&a);
    assert_eq!(id(&a), first, "kept across opens");
    assert_ne!(id(&b), first, "another file, another id");
}
