//! Schema migrations: forward only, numbered SQL files, the version in
//! `PRAGMA user_version`, a copy of the file before migrating.
//!
//! Small on purpose (a list and a loop) rather than a migration crate: the
//! store needs three extra rules a generic runner does not have (refuse a
//! file that is not ours, copy the file first, re-check the version inside
//! the write lock). See `docs/spec/store.md`, "Migrations".

use std::path::{Path, PathBuf};

use jiff::Timestamp;
use rusqlite::{Connection, TransactionBehavior};

use crate::error::{Result, StoreError};

/// One step of the schema. `version` is the `user_version` after it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Migration {
    pub version: i64,
    pub sql: &'static str,
}

/// Every migration, in order. Append only: a migration that shipped is
/// never edited (a test pins their hashes).
pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    sql: include_str!("../migrations/0001_initial.sql"),
}];

/// The schema version this build writes.
pub const SCHEMA_VERSION: i64 = 1;

/// `PRAGMA application_id` of an Asobia database: "ASOB".
pub(crate) const APPLICATION_ID: i64 = 0x4153_4F42;

/// What opening did to the file's schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Migrated {
    pub from: i64,
    pub to: i64,
    /// The name of the copy made before migrating, next to the database.
    /// `None` when the file was new (nothing to copy).
    pub backup_file: Option<String>,
}

/// Brings the database to the newest version. `None` if it already was.
pub(crate) fn migrate(conn: &mut Connection, db_path: &Path) -> Result<Option<Migrated>> {
    migrate_with(conn, db_path, MIGRATIONS)
}

pub(crate) fn migrate_with(
    conn: &mut Connection,
    db_path: &Path,
    migrations: &[Migration],
) -> Result<Option<Migrated>> {
    let from = user_version(conn)?;
    let latest = migrations.last().map_or(0, |m| m.version);
    if from > latest {
        return Err(StoreError::NewerSchema {
            found: from,
            known: latest,
        });
    }
    check_ours(conn, from)?;
    if from == latest {
        return Ok(None);
    }
    let backup_file = if from > 0 {
        Some(backup(conn, db_path, from, Timestamp::now())?)
    } else {
        None
    };
    for migration in migrations.iter().filter(|m| m.version > from) {
        apply(conn, migration)?;
    }
    Ok(Some(Migrated {
        from,
        to: latest,
        backup_file,
    }))
}

pub(crate) fn user_version(conn: &Connection) -> Result<i64> {
    Ok(conn.pragma_query_value(None, "user_version", |r| r.get(0))?)
}

/// Refuses a file that is not an Asobia database, before anything is
/// written to it: a version 0 file must be empty, any other must carry
/// our application id.
fn check_ours(conn: &Connection, version: i64) -> Result<()> {
    let app_id: i64 = conn.pragma_query_value(None, "application_id", |r| r.get(0))?;
    if version > 0 {
        return if app_id == APPLICATION_ID {
            Ok(())
        } else {
            Err(StoreError::NotAsobia)
        };
    }
    let objects: i64 = conn.query_row("SELECT count(*) FROM sqlite_schema", [], |r| r.get(0))?;
    if objects > 0 || (app_id != 0 && app_id != APPLICATION_ID) {
        return Err(StoreError::NotAsobia);
    }
    Ok(())
}

/// One migration in its own write transaction, together with the new
/// version. The version is read again under the write lock: another
/// process may have migrated meanwhile, and then this step is skipped.
fn apply(conn: &mut Connection, migration: &Migration) -> Result<()> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current = user_version(&tx)?;
    if current >= migration.version {
        return Ok(());
    }
    let failed = |source| StoreError::Migration {
        to: migration.version,
        source,
    };
    tx.execute_batch(migration.sql).map_err(failed)?;
    tx.pragma_update(None, "user_version", migration.version)
        .map_err(failed)?;
    tx.commit().map_err(failed)?;
    Ok(())
}

/// Copies the database next to itself with `VACUUM INTO`, which writes a
/// consistent, compact copy even while readers are open.
fn backup(conn: &Connection, db_path: &Path, version: i64, now: Timestamp) -> Result<String> {
    let target = backup_path(db_path, version, now)?;
    let text = target
        .to_str()
        .ok_or_else(|| StoreError::Backup("the folder name is not valid text".into()))?;
    conn.execute("VACUUM INTO ?1", [text]).map_err(|e| {
        // The error text may name the file; keep only the code.
        let code = e
            .sqlite_error_code()
            .map_or_else(|| "unknown".to_owned(), |c| format!("{c:?}"));
        StoreError::Backup(format!("SQLite error {code}"))
    })?;
    Ok(file_name(&target))
}

/// `<db file name>.v<version>-<UTC time>.bak`, with `-2`, `-3`... if a copy
/// of that second already exists (`VACUUM INTO` refuses a non-empty file).
fn backup_path(db_path: &Path, version: i64, now: Timestamp) -> Result<PathBuf> {
    let base = format!(
        "{}.v{version}-{}",
        file_name(db_path),
        now.strftime("%Y%m%dT%H%M%SZ")
    );
    let dir = db_path.parent().unwrap_or(Path::new("."));
    for n in 1..100 {
        let name = if n == 1 {
            format!("{base}.bak")
        } else {
            format!("{base}-{n}.bak")
        };
        let path = dir.join(name);
        if !path.exists() {
            return Ok(path);
        }
    }
    Err(StoreError::Backup(
        "too many copies made this second".into(),
    ))
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
