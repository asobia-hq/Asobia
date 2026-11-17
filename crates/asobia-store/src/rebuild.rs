//! Rebuilding and syncing the snapshot index from the vault.
//!
//! The vault is the source of truth (invariant 1 of `docs/spec/store.md`).
//! One function serves both the rebuild after a lost database and the
//! check at start-up that picks up manifests written just before a crash:
//!
//! ```text
//! any thread:     Reader::snapshot_generation     where the index is now
//!                 VaultIndex::read(&vault)        every manifest and pin
//! writer thread:  Writer::sync_snapshot_index     rows made equal to it
//! ```
//!
//! Reading happens outside the write transaction, so the vault (which is
//! not `Send`) never has to travel to the writer thread, and the write lock
//! is held only for the short update. The price: snapshots may be recorded
//! while the vault is read. A row written after the reading began (its
//! generation is newer) is never removed or changed by that sync.
//!
//! A sync never fails because of one manifest. Each one that cannot be
//! read or stored is reported in the problems and skipped; a manifest that
//! is there but unreadable keeps its row.

use std::collections::{BTreeMap, BTreeSet};

use asobia_saves::{Fs, GameInfo, GameKey, ManifestRef, SavesError, SnapshotManifest, Vault};
use jiff::Timestamp;
use uuid::Uuid;

use crate::access::{Reader, Writer};
use crate::codec::{time_to_db, uuid_from_db};
use crate::error::Result;
use crate::snapshots::{IndexGeneration, SnapshotRow};
use crate::store::Store;

const VAULT_ID: &str = "vault_id";

/// What the vault holds, as the index needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VaultIndex {
    pub vault_id: Uuid,
    /// Each game that has an indexable snapshot, as its newest manifest
    /// names it.
    pub games: Vec<GameInfo>,
    /// One row per manifest that can be indexed.
    pub snapshots: Vec<SnapshotRow>,
    /// Manifests that are in the vault but could not be read this time
    /// (another program holds the file, it is damaged, the game's pins
    /// could not be read). Their rows are kept.
    pub unreadable: Vec<ManifestRef>,
    /// Everything that was not indexed, and why.
    pub problems: Vec<IndexProblem>,
}

/// A manifest a sync did not index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexProblem {
    pub manifest: ManifestRef,
    pub kind: ProblemKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProblemKind {
    /// The manifest is there but could not be read or failed its check.
    Unreadable,
    /// The game's pins could not be read, so none of its manifests was.
    PinsUnreadable,
    /// Its time is outside what the index can store (before 1677, after
    /// 2262).
    TimeOutOfRange,
    /// Another manifest has the same snapshot id; that one (`kept`, a file
    /// name) is indexed. The older one wins, so the choice never changes.
    DuplicateId { kept: String },
    /// The index refused the row; `error` is the store error's key.
    NotStored { error: &'static str },
    /// Its game could not be stored (`error` is the store error's key, such
    /// as `store.bad_external_id`), so neither could the snapshot.
    GameNotStored { error: &'static str },
}

/// What a sync changed.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncReport {
    /// The index described another vault (or none) before.
    pub vault_changed: bool,
    pub games_added: u64,
    pub added: u64,
    pub updated: u64,
    pub removed: u64,
    /// Rows kept because their manifest is there but unreadable.
    pub kept_unreadable: u64,
    /// Rows left alone because they were written after the vault was read.
    pub kept_newer: u64,
    /// Rows not added back because they were forgotten after the vault
    /// was read (their tombstone is newer).
    pub kept_forgotten: u64,
    /// Manifests the index refused (in addition to the read problems in
    /// [`VaultIndex::problems`]).
    pub problems: Vec<IndexProblem>,
}

/// A manifest read from the vault, before duplicates are settled.
struct Candidate {
    manifest_ref: ManifestRef,
    manifest: SnapshotManifest,
    pinned: bool,
}

impl VaultIndex {
    /// Reads every manifest and pin of the vault. A manifest that cannot be
    /// read is reported; only a vault that cannot be listed at all is an
    /// error.
    pub fn read<F: Fs>(vault: &Vault<F>) -> Result<VaultIndex> {
        let mut index = VaultIndex {
            vault_id: vault.id(),
            games: Vec::new(),
            snapshots: Vec::new(),
            unreadable: Vec::new(),
            problems: Vec::new(),
        };
        let mut by_game: BTreeMap<GameKey, Vec<ManifestRef>> = BTreeMap::new();
        for manifest_ref in vault.list_manifests()? {
            by_game
                .entry(manifest_ref.game.clone())
                .or_default()
                .push(manifest_ref);
        }
        let mut candidates = Vec::new();
        for (game, refs) in by_game {
            index.read_game(vault, &game, refs, &mut candidates);
        }
        index.settle(candidates);
        Ok(index)
    }

    fn read_game<F: Fs>(
        &mut self,
        vault: &Vault<F>,
        game: &GameKey,
        refs: Vec<ManifestRef>,
        candidates: &mut Vec<Candidate>,
    ) {
        let pins = match vault.pinned_snapshots(game) {
            Ok(pins) => pins,
            Err(_) => {
                // Without pins the rows would lose them: keep this game's
                // rows as they are until the pins can be read.
                for manifest_ref in refs {
                    self.unreadable(manifest_ref, ProblemKind::PinsUnreadable);
                }
                return;
            }
        };
        for manifest_ref in refs {
            match vault.read_manifest(&manifest_ref) {
                Ok(manifest) => candidates.push(Candidate {
                    pinned: pins.contains(&manifest_ref.file_name),
                    manifest_ref,
                    manifest,
                }),
                // Deleted between listing and reading: as if not listed.
                Err(e) if is_gone(&e) => {}
                Err(_) => self.unreadable(manifest_ref, ProblemKind::Unreadable),
            }
        }
    }

    fn unreadable(&mut self, manifest: ManifestRef, kind: ProblemKind) {
        self.unreadable.push(manifest.clone());
        self.problems.push(IndexProblem { manifest, kind });
    }

    /// Drops what cannot be stored, settles duplicate ids, and collects
    /// rows and games.
    fn settle(&mut self, mut candidates: Vec<Candidate>) {
        // Per id, the oldest manifest first (then the smaller name), so the
        // same one wins on every sync.
        candidates.sort_by(|a, b| {
            (
                a.manifest.id,
                a.manifest.created_at,
                &a.manifest_ref.file_name,
            )
                .cmp(&(
                    b.manifest.id,
                    b.manifest.created_at,
                    &b.manifest_ref.file_name,
                ))
        });
        let mut newest: BTreeMap<GameKey, (Timestamp, GameInfo)> = BTreeMap::new();
        let mut kept: Option<(Uuid, String)> = None;
        for c in candidates {
            if time_to_db(c.manifest.created_at).is_err() {
                self.problems.push(IndexProblem {
                    manifest: c.manifest_ref,
                    kind: ProblemKind::TimeOutOfRange,
                });
                continue;
            }
            if let Some((id, file_name)) = &kept
                && *id == c.manifest.id
            {
                self.problems.push(IndexProblem {
                    manifest: c.manifest_ref,
                    kind: ProblemKind::DuplicateId {
                        kept: file_name.clone(),
                    },
                });
                continue;
            }
            kept = Some((c.manifest.id, c.manifest_ref.file_name.clone()));
            let game = &c.manifest.game;
            if newest
                .get(&game.key)
                .is_none_or(|(at, _)| c.manifest.created_at >= *at)
            {
                newest.insert(game.key.clone(), (c.manifest.created_at, game.clone()));
            }
            self.snapshots
                .push(SnapshotRow::from_manifest(&c.manifest, c.pinned));
        }
        self.snapshots.sort_by(|a, b| {
            (&a.game, a.created_at, &a.file_name).cmp(&(&b.game, b.created_at, &b.file_name))
        });
        self.games = newest.into_values().map(|(_, info)| info).collect();
    }
}

/// The manifest file is not there any more (it was deleted or moved to
/// the quarantine after the vault was listed).
fn is_gone(e: &SavesError) -> bool {
    matches!(e, SavesError::Io { source, .. } if source.kind() == std::io::ErrorKind::NotFound)
}

impl Writer<'_> {
    /// Makes the snapshot index equal to `index`, which was read after the
    /// index was at generation `since` (taken from this database; another
    /// file's generation is refused with `OtherDatabase`). See
    /// `docs/spec/store.md`, "Rebuild and sync from the vault".
    pub fn sync_snapshot_index(
        &self,
        index: &VaultIndex,
        since: IndexGeneration,
        now: Timestamp,
    ) -> Result<SyncReport> {
        self.reader().check_generation(since)?;
        let mut report = SyncReport::default();
        match self.reader().indexed_vault()? {
            Some(id) if id == index.vault_id => {}
            Some(_) => {
                // Rows of another vault describe nothing in this one.
                self.conn().execute("DELETE FROM snapshot", [])?;
                self.conn().execute("DELETE FROM snapshot_tombstone", [])?;
                report.vault_changed = true;
            }
            None => report.vault_changed = true,
        }
        let refused_games = self.sync_games(index, now, &mut report)?;
        let generation = self.next_generation()?;
        let mut old: BTreeMap<Uuid, (SnapshotRow, i64)> = self
            .reader()
            .snapshot_rows_with_generation()?
            .into_iter()
            .map(|(row, g)| (row.id, (row, g)))
            .collect();
        for row in &index.snapshots {
            if let Some(error) = refused_games.get(&row.game) {
                // Its game has no row, so neither can it. Report why.
                report.problems.push(IndexProblem {
                    manifest: row.manifest_ref(),
                    kind: ProblemKind::GameNotStored { error },
                });
                continue;
            }
            let existing = old.remove(&row.id);
            self.sync_row(row, existing, since, generation, &mut report)?;
        }
        let unreadable: BTreeSet<&ManifestRef> = index.unreadable.iter().collect();
        for (id, (row, g)) in old {
            if g > since.value {
                report.kept_newer += 1;
            } else if unreadable.contains(&row.manifest_ref()) {
                self.mark_snapshot_unreadable(id, now)?;
                report.kept_unreadable += 1;
            } else {
                self.forget_snapshot(id)?;
                report.removed += 1;
            }
        }
        self.set_indexed_vault(index.vault_id)?;
        Ok(report)
    }

    /// Adds the missing game rows. Returns the games the store refused,
    /// with the key of the error.
    fn sync_games(
        &self,
        index: &VaultIndex,
        now: Timestamp,
        report: &mut SyncReport,
    ) -> Result<BTreeMap<GameKey, &'static str>> {
        let mut refused = BTreeMap::new();
        for game in &index.games {
            match self.attempt(|| self.ensure_vault_game(game, now))? {
                Ok(true) => report.games_added += 1,
                Ok(false) => {}
                Err(e) => {
                    refused.insert(game.key.clone(), e.key());
                }
            }
        }
        Ok(refused)
    }

    fn sync_row(
        &self,
        row: &SnapshotRow,
        existing: Option<(SnapshotRow, i64)>,
        since: IndexGeneration,
        generation: i64,
        report: &mut SyncReport,
    ) -> Result<()> {
        let is_new = match existing {
            // Written after the vault was read: it knows more.
            Some((_, g)) if g > since.value => {
                report.kept_newer += 1;
                return Ok(());
            }
            Some((old, _)) if old.same_in_vault(row) && old.unreadable_at.is_none() => {
                return Ok(());
            }
            Some(_) => false,
            None => {
                // Forgotten after the vault was read (retention dropped
                // it meanwhile): the reading is older than the forgetting.
                if self
                    .reader()
                    .tombstone(row.id)?
                    .is_some_and(|g| g > since.value)
                {
                    report.kept_forgotten += 1;
                    return Ok(());
                }
                true
            }
        };
        match self.attempt(|| self.put_snapshot_row(row, generation))? {
            Ok(()) if is_new => report.added += 1,
            Ok(()) => report.updated += 1,
            Err(e) => report.problems.push(IndexProblem {
                manifest: row.manifest_ref(),
                kind: ProblemKind::NotStored { error: e.key() },
            }),
        }
        Ok(())
    }

    pub(crate) fn set_indexed_vault(&self, vault: Uuid) -> Result<()> {
        self.set_meta(VAULT_ID, &vault.to_string())
    }
}

impl Reader<'_> {
    /// The vault the snapshot rows describe, if a sync or a recorded
    /// snapshot ever named one.
    pub fn indexed_vault(&self) -> Result<Option<Uuid>> {
        self.meta(VAULT_ID)?
            .map(|text| uuid_from_db("meta", &text))
            .transpose()
    }
}

impl Store {
    /// Notes where the index is, reads the vault on this thread, then syncs
    /// the index with it in one write transaction. Snapshots recorded or
    /// forgotten meanwhile are safe.
    ///
    /// The same transaction prunes the tombstones no sync of this process
    /// can still need: those up to the generation the oldest running sync
    /// started from. A sync of another process on the same file is not
    /// known here; in the worst case it re-adds a forgotten row once and
    /// the next sync removes it.
    pub fn sync_with_vault<F: Fs>(
        &self,
        vault: &Vault<F>,
        now: Timestamp,
    ) -> Result<(SyncReport, VaultIndex)> {
        let since = self.read(|r| r.snapshot_generation())?;
        let _running = self.begin_sync(since.value);
        let index = VaultIndex::read(vault)?;
        let floor = IndexGeneration {
            value: self.oldest_sync().unwrap_or(since.value),
            ..since
        };
        let shared = index.clone();
        let report = self.write(move |w| {
            let report = w.sync_snapshot_index(&shared, since, now)?;
            w.prune_tombstones(floor)?;
            Ok(report)
        })?;
        Ok((report, index))
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use asobia_saves::{NewSnapshot, RelPath, RootInfo, RootToken, SnapshotKind};

    use super::*;

    fn snapshot(vault: &Vault) -> SnapshotManifest {
        let root = RootToken::new("winAppData").unwrap();
        let mut writer = vault
            .begin_snapshot(NewSnapshot {
                game: GameInfo {
                    key: GameKey::new("steam-1").unwrap(),
                    title: "One".into(),
                    ext: BTreeMap::new(),
                },
                device: Uuid::from_u128(1),
                created_at: Timestamp::now(),
                kind: SnapshotKind::Manual,
                session: None,
                parent: None,
                label: None,
                context: BTreeMap::new(),
                roots: BTreeMap::from([(
                    root.clone(),
                    RootInfo {
                        resolved: "<winAppData>".into(),
                    },
                )]),
            })
            .unwrap();
        let mut content: &[u8] = b"save";
        writer
            .add_file(&root, RelPath::new("a.sav").unwrap(), &mut content, None)
            .unwrap();
        writer.finish().unwrap()
    }

    #[test]
    fn tombstones_stay_while_an_older_sync_is_still_running() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(&dir.path().join("vault")).unwrap();
        let store = Store::open(&dir.path().join("asobia.db")).unwrap();
        let m = snapshot(&vault);
        let now = Timestamp::now();
        store.sync_with_vault(&vault, now).unwrap();

        // A slow sync started before the forgetting is still running.
        let before = store.read(|r| r.snapshot_generation()).unwrap();
        let slow = store.begin_sync(before.value);
        // Retention drops the snapshot: manifest out of the vault, row
        // forgotten.
        let manifest_ref = SnapshotRow::from_manifest(&m, false).manifest_ref();
        std::fs::remove_file(dir.path().join("vault").join(manifest_ref.vault_path())).unwrap();
        let id = m.id;
        store.write(move |w| w.forget_snapshot(id)).unwrap();
        store.sync_with_vault(&vault, now).unwrap();
        assert_eq!(store.read(|r| r.tombstone_count()).unwrap(), 1);

        // Once it is done, the next sync prunes the tombstone.
        drop(slow);
        store.sync_with_vault(&vault, now).unwrap();
        assert_eq!(store.read(|r| r.tombstone_count()).unwrap(), 0);
    }
}
