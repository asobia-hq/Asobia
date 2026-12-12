//! What the daemon knows about a game's saves, for the shared saves adapter
//! (`asobia_launch_host::SaveHome`):
//!
//! | Question | Answer |
//! |---|---|
//! | where the saves are | the game's rules in the database (`save_config`), else the command line's games file (`games.json`), else the guessed layers of `save_sources` |
//! | what the placeholders mean | the computer's known folders, the copy's `<root>`, `<base>` and `<storeGameId>`, the last scan's `<storeUserId>`, the manifest's `<game>` |
//! | which restore ran last | the newer of the database's record and `restores.json`'s |
//! | which device this is | `device.json` in the data folder, the command line's file (made on first use) |
//! | where the vault is | `vault` in the data folder, or `ASOBIA_VAULT` (`Config::vault_dir`) |
//!
//! Nothing here writes but the device id. Errors never carry a path.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use asobia_api::{CopyRecord, HostPath};
use asobia_launch_host::{GameSaves, LastRestore, SaveHome};
use asobia_provider_manual::games_file::{GAMES_FILE, GamesFile};
use asobia_saves::{Anchor, Exclusion, GameInfo, GameKey, Placeholders, SaveRule, Var};
use asobia_store::{CliData, RestoreState, Store};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::save_sources::{self, Located, SaveSources};

const DEVICE_FILE: &str = "device.json";

/// The values of a launch's value placeholders (see [`DaemonHome::new`]).
#[derive(Debug, Clone, Default)]
pub struct PlaceholderValues {
    pub store_user_ids: Vec<String>,
    pub game: Vec<String>,
}

/// One launch's view of the saves.
pub struct DaemonHome {
    store: Store,
    data_dir: PathBuf,
    vault_dir: PathBuf,
    places: Placeholders,
}

impl DaemonHome {
    /// The known folders of this computer, with `<root>` and `<base>` from `copy` when
    /// they are local absolute folders, and the value placeholders: `<storeGameId>`
    /// from the copy, `<storeUserId>` from the provider's last scan (`user_ids`),
    /// `<game>` from the rules' source (`game_values`). A value that is not a plain
    /// name is left out (the save engine refuses it), so its rules stay unresolved.
    pub fn new(
        store: Store,
        data_dir: &Path,
        vault_dir: &Path,
        copy: Option<&CopyRecord>,
        values: &PlaceholderValues,
    ) -> Self {
        let os = asobia_platform::host_os();
        let mut places = asobia_launch_host::places::this_computer();
        for (anchor, dir) in [
            (Anchor::Root, copy.and_then(|c| c.save_roots.root.as_ref())),
            (Anchor::Base, copy.and_then(|c| c.save_roots.base.as_ref())),
        ] {
            if let Some(dir) = dir.filter(|d| d.is_local_absolute(os)) {
                // Not absolute: the rules using it stay unresolved, which is right.
                let _ = places.set_folder(anchor, PathBuf::from(dir.as_str()));
            }
        }
        if let Some(id) = copy.and_then(|c| c.save_roots.store_game_id.as_ref()) {
            let _ = places.add_value(Var::StoreGameId, id.clone());
        }
        for id in &values.store_user_ids {
            let _ = places.add_value(Var::StoreUserId, id.clone());
        }
        for name in &values.game {
            let _ = places.add_value(Var::Game, name.clone());
        }
        Self {
            store,
            data_dir: data_dir.to_path_buf(),
            vault_dir: vault_dir.to_path_buf(),
            places,
        }
    }
}

impl DaemonHome {
    /// For a game an install engine of Asobia installed: `<base>` is the engine's folder
    /// (`folder`, when it is a local absolute one), whatever copy the store's files have.
    /// With that folder known, a `<root>` the store's files do not give stays "not on this
    /// computer", as for a game the store's own launcher installed (Epic has none: a
    /// `<root>` rule of an Epic game is never a save there). With the folder unknown, a
    /// `<base>` or `<root>` without a folder is "cannot be found right now" (its rules are
    /// a failure: the copy says it is incomplete), never "not on this computer", which
    /// would let a copy without them pass for complete.
    pub fn engine_installed(mut self, folder: Option<&HostPath>) -> Self {
        let os = asobia_platform::host_os();
        let base_set = folder
            .filter(|d| d.is_local_absolute(os))
            .is_some_and(|dir| {
                self.places
                    .set_folder(Anchor::Base, PathBuf::from(dir.as_str()))
                    .is_ok()
            });
        let gaps: &[Anchor] = if base_set {
            &[]
        } else {
            &[Anchor::Base, Anchor::Root]
        };
        for &anchor in gaps {
            if self.places.folder(anchor).is_none() {
                self.places.set_unavailable(anchor);
            }
        }
        self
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

/// Where a game's saves are, in the layers of `save_sources.rs`: the user's rules
/// alone when there are any, else the guessed layers (Steam Cloud and the ludusavi
/// manifest) joined; for a game added by hand, the manifest's rules of the game the user
/// said it is. An empty [`Located`]: nobody knows.
pub fn locate(
    store: &Store,
    data_dir: &Path,
    key: &GameKey,
    sources: &SaveSources,
) -> Result<(GameInfo, Located), String> {
    let (info, user) = user_rules(store, data_dir, key)?;
    match user {
        Some(Some(user)) => {
            return Ok((info, save_sources::from_user(user.rules, user.exclusions)));
        }
        // Rules a person wrote that cannot be read are never swapped for a guess.
        Some(None) => return Ok((info, Located::default())),
        None => {}
    }
    let steam_app = info.ext.get(STEAM_NAMESPACE).map(String::as_str);
    let located = if key.as_str().starts_with(STEAM_KEY_PREFIX) {
        sources.guessed(steam_app)
    } else if info.ext.contains_key(EPIC_NAMESPACE) {
        // Epic keeps no save locations here: the manifest's entry for the game's title,
        // else its install folder's name, when exactly one fits (`guessed_by_store`).
        let folder = install_folder_name(store, key, EPIC_NAMESPACE);
        sources.guessed_by_store(
            &info.title,
            folder.as_deref(),
            &asobia_saves::ludusavi::Store::Epic,
        )
    } else {
        // A game added by hand: only what the user said it is (the window's "Is it X?").
        sources.guessed_by_hand(
            steam_app,
            info.ext.get(LUDUSAVI_NAMESPACE).map(String::as_str),
        )
    };
    Ok((info, located))
}

/// The game's own rules, as a launch takes them: `None` when nobody gave any.
pub fn save_rules(
    store: &Store,
    data_dir: &Path,
    key: &GameKey,
    sources: &SaveSources,
) -> Result<Option<(GameSaves, Vec<String>)>, String> {
    let (info, located) = locate(store, data_dir, key, sources)?;
    if located.is_empty() {
        return Ok(None);
    }
    Ok(Some((
        GameSaves {
            info,
            rules: located.save_rules(),
            exclusions: located.exclusions,
        },
        located.game_values,
    )))
}

/// The namespace of Steam app ids in a game's external ids.
const STEAM_NAMESPACE: &str = "steam";
/// The namespace of the ludusavi manifest's names in a game's external ids (games added by
/// hand that the user said are a known game).
const LUDUSAVI_NAMESPACE: &str = "ludusavi";
/// The start of the keys of Steam's games.
const STEAM_KEY_PREFIX: &str = "steam-";
/// The namespace of Epic's `AppName`s in a game's external ids (the Epic provider's id).
const EPIC_NAMESPACE: &str = "epic";

/// The last name of the install folder of the game's live copy from `provider`, if one is
/// installed (or being updated): a clue for the ludusavi manifest, never a path to use.
fn install_folder_name(store: &Store, key: &GameKey, provider: &str) -> Option<String> {
    let owned = key.clone();
    let copies = store.read(move |r| r.copies_of_game(&owned)).ok()?;
    copies
        .iter()
        .filter(|c| c.removed_at.is_none() && c.provider.0 == provider)
        .find_map(|c| match &c.record.install {
            asobia_api::InstallState::Installed(i) | asobia_api::InstallState::Incomplete(i) => i
                .dir
                .as_str()
                .rsplit(['/', '\\'])
                .find(|part| !part.is_empty())
                .map(str::to_owned),
            _ => None,
        })
}

/// Rules a person gave: the database's rules, else the command line's games file.
/// `Ok((info, None))`: nobody gave any; `Some(None)`: a rule the save engine cannot
/// read, which makes the whole game unknown (a launch must not take half a copy and
/// call it whole).
fn user_rules(
    store: &Store,
    data_dir: &Path,
    key: &GameKey,
) -> Result<(GameInfo, Option<Option<GameSaves>>), String> {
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
        let saves = GameSaves {
            info: info.clone(),
            rules: config.rules,
            exclusions: config.exclusions,
        };
        return Ok((info, Some(Some(saves))));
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
        return Ok((info, None));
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
    let saves = match (rules, exclusions) {
        (Some(rules), Some(exclusions)) => Some(GameSaves {
            info: info.clone(),
            rules,
            exclusions,
        }),
        _ => None,
    };
    Ok((info, Some(saves)))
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

    /// A game an engine of Asobia installed: `<base>` is the engine's folder even when the
    /// store's files have no copy of it; with no folder, a `<base>` or `<root>` rule is a
    /// gap (the copy says it is incomplete). Before, with no copy, `<base>` was "not on
    /// this computer": a copy with none of those saves looked complete.
    #[test]
    fn rt2_an_engines_game_has_its_base_or_a_gap() {
        use asobia_saves::StdFs;
        use asobia_saves::scan::{ScanOptions, scan};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("asobia.db")).unwrap();
        let game_dir = dir.path().join("Game");
        fs::create_dir_all(game_dir.join("Saved")).unwrap();
        fs::write(game_dir.join("Saved/slot1.sav"), "forty hours").unwrap();
        let rules = [
            SaveRule::parse("<base>/Saved").unwrap(),
            SaveRule::parse("<home>/asobia-rt2-no-such-folder-5c1e").unwrap(),
        ];
        let home = || {
            DaemonHome::new(
                store.clone(),
                dir.path(),
                &dir.path().join("vault"),
                None,
                &PlaceholderValues::default(),
            )
        };
        let options = ScanOptions::default();
        let folder = HostPath::new(game_dir.to_str().unwrap());
        let at = scan(
            &StdFs,
            home().engine_installed(Some(&folder)).places(),
            &rules,
            &options,
        );
        assert_eq!(at.files.len(), 1);
        assert!(at.looks_complete());
        let unknown = scan(
            &StdFs,
            home().engine_installed(None).places(),
            &rules,
            &options,
        );
        assert!(unknown.files.is_empty());
        assert!(!unknown.looks_complete(), "a gap, never \"no saves\"");
        store.close().unwrap();
    }

    /// With the engine's folder known, a `<root>` rule (Epic games have no `<root>`) is
    /// "not on this computer", as for the same game installed by Epic's own launcher: the
    /// copy is complete. Before, every `<root>` rule made every copy incomplete for ever
    /// (and a required copy before an uninstall failed every time).
    #[test]
    fn rt3_a_root_rule_is_no_gap_when_the_engines_folder_is_known() {
        use asobia_saves::StdFs;
        use asobia_saves::scan::{ScanOptions, scan};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::open(&dir.path().join("asobia.db")).unwrap();
        let game_dir = dir.path().join("Game");
        fs::create_dir_all(game_dir.join("Saved")).unwrap();
        fs::write(game_dir.join("Saved/slot1.sav"), "forty hours").unwrap();
        let rules = [
            SaveRule::parse("<base>/Saved").unwrap(),
            SaveRule::parse("<root>/userdata/remote").unwrap(),
        ];
        let home = DaemonHome::new(
            store.clone(),
            dir.path(),
            &dir.path().join("vault"),
            None,
            &PlaceholderValues::default(),
        );
        let folder = HostPath::new(game_dir.to_str().unwrap());
        let found = scan(
            &StdFs,
            home.engine_installed(Some(&folder)).places(),
            &rules,
            &ScanOptions::default(),
        );
        assert_eq!(found.files.len(), 1);
        assert!(found.looks_complete(), "{:?}", found.skipped);
        store.close().unwrap();
    }
}
