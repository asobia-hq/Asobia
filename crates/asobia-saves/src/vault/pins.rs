//! Pins: snapshots that retention must never drop.
//!
//! Manifests never change, so a pin cannot be a field inside one. A pin is
//! its own file, `pins/<game key>/<manifest file name>`, holding the time it
//! was made. One file per pin (not one list per game) means two devices
//! pinning different snapshots never write the same file, so a sync tool
//! never makes a conflict copy of it.
//!
//! The file's presence is the pin; its content is only shown. A pin file
//! that cannot be parsed still counts: when in doubt, keep the snapshot.

use std::collections::BTreeSet;
use std::io;
use std::path::{Path, PathBuf};

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::{ManifestRef, Replace, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;
use crate::names::GameKey;

pub(crate) const PINS: &str = "pins";

/// Contents of a pin file.
#[derive(Debug, Serialize, Deserialize)]
struct Pin {
    pinned_at: Timestamp,
}

/// Where the pin of a snapshot lives, relative to the vault. Refuses a
/// manifest name that is not a plain `.json` file name, so a pin can never
/// land outside `pins/<game key>/`.
fn pin_path(snapshot: &ManifestRef) -> Result<PathBuf, SavesError> {
    let name = &snapshot.file_name;
    let plain = name.ends_with(".json")
        && !name.contains(['/', '\\'])
        && Path::new(name).file_name() == Some(std::ffi::OsStr::new(name));
    if !plain {
        return Err(SavesError::SnapshotNotFound(name.clone()));
    }
    Ok(Path::new(PINS).join(snapshot.game.as_str()).join(name))
}

impl<F: Fs> Vault<F> {
    /// Pins a snapshot, so retention never drops it. Pinning a pinned
    /// snapshot again changes nothing (the first time stays).
    pub fn pin(&self, snapshot: &ManifestRef, now: Timestamp) -> Result<(), SavesError> {
        let path = pin_path(snapshot)?;
        let manifest = snapshot.vault_path();
        if !self
            .fs()
            .exists(&self.dir().join(&manifest))
            .map_err(SavesError::io("check", shown_path(&manifest)))?
        {
            return Err(SavesError::SnapshotNotFound(shown_path(&manifest)));
        }
        if self.is_pinned(snapshot)? {
            return Ok(());
        }
        if let Some(parent) = path.parent() {
            self.ensure_dir(parent)?;
        }
        self.write_json(&path, &Pin { pinned_at: now }, Replace::No)
    }

    /// Removes a pin. Fine if the snapshot was not pinned.
    pub fn unpin(&self, snapshot: &ManifestRef) -> Result<(), SavesError> {
        let path = pin_path(snapshot)?;
        match self.fs().remove_file(&self.dir().join(&path)) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(SavesError::io("unpin", shown_path(&path))(e)),
        }
    }

    pub fn is_pinned(&self, snapshot: &ManifestRef) -> Result<bool, SavesError> {
        let path = pin_path(snapshot)?;
        self.fs()
            .exists(&self.dir().join(&path))
            .map_err(SavesError::io("check", shown_path(&path)))
    }

    /// File names of the pinned manifests of one game. A pin whose
    /// manifest is gone is listed too; it simply matches nothing.
    pub fn pinned_snapshots(&self, game: &GameKey) -> Result<BTreeSet<String>, SavesError> {
        let folder = Path::new(PINS).join(game.as_str());
        let items = self
            .fs()
            .list_dir(&self.dir().join(&folder))
            .map_err(SavesError::io("list", shown_path(&folder)))?;
        Ok(items
            .into_iter()
            .filter(|i| !i.is_dir && i.name.ends_with(".json"))
            .map(|i| i.name)
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::sample_manifest;

    fn now() -> Timestamp {
        "2026-11-17T09:00:00Z".parse().unwrap()
    }

    fn vault_with_a_snapshot() -> (tempfile::TempDir, Vault, ManifestRef) {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        vault.put_object(&mut &b"save one"[..]).unwrap();
        let snapshot = vault.write_manifest(&sample_manifest()).unwrap();
        (dir, vault, snapshot)
    }

    #[test]
    fn pin_and_unpin() {
        let (dir, vault, snapshot) = vault_with_a_snapshot();
        assert!(!vault.is_pinned(&snapshot).unwrap());
        vault.pin(&snapshot, now()).unwrap();
        assert!(vault.is_pinned(&snapshot).unwrap());
        assert_eq!(
            vault.pinned_snapshots(&snapshot.game).unwrap(),
            BTreeSet::from([snapshot.file_name.clone()])
        );
        let file = dir
            .path()
            .join("pins")
            .join(snapshot.game.as_str())
            .join(&snapshot.file_name);
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(
            text.contains("\"pinned_at\": \"2026-11-17T09:00:00Z\""),
            "{text}"
        );

        vault.unpin(&snapshot).unwrap();
        assert!(!vault.is_pinned(&snapshot).unwrap());
        vault.unpin(&snapshot).unwrap();
    }

    #[test]
    fn pinning_twice_keeps_the_first_time() {
        let (dir, vault, snapshot) = vault_with_a_snapshot();
        vault.pin(&snapshot, now()).unwrap();
        vault
            .pin(&snapshot, "2030-01-01T00:00:00Z".parse().unwrap())
            .unwrap();
        let file = dir
            .path()
            .join("pins")
            .join(snapshot.game.as_str())
            .join(&snapshot.file_name);
        assert!(
            std::fs::read_to_string(file)
                .unwrap()
                .contains("2026-11-17")
        );
    }

    #[test]
    fn only_a_snapshot_in_the_vault_can_be_pinned() {
        let (_dir, vault, snapshot) = vault_with_a_snapshot();
        let missing = ManifestRef {
            file_name: "20990101T000000Z-x-y.json".into(),
            ..snapshot
        };
        assert!(matches!(
            vault.pin(&missing, now()),
            Err(SavesError::SnapshotNotFound(_))
        ));
    }

    #[test]
    fn a_name_that_is_not_a_plain_manifest_name_is_refused() {
        let (_dir, vault, snapshot) = vault_with_a_snapshot();
        for name in ["../escape.json", "a/b.json", "a\\b.json", "notes.txt", ".."] {
            let odd = ManifestRef {
                file_name: name.into(),
                ..snapshot.clone()
            };
            assert!(
                matches!(vault.pin(&odd, now()), Err(SavesError::SnapshotNotFound(_))),
                "{name}"
            );
            assert!(vault.unpin(&odd).is_err(), "{name}");
            assert!(vault.is_pinned(&odd).is_err(), "{name}");
        }
    }

    #[test]
    fn listing_ignores_other_files_and_folders() {
        let (dir, vault, snapshot) = vault_with_a_snapshot();
        vault.pin(&snapshot, now()).unwrap();
        let folder = dir.path().join("pins").join(snapshot.game.as_str());
        std::fs::write(folder.join("notes.txt"), b"x").unwrap();
        std::fs::create_dir(folder.join("sub.json")).unwrap();
        assert_eq!(vault.pinned_snapshots(&snapshot.game).unwrap().len(), 1);
    }

    /// Found by mutation testing: only "there was no pin" counts as done.
    /// Any other failure to remove the pin is reported, so the caller does
    /// not believe a snapshot is unpinned while retention still keeps it.
    #[test]
    fn a_pin_that_cannot_be_removed_is_reported() {
        let (dir, vault, snapshot) = vault_with_a_snapshot();
        // A folder where the pin file would be: deleting it as a file fails.
        let pin = dir
            .path()
            .join("pins")
            .join(snapshot.game.as_str())
            .join(&snapshot.file_name);
        std::fs::create_dir_all(&pin).unwrap();
        assert!(matches!(
            vault.unpin(&snapshot),
            Err(SavesError::Io { op: "unpin", .. })
        ));
    }
}
