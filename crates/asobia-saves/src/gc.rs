//! Garbage collection: objects no manifest uses go to the quarantine, and
//! quarantine batches that are due are emptied.
//!
//! The steps, and why each one is there, are in
//! `docs/spec/retention-and-gc.md`. In short:
//!
//! ```text
//! pins     a quarantined manifest that has a pin moves back
//! mark     read every *.json under snapshots/; the objects they use are "in use"
//! rescue   an object in use that is only in the quarantine moves back
//! sweep    every other object moves into a new quarantine batch
//! again    pins, mark and rescue once more (a sync tool may have added a manifest)
//! empty    due batches are emptied, but only in a vault one device uses
//! ```
//!
//! Invariant 7: an object a manifest uses is never deleted, and nothing is
//! deleted without passing through the quarantine first. What this holds
//! for, and what waits for the sync design, is in the spec.

use std::collections::BTreeSet;
use std::io::Read;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use uuid::Uuid;

use crate::error::SavesError;
use crate::fs::{DirItem, EntryKind, Fs};
use crate::manifest::{MANIFEST_FORMAT, SnapshotManifest};
use crate::object_id::ObjectId;
use crate::vault::{DEVICES, SNAPSHOTS, TRASH, TrashBatch, Vault, shown_path};

/// What one garbage collection did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Objects the manifests use.
    pub objects_in_use: usize,
    /// Unused objects moved into the quarantine by this run.
    pub moved_to_trash: usize,
    /// Objects in use that were brought back from the quarantine.
    pub rescued: usize,
    /// Quarantined manifests brought back because they have a pin.
    pub manifests_rescued: usize,
    /// Damaged objects in `objects/` replaced by an intact quarantine copy.
    pub objects_healed: usize,
    /// Files deleted from quarantine batches that were due.
    pub deleted_from_trash: usize,
    /// Whether the quarantine was emptied at all.
    pub emptying: TrashEmptying,
}

/// Whether garbage collection emptied the quarantine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TrashEmptying {
    /// Due batches were emptied.
    #[default]
    Done,
    /// Nothing was deleted because the vault shows more than one device.
    /// A device that was offline could come back with a manifest that
    /// needs a quarantined object. Until sync between devices has its own
    /// design, the quarantine is kept; only disk space is lost.
    HeldForSeveralDevices { devices: usize },
}

impl<F: Fs> Vault<F> {
    /// Collects garbage. See the module docs for the steps. `this_device`
    /// is the id of the device running it (the one its snapshots carry).
    ///
    /// If any `*.json` in a folder of `snapshots/` cannot be read as a
    /// manifest, this stops before deleting anything and returns
    /// [`SavesError::BadManifest`] naming the file (relative to the vault):
    /// without it, GC cannot know which objects are in use. Moving the
    /// file out of `snapshots/` lets GC run again.
    ///
    /// Takes `&mut self`, and that is what makes it safe: a snapshot is
    /// written through a [`crate::SnapshotWriter`], which borrows the vault
    /// from `begin_snapshot` to `finish`, so no snapshot can be in progress
    /// while this runs. This does not compile:
    ///
    /// ```compile_fail,E0502
    /// # fn run(mut vault: asobia_saves::Vault, info: asobia_saves::NewSnapshot,
    /// #        now: jiff::Timestamp) -> Result<(), asobia_saves::SavesError> {
    /// let device = info.device;
    /// let writer = vault.begin_snapshot(info)?;
    /// vault.collect_garbage(now, device)?; // the writer still borrows the vault
    /// writer.finish()?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Finishing the snapshot first does:
    ///
    /// ```no_run
    /// # fn run(mut vault: asobia_saves::Vault, info: asobia_saves::NewSnapshot,
    /// #        now: jiff::Timestamp) -> Result<(), asobia_saves::SavesError> {
    /// let device = info.device;
    /// let writer = vault.begin_snapshot(info)?;
    /// writer.finish()?;
    /// vault.collect_garbage(now, device)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Other processes are kept out by the vault lock. A sync tool writing
    /// into the folder is not; that is what the second mark and the
    /// quarantine are for.
    pub fn collect_garbage(
        &mut self,
        now: Timestamp,
        this_device: Uuid,
    ) -> Result<GcReport, SavesError> {
        let mut report = GcReport {
            manifests_rescued: self.take_back_pinned_manifests()?,
            ..GcReport::default()
        };
        let in_use = self.mark()?.in_use;
        report.rescued += self.rescue(&in_use)?;
        report.moved_to_trash = self.sweep(&in_use, &TrashBatch::new(now))?;

        // Again: a manifest or pin that appeared during the sweep gets its
        // objects back before anything is deleted.
        report.manifests_rescued += self.take_back_pinned_manifests()?;
        let marked = self.mark()?;
        report.rescued += self.rescue(&marked.in_use)?;
        report.objects_in_use = marked.in_use.len();

        let devices = self.devices_seen(&marked, this_device)?;
        if devices > 1 {
            report.emptying = TrashEmptying::HeldForSeveralDevices { devices };
            return Ok(report);
        }
        let emptied = self.empty_expired_trash(now, this_device, &marked.in_use)?;
        report.deleted_from_trash = emptied.deleted;
        report.objects_healed = emptied.healed;
        Ok(report)
    }

    /// Reads every manifest and collects what GC needs from them.
    fn mark(&self) -> Result<Marked, SavesError> {
        let mut marked = Marked::default();
        for path in self.manifest_files()? {
            let manifest = self.manifest_for_marking(&path)?;
            marked.in_use.extend(manifest.objects());
            marked.devices.insert(manifest.device.to_string());
        }
        Ok(marked)
    }

    /// Paths (relative to the vault) of every `*.json` file in every real
    /// folder of `snapshots/`, whatever the folder is called: a folder a
    /// sync tool renamed (`steam-1 (1)`) still protects its objects,
    /// although readers ignore it. A link directly in `snapshots/` stops
    /// GC: it is not followed, and what is behind it might be manifests.
    fn manifest_files(&self) -> Result<Vec<PathBuf>, SavesError> {
        let top = Path::new(SNAPSHOTS);
        let mut files = Vec::new();
        for item in self.list_for_marking(top)? {
            let folder = top.join(&item.name);
            if !item.is_dir {
                if self.kind_of(&folder)? == Some(EntryKind::NotAFile) {
                    return Err(stopped(
                        &folder,
                        "is a link, which garbage collection does not follow",
                    ));
                }
                continue;
            }
            for file in self.list_for_marking(&folder)? {
                if !file.is_dir && file.name.ends_with(".json") {
                    files.push(folder.join(&file.name));
                }
            }
        }
        Ok(files)
    }

    /// Reads one manifest for marking. Laxer than [`Vault::read_manifest`]
    /// on purpose: a file whose name does not match its content (a copy
    /// made by a sync tool) still protects the objects it names. Stricter
    /// on the format: a manifest of another format may use objects in ways
    /// this code cannot see, so it stops garbage collection.
    fn manifest_for_marking(&self, path: &Path) -> Result<SnapshotManifest, SavesError> {
        let mut bytes = Vec::new();
        self.fs()
            .open(&self.dir().join(path))
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(SavesError::io("read", shown_path(path)))?;
        let manifest: SnapshotManifest = serde_json::from_slice(&bytes)
            .map_err(|e| stopped(path, &format!("is not a snapshot manifest ({e})")))?;
        if manifest.format != MANIFEST_FORMAT {
            let problem = format!(
                "has manifest format {}, not {MANIFEST_FORMAT}",
                manifest.format
            );
            return Err(stopped(path, &problem));
        }
        Ok(manifest)
    }

    /// How many devices the vault shows: this one, every device that took
    /// a manifest in `snapshots/` or in the quarantine, and every
    /// `devices/*.json`. A quarantined manifest that cannot be read counts
    /// as one more device: when in doubt, keep the quarantine.
    fn devices_seen(&self, marked: &Marked, this_device: Uuid) -> Result<usize, SavesError> {
        let mut devices = marked.devices.clone();
        devices.insert(this_device.to_string());
        for (batch, manifest) in self.manifests_in_trash()? {
            let path = Path::new(TRASH).join(batch).join(manifest.vault_path());
            match self.manifest_for_marking(&path) {
                Ok(m) => devices.insert(m.device.to_string()),
                Err(_) => devices.insert(format!("unreadable {}", shown_path(&path))),
            };
        }
        for item in self.list_for_marking(Path::new(DEVICES))? {
            if let Some(id) = item.name.strip_suffix(".json") {
                // The same spelling as manifest device ids, so one device
                // with a passport counts once.
                let id = Uuid::try_parse(id).map_or(id.to_string(), |u| u.to_string());
                devices.insert(id);
            }
        }
        Ok(devices.len())
    }

    /// Objects in `in_use` that are not in `objects/`.
    fn missing_objects(
        &self,
        in_use: &BTreeSet<ObjectId>,
    ) -> Result<BTreeSet<ObjectId>, SavesError> {
        let stored: BTreeSet<ObjectId> = self.objects_in(Path::new(""))?.into_iter().collect();
        Ok(in_use.difference(&stored).copied().collect())
    }

    /// Moves every object in use that is missing from `objects/` back from
    /// the quarantine, if it is there. Returns how many came back. An
    /// object that is nowhere stays missing; `verify` reports it.
    fn rescue(&self, in_use: &BTreeSet<ObjectId>) -> Result<usize, SavesError> {
        let mut rescued = 0;
        for id in self.missing_objects(in_use)? {
            if self.take_back_from_trash(&id.vault_path())? {
                rescued += 1;
            }
        }
        Ok(rescued)
    }

    /// Moves every stored object that is not in use into `batch`. Returns
    /// how many moved.
    fn sweep(
        &mut self,
        in_use: &BTreeSet<ObjectId>,
        batch: &TrashBatch,
    ) -> Result<usize, SavesError> {
        let mut moved = 0;
        for id in self.objects_in(Path::new(""))? {
            if !in_use.contains(&id) {
                self.move_to_trash(batch, &id.vault_path())?;
                moved += 1;
            }
        }
        Ok(moved)
    }

    fn list_for_marking(&self, path: &Path) -> Result<Vec<DirItem>, SavesError> {
        self.fs()
            .list_dir(&self.dir().join(path))
            .map_err(SavesError::io("list", shown_path(path)))
    }
}

/// What the mark step found.
#[derive(Debug, Default)]
struct Marked {
    in_use: BTreeSet<ObjectId>,
    /// Device ids of the manifests, as text.
    devices: BTreeSet<String>,
}

/// The error that stops garbage collection because of one file. It names
/// the file, so the user can move it away, and says nothing was deleted.
fn stopped(path: &Path, problem: &str) -> SavesError {
    SavesError::BadManifest {
        path: shown_path(path),
        reason: format!(
            "{problem}. Garbage collection stopped and deleted nothing; \
             if this is not a snapshot, move it out of snapshots/"
        ),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::manifest::SnapshotKind;
    use crate::names::RelPath;
    use crate::test_support::{HookFs, app_data, at, files_under, new_snapshot, snapshot_at};

    /// The device the test snapshots come from (see `new_snapshot`).
    const DEVICE: Uuid = Uuid::from_u128(0xd1a9);
    const T0: &str = "2026-11-01T12:00:00Z";
    /// The next GC run, which dates T0's batch as first seen.
    const T1: &str = "2026-11-02T12:00:00Z";
    /// 7 days after T1: T0's batch is due.
    const T8: &str = "2026-11-09T12:00:00Z";

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    fn orphan(vault: &Vault, content: &[u8]) -> ObjectId {
        vault.put_object(&mut &content[..]).unwrap().id
    }

    fn gc(vault: &mut Vault, now: &str) -> GcReport {
        vault.collect_garbage(at(now), DEVICE).unwrap()
    }

    /// Files in the quarantine, as paths inside their batch, without the
    /// "first seen" markers.
    fn in_trash(dir: &Path) -> Vec<String> {
        files_under(&dir.join("trash"))
            .into_iter()
            .map(|p| p.split_once('/').unwrap().1.to_string())
            .filter(|p| !p.starts_with("seen-"))
            .collect()
    }

    fn assert_clean(vault: &Vault) {
        let report = vault.verify().unwrap();
        assert!(report.is_clean(), "{report:?}");
    }

    /// Invariant 7, the plain case.
    #[test]
    fn unused_objects_go_to_the_quarantine_and_used_ones_stay() {
        let (dir, mut vault) = new_vault();
        snapshot_at(
            &vault,
            T0,
            SnapshotKind::PreLaunch,
            &[("a", b"aa"), ("b", b"bb")],
        );
        let unused = orphan(&vault, b"nobody uses me");

        assert_eq!(
            gc(&mut vault, T0),
            GcReport {
                objects_in_use: 2,
                moved_to_trash: 1,
                ..GcReport::default()
            }
        );
        assert!(!vault.has_object(unused).unwrap());
        assert_eq!(
            in_trash(dir.path()),
            [unused.vault_path().to_string_lossy().replace('\\', "/")]
        );
        assert_clean(&vault);
    }

    /// Invariant 7: a manifest written right before GC protects its
    /// objects; a snapshot that was abandoned (never finished) does not.
    #[test]
    fn a_snapshot_written_right_before_gc_keeps_its_objects() {
        let (_dir, mut vault) = new_vault();
        let abandoned = {
            let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
            writer
                .add_file(
                    &app_data(),
                    RelPath::new("x").unwrap(),
                    &mut &b"half"[..],
                    None,
                )
                .unwrap()
            // dropped without finish: no manifest
        };
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        let used = writer
            .add_file(
                &app_data(),
                RelPath::new("y").unwrap(),
                &mut &b"whole"[..],
                None,
            )
            .unwrap();
        writer.finish().unwrap();

        gc(&mut vault, T0);
        assert!(vault.has_object(used).unwrap());
        assert!(!vault.has_object(abandoned).unwrap());
        assert_clean(&vault);
    }

    /// A batch is emptied 7 days after a later run first saw it, and only
    /// if its own name is 7 days old too.
    #[test]
    fn the_quarantine_is_emptied_seven_days_after_it_was_first_seen() {
        let (dir, mut vault) = new_vault();
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        orphan(&vault, b"old");
        gc(&mut vault, T0); // makes the batch
        gc(&mut vault, T1); // first sees it

        assert_eq!(gc(&mut vault, "2026-11-09T12:00:00Z").deleted_from_trash, 1);
        assert_eq!(in_trash(dir.path()), Vec::<String>::new());
        assert_eq!(files_under(&dir.path().join("trash")), Vec::<String>::new());
        assert_clean(&vault);
    }

    #[test]
    fn a_batch_first_seen_less_than_seven_days_ago_stays() {
        let (dir, mut vault) = new_vault();
        orphan(&vault, b"old");
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        assert_eq!(gc(&mut vault, "2026-11-09T11:59:59Z").deleted_from_trash, 0);
        assert_eq!(in_trash(dir.path()).len(), 1);
    }

    /// Red team finding 1: GC with the clock behind, then with the right
    /// clock, emptied the batch at once.
    #[test]
    fn a_batch_made_with_the_clock_behind_does_not_expire_at_once() {
        let (dir, mut vault) = new_vault();
        orphan(&vault, b"swept with a wrong clock");
        gc(&mut vault, "2025-01-01T00:00:00Z");
        assert_eq!(gc(&mut vault, "2026-11-17T00:00:00Z").deleted_from_trash, 0);
        assert_eq!(gc(&mut vault, "2026-11-23T23:59:59Z").deleted_from_trash, 0);
        assert_eq!(in_trash(dir.path()).len(), 1);
        assert_eq!(gc(&mut vault, "2026-11-24T00:00:00Z").deleted_from_trash, 1);
    }

    /// Red team finding 1, the same in a new session: the vault was
    /// closed between the two runs, so nothing in memory helps.
    #[test]
    fn a_batch_made_with_the_clock_behind_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        {
            let mut vault = Vault::open_or_create(dir.path()).unwrap();
            orphan(&vault, b"swept with a wrong clock");
            gc(&mut vault, "2025-01-01T00:00:00Z");
        }
        let mut vault = Vault::open(dir.path()).unwrap();
        assert_eq!(gc(&mut vault, "2026-11-17T00:00:00Z").deleted_from_trash, 0);
        assert_eq!(in_trash(dir.path()).len(), 1);
    }

    /// A quarantined object whose content a later snapshot stores again is
    /// written fresh, and the fresh copy survives the quarantine.
    #[test]
    fn content_stored_again_after_quarantine_is_not_lost() {
        let (_dir, mut vault) = new_vault();
        let id = orphan(&vault, b"comes back");
        gc(&mut vault, T0);
        assert!(!vault.has_object(id).unwrap());

        snapshot_at(&vault, T1, SnapshotKind::PreLaunch, &[("a", b"comes back")]);
        assert!(vault.has_object(id).unwrap());
        assert_clean(&vault);

        gc(&mut vault, T1);
        assert_eq!(gc(&mut vault, "2026-11-20T00:00:00Z").deleted_from_trash, 1);
        assert!(vault.has_object(id).unwrap());
        assert_clean(&vault);
    }

    /// The same, but the fresh copy in `objects/` rots before the batch is
    /// due: emptying heals it from the quarantine copy, and the report
    /// counts that. (Found by mutation testing: the count was not checked
    /// through `collect_garbage`.)
    #[test]
    fn a_rotten_fresh_copy_is_healed_from_the_quarantine_and_counted() {
        let (dir, mut vault) = new_vault();
        let id = orphan(&vault, b"comes back");
        gc(&mut vault, T0);
        snapshot_at(&vault, T1, SnapshotKind::PreLaunch, &[("a", b"comes back")]);
        gc(&mut vault, T1);
        std::fs::write(dir.path().join(id.vault_path()), b"rotten").unwrap();

        let report = gc(&mut vault, "2026-11-20T00:00:00Z");
        assert_eq!((report.objects_healed, report.deleted_from_trash), (1, 0));
        assert_clean(&vault);
    }

    /// A manifest put back by hand (or arriving from a sync tool) gets its
    /// objects back from the quarantine at the next GC.
    #[test]
    fn a_manifest_that_comes_back_gets_its_objects_back() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(
            &vault,
            T0,
            SnapshotKind::PreLaunch,
            &[("a", b"aa"), ("b", b"bb")],
        );
        let manifest = dir.path().join(snapshot.vault_path());
        let aside = dir.path().join("aside.json");
        std::fs::rename(&manifest, &aside).unwrap();
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        assert_eq!(in_trash(dir.path()).len(), 2);

        std::fs::rename(&aside, &manifest).unwrap();
        assert!(!vault.verify().unwrap().is_clean(), "objects are missing");
        let report = gc(&mut vault, "2026-11-20T00:00:00Z");
        assert_eq!(report.rescued, 2);
        assert_eq!(report.deleted_from_trash, 0);
        assert_clean(&vault);
    }

    /// Red team finding 2: a pin that arrives after retention quarantined
    /// its manifest brings the manifest (and its objects) back.
    #[test]
    fn a_pin_for_a_quarantined_manifest_brings_it_back() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(
            &vault,
            "2026-01-01T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("a", b"old save")],
        );
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"new save")]);
        let policy = crate::retention::RetentionPolicy {
            keep_last: 1,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };
        assert_eq!(
            vault.apply_retention(&policy, at(T0)).unwrap().drop,
            std::slice::from_ref(&old)
        );
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        assert!(!vault.has_object(ObjectId::of(b"old save")).unwrap());

        // The pin arrives (from another device, or written by hand).
        let pin = dir
            .path()
            .join("pins")
            .join(old.game.as_str())
            .join(&old.file_name);
        std::fs::create_dir_all(pin.parent().unwrap()).unwrap();
        std::fs::write(&pin, b"{\"pinned_at\": \"2026-11-01T12:00:00Z\"}").unwrap();

        let report = gc(&mut vault, T8);
        assert_eq!(report.manifests_rescued, 1);
        assert_eq!(report.rescued, 1);
        assert!(vault.list_manifests().unwrap().contains(&old));
        assert!(vault.has_object(ObjectId::of(b"old save")).unwrap());
        assert_clean(&vault);
    }

    /// A pin that is already there when GC starts brings its manifest back
    /// before the first mark: the manifest's objects never go into the
    /// quarantine at all. (Found by mutation testing: dropping the first
    /// take-back went unseen, because the second one did the same work.)
    #[test]
    fn a_pin_there_before_gc_keeps_the_objects_out_of_the_quarantine() {
        let (dir, mut vault) = new_vault();
        let old = snapshot_at(
            &vault,
            "2026-01-01T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("a", b"old save")],
        );
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"new save")]);
        let keep_one = crate::retention::RetentionPolicy {
            keep_last: 1,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };
        vault.apply_retention(&keep_one, at(T0)).unwrap();
        // Written by hand: `Vault::pin` refuses a quarantined snapshot.
        let pin = dir
            .path()
            .join("pins")
            .join(old.game.as_str())
            .join(&old.file_name);
        std::fs::create_dir_all(pin.parent().unwrap()).unwrap();
        std::fs::write(&pin, b"{\"pinned_at\": \"2026-11-01T12:00:00Z\"}").unwrap();

        let report = gc(&mut vault, T0);
        assert_eq!(report.manifests_rescued, 1);
        assert_eq!((report.moved_to_trash, report.rescued), (0, 0));
        assert!(vault.list_manifests().unwrap().contains(&old));
        assert!(vault.has_object(ObjectId::of(b"old save")).unwrap());
        assert_clean(&vault);
    }

    /// A pin that arrives while GC sweeps (a sync tool) brings its
    /// manifest back in the same run, before anything can be deleted, and
    /// the report counts it.
    #[test]
    fn a_pin_that_arrives_during_gc_brings_its_manifest_back_in_the_same_run() {
        let dir = tempfile::tempdir().unwrap();
        let (old, pin) = {
            let mut vault = Vault::open_or_create(dir.path()).unwrap();
            let old = snapshot_at(
                &vault,
                "2026-01-01T00:00:00Z",
                SnapshotKind::PreLaunch,
                &[("a", b"old save")],
            );
            snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"new save")]);
            let keep_one = crate::retention::RetentionPolicy {
                keep_last: 1,
                daily_days: 0,
                weekly_weeks: 0,
                pre_restore_days: 0,
                keep_pre_restore: 0,
            };
            vault.apply_retention(&keep_one, at(T0)).unwrap();
            let pin = dir
                .path()
                .join("pins")
                .join(old.game.as_str())
                .join(&old.file_name);
            (old, pin)
        };
        // The pin is written by "a sync tool" at the first move into the
        // quarantine, that is during the sweep.
        let fs = HookFs::new(move |_from, to| {
            let into_trash = to.components().any(|c| c.as_os_str() == "trash");
            if into_trash && !pin.exists() {
                std::fs::create_dir_all(pin.parent().unwrap()).unwrap();
                std::fs::write(&pin, b"{\"pinned_at\": \"2026-11-01T12:00:00Z\"}").unwrap();
            }
        });
        let mut vault = Vault::open_with(fs, dir.path()).unwrap();

        let report = vault.collect_garbage(at(T0), DEVICE).unwrap();
        assert_eq!(report.manifests_rescued, 1);
        assert_eq!((report.moved_to_trash, report.rescued), (1, 1));
        assert!(vault.list_manifests().unwrap().contains(&old));
        assert!(vault.has_object(ObjectId::of(b"old save")).unwrap());
        assert!(vault.verify().unwrap().is_clean());
    }

    /// Only `*.json` files in a game folder are read as manifests. A note
    /// or a folder there does not stop GC.
    #[test]
    fn other_files_in_a_snapshot_folder_do_not_stop_gc() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        let folder = dir.path().join("snapshots").join(snapshot.game.as_str());
        std::fs::write(folder.join("readme.txt"), b"not a manifest").unwrap();
        std::fs::create_dir(folder.join("old.json")).unwrap();
        let unused = orphan(&vault, b"unused");

        let report = gc(&mut vault, T0);
        assert_eq!((report.objects_in_use, report.moved_to_trash), (1, 1));
        assert!(!vault.has_object(unused).unwrap());
        assert!(folder.join("readme.txt").exists());
    }

    /// Red team finding 3: a folder in `snapshots/` that is not a valid game
    /// key (a sync tool's copy, a hand rename) still protects its objects.
    #[test]
    fn manifests_in_a_folder_that_is_not_a_game_key_still_protect_their_objects() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        let folder = dir.path().join("snapshots").join(snapshot.game.as_str());
        std::fs::rename(&folder, folder.with_file_name("steam-1245620 (1)")).unwrap();
        assert_eq!(vault.list_manifests().unwrap(), []);

        let report = gc(&mut vault, T0);
        assert_eq!((report.objects_in_use, report.moved_to_trash), (1, 0));
        assert!(vault.has_object(ObjectId::of(b"aa")).unwrap());
    }

    /// Red team finding 3: a link directly in `snapshots/` is not followed
    /// and stops GC, naming it.
    #[test]
    fn a_link_in_snapshots_stops_gc() {
        let (dir, mut vault) = new_vault();
        orphan(&vault, b"maybe used behind the link");
        let elsewhere = tempfile::tempdir().unwrap();
        crate::test_support::link_folder(
            elsewhere.path(),
            &dir.path().join("snapshots").join("linked"),
        );
        match vault.collect_garbage(at(T0), DEVICE) {
            Err(SavesError::BadManifest { path, .. }) => assert_eq!(path, "snapshots/linked"),
            other => panic!("expected BadManifest, got {other:?}"),
        }
        assert!(!dir.path().join("trash").exists());
    }

    /// An entry in `snapshots/` that cannot be looked at might be a link
    /// to manifests: GC stops instead of taking it for missing. (Found by
    /// mutation testing.)
    #[test]
    fn an_entry_in_snapshots_that_cannot_be_looked_at_stops_gc() {
        let dir = tempfile::tempdir().unwrap();
        {
            let vault = Vault::open_or_create(dir.path()).unwrap();
            orphan(&vault, b"maybe used behind it");
        }
        std::fs::write(dir.path().join("snapshots").join("odd"), b"?").unwrap();
        let fs = HookFs::denying_metadata_of("odd");
        let mut vault = Vault::open_with(fs, dir.path()).unwrap();
        match vault.collect_garbage(at(T0), DEVICE) {
            Err(SavesError::Io { path, .. }) => assert_eq!(path, "snapshots/odd"),
            other => panic!("expected an I/O error, got {other:?}"),
        }
        assert!(!dir.path().join("trash").exists());
    }

    /// Invariant 7 with a manifest that appears while GC sweeps, as a sync
    /// tool could make it appear. The second mark brings its object back.
    #[test]
    fn a_manifest_added_during_gc_keeps_its_objects() {
        // The manifest that will appear, made in another vault.
        let other = tempfile::tempdir().unwrap();
        let (incoming, incoming_text) = {
            let source = Vault::open_or_create(other.path()).unwrap();
            let r = snapshot_at(&source, T0, SnapshotKind::PreLaunch, &[("a", b"shared")]);
            let text = std::fs::read(other.path().join(r.vault_path())).unwrap();
            (r, text)
        };

        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        let target = dir.path().join(incoming.vault_path());
        let mut dropped_in = false;
        let fs = HookFs::new(move |_from, to| {
            let into_trash = to.components().any(|c| c.as_os_str() == "trash");
            if into_trash && !dropped_in {
                std::fs::create_dir_all(target.parent().unwrap()).unwrap();
                std::fs::write(&target, &incoming_text).unwrap();
                dropped_in = true;
            }
        });
        let mut vault = Vault::open_with(fs, dir.path()).unwrap();
        let shared = vault.put_object(&mut &b"shared"[..]).unwrap().id;
        vault.put_object(&mut &b"other"[..]).unwrap();

        let report = vault.collect_garbage(at(T0), DEVICE).unwrap();
        assert!(vault.has_object(shared).unwrap());
        assert_eq!(report.objects_in_use, 1);
        assert_eq!(vault.list_manifests().unwrap(), vec![incoming]);
        assert!(vault.verify().unwrap().is_clean());
    }

    #[test]
    fn an_unreadable_manifest_stops_gc_before_anything_moves() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        let unused = orphan(&vault, b"unused");
        let broken = dir
            .path()
            .join("snapshots")
            .join(snapshot.game.as_str())
            .join("broken.json");
        std::fs::write(&broken, b"{ not json").unwrap();

        assert!(vault.collect_garbage(at(T0), DEVICE).is_err());
        assert!(vault.has_object(unused).unwrap());
        assert!(!dir.path().join("trash").exists());
    }

    /// Red team finding 9: one stray `.json` that is not a manifest blocks
    /// GC (that is the safe side), and the error names it and says what
    /// to do.
    #[test]
    fn a_stray_json_file_blocks_gc_and_the_error_names_it() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        let stray = dir
            .path()
            .join("snapshots")
            .join(snapshot.game.as_str())
            .join("settings.json");
        std::fs::write(&stray, b"{\"volume\": 3}").unwrap();

        let err = vault.collect_garbage(at(T0), DEVICE).unwrap_err();
        let SavesError::BadManifest { path, reason } = &err else {
            panic!("expected BadManifest, got {err:?}");
        };
        assert_eq!(path, &format!("snapshots/{}/settings.json", snapshot.game));
        assert!(reason.contains("deleted nothing"), "{reason}");
        assert!(reason.contains("move it out of snapshots/"), "{reason}");
        assert!(err.to_string().contains("settings.json"));

        std::fs::remove_file(&stray).unwrap();
        gc(&mut vault, T0);
    }

    #[test]
    fn a_manifest_of_another_format_stops_gc() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        orphan(&vault, b"unused");
        let path = dir.path().join(snapshot.vault_path());
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\"format\": 1", "\"format\": 2");
        std::fs::write(&path, text).unwrap();
        match vault.collect_garbage(at(T0), DEVICE) {
            Err(SavesError::BadManifest { reason, .. }) => {
                assert!(reason.contains("format 2"), "{reason}");
            }
            other => panic!("expected BadManifest, got {other:?}"),
        }
        assert!(!dir.path().join("trash").exists());
    }

    /// A copy of a manifest under another name (a sync tool's conflict
    /// copy) is not trusted by readers, but its objects stay protected.
    #[test]
    fn a_sync_tool_copy_of_a_manifest_still_protects_its_objects() {
        let (dir, mut vault) = new_vault();
        let snapshot = snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        let original = dir.path().join(snapshot.vault_path());
        let copy = original.with_file_name(
            snapshot
                .file_name
                .replace(".json", ".sync-conflict-20261117.json"),
        );
        std::fs::rename(&original, &copy).unwrap();

        let report = gc(&mut vault, T0);
        assert_eq!(report.objects_in_use, 1);
        assert_eq!(report.moved_to_trash, 0);
        assert!(vault.has_object(ObjectId::of(b"aa")).unwrap());
    }

    /// Red team finding 8: a vault that shows a second device never
    /// empties its quarantine, and says so.
    #[test]
    fn a_vault_with_several_devices_never_empties_the_quarantine() {
        // A manifest from another device.
        let (dir, mut vault) = new_vault();
        let mut info = new_snapshot();
        info.device = Uuid::from_u128(0xbeef);
        vault.begin_snapshot(info).unwrap().finish().unwrap();
        orphan(&vault, b"old");
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        let report = gc(&mut vault, "2027-01-01T00:00:00Z");
        assert_eq!(
            report.emptying,
            TrashEmptying::HeldForSeveralDevices { devices: 2 }
        );
        assert_eq!(report.deleted_from_trash, 0);
        assert_eq!(in_trash(dir.path()).len(), 1);

        // Only a device passport of another device.
        let (dir, mut vault) = new_vault();
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[]);
        let laptop = crate::vault::DeviceInfo {
            id: Uuid::from_u128(0xbeef),
            name: "Laptop".into(),
        };
        vault.write_device(&laptop).unwrap();
        let mine = crate::vault::DeviceInfo {
            id: DEVICE,
            name: "Desk".into(),
        };
        vault.write_device(&mine).unwrap();
        orphan(&vault, b"old");
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        let report = gc(&mut vault, "2027-01-01T00:00:00Z");
        assert_eq!(
            report.emptying,
            TrashEmptying::HeldForSeveralDevices { devices: 2 }
        );
        assert_eq!(in_trash(dir.path()).len(), 1);
    }

    /// Red team finding 8: a manifest of another device that sits in the
    /// quarantine counts too (that device may come back).
    #[test]
    fn a_quarantined_manifest_of_another_device_holds_the_quarantine() {
        let (dir, mut vault) = new_vault();
        let mut info = new_snapshot();
        info.device = Uuid::from_u128(0xbeef);
        info.created_at = at("2026-01-01T00:00:00Z");
        vault.begin_snapshot(info).unwrap().finish().unwrap();
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[]);
        let policy = crate::retention::RetentionPolicy {
            keep_last: 1,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };
        assert_eq!(
            vault.apply_retention(&policy, at(T0)).unwrap().drop.len(),
            1
        );
        gc(&mut vault, T0);
        gc(&mut vault, T1);
        let report = gc(&mut vault, "2027-01-01T00:00:00Z");
        assert_eq!(
            report.emptying,
            TrashEmptying::HeldForSeveralDevices { devices: 2 }
        );
        assert_eq!(in_trash(dir.path()).len(), 1);
    }

    /// One device with a passport counts once.
    #[test]
    fn this_devices_own_passport_does_not_count_twice() {
        let (_dir, mut vault) = new_vault();
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[]);
        let mine = crate::vault::DeviceInfo {
            id: DEVICE,
            name: "Desk".into(),
        };
        vault.write_device(&mine).unwrap();
        assert_eq!(gc(&mut vault, T0).emptying, TrashEmptying::Done);
    }

    /// The vault never moves or deletes a file it did not create.
    #[test]
    fn foreign_files_in_objects_are_left_alone() {
        let (dir, mut vault) = new_vault();
        let foreign: Vec<PathBuf> = vec![
            dir.path().join("objects").join("readme.txt"),
            dir.path().join("objects").join("ab").join("notes.txt"),
        ];
        for path in &foreign {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"mine").unwrap();
        }
        assert_eq!(gc(&mut vault, T0).moved_to_trash, 0);
        gc(&mut vault, "2027-01-01T00:00:00Z");
        for path in &foreign {
            assert!(path.exists());
        }
    }

    /// Retention and GC together: the objects of a dropped snapshot leave
    /// only through the quarantine, and the ones still shared stay.
    #[test]
    fn retention_then_gc_frees_only_what_nobody_uses() {
        let (dir, mut vault) = new_vault();
        snapshot_at(
            &vault,
            "2026-09-01T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("shared", b"same"), ("old", b"only old")],
        );
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("shared", b"same")]);
        let policy = crate::retention::RetentionPolicy {
            keep_last: 1,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };
        let plan = vault.apply_retention(&policy, at(T0)).unwrap();
        assert_eq!(plan.drop.len(), 1);
        let report = gc(&mut vault, T0);
        assert_eq!(report.moved_to_trash, 1);
        assert!(vault.has_object(ObjectId::of(b"same")).unwrap());
        assert!(!vault.has_object(ObjectId::of(b"only old")).unwrap());
        assert_eq!(in_trash(dir.path()).len(), 2, "one manifest, one object");
        assert_clean(&vault);

        gc(&mut vault, T1);
        assert_eq!(gc(&mut vault, T8).deleted_from_trash, 2);
        assert_eq!(in_trash(dir.path()).len(), 0);
        assert_clean(&vault);
    }

    /// Found when restore and GC were merged. An unfinished restore needs
    /// the objects of its `pre_restore` snapshot: recovery deletes the
    /// user's moved-away files only while this vault holds their content.
    /// Retention keeps the snapshots a journal names, so their objects
    /// survive any number of GC runs, also once a quarantine batch is due.
    #[test]
    fn an_unfinished_restore_keeps_its_objects_through_retention_and_gc() {
        let (dir, mut vault) = new_vault();
        let target = snapshot_at(
            &vault,
            "2026-08-01T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("a", b"target")],
        );
        let pre_restore = snapshot_at(
            &vault,
            "2026-09-01T00:00:00Z",
            SnapshotKind::PreRestore,
            &[("a", b"undo")],
        );
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"now")]);
        crate::test_support::pending_restore(&vault, &target, &pre_restore);
        let journals = files_under(&dir.path().join("restores"));
        let keep_nothing = crate::retention::RetentionPolicy {
            keep_last: 0,
            daily_days: 0,
            weekly_weeks: 0,
            pre_restore_days: 0,
            keep_pre_restore: 0,
        };

        for now in [T0, T1, T8] {
            vault.apply_retention(&keep_nothing, at(now)).unwrap();
            gc(&mut vault, now);
        }
        assert_eq!(vault.list_manifests().unwrap().len(), 3);
        for content in [&b"target"[..], b"undo", b"now"] {
            assert!(vault.has_object(ObjectId::of(content)).unwrap());
        }
        assert_eq!(
            files_under(&dir.path().join("restores")),
            journals,
            "GC never touches restore journals"
        );
        assert_clean(&vault);
    }
}
