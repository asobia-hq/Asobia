//! The store handle: one writer thread, a small pool of readers.
//!
//! ```text
//! any thread --Store::write(closure)--> writer thread: BEGIN IMMEDIATE,
//!                                       closure, COMMIT or ROLLBACK
//!            <--------- result --------
//! any thread --Store::read(closure)---> a pooled read connection, one
//!                                       read transaction, on the caller's thread
//! ```
//!
//! Why a writer thread and not a mutex around one connection: SQLite has
//! one write lock per file anyway, and a thread that owns the connection
//! makes "every write is one transaction" impossible to forget. Readers do
//! not queue behind writes: in WAL mode they see the last committed state.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};

use rusqlite::{Connection, TransactionBehavior};

use crate::access::{Reader, Writer};
use crate::connection::{open_reader, open_writer};
use crate::error::{Result, StoreError};
use crate::migrate::{self, Migrated};

/// A write job: runs on the writer thread with its connection.
type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// How many idle read connections are kept. More can be open at once;
/// the extra ones are closed when returned.
const IDLE_READERS: usize = 4;

/// The open database. Cheap to clone; every clone talks to the same
/// writer thread. `Send + Sync`, so the daemon can hand it to any thread.
#[derive(Clone)]
pub struct Store {
    shared: Arc<Shared>,
}

struct Shared {
    path: PathBuf,
    /// `None` once the store is closing.
    jobs: Mutex<Option<mpsc::Sender<Job>>>,
    writer: Mutex<Option<JoinHandle<()>>>,
    writer_id: ThreadId,
    readers: Mutex<Vec<Connection>>,
    migrated: Option<Migrated>,
}

/// What the integrity checks found. Both lists empty means healthy.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Health {
    /// Lines of `PRAGMA integrity_check` other than `ok`.
    pub integrity: Vec<String>,
    /// Rows that break a foreign key, as `table` names.
    pub foreign_keys: Vec<String>,
}

impl Health {
    pub fn is_ok(&self) -> bool {
        self.integrity.is_empty() && self.foreign_keys.is_empty()
    }
}

impl Store {
    /// Opens the database file, creating it if needed, and migrates it to
    /// the newest schema (copying it first, see [`Store::migrated`]). The
    /// folder must exist.
    pub fn open(path: &Path) -> Result<Store> {
        let mut conn = open_writer(path)?;
        let migrated = migrate::migrate(&mut conn, path)?;
        conn.execute(
            "INSERT OR IGNORE INTO meta (key, value) VALUES ('created_by', ?1)",
            [concat!("asobia ", env!("CARGO_PKG_VERSION"))],
        )?;

        let (sender, jobs) = mpsc::channel::<Job>();
        let writer = thread::Builder::new()
            .name("asobia-store-writer".into())
            .spawn(move || run_writer(conn, jobs))
            .map_err(|e| StoreError::Setup(format!("cannot start the writer thread: {e}")))?;
        let writer_id = writer.thread().id();
        Ok(Store {
            shared: Arc::new(Shared {
                path: path.to_owned(),
                jobs: Mutex::new(Some(sender)),
                writer: Mutex::new(Some(writer)),
                writer_id,
                readers: Mutex::new(Vec::new()),
                migrated,
            }),
        })
    }

    /// What opening did to the schema: `None` if the file was already at
    /// the newest version.
    pub fn migrated(&self) -> Option<&Migrated> {
        self.shared.migrated.as_ref()
    }

    /// Runs `f` on the writer thread inside one transaction. The changes
    /// are committed if `f` returns `Ok`, rolled back if it returns an
    /// error or panics. Blocks until done.
    pub fn write<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Writer<'_>) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        let (reply, answer) = mpsc::sync_channel(1);
        let job: Job = Box::new(move |conn| {
            // The caller may have stopped waiting; then nobody needs it.
            let _ = reply.send(run_in_transaction(conn, f));
        });
        self.send(job)?;
        answer.recv().map_err(|_| StoreError::WriterGone)?
    }

    /// Runs `f` on this thread with a read connection, inside one read
    /// transaction: everything `f` reads is from one committed state.
    pub fn read<T>(&self, f: impl FnOnce(&Reader<'_>) -> Result<T>) -> Result<T> {
        let mut conn = self.take_reader()?;
        let result = (|| {
            // Deferred: the snapshot is taken at the first read. Dropped
            // without commit; there is nothing to keep.
            let tx = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
            f(&Reader::new(&tx))
        })();
        self.return_reader(conn);
        result
    }

    /// Runs SQLite's integrity and foreign key checks.
    pub fn check(&self) -> Result<Health> {
        self.read(|r| r.health())
    }

    fn send(&self, job: Job) -> Result<()> {
        let jobs = self
            .shared
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match jobs.as_ref() {
            Some(sender) => sender.send(job).map_err(|_| StoreError::WriterGone),
            None => Err(StoreError::WriterGone),
        }
    }

    fn take_reader(&self) -> Result<Connection> {
        let idle = self
            .shared
            .readers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop();
        match idle {
            Some(conn) => Ok(conn),
            None => open_reader(&self.shared.path),
        }
    }

    fn return_reader(&self, conn: Connection) {
        let mut idle = self
            .shared
            .readers
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if idle.len() < IDLE_READERS {
            idle.push(conn);
        }
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        // Closing the channel ends the writer's loop; wait for it so the
        // file is closed when the last handle is gone. Never join from the
        // writer itself (a job that held the last clone).
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(writer) = writer
            && thread::current().id() != self.writer_id
        {
            let _ = writer.join();
        }
    }
}

fn run_writer(mut conn: Connection, jobs: mpsc::Receiver<Job>) {
    for job in jobs {
        job(&mut conn);
    }
}

fn run_in_transaction<T, F>(conn: &mut Connection, f: F) -> Result<T>
where
    F: FnOnce(&Writer<'_>) -> Result<T>,
{
    let outcome = catch_unwind(AssertUnwindSafe(|| -> Result<T> {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = f(&Writer::new(&tx))?;
        tx.commit()?;
        Ok(value)
    }));
    match outcome {
        Ok(result) => result,
        Err(_) => {
            // Unwinding dropped the transaction, which rolls back. Make
            // sure, so the next job does not start inside a dead one.
            if !conn.is_autocommit() {
                let _ = conn.execute_batch("ROLLBACK");
            }
            Err(StoreError::WriterPanicked)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync + Clone>() {}

    #[test]
    fn the_handle_can_be_shared_between_threads() {
        assert_send_sync::<Store>();
    }
}
