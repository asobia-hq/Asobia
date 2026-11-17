//! Errors of the store, as stable codes.
//!
//! Messages never carry a path or a user's text: the database file lives
//! in the user's profile, and rows hold titles and account names.

use asobia_saves::SavesError;

/// Why a store call failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    /// SQLite itself failed (a full disk, a locked file, a broken file).
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),

    /// The file was made by a newer Asobia. Nothing was changed.
    #[error("the database has schema version {found}; this build knows up to {known}")]
    NewerSchema { found: i64, known: i64 },

    /// The file is an SQLite database, but not one of Asobia's.
    #[error("the file is not an Asobia database")]
    NotAsobia,

    /// A migration failed; the file stays at version `from`.
    #[error("migration to version {to} failed: {source}")]
    Migration {
        to: i64,
        #[source]
        source: rusqlite::Error,
    },

    /// The copy of the file before migrating could not be made, so the
    /// migration did not run.
    #[error("could not copy the database before migrating: {0}")]
    Backup(String),

    /// The connection could not be set up as the store needs it (WAL
    /// refused, a path that is not UTF-8).
    #[error("the database cannot be set up: {0}")]
    Setup(String),

    /// The row a call names does not exist.
    #[error("{what} not found")]
    NotFound { what: &'static str },

    /// A value the caller passed breaks a rule of the store.
    #[error("invalid {what}: {reason}")]
    Invalid { what: &'static str, reason: String },

    /// A row in the file does not read back as the type it should be.
    #[error("a row of {table} cannot be read: {reason}")]
    BadRow { table: &'static str, reason: String },

    /// The game still has snapshot rows; its snapshots are in the vault.
    #[error("the game still has snapshots")]
    GameHasSnapshots,

    /// The writer thread is gone (the store is closing).
    #[error("the database writer has stopped")]
    WriterGone,

    /// A write closure panicked. Its transaction was rolled back and the
    /// writer goes on.
    #[error("a database write failed unexpectedly and was rolled back")]
    WriterPanicked,

    /// Reading a file next to the database failed (the command line's
    /// files when importing them).
    #[error("could not {action} {file}: {source}")]
    Io {
        action: &'static str,
        /// A file name, never a full path.
        file: &'static str,
        #[source]
        source: std::io::Error,
    },

    /// Reading the vault failed as a whole.
    #[error("vault: {0}")]
    Vault(#[from] SavesError),

    /// `Store::write` was called from inside a write closure. It would
    /// wait for itself forever.
    #[error("a database write was started from inside another write")]
    NestedWrite,

    /// The store was closed with `Store::close`.
    #[error("the database is closed")]
    Closed,

    /// The account still has copies.
    #[error("the account still has copies")]
    AccountInUse,

    /// A row with this id already exists.
    #[error("{what} already exists")]
    Duplicate { what: &'static str },

    /// A snapshot of another vault than the one the index mirrors.
    #[error("the snapshot belongs to another vault")]
    OtherVault,

    /// A migration that rebuilds tables would leave rows that break a
    /// foreign key. It was rolled back; the file stays at the old version.
    #[error("migration to version {to} would break foreign keys")]
    MigrationBrokeKeys { to: i64 },

    /// An `IndexGeneration` taken from another database file was given to
    /// this one. Generations only compare within one file.
    #[error("the index generation belongs to another database")]
    OtherDatabase,

    /// An external id with an empty namespace (`"": "123"`). A game's ids
    /// need a name for what they are (`steam`, `gog`).
    #[error("an external id has an empty namespace")]
    BadExternalId,
}

impl StoreError {
    /// The numeric code (11xx: the store, inside the core's 1xxx range).
    pub fn code(&self) -> i32 {
        match self {
            StoreError::Sqlite(_) => 1101,
            StoreError::NewerSchema { .. } => 1102,
            StoreError::NotAsobia => 1103,
            StoreError::Migration { .. } => 1104,
            StoreError::Backup(_) => 1105,
            StoreError::Setup(_) => 1106,
            StoreError::NotFound { .. } => 1107,
            StoreError::Invalid { .. } => 1108,
            StoreError::BadRow { .. } => 1109,
            StoreError::GameHasSnapshots => 1110,
            StoreError::WriterGone => 1111,
            StoreError::WriterPanicked => 1112,
            StoreError::Io { .. } => 1113,
            StoreError::Vault(_) => 1114,
            StoreError::NestedWrite => 1115,
            StoreError::Closed => 1116,
            StoreError::AccountInUse => 1117,
            StoreError::Duplicate { .. } => 1118,
            StoreError::OtherVault => 1119,
            StoreError::MigrationBrokeKeys { .. } => 1120,
            StoreError::OtherDatabase => 1121,
            StoreError::BadExternalId => 1122,
        }
    }

    /// The stable machine key, also the translation key.
    pub fn key(&self) -> &'static str {
        match self {
            StoreError::Sqlite(_) => "store.sqlite",
            StoreError::NewerSchema { .. } => "store.newer_schema",
            StoreError::NotAsobia => "store.not_asobia",
            StoreError::Migration { .. } => "store.migration",
            StoreError::Backup(_) => "store.backup",
            StoreError::Setup(_) => "store.setup",
            StoreError::NotFound { .. } => "store.not_found",
            StoreError::Invalid { .. } => "store.invalid",
            StoreError::BadRow { .. } => "store.bad_row",
            StoreError::GameHasSnapshots => "store.game_has_snapshots",
            StoreError::WriterGone => "store.writer_gone",
            StoreError::WriterPanicked => "store.writer_panicked",
            StoreError::Io { .. } => "store.io",
            StoreError::Vault(_) => "store.vault",
            StoreError::NestedWrite => "store.nested_write",
            StoreError::Closed => "store.closed",
            StoreError::AccountInUse => "store.account_in_use",
            StoreError::Duplicate { .. } => "store.duplicate",
            StoreError::OtherVault => "store.other_vault",
            StoreError::MigrationBrokeKeys { .. } => "store.migration_broke_keys",
            StoreError::OtherDatabase => "store.other_database",
            StoreError::BadExternalId => "store.bad_external_id",
        }
    }

    /// Another connection (another process) holds the lock right now:
    /// trying again a little later can work.
    pub fn is_busy(&self) -> bool {
        let sqlite = match self {
            StoreError::Sqlite(e) | StoreError::Migration { source: e, .. } => e,
            _ => return false,
        };
        matches!(
            sqlite.sqlite_error_code(),
            Some(rusqlite::ErrorCode::DatabaseBusy | rusqlite::ErrorCode::DatabaseLocked)
        )
    }

    /// The error is about one item (a value the store cannot keep, a row
    /// that breaks a constraint), not about the database as a whole. Bulk
    /// operations (sync, import) skip such an item and go on; any other
    /// error stops them.
    pub(crate) fn is_item_error(&self) -> bool {
        match self {
            StoreError::Invalid { .. } | StoreError::BadRow { .. } | StoreError::BadExternalId => {
                true
            }
            StoreError::Sqlite(e) => matches!(
                e.sqlite_error_code(),
                Some(rusqlite::ErrorCode::ConstraintViolation)
            ),
            _ => false,
        }
    }

    pub(crate) fn invalid(what: &'static str, reason: impl Into<String>) -> Self {
        StoreError::Invalid {
            what,
            reason: reason.into(),
        }
    }

    pub(crate) fn bad_row(table: &'static str, reason: impl ToString) -> Self {
        StoreError::BadRow {
            table,
            reason: reason.to_string(),
        }
    }
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;
