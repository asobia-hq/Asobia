//! Opening connections with the settings the store relies on.
//!
//! Every connection gets `foreign_keys=ON` (SQLite's default is off, per
//! connection), `synchronous=NORMAL` and a busy timeout. None of these
//! changes the file. WAL does (it is kept in the file), so the writer turns
//! it on only after the file was checked to be ours ([`enable_wal`]). See
//! `docs/spec/store.md`, "Concurrency" and "Opening a file".

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{Result, StoreError};

/// How long a connection waits for another one's lock before failing.
/// Inside one process only the writer writes, so this is for another
/// process (the command line) holding the write lock for a moment. Opening
/// a file retries for the same time.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens (or creates) the database for the one writer, without changing
/// the file: nothing is written until the caller has checked it is ours.
pub(crate) fn open_writer(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = open(path, flags)?;
    apply_common(&conn)?;
    Ok(conn)
}

/// Turns on the write-ahead log. Changes the file; call it only for a file
/// that is ours (or empty).
pub(crate) fn enable_wal(conn: &Connection) -> Result<()> {
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::Setup(format!(
            "write-ahead log refused (journal mode {mode})"
        )));
    }
    Ok(())
}

/// Opens a connection for reading only. The file must already exist (the
/// writer made it).
pub(crate) fn open_reader(path: &Path) -> Result<Connection> {
    // Read-write at the file level on purpose: a read-only connection
    // cannot create the WAL index (`-shm`) if it is missing. `query_only`
    // keeps it from writing anything.
    let conn = open(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    apply_common(&conn)?;
    conn.pragma_update(None, "query_only", true)?;
    Ok(conn)
}

fn open(path: &Path, flags: OpenFlags) -> Result<Connection> {
    // rusqlite puts the path into the error text; the store's errors never
    // carry a path, so keep only SQLite's error code.
    Connection::open_with_flags(path, flags).map_err(|e| {
        let code = e
            .sqlite_error_code()
            .map_or_else(|| "unknown".to_owned(), |c| format!("{c:?}"));
        StoreError::Setup(format!("cannot open the database file ({code})"))
    })
}

/// Per-connection settings. None of them is written to the file.
fn apply_common(conn: &Connection) -> Result<()> {
    conn.busy_timeout(BUSY_TIMEOUT)?;
    conn.pragma_update(None, "foreign_keys", true)?;
    conn.pragma_update(None, "synchronous", "NORMAL")?;
    let fk: bool = conn.pragma_query_value(None, "foreign_keys", |r| r.get(0))?;
    if !fk {
        // A SQLite built without foreign keys would silently skip them.
        return Err(StoreError::Setup("foreign keys are not supported".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pragma_i64(conn: &Connection, name: &str) -> i64 {
        conn.pragma_query_value(None, name, |r| r.get(0)).unwrap()
    }

    #[test]
    fn every_connection_has_foreign_keys_a_busy_timeout_and_normal_sync() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        let writer = open_writer(&path).unwrap();
        enable_wal(&writer).unwrap();
        let reader = open_reader(&path).unwrap();
        for conn in [&writer, &reader] {
            assert_eq!(pragma_i64(conn, "foreign_keys"), 1);
            assert_eq!(pragma_i64(conn, "busy_timeout"), 5000);
            assert_eq!(pragma_i64(conn, "synchronous"), 1, "NORMAL");
        }
        assert_eq!(pragma_i64(&reader, "query_only"), 1);
        assert_eq!(pragma_i64(&writer, "query_only"), 0);
        let mode: String = reader
            .pragma_query_value(None, "journal_mode", |r| r.get(0))
            .unwrap();
        assert_eq!(mode, "wal");
    }

    #[test]
    fn opening_the_writer_does_not_change_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE t (x INTEGER)").unwrap();
        }
        let before = std::fs::read(&path).unwrap();
        drop(open_writer(&path).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
