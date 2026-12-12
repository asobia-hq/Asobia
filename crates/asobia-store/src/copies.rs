//! Copies of a game in a store (`game_copy`), as provider scans report them.
//!
//! A copy is identified by `(provider, account or none, external id)`, so a
//! rescan updates the same row. It also has a number ([`CopyId`]) that
//! sessions point at. A copy a scan no longer reports keeps its row with
//! `removed_at` set, so its sessions keep their link.
//!
//! The columns follow `asobia-api`'s [`CopyRecord`] field by field instead
//! of storing it as one JSON blob: a later change of the contract type must
//! not make old rows unreadable.

use asobia_api::{
    AccountId, AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HostPath, InstallState,
    Installation, LocalAsset, ProviderId, RemoteAsset, SaveRoots, StorePageRef,
};
use asobia_saves::GameKey;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};

use crate::access::{Reader, Writer};
use crate::accounts::check_provider;
use crate::codec::{
    count_from_db, count_to_db, json_from_db, json_to_db, opt_time_from_db, time_from_db,
    time_to_db, word_from_db, word_to_db,
};
use crate::error::{Result, StoreError};

const TABLE: &str = "game_copy";

/// The number of a copy row. Stable for as long as the row exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CopyId(pub i64);

/// A copy as stored.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredCopy {
    pub id: CopyId,
    /// The game card the copy belongs to.
    pub game: GameKey,
    pub provider: ProviderId,
    /// The copy exactly as the last scan reported it.
    pub record: CopyRecord,
    pub first_seen_at: Timestamp,
    pub last_seen_at: Timestamp,
    /// When a scan of the provider first no longer reported it.
    pub removed_at: Option<Timestamp>,
}

fn check_record(provider: &ProviderId, record: &CopyRecord) -> Result<()> {
    check_provider(provider)?;
    if record.external_id.0.is_empty() {
        return Err(StoreError::invalid("external id", "must not be empty"));
    }
    if record.account.as_ref().is_some_and(|a| a.0.is_empty()) {
        return Err(StoreError::invalid("account id", "must not be empty"));
    }
    Ok(())
}

fn install_word(state: &InstallState) -> &'static str {
    match state {
        InstallState::Installed(_) => "installed",
        InstallState::Incomplete(_) => "incomplete",
        InstallState::NotInstalled => "not_installed",
        InstallState::Unavailable => "unavailable",
    }
}

impl Writer<'_> {
    /// Records a copy a scan reported. A new copy gets a row under `game`.
    /// A known one gets every field replaced, `last_seen_at` moved and
    /// `removed_at` cleared; it stays under the game it already belongs to
    /// (the user may have moved it). Returns the copy's number.
    pub fn put_copy(
        &self,
        game: &GameKey,
        provider: &ProviderId,
        record: &CopyRecord,
        seen_at: Timestamp,
    ) -> Result<CopyId> {
        check_record(provider, record)?;
        let existing =
            self.reader()
                .find_copy_id(provider, record.account.as_ref(), &record.external_id)?;
        let id = match existing {
            Some(id) => id,
            None => {
                self.require_game(game)?;
                if let Some(account) = &record.account
                    && self.reader().account(provider, account)?.is_none()
                {
                    return Err(StoreError::NotFound { what: "account" });
                }
                self.insert_copy_identity(game, provider, record, seen_at)?
            }
        };
        self.update_copy_fields(id, record, seen_at)?;
        Ok(id)
    }

    /// Marks every copy of `provider` not seen since `scan_started_at` as
    /// removed at `now`. Call it after a scan that completed. Returns how
    /// many were marked.
    pub fn mark_unseen_copies_removed(
        &self,
        provider: &ProviderId,
        scan_started_at: Timestamp,
        now: Timestamp,
    ) -> Result<u64> {
        let n = self.conn().execute(
            "UPDATE game_copy SET removed_at = ?3
             WHERE provider = ?1 AND last_seen_at < ?2 AND removed_at IS NULL",
            params![provider.0, time_to_db(scan_started_at)?, time_to_db(now)?],
        )?;
        Ok(n as u64)
    }

    /// As [`Writer::mark_unseen_copies_removed`], but a copy whose external
    /// id is in `kept` stays (whatever its account): a complete scan that
    /// could not show those yet (`ScanReport::not_installed_kept`). Returns
    /// how many were marked.
    pub fn mark_unseen_copies_removed_except(
        &self,
        provider: &ProviderId,
        scan_started_at: Timestamp,
        now: Timestamp,
        kept: &[ExternalId],
    ) -> Result<u64> {
        if kept.is_empty() {
            return self.mark_unseen_copies_removed(provider, scan_started_at, now);
        }
        let kept: std::collections::HashSet<&str> = kept.iter().map(|id| id.0.as_str()).collect();
        let unseen: Vec<(i64, String)> = {
            let mut statement = self.conn().prepare(
                "SELECT id, external_id FROM game_copy
                 WHERE provider = ?1 AND last_seen_at < ?2 AND removed_at IS NULL",
            )?;
            let rows = statement
                .query_map(params![provider.0, time_to_db(scan_started_at)?], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?;
            rows.collect::<std::result::Result<_, _>>()?
        };
        let now = time_to_db(now)?;
        let mut marked = 0;
        for (id, external_id) in unseen {
            if !kept.contains(external_id.as_str()) {
                marked += self.conn().execute(
                    "UPDATE game_copy SET removed_at = ?2 WHERE id = ?1",
                    params![id, now],
                )? as u64;
            }
        }
        Ok(marked)
    }

    /// Marks every live copy of `provider` not seen since `scan_started_at`
    /// that has (or had) files, installed, incomplete or unavailable, as
    /// `not_installed`, with its folders, size and build cleared. Never
    /// removes one. Call it after a scan that saw every installed copy but
    /// not every not-installed one (`ScanReport::not_installed_incomplete`).
    /// Returns how many were marked.
    pub fn mark_unseen_copies_not_installed(
        &self,
        provider: &ProviderId,
        scan_started_at: Timestamp,
    ) -> Result<u64> {
        let n = self.conn().execute(
            "UPDATE game_copy SET install_state = 'not_installed', library_dir = NULL,
                 install_dir = NULL, size_bytes = NULL, build = NULL, save_base = NULL
             WHERE provider = ?1 AND last_seen_at < ?2 AND removed_at IS NULL
                 AND install_state <> 'not_installed'",
            params![provider.0, time_to_db(scan_started_at)?],
        )?;
        Ok(n as u64)
    }

    fn insert_copy_identity(
        &self,
        game: &GameKey,
        provider: &ProviderId,
        record: &CopyRecord,
        seen_at: Timestamp,
    ) -> Result<CopyId> {
        let seen = time_to_db(seen_at)?;
        // The other fields are filled right after by update_copy_fields;
        // `not_installed` is the one state that needs no paths.
        self.conn().execute(
            "INSERT INTO game_copy (game_key, provider, account, external_id, kind,
                 install_state, first_seen_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, 'unknown', 'not_installed', ?5, ?5)",
            params![
                game.as_str(),
                provider.0,
                record.account.as_ref().map(|a| &a.0),
                record.external_id.0,
                seen,
            ],
        )?;
        Ok(CopyId(self.conn().last_insert_rowid()))
    }

    fn update_copy_fields(
        &self,
        id: CopyId,
        record: &CopyRecord,
        seen_at: Timestamp,
    ) -> Result<()> {
        let install = record.install.installation();
        let size = install
            .and_then(|i| i.size_bytes)
            .map(|s| count_to_db("size", s))
            .transpose()?;
        self.conn().execute(
            "UPDATE game_copy SET
                 title = ?2, kind = ?3, install_state = ?4, library_dir = ?5, install_dir = ?6,
                 size_bytes = ?7, build = ?8, save_root = ?9, save_base = ?10,
                 store_game_id = ?11, local_assets_json = ?12, store_cloud = ?13,
                 anti_cheat = ?14, parent_external_id = ?15, last_seen_at = ?16,
                 remote_assets_json = ?17, store_page_json = ?18, removed_at = NULL
             WHERE id = ?1",
            params![
                id.0,
                record.title,
                word_to_db("app kind", &record.kind)?,
                install_word(&record.install),
                install.map(|i| i.library.as_str()),
                install.map(|i| i.dir.as_str()),
                size,
                install.and_then(|i| i.build.as_deref()),
                record.save_roots.root.as_ref().map(HostPath::as_str),
                record.save_roots.base.as_ref().map(HostPath::as_str),
                record.save_roots.store_game_id,
                json_to_db("local assets", &record.local_assets)?,
                record.cloud.store_cloud,
                record.flags.anti_cheat,
                record.flags.parent.as_ref().map(|p| &p.0),
                time_to_db(seen_at)?,
                json_to_db("remote assets", &record.remote_assets)?,
                record
                    .store_page
                    .as_ref()
                    .map(|page| json_to_db("store page", page))
                    .transpose()?,
            ],
        )?;
        Ok(())
    }
}

const COLUMNS: &str = "id, game_key, provider, account, external_id, title, kind, install_state,
    library_dir, install_dir, size_bytes, build, save_root, save_base, store_game_id,
    local_assets_json, store_cloud, anti_cheat, parent_external_id,
    first_seen_at, last_seen_at, removed_at, remote_assets_json, store_page_json";

/// A copy row as SQLite gives it, before the checks of [`RawCopy::into_copy`].
struct RawCopy {
    id: i64,
    game_key: String,
    provider: String,
    account: Option<String>,
    external_id: String,
    title: Option<String>,
    kind: String,
    install_state: String,
    library_dir: Option<String>,
    install_dir: Option<String>,
    size_bytes: Option<i64>,
    build: Option<String>,
    save_root: Option<String>,
    save_base: Option<String>,
    store_game_id: Option<String>,
    local_assets_json: String,
    store_cloud: Option<bool>,
    anti_cheat: Option<bool>,
    parent_external_id: Option<String>,
    first_seen_at: i64,
    last_seen_at: i64,
    removed_at: Option<i64>,
    remote_assets_json: String,
    store_page_json: Option<String>,
}

impl RawCopy {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<RawCopy> {
        Ok(RawCopy {
            id: row.get(0)?,
            game_key: row.get(1)?,
            provider: row.get(2)?,
            account: row.get(3)?,
            external_id: row.get(4)?,
            title: row.get(5)?,
            kind: row.get(6)?,
            install_state: row.get(7)?,
            library_dir: row.get(8)?,
            install_dir: row.get(9)?,
            size_bytes: row.get(10)?,
            build: row.get(11)?,
            save_root: row.get(12)?,
            save_base: row.get(13)?,
            store_game_id: row.get(14)?,
            local_assets_json: row.get(15)?,
            store_cloud: row.get(16)?,
            anti_cheat: row.get(17)?,
            parent_external_id: row.get(18)?,
            first_seen_at: row.get(19)?,
            last_seen_at: row.get(20)?,
            removed_at: row.get(21)?,
            remote_assets_json: row.get(22)?,
            store_page_json: row.get(23)?,
        })
    }

    fn installation(&mut self) -> Result<Installation> {
        match (self.library_dir.take(), self.install_dir.take()) {
            (Some(library), Some(dir)) => Ok(Installation {
                library: HostPath::new(library),
                dir: HostPath::new(dir),
                size_bytes: self
                    .size_bytes
                    .map(|s| count_from_db(TABLE, s))
                    .transpose()?,
                build: self.build.take(),
            }),
            _ => Err(StoreError::bad_row(TABLE, "installed without folders")),
        }
    }

    fn install_state(&mut self) -> Result<InstallState> {
        Ok(match self.install_state.as_str() {
            "installed" => InstallState::Installed(self.installation()?),
            "incomplete" => InstallState::Incomplete(self.installation()?),
            "not_installed" => InstallState::NotInstalled,
            "unavailable" => InstallState::Unavailable,
            other => {
                return Err(StoreError::bad_row(
                    TABLE,
                    format!("unknown install state {other}"),
                ));
            }
        })
    }

    fn into_copy(mut self) -> Result<StoredCopy> {
        let install = self.install_state()?;
        let local_assets: Vec<LocalAsset> = json_from_db(TABLE, &self.local_assets_json)?;
        let remote_assets: Vec<RemoteAsset> = json_from_db(TABLE, &self.remote_assets_json)?;
        let kind: AppKind = word_from_db(TABLE, self.kind)?;
        Ok(StoredCopy {
            id: CopyId(self.id),
            game: GameKey::new(self.game_key).map_err(|e| StoreError::bad_row(TABLE, e))?,
            provider: ProviderId(self.provider),
            record: CopyRecord {
                external_id: ExternalId(self.external_id),
                account: self.account.map(AccountId),
                title: self.title,
                kind,
                install,
                save_roots: SaveRoots {
                    root: self.save_root.map(HostPath::new),
                    base: self.save_base.map(HostPath::new),
                    store_game_id: self.store_game_id,
                },
                local_assets,
                remote_assets,
                // Only a hint for the About tab: a value this build cannot read is none,
                // not a copy that cannot be read.
                store_page: self
                    .store_page_json
                    .as_deref()
                    .and_then(|text| serde_json::from_str::<StorePageRef>(text).ok()),
                // Not kept: the daemon holds the last scan's (`providers.md`, "Store art").
                store_art: None,
                cloud: CloudInfo {
                    store_cloud: self.store_cloud,
                    ..CloudInfo::default()
                },
                flags: CopyFlags {
                    anti_cheat: self.anti_cheat,
                    parent: self.parent_external_id.map(ExternalId),
                },
            },
            first_seen_at: time_from_db(TABLE, self.first_seen_at)?,
            last_seen_at: time_from_db(TABLE, self.last_seen_at)?,
            removed_at: opt_time_from_db(TABLE, self.removed_at)?,
        })
    }
}

impl Reader<'_> {
    pub fn copy(&self, id: CopyId) -> Result<Option<StoredCopy>> {
        self.conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM game_copy WHERE id = ?1"),
                [id.0],
                RawCopy::from_row,
            )
            .optional()?
            .map(RawCopy::into_copy)
            .transpose()
    }

    /// The copy a store calls by these ids, if there is a row for it.
    pub fn find_copy(
        &self,
        provider: &ProviderId,
        account: Option<&AccountId>,
        external_id: &ExternalId,
    ) -> Result<Option<StoredCopy>> {
        match self.find_copy_id(provider, account, external_id)? {
            Some(id) => self.copy(id),
            None => Ok(None),
        }
    }

    /// The copies of one game, oldest row first.
    pub fn copies_of_game(&self, game: &GameKey) -> Result<Vec<StoredCopy>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM game_copy WHERE game_key = ?1 ORDER BY id"
        ))?;
        let raws = stmt
            .query_map([game.as_str()], RawCopy::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(RawCopy::into_copy).collect()
    }

    fn find_copy_id(
        &self,
        provider: &ProviderId,
        account: Option<&AccountId>,
        external_id: &ExternalId,
    ) -> Result<Option<CopyId>> {
        // The same expression as the unique index, so the index is used.
        Ok(self
            .conn()
            .query_row(
                "SELECT id FROM game_copy
                 WHERE provider = ?1 AND ifnull(account, '') = ifnull(?2, '') AND external_id = ?3",
                params![provider.0, account.map(|a| &a.0), external_id.0],
                |r| r.get(0),
            )
            .optional()?
            .map(CopyId))
    }
}
