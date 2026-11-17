//! Opening connections with the settings the store relies on.
//!
//! Every connection gets `foreign_keys=ON` (SQLite's default is off, per
//! connection), `synchronous=NORMAL` and a busy timeout. The writer also
//! turns on WAL, which is kept in the file. See `docs/spec/store.md`,
//! "Concurrency".

use std::path::Path;
use std::time::Duration;

use rusqlite::{Connection, OpenFlags};

use crate::error::{Result, StoreError};

/// How long a connection waits for another one's lock before failing.
/// Inside one process only the writer writes, so this is for another
/// process (the command line) holding the write lock for a moment.
pub(crate) const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

/// Opens (or creates) the database for the one writer.
pub(crate) fn open_writer(path: &Path) -> Result<Connection> {
    let flags = OpenFlags::SQLITE_OPEN_READ_WRITE
        | OpenFlags::SQLITE_OPEN_CREATE
        | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = open(path, flags)?;
    let mode: String = conn.pragma_update_and_check(None, "journal_mode", "WAL", |r| r.get(0))?;
    if !mode.eq_ignore_ascii_case("wal") {
        return Err(StoreError::Setup(format!(
            "write-ahead log refused (journal mode {mode})"
        )));
    }
    apply_common(&conn)?;
    Ok(conn)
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
