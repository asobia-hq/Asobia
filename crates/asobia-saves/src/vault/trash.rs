//! The quarantine (`trash/`): what retention and garbage collection take
//! out of the vault waits here for [`QUARANTINE_DAYS`] before it is
//! deleted.
//!
//! Each run puts what it removes into its own batch folder,
//! `trash/<UTC time>-<uuid>/`. Inside a batch every file keeps the path it
//! had in the vault (`objects/ab/cdef...`, `snapshots/<game>/<name>.json`),
//! so putting it back is one rename. The batch name carries its time, so
//! the age of a batch is known without trusting file times (a rename keeps
//! the old modification time on most systems).
//!
//! Emptying a batch deletes only object files and manifests, by their
//! names, and then the folders that are left empty. Anything else stays:
//! the vault never deletes a file it did not create.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use super::{SNAPSHOTS, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;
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

/// Whether a batch made at `made` may be emptied at `now`.
fn is_expired(made: Timestamp, now: Timestamp) -> bool {
    now.as_second() - made.as_second() >= QUARANTINE_DAYS * SECONDS_PER_DAY
}

impl<F: Fs> Vault<F> {
    /// Moves one file of the vault (`vault_path`, relative to the vault)
    /// into `batch`, keeping its path. Never deletes anything.
    pub(crate) fn move_to_trash(
        &self,
        batch: &TrashBatch,
        vault_path: &Path,
    ) -> Result<(), SavesError> {
        self.move_within(vault_path, &batch.path_of(vault_path), "move to trash")
    }

    /// Puts `vault_path` back from the newest batch that has it. Returns
    /// whether one had it.
    pub(crate) fn take_back_from_trash(&self, vault_path: &Path) -> Result<bool, SavesError> {
        for name in self.trash_batches()?.into_iter().rev() {
            let in_trash = Path::new(TRASH).join(&name).join(vault_path);
            if self.exists_in_vault(&in_trash)? {
                self.move_within(&in_trash, vault_path, "take back from trash")?;
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Empties every batch that is at least [`QUARANTINE_DAYS`] old at
    /// `now`. Objects in `still_needed` are never deleted (see
    /// `empty_batch`). Returns how many files were deleted.
    pub(crate) fn empty_expired_trash(
        &self,
        now: Timestamp,
        still_needed: &BTreeSet<ObjectId>,
    ) -> Result<usize, SavesError> {
        let mut deleted = 0;
        for name in self.trash_batches()? {
            if batch_time(&name).is_some_and(|made| is_expired(made, now)) {
                deleted += self.empty_batch(&name, still_needed)?;
            }
        }
        Ok(deleted)
    }

    /// Names of the batch folders in `trash/`, oldest first. Folders with
    /// other names are not ours and are left out.
    fn trash_batches(&self) -> Result<Vec<String>, SavesError> {
        let items = self
            .fs()
            .list_dir(&self.dir().join(TRASH))
            .map_err(SavesError::io("list", TRASH))?;
        let mut names: Vec<String> = items
            .into_iter()
            .filter(|i| i.is_dir && batch_time(&i.name).is_some())
            .map(|i| i.name)
            .collect();
        // Names start with the time, so sorting by name sorts by time.
        names.sort();
        Ok(names)
    }

    /// Deletes the objects and manifests of one batch, then its folders
    /// that are left empty.
    ///
    /// `still_needed` holds objects a manifest uses that are not in
    /// `objects/`. Garbage collection moves such objects back before it
    /// empties anything, so this set is empty in practice; the check is a
    /// second line of defence, because a mistake here loses a save for
    /// good.
    ///
    /// A file that cannot be deleted now (an antivirus holds it) stays for
    /// the next run.
    fn empty_batch(
        &self,
        batch: &str,
        still_needed: &BTreeSet<ObjectId>,
    ) -> Result<usize, SavesError> {
        let root = Path::new(TRASH).join(batch);
        let mut doomed: Vec<PathBuf> = self
            .objects_in(&root)?
            .into_iter()
            .filter(|id| !still_needed.contains(id))
            .map(|id| root.join(id.vault_path()))
            .collect();
        doomed.extend(self.manifest_files_in(&root)?);

        let mut deleted = 0;
        for path in &doomed {
            if self.fs().remove_file(&self.dir().join(path)).is_ok() {
                deleted += 1;
            }
        }
        self.remove_empty_folders(&root);
        Ok(deleted)
    }

    /// Manifest files in a batch: `snapshots/<game key>/<name>.json`, the
    /// same shapes the vault reads. Paths are relative to the vault.
    fn manifest_files_in(&self, root: &Path) -> Result<Vec<PathBuf>, SavesError> {
        let snapshots = root.join(SNAPSHOTS);
        let mut files = Vec::new();
        for game in self.list_vault_dir(&snapshots)? {
            if !game.is_dir || GameKey::new(game.name.clone()).is_err() {
                continue;
            }
            let folder = snapshots.join(&game.name);
            for file in self.list_vault_dir(&folder)? {
                if !file.is_dir && file.name.ends_with(".json") {
                    files.push(folder.join(&file.name));
                }
            }
        }
        Ok(files)
    }

    /// Removes the folders of a batch that are empty, deepest first, and
    /// the batch folder itself if nothing is left. Best effort: a folder
    /// that still holds something just stays.
    fn remove_empty_folders(&self, root: &Path) {
        for top in [super::OBJECTS, SNAPSHOTS] {
            let top = root.join(top);
            for sub in self.list_vault_dir(&top).unwrap_or_default() {
                if sub.is_dir {
                    let _ = self
                        .fs()
                        .remove_empty_dir(&self.dir().join(top.join(&sub.name)));
                }
            }
            let _ = self.fs().remove_empty_dir(&self.dir().join(&top));
        }
        let _ = self.fs().remove_empty_dir(&self.dir().join(root));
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

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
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
    fn a_batch_expires_after_exactly_seven_days() {
        let made = at("2026-11-01T12:00:00Z");
        assert!(!is_expired(made, at("2026-11-08T11:59:59Z")));
        assert!(is_expired(made, at("2026-11-08T12:00:00Z")));
        assert!(
            !is_expired(made, at("2026-10-01T00:00:00Z")),
            "the clock went back"
        );
    }

    #[test]
    fn a_file_moves_into_a_batch_and_back_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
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

    /// The quarantine never deletes what it did not put there.
    #[test]
    fn emptying_leaves_foreign_files_and_folders_alone() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let id = vault.put_object(&mut &b"old"[..]).unwrap().id;
        let made = at("2026-11-01T00:00:00Z");
        let batch = TrashBatch::new(made);
        vault.move_to_trash(&batch, &id.vault_path()).unwrap();

        let trash = dir.path().join("trash");
        let batch_dir = trash.join(&batch.name);
        let foreign = [
            batch_dir.join("notes.txt"),
            batch_dir.join("objects").join("zz").join("readme.txt"),
            batch_dir.join("snapshots").join("Not A Key").join("x.json"),
            batch_dir.join("snapshots").join("steam-1").join("x.txt"),
            trash.join("photos").join("cat.jpg"),
        ];
        for path in &foreign {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"mine").unwrap();
        }

        let deleted = vault
            .empty_expired_trash(at("2026-11-30T00:00:00Z"), &BTreeSet::new())
            .unwrap();
        assert_eq!(deleted, 1);
        assert!(!batch_dir.join(id.vault_path()).exists());
        for path in &foreign {
            assert!(path.exists(), "{} was deleted", path.display());
        }
    }

    #[test]
    fn an_emptied_batch_leaves_no_folders_behind() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let id = vault.put_object(&mut &b"old"[..]).unwrap().id;
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&batch, &id.vault_path()).unwrap();
        let manifest = Path::new("snapshots").join("steam-1").join("a.json");
        std::fs::create_dir_all(dir.path().join(&manifest).parent().unwrap()).unwrap();
        std::fs::write(dir.path().join(&manifest), b"{}").unwrap();
        vault.move_to_trash(&batch, &manifest).unwrap();

        let deleted = vault
            .empty_expired_trash(at("2026-11-08T00:00:00Z"), &BTreeSet::new())
            .unwrap();
        assert_eq!(deleted, 2);
        assert_eq!(
            std::fs::read_dir(dir.path().join("trash")).unwrap().count(),
            0
        );
    }

    #[test]
    fn a_young_batch_is_not_emptied() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let id = vault.put_object(&mut &b"old"[..]).unwrap().id;
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&batch, &id.vault_path()).unwrap();
        let deleted = vault
            .empty_expired_trash(at("2026-11-07T23:59:59Z"), &BTreeSet::new())
            .unwrap();
        assert_eq!(deleted, 0);
        assert!(dir.path().join(batch.path_of(&id.vault_path())).exists());
    }

    /// The second line of defence: an object a manifest still needs is
    /// never deleted from the quarantine, even if nothing moved it back.
    #[test]
    fn an_object_still_needed_is_never_deleted() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let needed = vault.put_object(&mut &b"needed"[..]).unwrap().id;
        let unused = vault.put_object(&mut &b"unused"[..]).unwrap().id;
        let batch = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&batch, &needed.vault_path()).unwrap();
        vault.move_to_trash(&batch, &unused.vault_path()).unwrap();

        let deleted = vault
            .empty_expired_trash(at("2026-12-01T00:00:00Z"), &BTreeSet::from([needed]))
            .unwrap();
        assert_eq!(deleted, 1);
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

    #[test]
    fn take_back_prefers_the_newest_batch() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let id = vault.put_object(&mut &b"twice"[..]).unwrap().id;
        let old = TrashBatch::new(at("2026-11-01T00:00:00Z"));
        vault.move_to_trash(&old, &id.vault_path()).unwrap();
        vault.put_object(&mut &b"twice"[..]).unwrap();
        let new = TrashBatch::new(at("2026-11-02T00:00:00Z"));
        vault.move_to_trash(&new, &id.vault_path()).unwrap();

        assert!(vault.take_back_from_trash(&id.vault_path()).unwrap());
        assert!(dir.path().join(old.path_of(&id.vault_path())).exists());
        assert!(!dir.path().join(new.path_of(&id.vault_path())).exists());
    }

    /// Found by mutation testing: only batch folders count. A folder with
    /// another name in `trash/` is not ours, so nothing is taken from it,
    /// even if it holds a file at an object's path.
    #[test]
    fn nothing_is_taken_back_from_a_folder_that_is_not_a_batch() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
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
