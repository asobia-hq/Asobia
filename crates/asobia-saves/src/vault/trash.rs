//! The quarantine (`trash/`): what retention and garbage collection take
//! out of the vault waits here for [`QUARANTINE_DAYS`] before it is
//! deleted.
//!
//! Each run puts what it removes into its own batch folder,
//! `trash/<UTC time>-<uuid>/`. Inside a batch every file keeps the path it
//! had in the vault (`objects/ab/cdef...`, `snapshots/<game>/<name>.json`),
//! so putting it back is one rename.
//!
//! # When a batch may be emptied
//!
//! Only when both of these are at least [`QUARANTINE_DAYS`] old:
//!
//! - the time in the batch name (when it was made, by the clock of the
//!   device that made it);
//! - the "first seen" time in `seen-<device>.json`, a marker this device
//!   writes into the batch the first time a garbage collection lists it,
//!   but never in the run that made the batch.
//!
//! The name alone is not enough: a batch made while the clock was behind
//! (or synced in from a device whose clock was) would look old at once.
//! The marker is written by a later run, with that run's clock, so one
//! wrong clock reading cannot expire a batch. A marker written by another
//! device does not count. File times are not used: a rename keeps them.
//!
//! # What emptying deletes
//!
//! Only files the vault itself would have written, by their names:
//! objects (`objects/<2 hex>/<62 hex>`), manifests
//! (`snapshots/<game key>/<time>-<device>-<id>.json`) and markers. Never:
//!
//! - a manifest that has a pin (garbage collection moves it back first);
//! - an object a manifest uses, unless the copy in `objects/` is checked
//!   intact (a damaged one is healed from the quarantine copy instead);
//! - anything reached through a link: only real folders are walked, at
//!   every level from `trash/` down.
//!
//! Anything else stays: the vault never deletes a file it did not create.

use std::collections::BTreeSet;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{ManifestRef, OBJECTS, Replace, SNAPSHOTS, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::{EntryKind, Fs};
use crate::manifest::SnapshotManifest;
use crate::names::GameKey;
use crate::object_id::ObjectId;

/// How long a batch stays in the quarantine before it may be emptied.
pub const QUARANTINE_DAYS: i64 = 7;

pub(crate) const TRASH: &str = "trash";

const SECONDS_PER_DAY: i64 = 86_400;

/// The time part of a batch name, the same form as in manifest names.
const BATCH_TIME_FORMAT: &str = "%Y%m%dT%H%M%SZ";

/// One quarantine batch. Its folder is made when the first file moves in,
/// so a run that removes nothing leaves no empty batch behind.
#[derive(Debug)]
pub(crate) struct TrashBatch {
    name: String,
}

impl TrashBatch {
    /// A new batch dated `now`. The uuid keeps two runs in the same second
    /// apart.
    pub(crate) fn new(now: Timestamp) -> Self {
        Self {
            name: format!("{}-{}", now.strftime(BATCH_TIME_FORMAT), Uuid::now_v7()),
        }
    }

    /// Where `vault_path` (a path relative to the vault) goes inside this
    /// batch, relative to the vault.
    fn path_of(&self, vault_path: &Path) -> PathBuf {
        Path::new(TRASH).join(&self.name).join(vault_path)
    }
}

/// The time a batch was made, read from its folder name, or `None` if the
/// name is not a batch name (then the folder is not ours and stays).
fn batch_time(name: &str) -> Option<Timestamp> {
    // The time has no '-', the uuid does, so the first '-' splits them.
    let (time, id) = name.split_once('-')?;
    Uuid::try_parse(id).ok()?;
    let civil = jiff::civil::DateTime::strptime(BATCH_TIME_FORMAT, time).ok()?;
    jiff::tz::Offset::UTC.to_timestamp(civil).ok()
}

/// Whether something dated `then` is old enough at `now`.
fn is_expired(then: Timestamp, now: Timestamp) -> bool {
    now.as_second() - then.as_second() >= QUARANTINE_DAYS * SECONDS_PER_DAY
}

/// The marker a device writes into a batch it has seen.
fn marker_name(device: Uuid) -> String {
    format!("seen-{device}.json")
}

fn is_marker_name(name: &str) -> bool {
    name.strip_prefix("seen-")
        .and_then(|rest| rest.strip_suffix(".json"))
        .is_some_and(|id| id.len() == 36 && Uuid::try_parse(id).is_ok())
}

/// Contents of `seen-<device>.json`.
#[derive(Debug, Serialize, Deserialize)]
struct SeenMarker {
    device: Uuid,
    first_seen: Timestamp,
}

/// What emptying did.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Emptied {
    /// Objects and manifests deleted.
    pub deleted: usize,
    /// Damaged objects in `objects/` replaced by their intact quarantine
    /// copy.
    pub healed: usize,
}

/// What may happen to an object found in an expired batch.
enum Fate {
    Delete,
    /// The copy in `objects/` is damaged and this one is intact.
    Heal,
    Keep,
}

impl<F: Fs> Vault<F> {
    /// Moves one file of the vault (`vault_path`, relative to the vault)
    /// into `batch`, keeping its path, and remembers the batch as made in
    /// this session. Never deletes anything.
    pub(crate) fn move_to_trash(
        &mut self,
        batch: &TrashBatch,
        vault_path: &Path,
    ) -> Result<(), SavesError> {
        self.fresh_batches.insert(batch.name.clone());
        self.move_within(vault_path, &batch.path_of(vault_path), "move to trash")
    }

    /// Puts `vault_path` back from the newest batch that has it as a real
    /// file inside real folders. Returns whether one had it.
    pub(crate) fn take_back_from_trash(&self, vault_path: &Path) -> Result<bool, SavesError> {
        for name in self.trash_batches()?.into_iter().rev() {
            let batch = Path::new(TRASH).join(&name);
            if self.is_real_file_below(&batch, vault_path)? {
                self.move_within(&batch.join(vault_path), vault_path, "take back from trash")?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Every manifest in the quarantine, as (batch, where it would live in
    /// the vault). Only real folders with game-key names, and only file
    /// names the vault writes.
    pub(crate) fn manifests_in_trash(&self) -> Result<Vec<(String, ManifestRef)>, SavesError> {
        let mut found = Vec::new();
        for batch in self.trash_batches()? {
            let snapshots = Path::new(TRASH).join(&batch).join(SNAPSHOTS);
            if !self.is_real_dir(&snapshots)? {
                continue;
            }
            for game in self.real_subfolders(&snapshots)? {
                let Ok(game) = GameKey::new(game) else {
                    continue;
                };
                let folder = snapshots.join(game.as_str());
                for file in self.list_vault_dir(&folder)? {
                    if !file.is_dir && SnapshotManifest::is_file_name(&file.name) {
                        found.push((
                            batch.clone(),
                            ManifestRef {
                                game: game.clone(),
                                file_name: file.name,
                            },
                        ));
                    }
                }
            }
        }
        Ok(found)
    }

    /// Moves every quarantined manifest that has a pin back into
    /// `snapshots/`, unless a manifest of that name is already there.
    /// A pin can arrive after retention moved its manifest (from another
    /// device, or by hand); the pin wins. Returns how many came back.
    pub(crate) fn take_back_pinned_manifests(&self) -> Result<usize, SavesError> {
        let mut moved = 0;
        for (batch, manifest) in self.manifests_in_trash()? {
            let live = manifest.vault_path();
            if self.is_pinned(&manifest)? && !self.exists_in_vault(&live)? {
                let in_trash = Path::new(TRASH).join(&batch).join(&live);
                self.move_within(&in_trash, &live, "take back pinned manifest")?;
                moved += 1;
            }
        }
        Ok(moved)
    }

    /// Empties every batch that is due (see the module docs), except the
    /// ones made in this session since the last call. Objects in `in_use`
    /// are kept or used to heal `objects/` (see `object_fate`).
    pub(crate) fn empty_expired_trash(
        &mut self,
        now: Timestamp,
        this_device: Uuid,
        in_use: &BTreeSet<ObjectId>,
    ) -> Result<Emptied, SavesError> {
        let fresh = std::mem::take(&mut self.fresh_batches);
        let mut total = Emptied::default();
        for batch in self.trash_batches()? {
            if !fresh.contains(&batch) && self.batch_is_due(&batch, this_device, now)? {
                let emptied = self.empty_batch(&batch, in_use)?;
                total.deleted += emptied.deleted;
                total.healed += emptied.healed;
            }
        }
        Ok(total)
    }

    /// Whether a batch may be emptied at `now`. Writes this device's
    /// "first seen" marker if the batch has none (then it is not due yet).
    fn batch_is_due(
        &self,
        batch: &str,
        this_device: Uuid,
        now: Timestamp,
    ) -> Result<bool, SavesError> {
        let Some(made) = batch_time(batch) else {
            return Ok(false);
        };
        let marker = Path::new(TRASH).join(batch).join(marker_name(this_device));
        match self.read_marker(&marker, this_device)? {
            Some(first_seen) => Ok(is_expired(made, now) && is_expired(first_seen, now)),
            None => {
                let seen = SeenMarker {
                    device: this_device,
                    first_seen: now,
                };
                // Replace: a marker that could not be read is written
                // again with today's date, which only delays emptying.
                self.write_json(&marker, &seen, Replace::Yes)?;
                Ok(false)
            }
        }
    }

    /// This device's "first seen" time from a marker, or `None` if there is
    /// no readable marker for this device.
    fn read_marker(
        &self,
        marker: &Path,
        this_device: Uuid,
    ) -> Result<Option<Timestamp>, SavesError> {
        let mut bytes = Vec::new();
        match self.fs().open(&self.dir().join(marker)) {
            Ok(mut file) => file
                .read_to_end(&mut bytes)
                .map_err(SavesError::io("read", shown_path(marker)))?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(SavesError::io("open", shown_path(marker))(e)),
        };
        Ok(serde_json::from_slice::<SeenMarker>(&bytes)
            .ok()
            .filter(|m| m.device == this_device)
            .map(|m| m.first_seen))
    }

    /// Deletes what may be deleted from one batch (see the module docs),
    /// then its folders that are left empty, and its markers once nothing
    /// else is left. A file that cannot be deleted now (an antivirus holds
    /// it) stays for the next run.
    fn empty_batch(&self, batch: &str, in_use: &BTreeSet<ObjectId>) -> Result<Emptied, SavesError> {
        let root = Path::new(TRASH).join(batch);
        let mut emptied = Emptied::default();
        let mut doomed = Vec::new();

        if self.is_real_dir(&root.join(OBJECTS))? {
            for id in self.objects_in(&root)? {
                let path = root.join(id.vault_path());
                match self.object_fate(id, &path, in_use)? {
                    Fate::Delete => doomed.push(path),
                    Fate::Heal => {
                        self.move_within(&path, &id.vault_path(), "heal object")?;
                        emptied.healed += 1;
                    }
                    Fate::Keep => {}
                }
            }
        }
        for (manifest_batch, manifest) in self.manifests_in_trash()? {
            if manifest_batch == batch && !self.is_pinned(&manifest)? {
                doomed.push(root.join(manifest.vault_path()));
            }
        }

        for path in &doomed {
            if self.fs().remove_file(&self.dir().join(path)).is_ok() {
                emptied.deleted += 1;
            }
        }
        self.remove_empty_folders(&root)?;
        Ok(emptied)
    }

    /// Decides about one object in an expired batch. An object no manifest
    /// uses goes. One that a manifest uses goes only if the copy in
    /// `objects/` is checked intact; if that copy is damaged and this one
    /// is intact, this one heals it (one rename over the damaged file, the
    /// same way storing the content again would). Otherwise it stays.
    fn object_fate(
        &self,
        id: ObjectId,
        path: &Path,
        in_use: &BTreeSet<ObjectId>,
    ) -> Result<Fate, SavesError> {
        if !in_use.contains(&id) {
            return Ok(Fate::Delete);
        }
        Ok(match self.check_object(id) {
            Ok(()) => Fate::Delete,
            Err(SavesError::ObjectCorrupt(_)) => {
                match self.read_object_at(path, id, &mut io::sink()) {
                    Ok(_) => Fate::Heal,
                    Err(_) => Fate::Keep,
                }
            }
            Err(_) => Fate::Keep,
        })
    }

    /// Removes the empty real folders of a batch, deepest first. Once the
    /// batch holds no `objects` or `snapshots` folder any more, its markers
    /// go too, and then the batch folder if it is empty. Best effort for
    /// folders: one that still holds something just stays.
    fn remove_empty_folders(&self, root: &Path) -> Result<(), SavesError> {
        for top in [OBJECTS, SNAPSHOTS] {
            let top = root.join(top);
            if !self.is_real_dir(&top)? {
                continue;
            }
            for sub in self.real_subfolders(&top)? {
                let _ = self.fs().remove_empty_dir(&self.dir().join(top.join(sub)));
            }
            let _ = self.fs().remove_empty_dir(&self.dir().join(&top));
        }
        let content_left = self.exists_in_vault(&root.join(OBJECTS))?
            || self.exists_in_vault(&root.join(SNAPSHOTS))?;
        if !content_left {
            for item in self.list_vault_dir(root)? {
                if !item.is_dir && is_marker_name(&item.name) {
                    let _ = self
                        .fs()
                        .remove_file(&self.dir().join(root.join(&item.name)));
                }
            }
            let _ = self.fs().remove_empty_dir(&self.dir().join(root));
        }
        Ok(())
    }

    /// Names of the batch folders in `trash/`, oldest first. Only real
    /// folders with batch names count; `trash/` itself must be a real
    /// folder too (a link there is never followed).
    fn trash_batches(&self) -> Result<Vec<String>, SavesError> {
        if !self.is_real_dir(Path::new(TRASH))? {
            return Ok(Vec::new());
        }
        let mut names: Vec<String> = self
            .real_subfolders(Path::new(TRASH))?
            .into_iter()
            .filter(|name| batch_time(name).is_some())
            .collect();
        // Names start with the time, so sorting by name sorts by time.
        names.sort();
        Ok(names)
    }

    /// Whether `below` (relative to `base`) is a real file, reached from
    /// `base` through real folders only. `base` itself must be a real
    /// folder found by `trash_batches`.
    fn is_real_file_below(&self, base: &Path, below: &Path) -> Result<bool, SavesError> {
        let mut path = base.to_path_buf();
        let mut parts = below.components().peekable();
        while let Some(part) = parts.next() {
            path.push(part);
            let want = if parts.peek().is_some() {
                EntryKind::Dir
            } else {
                EntryKind::File
            };
            if self.kind_of(&path)? != Some(want) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn is_real_dir(&self, path: &Path) -> Result<bool, SavesError> {
        Ok(self.kind_of(path)? == Some(EntryKind::Dir))
    }

    /// What `path` is, without following a link; `None` if it is missing.
    pub(crate) fn kind_of(&self, path: &Path) -> Result<Option<EntryKind>, SavesError> {
        match self.fs().metadata(&self.dir().join(path)) {
            Ok(meta) => Ok(Some(meta.kind)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(SavesError::io("check", shown_path(path))(e)),
        }
    }

    /// Names of the real folders in `path` (links are not folders).
    fn real_subfolders(&self, path: &Path) -> Result<Vec<String>, SavesError> {
        Ok(self
            .list_vault_dir(path)?
            .into_iter()
            .filter(|i| i.is_dir)
            .map(|i| i.name)
            .collect())
    }

    /// Renames `from` to `to` (both relative to the vault), creating the
    /// target's folder first and syncing both folders afterwards.
    fn move_within(&self, from: &Path, to: &Path, op: &'static str) -> Result<(), SavesError> {
        if let Some(parent) = to.parent() {
            self.ensure_dir(parent)?;
        }
        let (full_from, full_to) = (self.dir().join(from), self.dir().join(to));
        self.fs()
            .rename(&full_from, &full_to)
            .map_err(SavesError::io(op, shown_path(from)))?;
        // The move happened. A failed folder sync only makes it less
        // durable against a power cut; see `publish` for why that is not
        // reported as a failure.
        for folder in [full_to.parent(), full_from.parent()].into_iter().flatten() {
            let _ = self.fs().sync_dir(folder);
        }
        Ok(())
    }

    fn exists_in_vault(&self, path: &Path) -> Result<bool, SavesError> {
        self.fs()
            .exists(&self.dir().join(path))
            .map_err(SavesError::io("check", shown_path(path)))
    }

    fn list_vault_dir(&self, path: &Path) -> Result<Vec<crate::fs::DirItem>, SavesError> {
        self.fs()
            .list_dir(&self.dir().join(path))
            .map_err(SavesError::io("list", shown_path(path)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::SnapshotKind;
    use crate::test_support::{at, link_folder, snapshot_at};

    const DEVICE: Uuid = Uuid::from_u128(0xd1a9);

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    /// Puts `content` into the vault and moves it into `batch` at once.
    fn trashed(vault: &mut Vault, batch: &TrashBatch, content: &[u8]) -> ObjectId {
        let id = vault.put_object(&mut &content[..]).unwrap().id;
        vault.move_to_trash(batch, &id.vault_path()).unwrap();
        id
    }

    #[test]
    fn batch_names_carry_their_time() {
        let now = at("2026-11-17T09:30:05Z");
        let batch = TrashBatch::new(now);
        assert!(batch.name.starts_with("20261117T093005Z-"));
        assert_eq!(batch_time(&batch.name), Some(now));
    }

    #[test]
    fn other_folder_names_are_not_batches() {
        let id = Uuid::now_v7();
        for name in [
            "photos".to_string(),
            format!("20261117T093005Z{id}"),
            format!("20261117T093005-{id}"),
            "20261117T093005Z-not-a-uuid".to_string(),
            format!("2026-11-17-{id}"),
        ] {
            assert_eq!(batch_time(&name), None, "{name}");
        }
    }

    #[test]
    fn something_expires_after_exactly_seven_days() {
        let made = at("2026-11-01T12:00:00Z");
        assert!(!is_expired(made, at("2026-11-08T11:59:59Z")));
        assert!(is_expired(made, at("2026-11-08T12:00:00Z")));
        assert!(
            !is_expired(made, at("2026-10-01T00:00:00Z")),
            "the clock went back"
        );
    }

    #[test]
    fn marker_names() {
        assert!(is_marker_name(&marker_name(DEVICE)));
        for odd in ["seen-.json", "seen-x.json", "seen.json", "notes.json"] {
            assert!(!is_marker_name(odd), "{odd}");
        }
        let simple = format!("seen-{}.json", DEVICE.simple());
        assert!(!is_marker_name(&simple));
    }

    #[test]
    fn a_file_moves_into_a_batch_and_back_unchanged() {
        let (dir, mut vault) = new_vault();
        let id = vault.put_object(&mut &b"content"[..]).unwrap().id;
        let before = std::fs::read(dir.path().join(id.vault_path())).unwrap();

        let batch = TrashBatch::new(at("2026-11-17T00:00:00Z"));
        vault.move_to_trash(&batch, &id.vault_path()).unwrap();
        assert!(!vault.has_object(id).unwrap());
        assert!(dir.path().join(batch.path_of(&id.vault_path())).exists());

        assert!(vault.take_back_from_trash(&id.vault_path()).unwrap());
        assert_eq!(
            std::fs::read(dir.path().join(id.vault_path())).unwrap(),
            before
        );
        assert!(
            !vault.take_back_from_trash(&id.vault_path()).unwrap(),
            "only once"
        );
    }

    /// Red team finding 1: the batch name was the only clock. A batch must
    /// also have been seen by this device, by a later run, 7 days before.
    #[test]
    fn a_batch_needs_its_own_first_seen_marker_seven_days_old() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2025-01-01T00:00:00Z"));
        trashed(&mut vault, &batch, b"old");
        let name = &batch.name;

        // Far in the future by the name, but never seen: not due, and
        // now seen.
        assert!(
            !vault
                .batch_is_due(name, DEVICE, at("2026-11-17T00:00:00Z"))
                .unwrap()
        );
        assert!(
            dir.path()
                .join("trash")
                .join(name)
                .join(marker_name(DEVICE))
                .exists()
        );
        assert!(
            !vault
                .batch_is_due(name, DEVICE, at("2026-11-23T23:59:59Z"))
                .unwrap()
        );
        assert!(
            vault
                .batch_is_due(name, DEVICE, at("2026-11-24T00:00:00Z"))
                .unwrap()
        );
    }

    /// Red team finding 1: a marker another device wrote does not count.
    #[test]
    fn another_devices_first_seen_marker_does_not_count() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-01-01T00:00:00Z"));
        trashed(&mut vault, &batch, b"old");
        let other = Uuid::from_u128(0xbeef);
        let folder = dir.path().join("trash").join(&batch.name);
        let theirs = SeenMarker {
            device: other,
            first_seen: at("2026-01-01T00:00:00Z"),
        };
        std::fs::write(
            folder.join(marker_name(other)),
            serde_json::to_vec(&theirs).unwrap(),
        )
        .unwrap();
        // A copy of their marker under our name does not count either.
        std::fs::write(
            folder.join(marker_name(DEVICE)),
            serde_json::to_vec(&theirs).unwrap(),
        )
        .unwrap();
        let now = at("2026-11-17T00:00:00Z");
        assert!(!vault.batch_is_due(&batch.name, DEVICE, now).unwrap());
        assert!(
            !vault.batch_is_due(&batch.name, DEVICE, now).unwrap(),
            "seen today"
        );
    }

    /// The run that made a batch never dates it as "first seen".
    #[test]
    fn a_batch_made_in_this_session_is_not_marked_by_the_next_emptying() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2025-01-01T00:00:00Z"));
        trashed(&mut vault, &batch, b"old");
        let marker = dir
            .path()
            .join("trash")
            .join(&batch.name)
            .join(marker_name(DEVICE));
        let now = at("2025-01-01T00:00:00Z");
        vault
            .empty_expired_trash(now, DEVICE, &BTreeSet::new())
            .unwrap();
        assert!(!marker.exists(), "made in this session");
        vault
            .empty_expired_trash(now, DEVICE, &BTreeSet::new())
            .unwrap();
        assert!(marker.exists(), "seen by the next run");
    }

    /// The quarantine never deletes what it did not put there.
    #[test]
    fn emptying_leaves_foreign_files_and_folders_alone() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &batch, b"old");

        let trash = dir.path().join("trash");
        let batch_dir = trash.join(&batch.name);
        let foreign = [
            batch_dir.join("notes.txt"),
            batch_dir.join("seen-x.json"),
            batch_dir.join("objects").join("zz").join("readme.txt"),
            batch_dir.join("snapshots").join("Not A Key").join("x.json"),
            batch_dir.join("snapshots").join("steam-1").join("x.txt"),
            trash.join("photos").join("cat.jpg"),
        ];
        for path in &foreign {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"mine").unwrap();
        }

        let emptied = vault.empty_batch(&batch.name, &BTreeSet::new()).unwrap();
        assert_eq!(emptied.deleted, 1);
        assert!(!batch_dir.join(id.vault_path()).exists());
        for path in &foreign {
            assert!(path.exists(), "{} was deleted", path.display());
        }
    }

    /// Once a batch holds nothing of the vault's, its markers go, but a
    /// stranger's file next to them stays, and so does the batch folder.
    /// (Found by mutation testing: the test above always left content, so
    /// the marker clean-up never ran.)
    #[test]
    fn the_marker_clean_up_leaves_a_strangers_file_alone() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &batch, b"old");
        let batch_dir = dir.path().join("trash").join(&batch.name);
        let marker = batch_dir.join(marker_name(Uuid::from_u128(7)));
        std::fs::write(&marker, b"{}").unwrap();
        let foreign = batch_dir.join("notes.txt");
        std::fs::write(&foreign, b"mine").unwrap();

        let emptied = vault.empty_batch(&batch.name, &BTreeSet::new()).unwrap();
        assert_eq!(emptied.deleted, 1);
        assert!(!batch_dir.join(id.vault_path()).exists());
        assert!(!batch_dir.join("objects").exists());
        assert!(!marker.exists(), "the vault's own marker goes");
        assert!(foreign.exists(), "a stranger's file stays");
    }

    /// Red team finding 6: only names the vault writes for manifests are
    /// deleted from `snapshots/<game key>/`.
    #[test]
    fn emptying_deletes_only_manifest_names_the_vault_writes() {
        let (dir, mut vault) = new_vault();
        let manifest = snapshot_at(&vault, "2026-11-01T00:00:00Z", SnapshotKind::PreLaunch, &[]);
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&batch, &manifest.vault_path()).unwrap();
        let folder = dir
            .path()
            .join("trash")
            .join(&batch.name)
            .join("snapshots")
            .join(manifest.game.as_str());
        let not_ours = folder.join("my-notes.json");
        std::fs::write(&not_ours, b"{}").unwrap();

        let emptied = vault.empty_batch(&batch.name, &BTreeSet::new()).unwrap();
        assert_eq!(emptied.deleted, 1);
        assert!(!folder.join(&manifest.file_name).exists());
        assert!(not_ours.exists());
    }

    /// Red team finding 2: a pinned manifest is never deleted from the
    /// quarantine.
    #[test]
    fn emptying_never_deletes_a_pinned_manifest() {
        let (dir, mut vault) = new_vault();
        let manifest = snapshot_at(&vault, "2026-11-01T00:00:00Z", SnapshotKind::PreLaunch, &[]);
        vault.pin(&manifest, at("2026-11-01T00:00:00Z")).unwrap();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&batch, &manifest.vault_path()).unwrap();

        let emptied = vault.empty_batch(&batch.name, &BTreeSet::new()).unwrap();
        assert_eq!(emptied.deleted, 0);
        assert!(
            dir.path()
                .join(batch.path_of(&manifest.vault_path()))
                .exists()
        );

        assert_eq!(vault.take_back_pinned_manifests().unwrap(), 1);
        assert!(dir.path().join(manifest.vault_path()).exists());
    }

    #[test]
    fn an_emptied_batch_leaves_no_folders_or_markers_behind() {
        let (dir, mut vault) = new_vault();
        let manifest = snapshot_at(&vault, "2026-11-01T00:00:00Z", SnapshotKind::PreLaunch, &[]);
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        trashed(&mut vault, &batch, b"old");
        vault.move_to_trash(&batch, &manifest.vault_path()).unwrap();
        vault
            .batch_is_due(&batch.name, DEVICE, at("2026-11-01T00:00:00Z"))
            .unwrap();

        let emptied = vault.empty_batch(&batch.name, &BTreeSet::new()).unwrap();
        assert_eq!(emptied.deleted, 2);
        assert_eq!(
            std::fs::read_dir(dir.path().join("trash")).unwrap().count(),
            0
        );
    }

    /// While something stays in a batch, its marker stays too, so the
    /// batch does not have to wait 7 more days.
    #[test]
    fn the_marker_stays_while_the_batch_holds_something() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let needed = trashed(&mut vault, &batch, b"needed");
        vault
            .batch_is_due(&batch.name, DEVICE, at("2026-11-01T00:00:00Z"))
            .unwrap();
        vault
            .empty_batch(&batch.name, &BTreeSet::from([needed]))
            .unwrap();
        let folder = dir.path().join("trash").join(&batch.name);
        assert!(folder.join(marker_name(DEVICE)).exists());
    }

    /// The second line of defence: an object a manifest still needs is
    /// never deleted from the quarantine while `objects/` lacks it.
    #[test]
    fn an_object_still_needed_is_never_deleted() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let needed = trashed(&mut vault, &batch, b"needed");
        let unused = trashed(&mut vault, &batch, b"unused");

        let emptied = vault
            .empty_batch(&batch.name, &BTreeSet::from([needed]))
            .unwrap();
        assert_eq!(emptied.deleted, 1);
        assert!(
            dir.path()
                .join(batch.path_of(&needed.vault_path()))
                .exists()
        );
        assert!(
            !dir.path()
                .join(batch.path_of(&unused.vault_path()))
                .exists()
        );
    }

    /// An object in use whose copy in `objects/` is intact: the quarantine
    /// copy is a spare and goes.
    #[test]
    fn a_spare_copy_of_an_intact_object_is_deleted() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &batch, b"twice");
        vault.put_object(&mut &b"twice"[..]).unwrap();
        let emptied = vault
            .empty_batch(&batch.name, &BTreeSet::from([id]))
            .unwrap();
        assert_eq!(
            emptied,
            Emptied {
                deleted: 1,
                healed: 0
            }
        );
        assert!(!dir.path().join(batch.path_of(&id.vault_path())).exists());
        vault.check_object(id).unwrap();
    }

    /// Red team finding 5: the intact quarantine copy heals a damaged copy
    /// in `objects/` instead of being deleted.
    #[test]
    fn emptying_heals_a_damaged_live_copy_from_the_quarantine() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &batch, b"precious");
        vault.put_object(&mut &b"precious"[..]).unwrap();
        std::fs::write(dir.path().join(id.vault_path()), b"rotten").unwrap();

        let emptied = vault
            .empty_batch(&batch.name, &BTreeSet::from([id]))
            .unwrap();
        assert_eq!(
            emptied,
            Emptied {
                deleted: 0,
                healed: 1
            }
        );
        vault.check_object(id).unwrap();
    }

    /// Both copies damaged: nothing to heal with, and nothing is deleted.
    #[test]
    fn a_damaged_quarantine_copy_is_kept_when_the_live_one_is_damaged_too() {
        let (dir, mut vault) = new_vault();
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &batch, b"precious");
        vault.put_object(&mut &b"precious"[..]).unwrap();
        std::fs::write(dir.path().join(id.vault_path()), b"rotten").unwrap();
        std::fs::write(
            dir.path().join(batch.path_of(&id.vault_path())),
            b"rotten too",
        )
        .unwrap();

        let emptied = vault
            .empty_batch(&batch.name, &BTreeSet::from([id]))
            .unwrap();
        assert_eq!(emptied, Emptied::default());
        assert!(dir.path().join(batch.path_of(&id.vault_path())).exists());
    }

    /// Red team finding 4: links inside the quarantine, at every level, are
    /// never followed, so emptying cannot reach the live vault.
    #[test]
    fn emptying_never_follows_a_link_at_any_level() {
        let (dir, vault) = new_vault();
        let live = snapshot_at(
            &vault,
            "2026-11-01T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("a", b"live")],
        );
        let live_object = ObjectId::of(b"live");
        let hex = live_object.to_hex();
        let live_files = [
            dir.path().join(live.vault_path()),
            dir.path().join(live_object.vault_path()),
        ];
        let made = at("2026-01-01T00:00:00Z");
        let link = |batch: &TrashBatch, inside: &[&str], target: PathBuf| {
            let mut path = dir.path().join("trash").join(&batch.name);
            for part in inside {
                path.push(part);
            }
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            link_folder(&target, &path);
        };
        let snapshots = dir.path().join("snapshots");
        let objects = dir.path().join("objects");

        let whole = TrashBatch::new(made);
        link(&whole, &["snapshots"], snapshots.clone());
        let objs = TrashBatch::new(made);
        link(&objs, &["objects"], objects.clone());
        let game = TrashBatch::new(made);
        link(
            &game,
            &["snapshots", live.game.as_str()],
            snapshots.join(live.game.as_str()),
        );
        let two_hex = TrashBatch::new(made);
        link(&two_hex, &["objects", &hex[..2]], objects.join(&hex[..2]));
        // A whole batch that is a link to the vault folder.
        let as_batch = dir.path().join("trash").join(TrashBatch::new(made).name);
        link_folder(dir.path(), &as_batch);

        for batch in vault.trash_batches().unwrap() {
            vault.empty_batch(&batch, &BTreeSet::new()).unwrap();
        }
        assert_eq!(vault.manifests_in_trash().unwrap(), []);
        assert!(
            !vault
                .take_back_from_trash(&live_object.vault_path())
                .unwrap()
        );
        for file in &live_files {
            assert!(file.exists(), "{} was deleted", file.display());
        }
        assert!(vault.verify().unwrap().is_clean());
    }

    /// Red team finding 4: `trash/` itself being a link is not followed.
    #[test]
    fn a_trash_folder_that_is_a_link_is_not_walked() {
        let (dir, vault) = new_vault();
        let elsewhere = tempfile::tempdir().unwrap();
        let batch = TrashBatch::new(at("2026-01-01T00:00:00Z"));
        std::fs::create_dir_all(elsewhere.path().join(&batch.name)).unwrap();
        link_folder(elsewhere.path(), &dir.path().join("trash"));
        assert_eq!(vault.trash_batches().unwrap(), Vec::<String>::new());
    }

    #[test]
    fn take_back_prefers_the_newest_batch() {
        let (dir, mut vault) = new_vault();
        let old = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        let id = trashed(&mut vault, &old, b"twice");
        let new = TrashBatch::new(at("2026-11-02T00:00:00Z"));
        trashed(&mut vault, &new, b"twice");

        assert!(vault.take_back_from_trash(&id.vault_path()).unwrap());
        assert!(dir.path().join(old.path_of(&id.vault_path())).exists());
        assert!(!dir.path().join(new.path_of(&id.vault_path())).exists());
    }

    /// Found by mutation testing: only batch folders count. A folder with
    /// another name in `trash/` is not ours, so nothing is taken from it,
    /// even if it holds a file at an object's path.
    #[test]
    fn nothing_is_taken_back_from_a_folder_that_is_not_a_batch() {
        let (dir, vault) = new_vault();
        let id = ObjectId::of(b"not ours");
        let foreign = dir
            .path()
            .join("trash")
            .join("photos")
            .join(id.vault_path());
        std::fs::create_dir_all(foreign.parent().unwrap()).unwrap();
        std::fs::write(&foreign, b"x").unwrap();
        assert!(!vault.take_back_from_trash(&id.vault_path()).unwrap());
        assert!(foreign.exists());
    }
}
