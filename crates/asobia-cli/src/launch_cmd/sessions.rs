//! The core's sessions port: the game's launch lock as a locked file in
//! the data folder, and the session rows in `asobia.db` (`asobia-store`).
//!
//! The lock file is `<data folder>/locks/launch-<game>.lock`, held with
//! the OS's file lock for as long as the launch runs. The OS lets go of it
//! when the process ends, however it ends, so a launch that died never
//! blocks the next one; and while one is held, an open session row of the
//! game belongs to it, so only an unheld lock lets the next launch close
//! open rows as stale. `saves restore` and `saves undo` hold the same lock
//! ([`take_game_lock`]): a restore while the game runs, or a launch in the
//! middle of a restore, would mix the game's files with the snapshot's.

use std::fs::{File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};

use asobia_core::launch::{GameId, Playtime, PortError, PortErrorKind, Sessions};
use asobia_saves::GameKey;
use asobia_store::{EndReason, Game, SessionOrigin, Store, StoreError};
use jiff::Timestamp;
use uuid::Uuid;

use crate::outcome::describe;

/// The database file in the data folder (`docs/spec/store.md`).
const DATABASE_FILE: &str = "asobia.db";
const LOCKS_FOLDER: &str = "locks";

/// Why the game's lock was not taken.
pub enum LockRefused {
    /// Another `asobia` process holds it.
    Busy,
    /// The lock file could not be made or locked. Never holds a path.
    Failed(String),
}

/// Takes the game's launch lock; it is held while the returned file is
/// open. Never waits.
pub fn take_game_lock(data_dir: &Path, key: &GameKey) -> Result<File, LockRefused> {
    let folder = data_dir.join(LOCKS_FOLDER);
    let io = |what: &str, e: std::io::Error| {
        LockRefused::Failed(format!("cannot {what} the launch lock: {}", describe(&e)))
    };
    std::fs::create_dir_all(&folder).map_err(|e| io("make the folder of", e))?;
    let file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(folder.join(format!("launch-{key}.lock")))
        .map_err(|e| io("open", e))?;
    match file.try_lock() {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(LockRefused::Busy),
        Err(TryLockError::Error(e)) => Err(io("take", e)),
    }
}

/// One game's sessions.
pub struct StoreSessions {
    data_dir: PathBuf,
    key: GameKey,
    title: String,
    /// Opened on first use.
    store: Option<Store>,
    lock: Option<File>,
}

impl StoreSessions {
    pub fn new(data_dir: &Path, key: GameKey, title: String) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            key,
            title,
            store: None,
            lock: None,
        }
    }

    fn store(&mut self) -> Result<&Store, PortError> {
        if self.store.is_none() {
            std::fs::create_dir_all(&self.data_dir).map_err(|e| {
                PortError::failed(format!("cannot make the data folder: {}", describe(&e)))
            })?;
            let store = Store::open(&self.data_dir.join(DATABASE_FILE)).map_err(store_error)?;
            self.store = Some(store);
        }
        self.store
            .as_ref()
            .ok_or_else(|| PortError::failed("the database is not open"))
    }
}

impl Sessions for StoreSessions {
    fn lock_game(&mut self, _game: &GameId) -> Result<(), PortError> {
        match take_game_lock(&self.data_dir, &self.key) {
            Ok(file) => {
                self.lock = Some(file);
                Ok(())
            }
            Err(LockRefused::Busy) => Err(PortError::new(
                PortErrorKind::Busy,
                "another asobia command holds this game (a launch, a restore or an undo)",
            )),
            Err(LockRefused::Failed(message)) => Err(PortError::failed(message)),
        }
    }

    fn unlock_game(&mut self, _game: &GameId) {
        // Dropping the file lets go of the lock; the file itself stays, so
        // two launches never race over creating it.
        self.lock = None;
    }

    fn close_stale(&mut self, _game: &GameId) -> Result<u64, PortError> {
        let key = self.key.clone();
        self.store()?
            .write(move |w| w.close_open_sessions_of_game(&key))
            .map_err(store_error)
    }

    fn start(&mut self, session: Uuid, _game: &GameId, at: Timestamp) -> Result<(), PortError> {
        let (key, title) = (self.key.clone(), self.title.clone());
        self.store()?
            .write(move |w| {
                w.add_game_if_missing(&Game::new(key.clone(), title, at))?;
                w.start_session(session, &key, None, SessionOrigin::Asobia, at)
            })
            .map_err(store_error)
    }

    fn touch(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError> {
        self.store()?
            .write(move |w| w.touch_session(session, at, played_s))
            .map_err(store_error)
    }

    fn end(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError> {
        self.store()?
            .write(move |w| w.end_session(session, at, played_s, EndReason::Exited))
            .map_err(store_error)
    }

    fn playtime(&mut self, _game: &GameId) -> Result<Playtime, PortError> {
        let key = self.key.clone();
        let totals = self
            .store()?
            .read(|r| r.playtime(&key))
            .map_err(store_error)?;
        Ok(Playtime {
            own_seconds: totals.own_seconds,
            imported_seconds: totals.imported_seconds,
        })
    }
}

/// Store errors never hold a path (`docs/spec/store.md`, "Error codes").
fn store_error(err: StoreError) -> PortError {
    PortError::failed(format!("{} ({})", describe(&err), err.key()))
}
