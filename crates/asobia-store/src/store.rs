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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::{Duration, Instant};

use rusqlite::{Connection, TransactionBehavior};

use crate::access::{Reader, Writer};
use crate::connection::{BUSY_TIMEOUT, open_reader, open_writer};
use crate::error::{Result, StoreError};
use crate::migrate::{self, Migrated};

/// A write job: runs on the writer thread with its connection.
type Job = Box<dyn FnOnce(&mut Connection) + Send>;

/// How many idle read connections are kept. More can be open at once;
/// the extra ones are closed when returned.
const IDLE_READERS: usize = 4;

/// The first and the longest pause between tries while another process
/// holds the file during open.
const FIRST_RETRY: Duration = Duration::from_millis(5);
const LONGEST_RETRY: Duration = Duration::from_millis(200);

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
    closed: AtomicBool,
    /// The generations that syncs still running started from (one entry
    /// per sync). Tombstones newer than the oldest are kept.
    syncs: Mutex<Vec<i64>>,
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
    ///
    /// A file that is not an Asobia database is refused before anything
    /// in it changes. While another process holds the file (it is creating
    /// or migrating it), opening waits and tries again, for up to the busy
    /// timeout.
    pub fn open(path: &Path) -> Result<Store> {
        let (conn, migrated) = retry_while_busy(|| {
            let mut conn = open_writer(path)?;
            let migrated = migrate::migrate(&mut conn, path)?;
            Ok((conn, migrated))
        })
        .map_err(not_a_database_is_not_ours)?;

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
                closed: AtomicBool::new(false),
                syncs: Mutex::new(Vec::new()),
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
    ///
    /// Called from inside a write closure it fails with `NestedWrite`
    /// instead of waiting for itself forever; use the [`Writer`] the
    /// closure was given.
    pub fn write<T, F>(&self, f: F) -> Result<T>
    where
        F: FnOnce(&Writer<'_>) -> Result<T> + Send + 'static,
        T: Send + 'static,
    {
        if thread::current().id() == self.shared.writer_id {
            return Err(StoreError::NestedWrite);
        }
        self.check_open()?;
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
        self.check_open()?;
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

    /// Closes the store for every clone: lets the write in progress
    /// finish, stops the writer and closes the file. Later calls on any
    /// clone fail with `Closed`. Dropping the last clone does the same
    /// without being asked.
    pub fn close(self) -> Result<()> {
        if thread::current().id() == self.shared.writer_id {
            return Err(StoreError::NestedWrite);
        }
        self.shared.shut_down();
        Ok(())
    }

    /// [`Store::close`], but waits at most `within` for the write in
    /// progress (a disk that does not answer can hold a commit for ever).
    /// No new work is taken either way. `Ok(false)`: the writer did not end
    /// in time and is let go; it closes the file whenever its write ends.
    pub fn close_within(self, within: Duration) -> Result<bool> {
        if thread::current().id() == self.shared.writer_id {
            return Err(StoreError::NestedWrite);
        }
        Ok(self.shared.shut_down_within(Some(within)))
    }

    fn check_open(&self) -> Result<()> {
        if self.shared.closed.load(Ordering::Acquire) {
            Err(StoreError::Closed)
        } else {
            Ok(())
        }
    }

    fn send(&self, job: Job) -> Result<()> {
        let jobs = self
            .shared
            .jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match jobs.as_ref() {
            Some(sender) => sender.send(job).map_err(|_| StoreError::WriterGone),
            None => Err(StoreError::Closed),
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
        // After close, a read that was running keeps nothing open.
        if idle.len() < IDLE_READERS && !self.shared.closed.load(Ordering::Acquire) {
            idle.push(conn);
        }
    }
}

/// A sync in progress, registered so that tombstones it may need are not
/// pruned. Unregisters itself when dropped, also on an error.
pub(crate) struct SyncSlot {
    store: Store,
    since: i64,
}

impl Store {
    pub(crate) fn begin_sync(&self, since: i64) -> SyncSlot {
        self.shared
            .syncs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(since);
        SyncSlot {
            store: self.clone(),
            since,
        }
    }

    /// The oldest generation a running sync of this process started from.
    pub(crate) fn oldest_sync(&self) -> Option<i64> {
        self.shared
            .syncs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .copied()
            .min()
    }
}

impl Drop for SyncSlot {
    fn drop(&mut self) {
        let mut syncs = self
            .store
            .shared
            .syncs
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(at) = syncs.iter().position(|s| *s == self.since) {
            syncs.swap_remove(at);
        }
    }
}

/// SQLite says "not a database" when the file's header is not SQLite's
/// (a text file, another format), already while preparing the first
/// statement. That file is not ours. A file of ours that is damaged
/// behind a good header gives other errors and stays `Sqlite`.
fn not_a_database_is_not_ours(e: StoreError) -> StoreError {
    match &e {
        StoreError::Sqlite(s)
            if s.sqlite_error_code() == Some(rusqlite::ErrorCode::NotADatabase) =>
        {
            StoreError::NotAsobia
        }
        _ => e,
    }
}

/// Runs `attempt` again while it fails because another connection holds
/// the file, with growing pauses, until the busy timeout has passed.
fn retry_while_busy<T>(mut attempt: impl FnMut() -> Result<T>) -> Result<T> {
    let deadline = Instant::now() + BUSY_TIMEOUT;
    let mut pause = FIRST_RETRY;
    loop {
        match attempt() {
            Err(e) if e.is_busy() && Instant::now() + pause < deadline => {
                thread::sleep(pause);
                pause = (pause * 2).min(LONGEST_RETRY);
            }
            result => return result,
        }
    }
}

impl Shared {
    /// Stops the writer and closes every connection. Safe to call twice.
    fn shut_down(&self) {
        self.shut_down_within(None);
    }

    /// [`Shared::shut_down`], waiting for the writer at most `within` (all
    /// the time it takes with `None`). False when the writer was let go.
    fn shut_down_within(&self, within: Option<Duration>) -> bool {
        self.closed.store(true, Ordering::Release);
        // Closing the channel ends the writer's loop after the job in
        // progress; wait for it, so the file is closed when this returns.
        // Never join from the writer itself (a job that held the last
        // clone).
        self.jobs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let writer = self
            .writer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        let mut ended = true;
        if let Some(writer) = writer
            && thread::current().id() != self.writer_id
        {
            match within {
                None => {
                    let _ = writer.join();
                }
                Some(within) => {
                    let until = std::time::Instant::now() + within;
                    while !writer.is_finished() && std::time::Instant::now() < until {
                        thread::sleep(Duration::from_millis(10));
                    }
                    if writer.is_finished() {
                        let _ = writer.join();
                    } else {
                        // Let go: it ends with its write, nobody waits for it.
                        ended = false;
                    }
                }
            }
        }
        self.readers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        ended
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        self.shut_down();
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

    #[test]
    fn busy_errors_are_retried_and_others_are_not() {
        let busy = || {
            StoreError::Sqlite(rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY),
                None,
            ))
        };
        let mut tries = 0;
        let result = retry_while_busy(|| {
            tries += 1;
            if tries < 3 { Err(busy()) } else { Ok(tries) }
        });
        assert_eq!(result.ok(), Some(3));

        let mut tries = 0;
        let result: Result<()> = retry_while_busy(|| {
            tries += 1;
            Err(StoreError::NotAsobia)
        });
        assert!(matches!(result, Err(StoreError::NotAsobia)));
        assert_eq!(tries, 1);
    }
}
