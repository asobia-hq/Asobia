//! [`Reader`] and [`Writer`]: what a closure given to [`Store::read`] and
//! [`Store::write`] works with.
//!
//! Each repository module (`games`, `copies`, `snapshots`...) adds its own
//! `impl Reader` and `impl Writer` block, so the queries of one table sit
//! together. A writer can read inside its own transaction through
//! [`Writer::reader`].
//!
//! [`Store::read`]: crate::Store::read
//! [`Store::write`]: crate::Store::write

use asobia_saves::GameKey;
use rusqlite::{Connection, OptionalExtension};

use crate::error::{Result, StoreError};
use crate::store::Health;

/// Read access inside one read transaction.
pub struct Reader<'a> {
    conn: &'a Connection,
}

/// Write access inside one write transaction. Nothing is visible to
/// readers until the closure returns `Ok` and the transaction commits.
pub struct Writer<'a> {
    conn: &'a Connection,
}

impl<'a> Reader<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Reader { conn }
    }

    pub(crate) fn conn(&self) -> &'a Connection {
        self.conn
    }

    /// Whether a game row exists.
    pub fn has_game(&self, key: &GameKey) -> Result<bool> {
        let found = self
            .conn
            .query_row("SELECT 1 FROM game WHERE key = ?1", [key.as_str()], |_| {
                Ok(())
            })
            .optional()?;
        Ok(found.is_some())
    }

    /// A value from `meta`.
    pub(crate) fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub(crate) fn health(&self) -> Result<Health> {
        let mut health = Health::default();
        let mut stmt = self.conn.prepare("PRAGMA integrity_check")?;
        for line in stmt.query_map([], |r| r.get::<_, String>(0))? {
            let line = line?;
            if line != "ok" {
                health.integrity.push(line);
            }
        }
        let mut stmt = self.conn.prepare("PRAGMA foreign_key_check")?;
        for table in stmt.query_map([], |r| r.get::<_, String>(0))? {
            health.foreign_keys.push(table?);
        }
        Ok(health)
    }
}

impl<'a> Writer<'a> {
    pub(crate) fn new(conn: &'a Connection) -> Self {
        Writer { conn }
    }

    pub(crate) fn conn(&self) -> &'a Connection {
        self.conn
    }

    /// Reads inside this write transaction (sees its own changes).
    pub fn reader(&self) -> Reader<'a> {
        Reader::new(self.conn)
    }

    pub(crate) fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO meta (key, value) VALUES (?1, ?2)
             ON CONFLICT (key) DO UPDATE SET value = excluded.value",
            [key, value],
        )?;
        Ok(())
    }

    /// Runs `f` as one item of a bulk operation: inside a savepoint, so an
    /// item that fails leaves nothing behind. Returns `Ok(Err(..))` for an
    /// error about the item alone (the caller reports it and goes on), and
    /// `Err(..)` for an error about the database (the caller stops).
    pub(crate) fn attempt<T>(&self, f: impl FnOnce() -> Result<T>) -> Result<Result<T>> {
        self.conn.execute_batch("SAVEPOINT item")?;
        match f() {
            Ok(value) => {
                self.conn.execute_batch("RELEASE item")?;
                Ok(Ok(value))
            }
            Err(e) => {
                self.conn.execute_batch("ROLLBACK TO item; RELEASE item")?;
                if e.is_item_error() {
                    Ok(Err(e))
                } else {
                    Err(e)
                }
            }
        }
    }

    /// Fails with `NotFound` unless the game row exists, so that callers
    /// get a typed error instead of a foreign key failure.
    pub(crate) fn require_game(&self, key: &GameKey) -> Result<()> {
        if self.reader().has_game(key)? {
            Ok(())
        } else {
            Err(StoreError::NotFound { what: "game" })
        }
    }
}
