//! Builds one snapshot: files first, manifest last.
//!
//! The writer stores each file as an object right away and only writes the
//! manifest in [`SnapshotWriter::finish`]. If anything fails before that, no
//! manifest exists, and the stored objects are just unused (garbage
//! collection removes them later).
//!
//! The writer decides `complete` by itself, so a snapshot can never claim
//! to be complete when it is not (invariant 10). A file handed to
//! [`SnapshotWriter::add_file`] ends up in the entries, or in the skipped
//! list when storing it fails. A file the writer refuses outright (unknown
//! root, or a name that clashes with another file on Windows) is not
//! recorded, but it marks the snapshot incomplete. One bad file never
//! costs the whole snapshot.
//!
//! Finding the files is not done here: the caller hands files in one by
//! one, or [`Vault::capture_scan`] does it from a scan of save folders.

use std::collections::BTreeMap;
use std::io::Read;

use uuid::Uuid;

use crate::error::SavesError;
use crate::fs::Fs;
use crate::manifest::{
    CoveredRule, Entry, FileKeys, GameInfo, MANIFEST_FORMAT, RootInfo, SkipReason, Skipped,
    SnapshotKind, SnapshotManifest, check_roots,
};
use crate::names::{RelPath, RootToken};
use crate::object_id::ObjectId;
use crate::vault::Vault;

/// Everything about a snapshot except its files.
#[derive(Debug, Clone)]
pub struct NewSnapshot {
    pub game: GameInfo,
    pub device: Uuid,
    pub created_at: jiff::Timestamp,
    pub kind: SnapshotKind,
    pub session: Option<Uuid>,
    pub parent: Option<Uuid>,
    pub label: Option<String>,
    pub context: BTreeMap<String, String>,
    pub roots: BTreeMap<RootToken, RootInfo>,
}

/// A path checked by [`SnapshotWriter::claim`] and not recorded yet.
#[derive(Debug)]
pub(crate) struct Claim {
    root: RootToken,
    path: RelPath,
}

/// A snapshot being written. Get one from [`Vault::begin_snapshot`].
#[derive(Debug)]
pub struct SnapshotWriter<'v, F: Fs> {
    vault: &'v Vault<F>,
    info: NewSnapshot,
    entries: Vec<Entry>,
    skipped: Vec<Skipped>,
    /// Every file handed in so far, to refuse clashes on the spot.
    keys: FileKeys,
    /// Set when a file that belongs in the snapshot is neither stored nor
    /// recorded as skipped (it was refused, or could not be recorded). The
    /// snapshot is then incomplete.
    lost_any: bool,
    /// What the scan behind this snapshot covered (rules, exclusions);
    /// set by `capture_scan`.
    coverage: Option<(Vec<CoveredRule>, Vec<String>)>,
}

impl<F: Fs> Vault<F> {
    /// Starts a snapshot. Nothing is written until files are added.
    /// Refuses roots that Windows would see as one folder.
    pub fn begin_snapshot(&self, info: NewSnapshot) -> Result<SnapshotWriter<'_, F>, SavesError> {
        check_roots(&info.roots).map_err(SavesError::RootsClash)?;
        Ok(SnapshotWriter {
            vault: self,
            info,
            entries: Vec::new(),
            skipped: Vec::new(),
            keys: FileKeys::default(),
            lost_any: false,
            coverage: None,
        })
    }
}

impl<F: Fs> SnapshotWriter<'_, F> {
    /// Stores one file. `root` must be one of the snapshot's roots.
    ///
    /// If storing fails, the file is recorded as skipped (`read_error` when
    /// `content` could not be read, `store_error` otherwise), so the
    /// snapshot will say it is incomplete. The error is still returned:
    /// a [`SavesError::SourceRead`] usually means "go on with the next
    /// file"; anything else usually means the vault is in trouble and the
    /// snapshot should stop.
    pub fn add_file(
        &mut self,
        root: &RootToken,
        path: RelPath,
        content: &mut dyn Read,
        mtime_ns: Option<i64>,
    ) -> Result<ObjectId, SavesError> {
        let claim = self.claim(root, path)?;
        match self.vault.put_object(content) {
            Ok(stored) => {
                self.push_entry(claim, stored.id, stored.size, mtime_ns);
                Ok(stored.id)
            }
            Err(err) => {
                let reason = match err {
                    SavesError::SourceRead(_) => SkipReason::ReadError,
                    _ => SkipReason::StoreError,
                };
                self.push_skip(claim, reason);
                Err(err)
            }
        }
    }

    /// Records a file that was seen but not stored, and why. A failure
    /// reason makes the snapshot incomplete. A skipped path is only shown,
    /// never restored, so it may share its name with a stored file; only
    /// its root must be declared.
    pub fn skip(
        &mut self,
        root: &RootToken,
        path: RelPath,
        reason: SkipReason,
    ) -> Result<(), SavesError> {
        if !self.info.roots.contains_key(root) {
            self.lost_any = true;
            return Err(SavesError::UnknownRoot(root.to_string()));
        }
        self.push_skip(
            Claim {
                root: root.clone(),
                path,
            },
            reason,
        );
        Ok(())
    }

    /// Writes the manifest. The snapshot exists once this returns `Ok`.
    /// The game passport is refreshed afterwards, best effort: it is only
    /// a label, and a sync tool holding it open must not cost a backup.
    pub fn finish(self) -> Result<SnapshotManifest, SavesError> {
        let complete = !self.lost_any && !self.skipped.iter().any(|s| s.reason.is_failure());
        let info = self.info;
        let (rules, exclusions) = self.coverage.unzip();
        let manifest = SnapshotManifest {
            format: MANIFEST_FORMAT,
            id: Uuid::now_v7(),
            game: info.game,
            device: info.device,
            created_at: info.created_at,
            kind: info.kind,
            session: info.session,
            parent: info.parent,
            label: info.label,
            context: info.context,
            roots: info.roots,
            entries: self.entries,
            skipped: self.skipped,
            complete,
            rules,
            exclusions,
        };
        self.vault.write_manifest(&manifest)?;
        let _ = self.vault.write_game_passport(&manifest.game);
        Ok(manifest)
    }

    // The pieces below let code in this crate that reads files itself
    // (`capture.rs`) claim a path first, then decide whether it becomes
    // an entry or a skip. A `Claim` can only come from `claim` and is used
    // up by `push_entry` or `push_skip`, so every recorded path is checked
    // exactly once.

    /// Checks that `root` is declared and that the path does not clash
    /// with a file already handed in. A refused file marks the snapshot
    /// incomplete.
    pub(crate) fn claim(&mut self, root: &RootToken, path: RelPath) -> Result<Claim, SavesError> {
        let result = if !self.info.roots.contains_key(root) {
            Err(SavesError::UnknownRoot(root.to_string()))
        } else {
            self.keys.add(root, &path).map_err(SavesError::PathClash)
        };
        match result {
            Ok(()) => Ok(Claim {
                root: root.clone(),
                path,
            }),
            Err(e) => {
                self.lost_any = true;
                Err(e)
            }
        }
    }

    /// Records a claimed file as stored.
    pub(crate) fn push_entry(
        &mut self,
        claim: Claim,
        object: ObjectId,
        size: u64,
        mtime_ns: Option<i64>,
    ) {
        self.entries.push(Entry {
            root: claim.root,
            path: claim.path,
            object,
            size,
            mtime_ns,
        });
    }

    /// Records a claimed file as skipped.
    pub(crate) fn push_skip(&mut self, claim: Claim, reason: SkipReason) {
        self.skipped.push(Skipped {
            root: claim.root,
            path: claim.path,
            reason,
        });
    }

    /// Marks the snapshot incomplete for a file that could not even be
    /// recorded as skipped.
    pub(crate) fn mark_lost(&mut self) {
        self.lost_any = true;
    }

    /// Records what the scan behind this snapshot covered.
    pub(crate) fn set_coverage(&mut self, rules: Vec<CoveredRule>, exclusions: Vec<String>) {
        self.coverage = Some((rules, exclusions));
    }
}

#[cfg(test)]
mod tests {
    use std::io;

    use super::*;
    use crate::test_support::{app_data, new_snapshot};

    fn new_vault() -> (tempfile::TempDir, Vault) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        (dir, vault)
    }

    fn path(text: &str) -> RelPath {
        RelPath::new(text).unwrap()
    }

    #[test]
    fn a_snapshot_round_trips() {
        let (dir, vault) = new_vault();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .add_file(&app_data(), path("Game/a.sav"), &mut &b"aaa"[..], Some(1))
            .unwrap();
        writer
            .add_file(&app_data(), path("Game/b.sav"), &mut &b"aaa"[..], None)
            .unwrap();
        writer
            .skip(&app_data(), path("Game/log.txt"), SkipReason::Excluded)
            .unwrap();
        let manifest = writer.finish().unwrap();

        assert!(
            manifest.complete,
            "an excluded file does not make it incomplete"
        );
        assert_eq!(manifest.entries.len(), 2);
        assert_eq!(manifest.objects().len(), 1, "same content is stored once");
        let listed = vault.list_manifests().unwrap();
        assert_eq!(vault.read_manifest(&listed[0]).unwrap(), manifest);
        assert!(dir.path().join("games/steam-1245620.json").exists());
    }

    /// Invariant 10: a snapshot with a failed file is marked incomplete.
    #[test]
    fn a_skipped_failure_makes_it_incomplete() {
        let (_dir, vault) = new_vault();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .skip(&app_data(), path("Game/locked.sav"), SkipReason::Busy)
            .unwrap();
        assert!(!writer.finish().unwrap().complete);
    }

    /// Found by review: a caller that logs an `add_file` error and goes on
    /// must still get an incomplete snapshot, not `complete: true`.
    #[test]
    fn a_failed_add_makes_it_incomplete() {
        struct Locked;
        impl Read for Locked {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::new(io::ErrorKind::PermissionDenied, "locked"))
            }
        }
        let (_dir, vault) = new_vault();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .add_file(&app_data(), path("Game/ok.sav"), &mut &b"ok"[..], None)
            .unwrap();
        assert!(
            writer
                .add_file(&app_data(), path("Game/locked.sav"), &mut Locked, None)
                .is_err()
        );
        let manifest = writer.finish().unwrap();
        assert!(!manifest.complete);
        assert_eq!(manifest.skipped[0].reason, SkipReason::ReadError);
    }

    #[test]
    fn unknown_roots_and_duplicates_are_refused_early() {
        let (_dir, vault) = new_vault();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        let other = RootToken::new("winDocuments").unwrap();
        assert!(matches!(
            writer.add_file(&other, path("x"), &mut &b""[..], None),
            Err(SavesError::UnknownRoot(_))
        ));
        writer
            .add_file(&app_data(), path("x"), &mut &b""[..], None)
            .unwrap();
        assert!(matches!(
            writer.add_file(&app_data(), path("X"), &mut &b""[..], None),
            Err(SavesError::PathClash(_))
        ));
        assert!(matches!(
            writer.skip(&other, path("y"), SkipReason::Excluded),
            Err(SavesError::UnknownRoot(_))
        ));
        // A skip is only shown, so it may share a stored file's name.
        writer
            .skip(&app_data(), path("x"), SkipReason::Excluded)
            .unwrap();
    }

    /// Found by review: on Linux `Save.dat` and `save.dat` are two files.
    /// The second one is refused, but the snapshot of everything else is
    /// still written, and it says it is incomplete.
    #[test]
    fn a_case_clash_costs_one_file_not_the_snapshot() {
        let (_dir, vault) = new_vault();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .add_file(&app_data(), path("Save.dat"), &mut &b"1"[..], None)
            .unwrap();
        assert!(
            writer
                .add_file(&app_data(), path("save.dat"), &mut &b"2"[..], None)
                .is_err()
        );
        assert!(
            writer
                .add_file(&app_data(), path("Save.dat/x"), &mut &b"3"[..], None)
                .is_err()
        );
        let manifest = writer.finish().unwrap();
        assert_eq!(manifest.entries.len(), 1);
        assert!(!manifest.complete);
    }

    #[test]
    fn roots_that_clash_on_windows_are_refused() {
        let (_dir, vault) = new_vault();
        let mut info = new_snapshot();
        info.roots.insert(
            RootToken::new("WINAPPDATA").unwrap(),
            RootInfo {
                resolved: "<x>".into(),
            },
        );
        assert!(matches!(
            vault.begin_snapshot(info),
            Err(SavesError::RootsClash(_))
        ));
    }
}
