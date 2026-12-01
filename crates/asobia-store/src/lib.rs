//! The SQLite index of Asobia: the library (games, copies, accounts),
//! save rules, play sessions, settings, and an index of the snapshot vault.
//!
//! The vault is the source of truth for saves; this database is an index
//! and can be deleted and rebuilt from the vault. What it holds, what it
//! never holds, the schema, migrations and crash behaviour are described
//! in `docs/spec/store.md`.
//!
//! # How it is used
//!
//! ```no_run
//! # fn main() -> Result<(), asobia_store::StoreError> {
//! use asobia_store::{Game, Store};
//! # let path = std::path::Path::new("asobia.db");
//! # let key = asobia_saves::GameKey::new("local-x").map_err(|e| asobia_store::StoreError::Setup(e.to_string()))?;
//! let store = Store::open(path)?;          // migrates if needed
//! let now = jiff::Timestamp::now();
//! let game = Game::new(key.clone(), "My Game", now);
//! store.write(move |w| w.put_game(&game))?; // one transaction, writer thread
//! let back = store.read(|r| r.game(&key))?; // any thread, consistent read
//! # let _ = back;
//! # Ok(())
//! # }
//! ```
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | `store` | [`Store`]: the writer thread and the reader pool |
//! | `access` | [`Reader`] and [`Writer`], which each table module extends |
//! | `connection` | connection settings: WAL, foreign keys, busy timeout |
//! | `migrate` | numbered migrations in `migrations/`, the copy before migrating |
//! | `codec` | how times, ids, enum words and JSON become column values |
//! | `games` | [`Game`]: library cards and their external ids |
//! | `accounts` | [`StoredAccount`]: store accounts on this computer |
//! | `copies` | [`StoredCopy`]: a game in a store, as scans report it |
//! | `save_rules` | [`SaveConfig`]: where a game's saves are |
//! | `snapshots` | [`SnapshotRow`]: one row per manifest in the vault |
//! | `rebuild` | [`VaultIndex`]: rebuilding and syncing the snapshot index |
//! | `sessions` | [`Session`] and [`Playtime`] |
//! | `restores` | [`RestoreRecord`]: restores that ran, for undo |
//! | `settings` | key and JSON value |
//! | `import_cli` | [`CliData`]: the command line's `games.json` and `restores.json` |
//!
//! Every table module adds its own `impl Reader` and `impl Writer` block:
//! plain SQL, no ORM, typed errors.

#![forbid(unsafe_code)]

mod access;
mod accounts;
mod codec;
mod connection;
mod copies;
mod error;
mod games;
mod import_cli;
mod migrate;
mod rebuild;
mod restores;
mod save_rules;
mod sessions;
mod settings;
mod snapshots;
mod store;

pub use access::{Reader, Writer};
pub use accounts::StoredAccount;
pub use copies::{CopyId, StoredCopy};
pub use error::{Result, StoreError};
pub use games::{Game, sort_title};
pub use import_cli::{CliData, CliGame, CliRestore, ImportReport};
pub use migrate::{Migrated, SCHEMA_VERSION};
pub use rebuild::{IndexProblem, ProblemKind, SyncReport, VaultIndex};
pub use restores::{RestoreRecord, RestoreState};
pub use save_rules::SaveConfig;
pub use sessions::{
    EndReason, ImportedPlaytime, MAX_SESSION_SECONDS, Playtime, Session, SessionOrigin,
    SessionTotals,
};
pub use snapshots::{IndexGeneration, SnapshotRow};
pub use store::{Health, Store};
