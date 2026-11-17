//! The snapshot index (`snapshot`): one row per manifest in the vault.
//!
//! A row is a summary of its manifest, made by one function,
//! [`SnapshotRow::from_manifest`]. The normal path ([`Writer::record_snapshot`],
//! right after the manifest is written) and the rebuild (`rebuild.rs`) both
//! use it, so a rebuild gives exactly the rows the normal path wrote.
//!
//! Every write to a row stamps it with a new generation number
//! (`meta.snapshot_generation`). A sync remembers the generation from
//! before it read the vault and never removes or changes a row stamped
//! later: that row knows more than the sync's reading of the vault.

use std::collections::BTreeMap;

use asobia_saves::{GameInfo, GameKey, ManifestRef, SnapshotKind, SnapshotManifest};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};
use uuid::Uuid;

use crate::access::{Reader, Writer};
use crate::codec::{
    count_from_db, count_to_db, json_from_db, json_to_db, opt_time_from_db, opt_time_to_db,
    opt_uuid_from_db, time_from_db, time_to_db, uuid_from_db, word_from_db, word_to_db,
};
use crate::error::{Result, StoreError};
use crate::games::Game;

const TABLE: &str = "snapshot";
const GENERATION: &str = "snapshot_generation";

/// One snapshot, as the index knows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotRow {
    /// The manifest's id.
    pub id: Uuid,
    pub game: GameKey,
    /// The manifest's file name in `snapshots/<game>/`.
    pub file_name: String,
    pub device: Uuid,
    pub created_at: Timestamp,
    pub kind: SnapshotKind,
    pub session: Option<Uuid>,
    pub parent: Option<Uuid>,
    pub label: Option<String>,
    pub complete: bool,
    /// Stored files.
    pub file_count: u64,
    /// Their size, uncompressed.
    pub bytes: u64,
    /// Files that should have been stored and were not.
    pub failed_count: u64,
    /// A pin in the vault keeps it from retention.
    pub pinned: bool,
    pub context: BTreeMap<String, String>,
    /// The last time a check found the saves equal to this snapshot.
    /// Database only: a rebuild cannot bring it back.
    pub verified_at: Option<Timestamp>,
    /// Since when a sync has found the manifest there but unreadable
    /// (locked by another program, damaged). Database only.
    pub unreadable_at: Option<Timestamp>,
}

/// Where the index was before a sync started reading the vault. Rows
/// written after it are newer than that reading.
///
/// Tied to its database file: `instance` is `meta.instance_id`, made once
/// per file. A generation of another file is refused (`OtherDatabase`),
/// because generation numbers only compare within one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IndexGeneration {
    pub(crate) instance: Uuid,
    pub(crate) value: i64,
}

const INSTANCE: &str = "instance_id";

impl SnapshotRow {
    /// The row for a manifest. The only place a manifest becomes a row.
    pub fn from_manifest(manifest: &SnapshotManifest, pinned: bool) -> SnapshotRow {
        SnapshotRow {
            id: manifest.id,
            game: manifest.game.key.clone(),
            file_name: manifest.file_name(),
            device: manifest.device,
            created_at: manifest.created_at,
            kind: manifest.kind,
            session: manifest.session,
            parent: manifest.parent,
            label: manifest.label.clone(),
            complete: manifest.complete,
            file_count: manifest.entries.len() as u64,
            bytes: manifest
                .entries
                .iter()
                .fold(0u64, |sum, e| sum.saturating_add(e.size)),
            failed_count: manifest
                .skipped
                .iter()
                .filter(|s| s.reason.is_failure())
                .count() as u64,
            pinned,
            context: manifest.context.clone(),
            verified_at: None,
            unreadable_at: None,
        }
    }

    /// Where its manifest is in the vault.
    pub fn manifest_ref(&self) -> ManifestRef {
        ManifestRef {
            game: self.game.clone(),
            file_name: self.file_name.clone(),
        }
    }

    /// Whether two rows say the same about the vault: equal in everything
    /// but what only the database knows.
    pub(crate) fn same_in_vault(&self, other: &SnapshotRow) -> bool {
        let vault_part = |row: &SnapshotRow| SnapshotRow {
            verified_at: None,
            unreadable_at: None,
            ..row.clone()
        };
        vault_part(self) == vault_part(other)
    }
}

impl Writer<'_> {
    /// Indexes a snapshot that was just written to `vault`. The game row is
    /// added if missing (as the manifest names it). Recording the same
    /// manifest twice changes nothing.
    ///
    /// Refused with `OtherVault` if the index mirrors another vault; the
    /// first snapshot recorded into an empty index ties it to `vault`.
    pub fn record_snapshot(
        &self,
        vault: Uuid,
        manifest: &SnapshotManifest,
        now: Timestamp,
    ) -> Result<()> {
        match self.reader().indexed_vault()? {
            Some(indexed) if indexed != vault => return Err(StoreError::OtherVault),
            Some(_) => {}
            None => self.set_indexed_vault(vault)?,
        }
        self.ensure_vault_game(&manifest.game, now)?;
        let pinned = self
            .reader()
            .snapshot(manifest.id)?
            .is_some_and(|r| r.pinned);
        let generation = self.next_generation()?;
        self.put_snapshot_row(&SnapshotRow::from_manifest(manifest, pinned), generation)
    }

    /// Mirrors a pin or unpin made in the vault.
    pub fn set_snapshot_pinned(&self, id: Uuid, pinned: bool) -> Result<()> {
        let generation = self.next_generation()?;
        self.update_one(
            "UPDATE snapshot SET pinned = ?2, recorded_gen = ?3 WHERE id = ?1",
            params![id.to_string(), pinned, generation],
        )
    }

    /// Notes that a check found the saves equal to this snapshot.
    pub fn set_snapshot_verified(&self, id: Uuid, at: Timestamp) -> Result<()> {
        self.update_one(
            "UPDATE snapshot SET verified_at = ?2 WHERE id = ?1",
            params![id.to_string(), time_to_db(at)?],
        )
    }

    /// Drops the row of a snapshot whose manifest left the vault (retention
    /// moved it to the quarantine). Returns whether there was a row.
    ///
    /// Leaves a tombstone with a new generation, so a sync that read the
    /// vault before this does not add the row back.
    pub fn forget_snapshot(&self, id: Uuid) -> Result<bool> {
        let n = self
            .conn()
            .execute("DELETE FROM snapshot WHERE id = ?1", [id.to_string()])?;
        if n == 0 {
            return Ok(false);
        }
        let generation = self.next_generation()?;
        self.conn().execute(
            "INSERT INTO snapshot_tombstone (id, forgotten_gen) VALUES (?1, ?2)
             ON CONFLICT (id) DO UPDATE SET forgotten_gen = excluded.forgotten_gen",
            params![id.to_string(), generation],
        )?;
        Ok(true)
    }

    /// Deletes the tombstones no running sync can need: those of
    /// generation `upto` and older. `upto` is the oldest generation a sync
    /// still running started from. Returns how many went.
    pub fn prune_tombstones(&self, upto: IndexGeneration) -> Result<u64> {
        self.reader().check_generation(upto)?;
        let n = self.conn().execute(
            "DELETE FROM snapshot_tombstone WHERE forgotten_gen <= ?1",
            [upto.value],
        )?;
        Ok(n as u64)
    }

    /// Adds the game row for a game the vault knows, if it has none.
    pub(crate) fn ensure_vault_game(&self, info: &GameInfo, now: Timestamp) -> Result<bool> {
        self.add_game_if_missing(&Game::from_vault(info, now))
    }

    /// A new generation number for the rows about to be written.
    pub(crate) fn next_generation(&self) -> Result<i64> {
        let next = self.reader().generation_value()? + 1;
        self.set_meta(GENERATION, &next.to_string())?;
        Ok(next)
    }

    /// Inserts the row, or updates every column the vault decides.
    /// `verified_at` is kept; `unreadable_at` is cleared (the manifest was
    /// just read).
    pub(crate) fn put_snapshot_row(&self, row: &SnapshotRow, generation: i64) -> Result<()> {
        self.conn().execute(
            "INSERT INTO snapshot (id, game_key, file_name, device, created_at, kind, session,
                 parent, label, complete, file_count, bytes, failed_count, pinned,
                 context_json, verified_at, unreadable_at, recorded_gen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
                 NULL, ?17)
             ON CONFLICT (id) DO UPDATE SET
                 game_key = excluded.game_key, file_name = excluded.file_name,
                 device = excluded.device, created_at = excluded.created_at,
                 kind = excluded.kind, session = excluded.session, parent = excluded.parent,
                 label = excluded.label, complete = excluded.complete,
                 file_count = excluded.file_count, bytes = excluded.bytes,
                 failed_count = excluded.failed_count, pinned = excluded.pinned,
                 context_json = excluded.context_json, unreadable_at = NULL,
                 recorded_gen = excluded.recorded_gen",
            params![
                row.id.to_string(),
                row.game.as_str(),
                row.file_name,
                row.device.to_string(),
                time_to_db(row.created_at)?,
                word_to_db("snapshot kind", &row.kind)?,
                row.session.map(|s| s.to_string()),
                row.parent.map(|p| p.to_string()),
                row.label,
                row.complete,
                count_to_db("file count", row.file_count)?,
                count_to_db("bytes", row.bytes)?,
                count_to_db("failed count", row.failed_count)?,
                row.pinned,
                json_to_db("context", &row.context)?,
                opt_time_to_db(row.verified_at)?,
                generation,
            ],
        )?;
        // The snapshot is back (its manifest was moved back from the
        // quarantine): its old tombstone no longer means anything.
        self.conn().execute(
            "DELETE FROM snapshot_tombstone WHERE id = ?1",
            [row.id.to_string()],
        )?;
        Ok(())
    }

    /// Notes that the row's manifest is there but could not be read. The
    /// first time is kept.
    pub(crate) fn mark_snapshot_unreadable(&self, id: Uuid, now: Timestamp) -> Result<()> {
        self.conn().execute(
            "UPDATE snapshot SET unreadable_at = ifnull(unreadable_at, ?2) WHERE id = ?1",
            params![id.to_string(), time_to_db(now)?],
        )?;
        Ok(())
    }

    fn update_one(&self, sql: &str, params: impl rusqlite::Params) -> Result<()> {
        match self.conn().execute(sql, params)? {
            0 => Err(StoreError::NotFound { what: "snapshot" }),
            _ => Ok(()),
        }
    }
}

const COLUMNS: &str = "id, game_key, file_name, device, created_at, kind, session, parent,
    label, complete, file_count, bytes, failed_count, pinned, context_json, verified_at,
    unreadable_at, recorded_gen";

struct RawSnapshot {
    id: String,
    game_key: String,
    file_name: String,
    device: String,
    created_at: i64,
    kind: String,
    session: Option<String>,
    parent: Option<String>,
    label: Option<String>,
    complete: bool,
    file_count: i64,
    bytes: i64,
    failed_count: i64,
    pinned: bool,
    context_json: String,
    verified_at: Option<i64>,
    unreadable_at: Option<i64>,
    recorded_gen: i64,
}

impl RawSnapshot {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<RawSnapshot> {
        Ok(RawSnapshot {
            id: row.get(0)?,
            game_key: row.get(1)?,
            file_name: row.get(2)?,
            device: row.get(3)?,
            created_at: row.get(4)?,
            kind: row.get(5)?,
            session: row.get(6)?,
            parent: row.get(7)?,
            label: row.get(8)?,
            complete: row.get(9)?,
            file_count: row.get(10)?,
            bytes: row.get(11)?,
            failed_count: row.get(12)?,
            pinned: row.get(13)?,
            context_json: row.get(14)?,
            verified_at: row.get(15)?,
            unreadable_at: row.get(16)?,
            recorded_gen: row.get(17)?,
        })
    }

    fn into_row(self) -> Result<(SnapshotRow, i64)> {
        let generation = self.recorded_gen;
        let row = SnapshotRow {
            id: uuid_from_db(TABLE, &self.id)?,
            game: GameKey::new(self.game_key).map_err(|e| StoreError::bad_row(TABLE, e))?,
            file_name: self.file_name,
            device: uuid_from_db(TABLE, &self.device)?,
            created_at: time_from_db(TABLE, self.created_at)?,
            kind: word_from_db(TABLE, self.kind)?,
            session: opt_uuid_from_db(TABLE, self.session)?,
            parent: opt_uuid_from_db(TABLE, self.parent)?,
            label: self.label,
            complete: self.complete,
            file_count: count_from_db(TABLE, self.file_count)?,
            bytes: count_from_db(TABLE, self.bytes)?,
            failed_count: count_from_db(TABLE, self.failed_count)?,
            pinned: self.pinned,
            context: json_from_db(TABLE, &self.context_json)?,
            verified_at: opt_time_from_db(TABLE, self.verified_at)?,
            unreadable_at: opt_time_from_db(TABLE, self.unreadable_at)?,
        };
        Ok((row, generation))
    }
}

impl Reader<'_> {
    pub fn snapshot(&self, id: Uuid) -> Result<Option<SnapshotRow>> {
        self.conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM snapshot WHERE id = ?1"),
                [id.to_string()],
                RawSnapshot::from_row,
            )
            .optional()?
            .map(|raw| raw.into_row().map(|(row, _)| row))
            .transpose()
    }

    /// The snapshots of one game, oldest first (the vault's order).
    pub fn snapshots_of_game(&self, game: &GameKey) -> Result<Vec<SnapshotRow>> {
        self.snapshot_rows("WHERE game_key = ?1", [game.as_str()])
    }

    /// The newest snapshot of a game.
    pub fn latest_snapshot(&self, game: &GameKey) -> Result<Option<SnapshotRow>> {
        Ok(self.snapshots_of_game(game)?.pop())
    }

    /// Every snapshot row, by game and then by time.
    pub fn all_snapshots(&self) -> Result<Vec<SnapshotRow>> {
        self.snapshot_rows("", [])
    }

    /// The generation of the last write to the snapshot index, tied to
    /// this database file. Take it before reading the vault for a sync.
    pub fn snapshot_generation(&self) -> Result<IndexGeneration> {
        Ok(IndexGeneration {
            instance: self.instance_id()?,
            value: self.generation_value()?,
        })
    }

    /// How many tombstones of forgotten snapshot rows are kept.
    pub fn tombstone_count(&self) -> Result<u64> {
        let n: i64 = self
            .conn()
            .query_row("SELECT count(*) FROM snapshot_tombstone", [], |r| r.get(0))?;
        count_from_db("snapshot_tombstone", n)
    }

    /// Refuses a generation taken from another database file.
    pub(crate) fn check_generation(&self, generation: IndexGeneration) -> Result<()> {
        if generation.instance == self.instance_id()? {
            Ok(())
        } else {
            Err(StoreError::OtherDatabase)
        }
    }

    /// The generation at which a snapshot row was forgotten, if a tombstone
    /// for it is kept.
    pub(crate) fn tombstone(&self, id: Uuid) -> Result<Option<i64>> {
        Ok(self
            .conn()
            .query_row(
                "SELECT forgotten_gen FROM snapshot_tombstone WHERE id = ?1",
                [id.to_string()],
                |r| r.get(0),
            )
            .optional()?)
    }

    pub(crate) fn generation_value(&self) -> Result<i64> {
        let value = self.meta(GENERATION)?.unwrap_or_else(|| "0".into());
        value
            .parse()
            .map_err(|_| StoreError::bad_row("meta", "snapshot generation is not a number"))
    }

    fn instance_id(&self) -> Result<Uuid> {
        match self.meta(INSTANCE)? {
            Some(text) => uuid_from_db("meta", &text),
            None => Err(StoreError::bad_row("meta", "the file has no instance id")),
        }
    }

    /// Every row with the generation that last wrote it.
    pub(crate) fn snapshot_rows_with_generation(&self) -> Result<Vec<(SnapshotRow, i64)>> {
        self.raw_snapshots("", [])?
            .into_iter()
            .map(RawSnapshot::into_row)
            .collect()
    }

    fn snapshot_rows(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<SnapshotRow>> {
        self.raw_snapshots(filter, params)?
            .into_iter()
            .map(|raw| raw.into_row().map(|(row, _)| row))
            .collect()
    }

    fn raw_snapshots(
        &self,
        filter: &str,
        params: impl rusqlite::Params,
    ) -> Result<Vec<RawSnapshot>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM snapshot {filter} ORDER BY game_key, created_at, file_name"
        ))?;
        let raws = stmt
            .query_map(params, RawSnapshot::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(raws)
    }
}
