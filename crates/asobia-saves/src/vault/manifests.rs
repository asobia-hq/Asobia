//! Snapshot manifests in the vault: writing, listing and reading them.
//!
//! A manifest lives at `snapshots/<game key>/<file name>.json` and is never
//! replaced. The file name is derived from the manifest itself (time,
//! device, id), and reading checks that it still matches: a copy made by a
//! sync tool (`...sync-conflict-....json`) is reported, not trusted.

use std::io::Read;
use std::path::{Path, PathBuf};

use super::{Replace, SNAPSHOTS, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;
use crate::manifest::SnapshotManifest;
use crate::names::GameKey;

/// Where a manifest lives: `snapshots/<game>/<file_name>`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ManifestRef {
    pub game: GameKey,
    pub file_name: String,
}

impl ManifestRef {
    /// Path relative to the vault folder.
    pub fn vault_path(&self) -> PathBuf {
        Path::new(SNAPSHOTS)
            .join(self.game.as_str())
            .join(&self.file_name)
    }
}

impl<F: Fs> Vault<F> {
    /// Writes a snapshot manifest. Refuses it if it breaks the format rules
    /// or points at an object that is not stored. Never replaces a
    /// manifest.
    ///
    /// Crate-internal on purpose: snapshots are made with
    /// [`crate::SnapshotWriter`], which decides `complete` by itself.
    pub(crate) fn write_manifest(
        &self,
        manifest: &SnapshotManifest,
    ) -> Result<ManifestRef, SavesError> {
        let manifest_ref = ManifestRef {
            game: manifest.game.key.clone(),
            file_name: manifest.file_name(),
        };
        let path = manifest_ref.vault_path();
        manifest
            .check_writable()
            .map_err(|reason| SavesError::BadManifest {
                path: shown_path(&path),
                reason,
            })?;
        for id in manifest.objects() {
            if !self.has_object(id)? {
                return Err(SavesError::ObjectMissing(id));
            }
        }
        if let Some(parent) = path.parent() {
            self.ensure_dir(parent)?;
        }
        self.write_json(&path, manifest, Replace::No)?;
        Ok(manifest_ref)
    }

    /// All manifests in the vault, sorted by game and then by time.
    pub fn list_manifests(&self) -> Result<Vec<ManifestRef>, SavesError> {
        let games = self
            .fs()
            .list_dir(&self.dir().join(SNAPSHOTS))
            .map_err(SavesError::io("list", SNAPSHOTS))?;
        let mut all = Vec::new();
        for item in games.into_iter().filter(|i| i.is_dir) {
            let Ok(game) = GameKey::new(item.name) else {
                continue; // not a folder the vault made
            };
            all.extend(self.list_game_manifests(&game)?);
        }
        Ok(all)
    }

    /// Manifests of one game, oldest first.
    pub fn list_game_manifests(&self, game: &GameKey) -> Result<Vec<ManifestRef>, SavesError> {
        let folder = Path::new(SNAPSHOTS).join(game.as_str());
        let files = self
            .fs()
            .list_dir(&self.dir().join(&folder))
            .map_err(SavesError::io("list", shown_path(&folder)))?;
        let mut refs: Vec<_> = files
            .into_iter()
            .filter(|i| !i.is_dir && i.name.ends_with(".json"))
            .map(|i| ManifestRef {
                game: game.clone(),
                file_name: i.name,
            })
            .collect();
        refs.sort();
        Ok(refs)
    }

    /// Reads and checks one manifest.
    pub fn read_manifest(
        &self,
        manifest_ref: &ManifestRef,
    ) -> Result<SnapshotManifest, SavesError> {
        let bytes = self.read_manifest_bytes(manifest_ref)?;
        let bad = |reason: String| SavesError::BadManifest {
            path: shown_path(&manifest_ref.vault_path()),
            reason,
        };
        let manifest: SnapshotManifest =
            serde_json::from_slice(&bytes).map_err(|e| bad(e.to_string()))?;
        manifest.check().map_err(bad)?;
        if manifest.game.key != manifest_ref.game {
            return Err(bad(format!("belongs to game {}", manifest.game.key)));
        }
        if manifest.file_name() != manifest_ref.file_name {
            return Err(bad(format!(
                "its name should be {}; it may be a copy made by a sync tool",
                manifest.file_name()
            )));
        }
        Ok(manifest)
    }

    /// The manifest file exactly as stored, for copying it out unchanged.
    pub(crate) fn read_manifest_bytes(
        &self,
        manifest_ref: &ManifestRef,
    ) -> Result<Vec<u8>, SavesError> {
        let path = manifest_ref.vault_path();
        let mut bytes = Vec::new();
        self.fs()
            .open(&self.dir().join(&path))
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(SavesError::io("read", shown_path(&path)))?;
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_manifest;

    #[test]
    fn manifests_need_their_objects_and_are_never_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let manifest = sample_manifest();
        assert!(matches!(
            vault.write_manifest(&manifest),
            Err(SavesError::ObjectMissing(_))
        ));

        vault.put_object(&mut &b"save one"[..]).unwrap();
        let manifest_ref = vault.write_manifest(&manifest).unwrap();
        assert_eq!(vault.read_manifest(&manifest_ref).unwrap(), manifest);
        assert_eq!(vault.list_manifests().unwrap(), vec![manifest_ref]);
        assert!(matches!(
            vault.write_manifest(&manifest),
            Err(SavesError::AlreadyExists(_))
        ));
    }

    #[test]
    fn a_copy_under_another_name_is_reported() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        vault.put_object(&mut &b"save one"[..]).unwrap();
        let manifest_ref = vault.write_manifest(&sample_manifest()).unwrap();

        let original = dir.path().join(manifest_ref.vault_path());
        let copy_name = manifest_ref
            .file_name
            .replace(".json", ".sync-conflict-20261117.json");
        std::fs::copy(&original, original.with_file_name(&copy_name)).unwrap();

        let copy = ManifestRef {
            game: manifest_ref.game.clone(),
            file_name: copy_name,
        };
        assert!(matches!(
            vault.read_manifest(&copy),
            Err(SavesError::BadManifest { .. })
        ));
    }

    #[test]
    fn listing_ignores_folders_and_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        vault.put_object(&mut &b"save one"[..]).unwrap();
        let manifest_ref = vault.write_manifest(&sample_manifest()).unwrap();
        let game_dir = dir.path().join("snapshots").join("steam-1245620");
        std::fs::create_dir(game_dir.join("folder.json")).unwrap();
        std::fs::write(game_dir.join("notes.txt"), b"x").unwrap();
        assert_eq!(vault.list_manifests().unwrap(), vec![manifest_ref]);
    }

    /// Errors name the file by its path inside the vault.
    #[test]
    fn errors_name_the_file_inside_the_vault() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        vault.put_object(&mut &b"save one"[..]).unwrap();
        let manifest = sample_manifest();
        vault.write_manifest(&manifest).unwrap();
        match vault.write_manifest(&manifest) {
            Err(SavesError::AlreadyExists(path)) => {
                assert_eq!(
                    path,
                    format!("snapshots/steam-1245620/{}", manifest.file_name())
                );
            }
            other => panic!("expected AlreadyExists, got {other:?}"),
        }
    }
}
