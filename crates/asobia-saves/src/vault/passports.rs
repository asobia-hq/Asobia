//! Game passports and device names: small labels that make the vault
//! readable without the database.
//!
//! Unlike manifests, these files may be rewritten (a game gets renamed, a
//! PC gets a new name). They describe; they are not history. Losing one
//! loses nothing: every manifest carries its own copy of the game info.

use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{DEVICES, GAMES, Replace, Vault};
use crate::error::SavesError;
use crate::fs::Fs;
use crate::manifest::GameInfo;

/// A device that takes snapshots, as stored in `devices/<id>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceInfo {
    pub id: Uuid,
    pub name: String,
}

impl<F: Fs> Vault<F> {
    /// Writes `games/<key>.json` unless it already says exactly this.
    /// Crate-internal: the snapshot writer keeps it up to date.
    pub(crate) fn write_game_passport(&self, game: &GameInfo) -> Result<(), SavesError> {
        let path = Path::new(GAMES).join(format!("{}.json", game.key));
        if self.read_json::<GameInfo>(&path).as_ref() == Some(game) {
            return Ok(());
        }
        self.write_json(&path, game, Replace::Yes)
    }

    /// Writes `devices/<id>.json`. Replaces an older name.
    pub fn write_device(&self, device: &DeviceInfo) -> Result<(), SavesError> {
        let path = Path::new(DEVICES).join(format!("{}.json", device.id));
        self.write_json(&path, device, Replace::Yes)
    }

    /// Reads a small JSON label, or `None` if it is missing or unreadable.
    fn read_json<T: for<'de> Deserialize<'de>>(&self, path: &Path) -> Option<T> {
        let mut bytes = Vec::new();
        self.fs()
            .open(&self.dir().join(path))
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .ok()?;
        serde_json::from_slice(&bytes).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::game;

    #[test]
    fn passports_and_devices_can_be_updated() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let mut info = game();
        vault.write_game_passport(&info).unwrap();
        info.title = "Renamed".into();
        vault.write_game_passport(&info).unwrap();
        let text = std::fs::read_to_string(dir.path().join("games/steam-1245620.json")).unwrap();
        assert!(text.contains("Renamed"));

        let device = DeviceInfo {
            id: Uuid::from_u128(1),
            name: "Desk PC".into(),
        };
        vault.write_device(&device).unwrap();
        vault.write_device(&device).unwrap();
    }

    #[test]
    fn a_device_is_written_and_readable() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let device = DeviceInfo {
            id: Uuid::from_u128(7),
            name: "Laptop".into(),
        };
        vault.write_device(&device).unwrap();
        let path = Path::new(DEVICES).join(format!("{}.json", device.id));
        assert_eq!(vault.read_json::<DeviceInfo>(&path), Some(device));
    }
}
