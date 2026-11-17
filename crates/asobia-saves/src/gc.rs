//! Garbage collection: objects no manifest uses go to the quarantine, and
//! quarantine batches older than 7 days are emptied.
//!
//! The steps, and why each one is there, are in
//! `docs/spec/retention-and-gc.md`. In short:
//!
//! ```text
//! mark     read every manifest; the objects they use are "in use"
//! rescue   an object in use that is only in the quarantine moves back
//! sweep    every other object moves into a new quarantine batch
//! again    mark and rescue once more (a sync tool may have added a manifest)
//! empty    batches 7 days old or more are emptied
//! ```
//!
//! Invariant 7: an object a manifest uses is never deleted, and nothing is
//! deleted without passing through the quarantine first.

use std::collections::BTreeSet;
use std::path::Path;

use jiff::Timestamp;

use crate::error::SavesError;
use crate::fs::Fs;
use crate::manifest::{MANIFEST_FORMAT, SnapshotManifest};
use crate::object_id::ObjectId;
use crate::vault::{ManifestRef, TrashBatch, Vault, shown_path};

/// What one garbage collection did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GcReport {
    /// Objects the manifests use.
    pub objects_in_use: usize,
    /// Unused objects moved into the quarantine by this run.
    pub moved_to_trash: usize,
    /// Objects in use that were brought back from the quarantine.
    pub rescued: usize,
    /// Files deleted from quarantine batches whose 7 days were over.
    pub deleted_from_trash: usize,
}

impl<F: Fs> Vault<F> {
    /// Collects garbage. See the module docs for the steps.
    ///
    /// If any manifest cannot be read, this stops before moving anything
    /// and returns the error: without that manifest it cannot know which
    /// objects are in use.
    ///
    /// Takes `&mut self`, and that is what makes it safe: a snapshot is
    /// written through a [`crate::SnapshotWriter`], which borrows the vault
    /// from `begin_snapshot` to `finish`, so no snapshot can be in progress
    /// while this runs. This does not compile:
    ///
    /// ```compile_fail,E0502
    /// # fn run(mut vault: asobia_saves::Vault, info: asobia_saves::NewSnapshot,
    /// #        now: jiff::Timestamp) -> Result<(), asobia_saves::SavesError> {
    /// let writer = vault.begin_snapshot(info)?;
    /// vault.collect_garbage(now)?; // the writer still borrows the vault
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
    /// let writer = vault.begin_snapshot(info)?;
    /// writer.finish()?;
    /// vault.collect_garbage(now)?;
    /// # Ok(())
    /// # }
    /// ```
    ///
    /// Other processes are kept out by the vault lock. A sync tool writing
    /// into the folder is not; that is what the second mark and the
    /// quarantine are for.
    pub fn collect_garbage(&mut self, now: Timestamp) -> Result<GcReport, SavesError> {
        let mut report = GcReport::default();

        let in_use = self.objects_in_use()?;
        report.rescued += self.rescue(&in_use)?;
        report.moved_to_trash = self.sweep(&in_use, &TrashBatch::new(now))?;

        // Mark again: a manifest that appeared during the sweep gets its
        // objects back before anything is deleted.
        let in_use = self.objects_in_use()?;
        report.rescued += self.rescue(&in_use)?;
        report.objects_in_use = in_use.len();

        let still_missing = self.missing_objects(&in_use)?;
        report.deleted_from_trash = self.empty_expired_trash(now, &still_missing)?;
        Ok(report)
    }

    /// Every object a manifest in `snapshots/` uses.
    fn objects_in_use(&self) -> Result<BTreeSet<ObjectId>, SavesError> {
        let mut in_use = BTreeSet::new();
        for manifest_ref in self.list_manifests()? {
            in_use.extend(self.manifest_for_marking(&manifest_ref)?.objects());
        }
        Ok(in_use)
    }

    /// Reads a manifest for marking. Laxer than [`Vault::read_manifest`]
    /// on purpose: a file whose name does not match its content (a copy
    /// made by a sync tool) still protects the objects it names. Stricter
    /// on the format: a manifest of another format may use objects in ways
    /// this code cannot see, so it stops garbage collection.
    fn manifest_for_marking(
        &self,
        manifest_ref: &ManifestRef,
    ) -> Result<SnapshotManifest, SavesError> {
        let bytes = self.read_manifest_bytes(manifest_ref)?;
        let bad = |reason: String| SavesError::BadManifest {
            path: shown_path(&manifest_ref.vault_path()),
            reason: format!("{reason}; garbage collection stopped, nothing was deleted"),
        };
        let manifest: SnapshotManifest =
            serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        if manifest.format != MANIFEST_FORMAT {
            return Err(bad(format!(
                "format {} is not {MANIFEST_FORMAT}",
                manifest.format
            )));
        }
        Ok(manifest)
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
    fn sweep(&self, in_use: &BTreeSet<ObjectId>, batch: &TrashBatch) -> Result<usize, SavesError> {
        let mut moved = 0;
        for id in self.objects_in(Path::new(""))? {
            if !in_use.contains(&id) {
                self.move_to_trash(batch, &id.vault_path())?;
                moved += 1;
            }
        }
        Ok(moved)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::manifest::SnapshotKind;
    use crate::names::RelPath;
    use crate::test_support::{HookFs, app_data, at, files_under, new_snapshot, snapshot_at};

    const T0: &str = "2026-11-01T12:00:00Z";

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    fn orphan(vault: &Vault, content: &[u8]) -> ObjectId {
        vault.put_object(&mut &content[..]).unwrap().id
    }

    /// Files in the quarantine, as paths inside their batch.
    fn in_trash(dir: &Path) -> Vec<String> {
        files_under(&dir.join("trash"))
            .into_iter()
            .map(|p| p.split_once('/').unwrap().1.to_string())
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

        let report = vault.collect_garbage(at(T0)).unwrap();
        assert_eq!(
            report,
            GcReport {
                objects_in_use: 2,
                moved_to_trash: 1,
                rescued: 0,
                deleted_from_trash: 0,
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

        vault.collect_garbage(at(T0)).unwrap();
        assert!(vault.has_object(used).unwrap());
        assert!(!vault.has_object(abandoned).unwrap());
        assert_clean(&vault);
    }

    #[test]
    fn the_quarantine_is_emptied_after_seven_days() {
        let (dir, mut vault) = new_vault();
        snapshot_at(&vault, T0, SnapshotKind::PreLaunch, &[("a", b"aa")]);
        orphan(&vault, b"old");
        vault.collect_garbage(at(T0)).unwrap();

        let report = vault.collect_garbage(at("2026-11-08T11:59:59Z")).unwrap();
        assert_eq!(report.deleted_from_trash, 0);
        assert_eq!(in_trash(dir.path()).len(), 1);

        let report = vault.collect_garbage(at("2026-11-08T12:00:00Z")).unwrap();
        assert_eq!(report.deleted_from_trash, 1);
        assert_eq!(files_under(&dir.path().join("trash")), Vec::<String>::new());
        assert_clean(&vault);
    }

    /// A quarantined object whose content a later snapshot stores again is
    /// written fresh, and the fresh copy survives the quarantine.
    #[test]
    fn content_stored_again_after_quarantine_is_not_lost() {
        let (_dir, mut vault) = new_vault();
        let id = orphan(&vault, b"comes back");
        vault.collect_garbage(at(T0)).unwrap();
        assert!(!vault.has_object(id).unwrap());

        snapshot_at(
            &vault,
            "2026-11-02T00:00:00Z",
            SnapshotKind::PreLaunch,
            &[("a", b"comes back")],
        );
        assert!(vault.has_object(id).unwrap());
        assert_clean(&vault);

        vault.collect_garbage(at("2026-11-20T00:00:00Z")).unwrap();
        assert!(vault.has_object(id).unwrap());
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
        vault.collect_garbage(at(T0)).unwrap();
        assert_eq!(in_trash(dir.path()).len(), 2);

        std::fs::rename(&aside, &manifest).unwrap();
        assert!(!vault.verify().unwrap().is_clean(), "objects are missing");
        let report = vault.collect_garbage(at("2026-11-20T00:00:00Z")).unwrap();
        assert_eq!(report.rescued, 2);
        assert_eq!(report.deleted_from_trash, 0);
        assert_clean(&vault);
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

        let report = vault.collect_garbage(at(T0)).unwrap();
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

        let err = vault.collect_garbage(at(T0)).unwrap_err();
        match err {
            SavesError::BadManifest { path, reason } => {
                assert_eq!(path, format!("snapshots/{}/broken.json", snapshot.game));
                assert!(reason.contains("nothing was deleted"), "{reason}");
            }
            other => panic!("expected BadManifest, got {other:?}"),
        }
        assert!(vault.has_object(unused).unwrap());
        assert!(!dir.path().join("trash").exists());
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
        assert!(matches!(
            vault.collect_garbage(at(T0)),
            Err(SavesError::BadManifest { .. })
        ));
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

        let report = vault.collect_garbage(at(T0)).unwrap();
        assert_eq!(report.objects_in_use, 1);
        assert_eq!(report.moved_to_trash, 0);
        assert!(vault.has_object(ObjectId::of(b"aa")).unwrap());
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
        let report = vault.collect_garbage(at(T0)).unwrap();
        assert_eq!(report.moved_to_trash, 0);
        vault.collect_garbage(at("2027-01-01T00:00:00Z")).unwrap();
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
        };
        let plan = vault.apply_retention(&policy, at(T0)).unwrap();
        assert_eq!(plan.drop.len(), 1);
        let report = vault.collect_garbage(at(T0)).unwrap();
        assert_eq!(report.moved_to_trash, 1);
        assert!(vault.has_object(ObjectId::of(b"same")).unwrap());
        assert!(!vault.has_object(ObjectId::of(b"only old")).unwrap());
        assert_eq!(in_trash(dir.path()).len(), 2, "one manifest, one object");
        assert_clean(&vault);

        vault.collect_garbage(at("2026-11-08T12:00:00Z")).unwrap();
        assert_eq!(in_trash(dir.path()).len(), 0);
        assert_clean(&vault);
    }
}
