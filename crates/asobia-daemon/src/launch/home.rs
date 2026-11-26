//! What the daemon knows about a game's saves, for the shared saves adapter
//! (`asobia_launch_host::SaveHome`):
//!
//! | Question | Answer |
//! |---|---|
//! | where the saves are | the game's rules in the database (`save_config`), else the command line's games file (`games.json`) |
//! | what the placeholders mean | the computer's known folders, plus the copy's `<root>` and `<base>` |
//! | which restore ran last | the newer of the database's record and `restores.json`'s |
//! | which device this is | `device.json` in the data folder, the command line's file (made on first use) |
//! | where the vault is | `vault` in the data folder, or `ASOBIA_VAULT` (`Config::vault_dir`) |
//!
//! Nothing here writes but the device id. Errors never carry a path.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use asobia_api::CopyRecord;
use asobia_launch_host::{GameSaves, LastRestore, SaveHome};
use asobia_provider_manual::games_file::{GAMES_FILE, GamesFile};
use asobia_saves::{Anchor, Exclusion, GameInfo, GameKey, Placeholders, SaveRule};
use asobia_store::{CliData, RestoreState, Store};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const DEVICE_FILE: &str = "device.json";

/// One launch's view of the saves.
pub struct DaemonHome {
    store: Store,
    data_dir: PathBuf,
    vault_dir: PathBuf,
    places: Placeholders,
}

impl DaemonHome {
    /// The known folders of this computer, with `<root>` and `<base>` from `copy` when
    /// they are local absolute folders.
    pub fn new(store: Store, data_dir: &Path, vault_dir: &Path, copy: &CopyRecord) -> Self {
        let os = asobia_platform::host_os();
        let mut places = asobia_launch_host::places::this_computer();
        for (anchor, dir) in [
            (Anchor::Root, copy.save_roots.root.as_ref()),
            (Anchor::Base, copy.save_roots.base.as_ref()),
        ] {
            if let Some(dir) = dir.filter(|d| d.is_local_absolute(os)) {
                // Not absolute: the rules using it stay unresolved, which is right.
                let _ = places.set_folder(anchor, PathBuf::from(dir.as_str()));
            }
        }
        Self {
            store,
            data_dir: data_dir.to_path_buf(),
            vault_dir: vault_dir.to_path_buf(),
            places,
        }
    }
}

impl SaveHome for DaemonHome {
    fn vault_dir(&self) -> &Path {
        &self.vault_dir
    }

    fn places(&self) -> &Placeholders {
        &self.places
    }

    fn never_enter(&self) -> Vec<PathBuf> {
        vec![self.vault_dir.clone(), self.data_dir.clone()]
    }

    fn device_id(&self) -> Result<Uuid, String> {
        device_id(&self.data_dir)
    }

    fn last_restore(&self, vault: Uuid, game: &GameKey) -> Result<Option<LastRestore>, String> {
        let key = game.clone();
        let stored = self
            .store
            .read(move |r| r.last_restore(&key))
            .map_err(|e| format!("the database could not be read ({})", e.key()))?
            .map(|r| (r.at, r.pre_restore, r.target, r.state));
        // The command line's own record of its restores (it writes both, or only this).
        let from_cli = CliData::read(&self.data_dir)
            .ok()
            .and_then(|data| {
                data.restores.into_iter().rfind(|r| {
                    r.vault == vault && &r.game == game && r.state != RestoreState::Failed
                })
            })
            .map(|r| (r.at, r.pre_restore, r.target, r.state));
        let newest = match (stored, from_cli) {
            (Some(a), Some(b)) => Some(if b.0 > a.0 { b } else { a }),
            (a, b) => a.or(b),
        };
        Ok(newest.map(|(_, pre_restore, target, state)| LastRestore {
            pre_restore,
            target,
            ran: state == RestoreState::Done,
        }))
    }

    fn source(&self) -> &'static str {
        "daemon launch"
    }
}

/// Where a game's saves are, as the daemon knows it: the database's rules, else the
/// command line's games file. `Ok(None)`: nobody knows. A rule the save engine cannot
/// read makes the whole game unknown (a launch must not take half a copy and call it
/// whole).
pub fn save_rules(
    store: &Store,
    data_dir: &Path,
    key: &GameKey,
) -> Result<Option<GameSaves>, String> {
    let owned = key.clone();
    let (game, config) = store
        .read(move |r| Ok((r.game(&owned)?, r.save_config(&owned)?)))
        .map_err(|e| format!("the database could not be read ({})", e.key()))?;
    let info = GameInfo {
        key: key.clone(),
        title: game
            .as_ref()
            .map_or_else(|| key.as_str().to_owned(), |g| g.title.clone()),
        ext: game.map(|g| g.ext).unwrap_or_default(),
    };
    if let Some(config) = config.filter(|c| !c.rules.is_empty()) {
        return Ok(Some(GameSaves {
            info,
            rules: config.rules,
            exclusions: config.exclusions,
        }));
    }
    // The games file in its one format (`asobia_provider_manual::games_file`), shared with
    // the command line and the games the window adds.
    let file = match fs::read(data_dir.join(GAMES_FILE)) {
        Ok(bytes) => GamesFile::from_json(&bytes).ok(),
        Err(_) => None,
    };
    let Some(entry) = file
        .as_ref()
        .and_then(|f| f.games.get(key.as_str()))
        .filter(|g| !g.rules.is_empty())
    else {
        return Ok(None);
    };
    let rules: Option<Vec<SaveRule>> = entry
        .rules
        .iter()
        .map(|t| SaveRule::parse(t).ok())
        .collect();
    let exclusions: Option<Vec<Exclusion>> = entry
        .exclusions
        .iter()
        .map(|t| Exclusion::parse(t).ok())
        .collect();
    Ok(match (rules, exclusions) {
        (Some(rules), Some(exclusions)) => Some(GameSaves {
            info,
            rules,
            exclusions,
        }),
        _ => None,
    })
}

#[derive(Serialize, Deserialize)]
struct Device {
    id: Uuid,
}

/// This device's id: the one in `device.json` of the data folder (the command line
/// keeps it there too), made on first use. A new file is written whole as a draft and
/// put in place with a hard link, which fails when the name is taken: two programs
/// making it at once both end up with the first one's id.
pub fn device_id(data_dir: &Path) -> Result<Uuid, String> {
    if let Some(id) = read_device(data_dir)? {
        return Ok(id);
    }
    let failed = |e: io::Error| format!("{DEVICE_FILE} could not be written ({})", e.kind());
    let id = Uuid::now_v7();
    let text = serde_json::to_vec_pretty(&Device { id }).map_err(|_| "device id".to_owned())?;
    fs::create_dir_all(data_dir).map_err(failed)?;
    let draft = data_dir.join(format!("{DEVICE_FILE}.{}.part", Uuid::now_v7()));
    let written = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| file.write_all(&text).and_then(|()| file.sync_all()));
    if let Err(e) = written {
        let _ = fs::remove_file(&draft);
        return Err(failed(e));
    }
    let linked = fs::hard_link(&draft, data_dir.join(DEVICE_FILE));
    let _ = fs::remove_file(&draft);
    match linked {
        Ok(()) => Ok(id),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
            read_device(data_dir)?.ok_or_else(|| format!("{DEVICE_FILE} vanished"))
        }
        Err(e) => Err(failed(e)),
    }
}

fn read_device(data_dir: &Path) -> Result<Option<Uuid>, String> {
    match fs::read(data_dir.join(DEVICE_FILE)) {
        Ok(bytes) => serde_json::from_slice::<Device>(&bytes)
            .map(|d| Some(d.id))
            .map_err(|_| format!("{DEVICE_FILE} in the data folder is damaged")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("{DEVICE_FILE} could not be read ({})", e.kind())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_device_id_is_made_once_and_kept() {
        let dir = tempfile::tempdir().unwrap();
        let first = device_id(dir.path()).unwrap();
        assert_eq!(device_id(dir.path()).unwrap(), first);
        // The command line's shape: `{"id": ...}`, and no draft left behind.
        let text = fs::read_to_string(dir.path().join(DEVICE_FILE)).unwrap();
        assert!(text.contains(&first.to_string()));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        fs::write(dir.path().join(DEVICE_FILE), "{").unwrap();
        assert!(device_id(dir.path()).unwrap_err().contains("damaged"));
    }
}
