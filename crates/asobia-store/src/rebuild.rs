//! Rebuilding and syncing the snapshot index from the vault.
//!
//! The vault is the source of truth (invariant 1 of `docs/spec/store.md`).
//! One function serves both the rebuild after a lost database and the
//! check at start-up that picks up manifests written just before a crash:
//!
//! ```text
//! caller's thread:  VaultIndex::read(&vault)   every manifest and pin
//! writer thread:    Writer::sync_snapshot_index  rows made equal to it
//! ```
//!
//! Reading happens outside the write transaction, so the vault (which is
//! not `Send`) never has to travel to the writer thread, and the write lock
//! is held only for the short update.

use std::collections::{BTreeMap, BTreeSet};

use asobia_saves::{Fs, GameInfo, ManifestRef, Vault};
use jiff::Timestamp;
use uuid::Uuid;

use crate::access::{Reader, Writer};
use crate::codec::uuid_from_db;
use crate::error::Result;
use crate::snapshots::SnapshotRow;
use crate::store::Store;

const VAULT_ID: &str = "vault_id";

/// What the vault holds, as the index needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultIndex {
    pub vault_id: Uuid,
    /// Each game that has a snapshot, as its newest manifest names it.
    pub games: Vec<GameInfo>,
    /// One row per readable manifest.
    pub snapshots: Vec<SnapshotRow>,
    /// Manifests that could not be read or failed their check, as paths
    /// relative to the vault (`snapshots/<game>/<file>`). They stay in the
    /// vault untouched and are not indexed.
    pub unreadable: Vec<String>,
}

/// What a sync changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SyncReport {
    /// The index described another vault (or none) before.
    pub vault_changed: bool,
    pub games_added: u64,
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
}

impl VaultIndex {
    /// Reads every manifest and pin of the vault. A manifest that cannot
    /// be read is listed in `unreadable`; a vault that cannot be listed at
    /// all is an error.
    pub fn read<F: Fs>(vault: &Vault<F>) -> Result<VaultIndex> {
        let mut snapshots = Vec::new();
        let mut unreadable = Vec::new();
        let mut newest: BTreeMap<String, (Timestamp, GameInfo)> = BTreeMap::new();
        let refs = vault.list_manifests()?;
        let mut pins_by_game = BTreeMap::new();
        for manifest_ref in refs {
            let manifest = match vault.read_manifest(&manifest_ref) {
                Ok(manifest) => manifest,
                Err(_) => {
                    unreadable.push(shown(&manifest_ref));
                    continue;
                }
            };
            if !pins_by_game.contains_key(&manifest_ref.game) {
                let pins = vault.pinned_snapshots(&manifest_ref.game)?;
                pins_by_game.insert(manifest_ref.game.clone(), pins);
            }
            let pinned = pins_by_game
                .get(&manifest_ref.game)
                .is_some_and(|pins: &BTreeSet<String>| pins.contains(&manifest_ref.file_name));
            let key = manifest.game.key.as_str().to_owned();
            if newest
                .get(&key)
                .is_none_or(|(at, _)| manifest.created_at >= *at)
            {
                newest.insert(key, (manifest.created_at, manifest.game.clone()));
            }
            snapshots.push(SnapshotRow::from_manifest(&manifest, pinned));
        }
        Ok(VaultIndex {
            vault_id: vault.id(),
            games: newest.into_values().map(|(_, info)| info).collect(),
            snapshots,
            unreadable,
        })
    }
}

fn shown(manifest_ref: &ManifestRef) -> String {
    manifest_ref
        .vault_path()
        .to_string_lossy()
        .replace('\\', "/")
}

impl Writer<'_> {
    /// Makes the snapshot index equal to `index`: adds missing game rows
    /// and snapshot rows, updates rows whose manifest or pin changed, and
    /// deletes rows whose manifest is gone. See `docs/spec/store.md`,
    /// "Rebuild and sync from the vault".
    pub fn sync_snapshot_index(&self, index: &VaultIndex, now: Timestamp) -> Result<SyncReport> {
        let mut report = SyncReport::default();
        if self.reader().indexed_vault()? != Some(index.vault_id) {
            // Rows of another vault describe nothing in this one.
            self.conn().execute("DELETE FROM snapshot", [])?;
            report.vault_changed = true;
        }
        for game in &index.games {
            if self.ensure_vault_game(game, now)? {
                report.games_added += 1;
            }
        }

        let mut old: BTreeMap<Uuid, SnapshotRow> = self
            .reader()
            .all_snapshots()?
            .into_iter()
            .map(|row| (row.id, row))
            .collect();
        for row in &index.snapshots {
            match old.remove(&row.id) {
                Some(existing) if existing.same_in_vault(row) => {}
                Some(_) => {
                    self.put_snapshot_row(row)?;
                    report.updated += 1;
                }
                None => {
                    self.put_snapshot_row(row)?;
                    report.added += 1;
                }
            }
        }
        for gone in old.into_keys() {
            self.forget_snapshot(gone)?;
            report.removed += 1;
        }
        self.set_meta(VAULT_ID, &index.vault_id.to_string())?;
        Ok(report)
    }
}

impl Reader<'_> {
    /// The vault the snapshot rows describe, if a sync ever ran.
    pub fn indexed_vault(&self) -> Result<Option<Uuid>> {
        self.meta(VAULT_ID)?
            .map(|text| uuid_from_db("meta", &text))
            .transpose()
    }
}

impl Store {
    /// Reads the vault on this thread, then syncs the index with it in one
    /// write transaction.
    pub fn sync_with_vault<F: Fs>(
        &self,
        vault: &Vault<F>,
        now: Timestamp,
    ) -> Result<(SyncReport, VaultIndex)> {
        let index = VaultIndex::read(vault)?;
        let shared = index.clone();
        let report = self.write(move |w| w.sync_snapshot_index(&shared, now))?;
        Ok((report, index))
    }
}
