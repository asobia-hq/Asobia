//! Schema migrations: forward only, numbered SQL files, the version in
//! `PRAGMA user_version`, a copy of the file before migrating.
//!
//! Small on purpose (a list and a loop) rather than a migration crate: the
//! store needs rules a generic runner does not have. It refuses a file that
//! is not ours before changing anything, copies the file first, re-checks
//! the version inside the write lock, and runs migrations that rebuild a
//! table with foreign keys off but checked before commit. See
//! `docs/spec/store.md`, "Opening a file" and "Migrations".

use std::collections::BTreeMap;
use std::path::Path;

use jiff::Timestamp;
use rusqlite::{Connection, ErrorCode, TransactionBehavior};
use uuid::Uuid;

use crate::connection::enable_wal;
use crate::error::{Result, StoreError};

/// One step of the schema. `version` is the `user_version` after it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Migration {
    pub version: i64,
    pub sql: &'static str,
    /// The migration rebuilds a table (create new, copy, drop old,
    /// rename): the way SQLite changes a column. It must run with foreign
    /// keys off, or dropping the old table would cascade into its
    /// children. Foreign keys are checked before commit instead.
    pub rebuilds_tables: bool,
}

/// Every migration, in order. Append only: a migration that shipped is
/// never edited (a test pins their hashes).
pub(crate) const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        sql: include_str!("../migrations/0001_initial.sql"),
        rebuilds_tables: false,
    },
    Migration {
        version: 2,
        sql: include_str!("../migrations/0002_account_avatar.sql"),
        rebuilds_tables: false,
    },
    Migration {
        version: 3,
        sql: include_str!("../migrations/0003_game_no_save.sql"),
        rebuilds_tables: false,
    },
    Migration {
        version: 4,
        sql: include_str!("../migrations/0004_account_in_login_list.sql"),
        rebuilds_tables: false,
    },
    Migration {
        version: 5,
        sql: include_str!("../migrations/0005_copy_remote_assets.sql"),
        rebuilds_tables: false,
    },
    Migration {
        version: 6,
        sql: include_str!("../migrations/0006_copy_store_page.sql"),
        rebuilds_tables: false,
    },
];

/// The schema version this build writes.
pub const SCHEMA_VERSION: i64 = 6;

/// `PRAGMA application_id` of an Asobia database: "ASOB".
pub(crate) const APPLICATION_ID: i64 = 0x4153_4F42;

/// How many copies made before migrating are kept per old version.
pub(crate) const KEEP_BACKUPS: usize = 3;

/// What opening did to the file's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    pub from: i64,
    pub to: i64,
    /// The name of the copy made before migrating, next to the database.
    /// `None` when the file was new (nothing to copy).
    pub backup_file: Option<String>,
}

/// Checks the file, turns on WAL and brings the schema to the newest
/// version. `None` if nothing had to change.
pub(crate) fn migrate(conn: &mut Connection, db_path: &Path) -> Result<Option<Migrated>> {
    migrate_with(conn, db_path, MIGRATIONS)
}

pub(crate) fn migrate_with(
    conn: &mut Connection,
    db_path: &Path,
    migrations: &[Migration],
) -> Result<Option<Migrated>> {
    let latest = migrations.last().map_or(0, |m| m.version);
    // Nothing is written before this check passes.
    let from = inspect(conn, latest)?;
    enable_wal(conn)?;
    remove_old_drafts(db_path, Timestamp::now());
    let migrated = if from == latest {
        None
    } else {
        migrate_from(conn, db_path, migrations, from, latest)?
    };
    ensure_instance_id(conn)?;
    Ok(migrated)
}

fn migrate_from(
    conn: &mut Connection,
    db_path: &Path,
    migrations: &[Migration],
    from: i64,
    latest: i64,
) -> Result<Option<Migrated>> {
    let backup_file = if from > 0 {
        Some(backup(conn, db_path, from, Timestamp::now())?)
    } else {
        None
    };
    // Each step has its own write lock, so openers racing on one file may
    // share the steps between them. The one that applies the last step
    // reports the migration; the others saw another process migrate it.
    let mut applied_last = false;
    for migration in migrations.iter().filter(|m| m.version > from) {
        applied_last = apply(conn, migration)?;
    }
    if !applied_last {
        return Ok(None);
    }
    if from == 0 {
        conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('created_by', ?1)",
            [concat!("asobia ", env!("CARGO_PKG_VERSION"))],
        )?;
    }
    Ok(Some(Migrated {
        from,
        to: latest,
        backup_file,
    }))
}

/// Gives the file its instance id (`meta.instance_id`) if it has none
/// yet: made once per database file, it ties index generations to the
/// file. Writes only when the id is missing.
fn ensure_instance_id(conn: &Connection) -> Result<()> {
    let has: bool = conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM meta WHERE key = 'instance_id')",
        [],
        |r| r.get(0),
    )?;
    if !has {
        conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('instance_id', ?1)",
            [Uuid::now_v7().to_string()],
        )?;
    }
    Ok(())
}

pub(crate) fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

/// What a file is, read in one read transaction without changing it.
struct Facts {
    version: i64,
    application_id: i64,
    schema_objects: i64,
}

/// Refuses a file that is not an Asobia database or is newer than this
/// build, and returns its version. Reads everything in one read
/// transaction, so a file another process is creating right now is seen
/// either before or after that process's migration, never in between.
fn inspect(conn: &mut Connection, latest: i64) -> Result<i64> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
    let facts = read_facts(&tx).map_err(|e| match e.sqlite_error_code() {
        // Not an SQLite file at all (a text file, a different format).
        Some(ErrorCode::NotADatabase) => StoreError::NotAsobia,
        _ => StoreError::Sqlite(e),
    })?;
    drop(tx); // read only: nothing to commit
    check_facts(&facts, latest)?;
    Ok(facts.version)
}

fn read_facts(conn: &Connection) -> rusqlite::Result<Facts> {
    // The first statement starts the read transaction; the pragmas after
    // it read the same state.
    let schema_objects = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    Ok(Facts {
        version: conn.pragma_query_value(None, "user_version", |r| r.get(0))?,
        application_id: conn.pragma_query_value(None, "application_id", |r| r.get(0))?,
        schema_objects,
    })
}

/// A versioned file must carry our application id; a version 0 file must
/// be empty and carry no other id. Only then does its version count.
fn check_facts(facts: &Facts, latest: i64) -> Result<()> {
    let ours = if facts.version > 0 {
        facts.application_id == APPLICATION_ID
    } else {
        facts.schema_objects == 0
            && (facts.application_id == 0 || facts.application_id == APPLICATION_ID)
    };
    if !ours {
        return Err(StoreError::NotAsobia);
    }
    if facts.version > latest {
        return Err(StoreError::NewerSchema {
            found: facts.version,
            known: latest,
        });
    }
    Ok(())
}

/// One migration in its own write transaction, together with the new
/// version. Returns whether it ran: the version is read again under the
/// write lock, and if another process migrated meanwhile the step is
/// skipped.
fn apply(conn: &mut Connection, migration: &Migration) -> Result<bool> {
    if !migration.rebuilds_tables {
        return apply_in_transaction(conn, migration);
    }
    // `PRAGMA foreign_keys` is ignored inside a transaction: switch it off
    // before, and back on after, whatever happened.
    conn.pragma_update(None, "foreign_keys", false)?;
    let applied = apply_in_transaction(conn, migration);
    let restored = conn.pragma_update(None, "foreign_keys", true);
    let applied = applied?;
    restored?;
    Ok(applied)
}

fn apply_in_transaction(conn: &mut Connection, migration: &Migration) -> Result<bool> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = user_version(&tx)?;
    if current >= migration.version {
        return Ok(false);
    }
    let failed = |source| StoreError::Migration {
        to: migration.version,
        source,
    };
    // A file may already hold rows that break a key (written by an old
    // bug, or with keys off). Only what the migration adds counts.
    let before = if migration.rebuilds_tables {
        key_violations(&tx).map_err(failed)?
    } else {
        BTreeMap::new()
    };
    tx.execute_batch(migration.sql).map_err(failed)?;
    if migration.rebuilds_tables {
        let after = key_violations(&tx).map_err(failed)?;
        let added = after
            .iter()
            .any(|(link, n)| *n > before.get(link).copied().unwrap_or(0));
        if added {
            // Dropping the transaction rolls it back.
            return Err(StoreError::MigrationBrokeKeys {
                to: migration.version,
            });
        }
    }
    tx.pragma_update(None, "user_version", migration.version)
        .map_err(failed)?;
    tx.commit().map_err(failed)?;
    Ok(true)
}

/// Rows that break a foreign key, counted per (child table, parent
/// table). Counted, not listed by row id: a rebuilt table may give its rows
/// new ids.
fn key_violations(conn: &Connection) -> rusqlite::Result<BTreeMap<(String, String), i64>> {
    let mut stmt = conn.prepare(
        "SELECT \"table\", parent, count(*) FROM pragma_foreign_key_check GROUP BY 1, 2",
    )?;
    let rows = stmt.query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?;
    rows.collect()
}

/// Copies the database next to itself with `VACUUM INTO`, which writes a
/// consistent, compact copy even while readers are open. The copy is made
/// under a unique draft name and renamed when complete, so a crash never
/// leaves a half copy under a backup name. Only the newest
/// [`KEEP_BACKUPS`] copies of each old version are kept.
fn backup(conn: &Connection, db_path: &Path, version: i64, now: Timestamp) -> Result<String> {
    let dir = db_path.parent().unwrap_or(Path::new("."));
    let db_name = file_name(db_path);
    let draft = dir.join(format!("{db_name}.v{version}-{}.bak-draft", Uuid::now_v7()));
    let target = dir.join(backup_name(&db_name, version, now));
    let draft_text = draft
        .to_str()
        .ok_or_else(|| StoreError::Backup("the folder name is not valid text".into()))?;
    if let Err(e) = conn.execute("VACUUM INTO ?1", [draft_text]) {
        let _ = std::fs::remove_file(&draft);
        // The error text may name the file; keep only the code.
        let code = e
            .sqlite_error_code()
            .map_or_else(|| "unknown".to_owned(), |c| format!("{c:?}"));
        return Err(StoreError::Backup(format!("SQLite error {code}")));
    }
    if let Err(e) = std::fs::rename(&draft, &target) {
        let _ = std::fs::remove_file(&draft);
        return Err(StoreError::Backup(format!(
            "rename failed ({:?})",
            e.kind()
        )));
    }
    prune_backups(dir, &db_name, version);
    Ok(file_name(&target))
}

/// `<db file name>.v<version>-<UTC time to the nanosecond>Z.bak`. The time
/// has a fixed width, so names sort by age.
fn backup_name(db_name: &str, version: i64, now: Timestamp) -> String {
    format!(
        "{db_name}.v{version}-{}{:09}Z.bak",
        now.strftime("%Y%m%dT%H%M%S"),
        now.subsec_nanosecond()
    )
}

/// Whether `name` is a copy [`backup_name`] made of `db_name` at `version`.
fn is_backup_name(name: &str, db_name: &str, version: i64) -> bool {
    let Some(stamp) = name
        .strip_prefix(&format!("{db_name}.v{version}-"))
        .and_then(|rest| rest.strip_suffix("Z.bak"))
    else {
        return false;
    };
    // YYYYMMDD T HHMMSS nnnnnnnnn
    stamp.len() == 24
        && stamp
            .char_indices()
            .all(|(i, c)| if i == 8 { c == 'T' } else { c.is_ascii_digit() })
}

/// How old a draft copy must be before an open deletes it. A younger one
/// may belong to another process that is migrating right now.
pub(crate) const DRAFT_AGE_SECONDS: u64 = 60 * 60;

/// Deletes draft copies a crash left behind (`<db>.v<N>-<uuid>.bak-draft`),
/// once they are older than [`DRAFT_AGE_SECONDS`]. The age comes from the
/// UUIDv7 in the name, not from the file. Best effort.
fn remove_old_drafts(db_path: &Path, now: Timestamp) {
    let dir = db_path.parent().unwrap_or(Path::new("."));
    let db_name = file_name(db_path);
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if draft_is_old(&name, &db_name, now) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Whether `name` is a draft copy of `db_name` made more than
/// [`DRAFT_AGE_SECONDS`] before `now`.
fn draft_is_old(name: &str, db_name: &str, now: Timestamp) -> bool {
    let Some(rest) = name
        .strip_prefix(&format!("{db_name}.v"))
        .and_then(|rest| rest.strip_suffix(".bak-draft"))
    else {
        return false;
    };
    let Some((version, id)) = rest.split_once('-') else {
        return false;
    };
    if version.is_empty() || !version.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(made) = Uuid::try_parse(id).ok().and_then(|u| u.get_timestamp()) else {
        return false;
    };
    let (made_s, _) = made.to_unix();
    let now_s = u64::try_from(now.as_second()).unwrap_or(0);
    now_s.saturating_sub(made_s) > DRAFT_AGE_SECONDS
}

/// Deletes all but the newest copies of this version. Best effort: a copy
/// that cannot be deleted now is deleted by a later migration.
fn prune_backups(dir: &Path, db_name: &str, version: i64) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| is_backup_name(name, db_name, version))
        .collect();
    names.sort();
    let excess = names.len().saturating_sub(KEEP_BACKUPS);
    for old in names.iter().take(excess) {
        let _ = std::fs::remove_file(dir.join(old));
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
