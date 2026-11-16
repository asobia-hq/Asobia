//! Lays a snapshot out as plain folders, so saves can be used without
//! Asobia.
//!
//! The result looks like this:
//!
//! ```text
//! <target>/
//!   snapshot.json            the manifest, byte for byte as stored
//!   winAppData/              one folder per root (see RootToken::folder_name)
//!     EldenRing/ER0000.sl2
//! ```
//!
//! Rules export keeps, and restore will keep too:
//! - it writes only into an empty or new target folder, and only below it:
//!   every path comes from a checked [`crate::RelPath`];
//! - a file appears under its final name only after its content was
//!   checked against the hash; until then it is a draft next to it;
//! - it never renames over an existing file. On Windows two different
//!   names can mean one file (`LONGFI~1.TXT` is the short name of
//!   `longfilename.txt`), so "the name is new" is asked of the disk right
//!   before each rename, not only of the manifest;
//! - the target must not be inside the vault;
//! - while the export runs, `EXPORT-IN-PROGRESS.txt` sits in the target
//!   folder; it is removed only when everything is written. If it is still
//!   there, the export is not complete.

use std::io::Write;
use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::error::SavesError;
use crate::fs::{Fs, NewFile};
use crate::manifest::SnapshotManifest;
use crate::vault::{ManifestRef, Vault};

/// The manifest at the top of an export. Root folders never contain a dot,
/// so this name cannot clash with one.
pub const MANIFEST_FILE: &str = "snapshot.json";

/// Present while an export is unfinished.
pub const IN_PROGRESS_FILE: &str = "EXPORT-IN-PROGRESS.txt";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExportSummary {
    pub files: usize,
    pub bytes: u64,
    /// Copied from the manifest: `false` means some files were never in the
    /// snapshot to begin with (see `skipped` in `snapshot.json`).
    pub snapshot_complete: bool,
}

impl<F: Fs> Vault<F> {
    /// Writes every file of a snapshot under `target`.
    pub fn export_snapshot(
        &self,
        manifest_ref: &ManifestRef,
        target: &Path,
    ) -> Result<ExportSummary, SavesError> {
        let manifest = self.read_manifest(manifest_ref)?;
        let manifest_bytes = self.read_manifest_bytes(manifest_ref)?;
        let fs = self.fs();
        let inside_vault = std::path::absolute(target)
            .and_then(|t| Ok(t.starts_with(std::path::absolute(self.dir())?)))
            .map_err(SavesError::io("resolve", "."))?;
        if inside_vault {
            return Err(SavesError::ExportInsideVault);
        }
        if !fs
            .list_dir(target)
            .map_err(SavesError::io("list", "."))?
            .is_empty()
        {
            return Err(SavesError::ExportTargetNotEmpty);
        }
        fs.create_dir_all(target)
            .map_err(SavesError::io("create folder", "."))?;
        write_new(
            fs,
            &target.join(IN_PROGRESS_FILE),
            IN_PROGRESS_TEXT.as_bytes(),
            IN_PROGRESS_FILE,
        )?;

        let summary = self.export_files(&manifest, target)?;
        write_new(
            fs,
            &target.join(MANIFEST_FILE),
            &manifest_bytes,
            MANIFEST_FILE,
        )?;
        fs.remove_file(&target.join(IN_PROGRESS_FILE))
            .map_err(SavesError::io("remove", IN_PROGRESS_FILE))?;
        Ok(summary)
    }

    fn export_files(
        &self,
        manifest: &SnapshotManifest,
        target: &Path,
    ) -> Result<ExportSummary, SavesError> {
        let fs = self.fs();
        let mut summary = ExportSummary {
            files: 0,
            bytes: 0,
            snapshot_complete: manifest.complete,
        };
        for entry in &manifest.entries {
            let shown = format!("{}/{}", entry.root.folder_name(), entry.path);
            let dest = entry.path.under(&target.join(entry.root.folder_name()));
            if let Some(parent) = dest.parent() {
                fs.create_dir_all(parent)
                    .map_err(SavesError::io("create folder", shown.clone()))?;
            }

            // Into a draft first; the final name only after the hash check.
            let draft = draft_path(&dest);
            let mut file = fs
                .create_new(&draft)
                .map_err(SavesError::io("create", shown.clone()))?;
            let written = self.read_object(entry.object, &mut file).and_then(|size| {
                file.sync()
                    .map(|()| size)
                    .map_err(SavesError::io("sync", shown.clone()))
            });
            drop(file);
            let size = match written {
                Ok(size) => size,
                Err(err) => {
                    let _ = fs.remove_file(&draft);
                    return Err(err);
                }
            };
            let renamed = match fs.exists(&dest) {
                Ok(false) => fs
                    .rename(&draft, &dest)
                    .map_err(SavesError::io("rename", shown.clone())),
                Ok(true) => Err(SavesError::AlreadyExists(shown.clone())),
                Err(e) => Err(SavesError::io("check", shown.clone())(e)),
            };
            if let Err(err) = renamed {
                let _ = fs.remove_file(&draft);
                return Err(err);
            }
            summary.bytes += size;
            summary.files += 1;
        }
        Ok(summary)
    }
}

const IN_PROGRESS_TEXT: &str = "Asobia is exporting a snapshot into this folder.\n\
If this file is still here, the export did not finish and some files may be missing.\n";

/// `~asobia-<uuid>.part` in the destination's folder, so the final rename
/// stays on the same disk. A fixed-length name, so a long file name does
/// not push the draft over the 255-byte limit.
fn draft_path(dest: &Path) -> PathBuf {
    dest.with_file_name(format!("~asobia-{}.part", Uuid::now_v7()))
}

fn write_new<F: Fs>(fs: &F, path: &Path, bytes: &[u8], shown: &str) -> Result<(), SavesError> {
    let mut file = fs
        .create_new(path)
        .map_err(SavesError::io("create", shown))?;
    file.write_all(bytes)
        .map_err(SavesError::io("write", shown))?;
    file.sync().map_err(SavesError::io("sync", shown))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;
    use crate::manifest::RootInfo;
    use crate::names::{RelPath, RootToken};
    use crate::test_support::{app_data, new_snapshot};

    fn snapshot_with_two_roots(vault: &Vault) -> ManifestRef {
        let steam_user = RootToken::new("steamUser:42").unwrap();
        let mut info = new_snapshot();
        info.roots = BTreeMap::from([
            (
                app_data(),
                RootInfo {
                    resolved: "<winAppData>".into(),
                },
            ),
            (
                steam_user.clone(),
                RootInfo {
                    resolved: "<root>/userdata/<storeUserId>".into(),
                },
            ),
        ]);
        let mut writer = vault.begin_snapshot(info).unwrap();
        writer
            .add_file(
                &app_data(),
                RelPath::new("Game/slot 1.sav").unwrap(),
                &mut &b"one"[..],
                None,
            )
            .unwrap();
        writer
            .add_file(
                &steam_user,
                RelPath::new("remote/cfg.bin").unwrap(),
                &mut &b"two"[..],
                None,
            )
            .unwrap();
        writer.finish().unwrap();
        vault.list_manifests().unwrap().remove(0)
    }

    #[test]
    fn export_gives_back_the_files() {
        let vault_dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(vault_dir.path()).unwrap();
        let manifest_ref = snapshot_with_two_roots(&vault);

        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("export");
        let summary = vault.export_snapshot(&manifest_ref, &target).unwrap();

        assert_eq!(summary.files, 2);
        assert_eq!(summary.bytes, 6);
        assert!(summary.snapshot_complete);
        assert_eq!(
            std::fs::read(target.join("winAppData/Game/slot 1.sav")).unwrap(),
            b"one"
        );
        assert_eq!(
            std::fs::read(target.join("steamUser%3A42/remote/cfg.bin")).unwrap(),
            b"two"
        );
        let stored = std::fs::read(vault_dir.path().join(manifest_ref.vault_path())).unwrap();
        assert_eq!(
            std::fs::read(target.join(MANIFEST_FILE)).unwrap(),
            stored,
            "byte for byte"
        );
        assert!(!target.join(IN_PROGRESS_FILE).exists());
    }

    /// Found by review: a damaged object must not end up under the final
    /// name, and the folder must show the export is unfinished.
    #[test]
    fn a_damaged_object_never_reaches_its_final_name() {
        let vault_dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(vault_dir.path()).unwrap();
        let manifest_ref = snapshot_with_two_roots(&vault);
        let manifest = vault.read_manifest(&manifest_ref).unwrap();
        let damaged = manifest.entries[0].object;
        std::fs::write(
            vault_dir.path().join(damaged.vault_path()),
            zstd::encode_all(&b"WRONG CONTENT"[..], 3).unwrap(),
        )
        .unwrap();

        let out = tempfile::tempdir().unwrap();
        let target = out.path().join("export");
        let err = vault.export_snapshot(&manifest_ref, &target).unwrap_err();
        assert!(matches!(err, SavesError::ObjectCorrupt(_)), "{err:?}");
        assert!(!target.join("winAppData/Game/slot 1.sav").exists());
        assert!(target.join(IN_PROGRESS_FILE).exists());
        let leftovers: Vec<_> = std::fs::read_dir(target.join("winAppData/Game"))
            .unwrap()
            .collect();
        assert!(leftovers.is_empty(), "the draft is removed");
    }

    #[test]
    fn export_refuses_a_target_inside_the_vault() {
        let vault_dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(vault_dir.path()).unwrap();
        let manifest_ref = snapshot_with_two_roots(&vault);
        let inside = vault_dir.path().join("snapshots").join("evil");
        assert!(matches!(
            vault.export_snapshot(&manifest_ref, &inside),
            Err(SavesError::ExportInsideVault)
        ));
    }

    /// Found by review: the draft name used to grow with the file name and
    /// broke the 255-byte limit for long names.
    #[test]
    fn long_file_names_export() {
        let vault_dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(vault_dir.path()).unwrap();
        let long = "n".repeat(230);
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .add_file(
                &app_data(),
                RelPath::new(long.clone()).unwrap(),
                &mut &b"x"[..],
                None,
            )
            .unwrap();
        writer.finish().unwrap();
        let manifest_ref = vault.list_manifests().unwrap().remove(0);
        let out = tempfile::tempdir().unwrap();
        vault
            .export_snapshot(&manifest_ref, &out.path().join("e"))
            .unwrap();
        assert!(out.path().join("e").join("winAppData").join(&long).exists());
    }

    #[test]
    fn export_refuses_a_folder_with_files() {
        let vault_dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(vault_dir.path()).unwrap();
        vault
            .begin_snapshot(new_snapshot())
            .unwrap()
            .finish()
            .unwrap();
        let manifest_ref = vault.list_manifests().unwrap().remove(0);
        let out = tempfile::tempdir().unwrap();
        std::fs::write(out.path().join("keep.txt"), b"mine").unwrap();
        assert!(matches!(
            vault.export_snapshot(&manifest_ref, out.path()),
            Err(SavesError::ExportTargetNotEmpty)
        ));
        assert_eq!(std::fs::read(out.path().join("keep.txt")).unwrap(), b"mine");
    }
}
