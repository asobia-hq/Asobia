//! The scan: the launcher's manifest folder becomes a list of installed
//! entries, and the list becomes copy records.
//!
//! ```text
//! <ProgramData>\Epic\EpicGamesLauncher\Data\Manifests\<hash>.item   one per install
//! <ProgramData>\Epic\UnrealEngineLauncher\LauncherInstalled.dat     the launcher's install list
//! ```
//!
//! The manifests are the truth. `LauncherInstalled.dat` is only a
//! cross-check: an entry there with no manifest is an issue (a game that
//! would otherwise vanish without a word).

use std::collections::BTreeSet;

use crate::catalog::{Found, Wanted};
use asobia_api::{
    CloudInfo, CopyFlags, CopyRecord, EntryKind, ExternalId, HostApi, HostError, HostPath,
    InstallState, Installation, Issue, IssueKind, KnownDir, RemoteAsset, SaveRoots, StorePageRef,
};
use serde_json::Value;

use crate::issues::Issues;
use crate::item::{InstalledGame, ItemError, parse_item};
use crate::limits::{
    MAX_DIR_ENTRIES, MAX_INSTALLED_LIST_BYTES, MAX_INSTALLED_LIST_ENTRIES, MAX_ITEM_BYTES,
    MAX_ITEMS,
};
use crate::names::{is_epic_id, is_home_or_above, is_plain_name, parent_of};

/// The manifest folder under the Epic data folder (`ProgramData\Epic`).
pub(crate) fn manifests_dir(epic_root: &HostPath) -> HostPath {
    epic_root.join("EpicGamesLauncher/Data/Manifests")
}

pub(crate) fn installed_list_file(epic_root: &HostPath) -> HostPath {
    epic_root.join("UnrealEngineLauncher/LauncherInstalled.dat")
}

fn game_id(app_name: &str) -> ExternalId {
    ExternalId(app_name.to_owned())
}

/// What the manifest folder gave.
pub(crate) struct Installed {
    /// Every manifest that could be read and trusted, sorted by `AppName`.
    pub(crate) games: Vec<InstalledGame>,
    /// False when a manifest could not be looked at whole (a host failure,
    /// garbage, more manifests than the limit): a game missing from `games`
    /// may still be installed, so nobody may take it as gone.
    pub(crate) complete: bool,
}

/// Every manifest that can be read and trusted, sorted by `AppName`;
/// everything else is an issue. A folder that cannot be listed (a host
/// failure, more entries than the limit) is an error, never an empty
/// list: an empty answer would say every game is gone.
pub(crate) fn read_installed(
    host: &dyn HostApi,
    epic_root: &HostPath,
    issues: &mut Issues,
) -> Result<Installed, HostError> {
    let dir = manifests_dir(epic_root);
    let entries = host.list_dir(&dir, MAX_DIR_ENTRIES)?;
    let mut complete = true;
    let mut files: Vec<(&str, EntryKind)> = entries
        .iter()
        .filter(|entry| is_item_name(&entry.name))
        .map(|entry| (entry.name.as_str(), entry.kind))
        .collect();
    files.sort_unstable_by_key(|(name, _)| *name);
    if files.len() > MAX_ITEMS {
        issues.add(IssueKind::TooLarge, "Manifests");
        files.truncate(MAX_ITEMS);
        complete = false;
    }

    let os = host.os();
    // The user's home, to refuse it (and the folders above it) as a game's folder.
    let home = host.known_dir(KnownDir::Home).ok();
    let mut games: Vec<InstalledGame> = Vec::new();
    let mut seen = BTreeSet::new();
    for (name, kind) in files {
        let subject = format!("Manifests/{name}");
        if kind != EntryKind::File {
            // A link or a folder named like a manifest: not followed.
            issues.add(IssueKind::EntrySkipped, subject);
            continue;
        }
        let bytes = match host.read_file(&dir.join(name), MAX_ITEM_BYTES) {
            Ok(bytes) => bytes,
            Err(error) => {
                issues.host(error, subject);
                complete = false;
                continue;
            }
        };
        match parse_item(&bytes, os) {
            Ok(game)
                if home
                    .as_ref()
                    .is_some_and(|home| is_home_or_above(&game.install_location, home, os)) =>
            {
                issues.add(IssueKind::RefusedPath, subject);
            }
            Ok(game) => {
                // Two manifests for one `AppName` (a leftover): the first
                // by file name wins, so two scans of one disk agree.
                if seen.insert(game.app_name.clone()) {
                    games.push(game);
                } else {
                    let id = game_id(&game.app_name);
                    issues.push(Issue::new(IssueKind::EntrySkipped, subject).for_game(id));
                }
            }
            Err(ItemError::Malformed | ItemError::NoInstallLocation) => {
                // A manifest caught half-written (the launcher updating it) reads
                // as garbage: its game may well still be there.
                issues.add(IssueKind::Malformed, subject);
                complete = false;
            }
            Err(ItemError::BadAppName) => issues.add(IssueKind::EntrySkipped, subject),
            Err(ItemError::RefusedInstallLocation) => issues.add(IssueKind::RefusedPath, subject),
        }
    }
    games.sort_by(|a, b| a.app_name.cmp(&b.app_name));
    check_installed_list(host, epic_root, &games, issues);
    Ok(Installed { games, complete })
}

/// A manifest file name: `<plain name>.item`.
pub(crate) fn is_item_name(name: &str) -> bool {
    name.len() > ".item".len()
        && name.to_ascii_lowercase().ends_with(".item")
        && is_plain_name(name)
}

/// The launcher's own list: an entry without a manifest is an issue.
fn check_installed_list(
    host: &dyn HostApi,
    epic_root: &HostPath,
    games: &[InstalledGame],
    issues: &mut Issues,
) {
    const SUBJECT: &str = "LauncherInstalled.dat";
    let bytes = match host.read_file(&installed_list_file(epic_root), MAX_INSTALLED_LIST_BYTES) {
        Ok(bytes) => bytes,
        // No list is normal (the launcher never wrote it, or the games
        // were all removed).
        Err(HostError::NotFound) => return,
        Err(error) => {
            issues.host(error, SUBJECT);
            return;
        }
    };
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    let Ok(Value::Object(list)) = serde_json::from_slice::<Value>(bytes) else {
        issues.add(IssueKind::Malformed, SUBJECT);
        return;
    };
    let known: BTreeSet<&str> = games.iter().map(|g| g.app_name.as_str()).collect();
    let Some(Value::Array(entries)) = list.get("InstallationList") else {
        return;
    };
    for entry in entries.iter().take(MAX_INSTALLED_LIST_ENTRIES) {
        let Some(app) = entry.get("AppName").and_then(Value::as_str) else {
            continue;
        };
        if is_epic_id(app) && !known.contains(app) {
            issues.push(Issue::new(IssueKind::Missing, SUBJECT).for_game(game_id(app)));
        }
    }
}

/// The games the catalog cache is asked about: the playable installed ones
/// that name a catalog item.
pub(crate) fn pictures_wanted(games: &[InstalledGame]) -> BTreeSet<Wanted> {
    games
        .iter()
        .filter(|game| game.kind.is_playable())
        .filter_map(|game| {
            Some(Wanted {
                item_id: game.catalog_item_id.clone()?,
                namespace: game.catalog_namespace.clone(),
            })
        })
        .collect()
}

/// The pictures the catalog cache had for one installed game.
pub(crate) fn pictures_of_game(found: &Found, game: &InstalledGame) -> Vec<RemoteAsset> {
    if !game.kind.is_playable() {
        return Vec::new();
    }
    let Some(item_id) = game.catalog_item_id.clone() else {
        return Vec::new();
    };
    found
        .get(&Wanted {
            item_id,
            namespace: game.catalog_namespace.clone(),
        })
        .cloned()
        .unwrap_or_default()
}

/// Where the store's page of a playable game is found: its catalog namespace, with the
/// item id and app name that tell two games of one namespace apart (`docs/spec/providers.md`,
/// "Store page"). None for DLC, tools and an entry without a namespace.
pub(crate) fn store_page_of(game: &InstalledGame) -> Option<StorePageRef> {
    if !game.kind.is_playable() {
        return None;
    }
    Some(StorePageRef {
        namespace: game.catalog_namespace.clone()?,
        item_id: game.catalog_item_id.clone(),
        app_name: Some(game.app_name.clone()),
    })
}

/// The copy record of one entry. Looks at the disk once: is the install
/// folder there?
pub(crate) fn copy_of(host: &dyn HostApi, game: &InstalledGame, issues: &mut Issues) -> CopyRecord {
    let dir = &game.install_location;
    let id = game_id(&game.app_name);
    let folder_there = match host.stat(dir) {
        Ok(stat) if stat.kind == EntryKind::Dir => true,
        Ok(_) | Err(HostError::NotFound) => {
            issues.push(Issue::new(IssueKind::Missing, "install folder").for_game(id.clone()));
            false
        }
        Err(error) => {
            issues.push(Issue::from_host(error, "install folder").for_game(id.clone()));
            false
        }
    };
    let install = if folder_there {
        let installation = Installation {
            // Epic has no library folders: the folder that holds the
            // game's folder stands in for it.
            library: parent_of(dir, host.os()),
            dir: dir.clone(),
            size_bytes: game.size_bytes,
            build: game.version.clone(),
        };
        if game.incomplete {
            InstallState::Incomplete(installation)
        } else {
            InstallState::Installed(installation)
        }
    } else {
        // The launcher says installed, the folder is not reachable (a drive
        // that is not plugged in, or deleted by hand). The card stays.
        InstallState::Unavailable
    };
    CopyRecord {
        external_id: id,
        account: None,
        title: game.title.clone(),
        kind: game.kind,
        install,
        // Epic keeps no save locations on this computer. `<base>` is the
        // game's folder, the one place a save rule can start from.
        // `<root>` and `<storeGameId>` have no meaning for Epic here.
        save_roots: SaveRoots {
            root: None,
            base: folder_there.then(|| dir.clone()),
            store_game_id: None,
        },
        local_assets: Vec::new(),
        remote_assets: Vec::new(),
        store_page: store_page_of(game),
        store_art: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags {
            anti_cheat: None,
            parent: game
                .main_game
                .as_ref()
                .filter(|main| **main != game.app_name)
                .map(|main| game_id(main)),
        },
    }
}
