//! The launch plan for an Epic game: ask the Epic launcher to start it
//! through its URL scheme, and follow the game by its install folder.
//!
//! ```text
//! EpicGamesLauncher.exe com.epicgames.launcher://apps/<namespace>%3A<item>%3A<app>?action=launch&silent=true
//! ```
//!
//! This is the line the launcher's own protocol handler runs when a browser
//! opens such a link. The three parts are the manifest's `CatalogNamespace`,
//! `CatalogItemId` and `AppName`, joined by an escaped colon (`%3A`). The
//! short form with only the app name is deprecated by Epic, so a manifest
//! without all three parts is not launchable here.
//!
//! The launcher stays running after the game, and may show a window of its
//! own (a login, an update), so its processes never count as the game: the
//! plan follows the install folder, as the Steam plan does.
//!
//! The provider starts nothing. It checks what it hands over: every part of
//! the URL is a strict id (no character that needs escaping), the copy is
//! fully installed, and the launcher's program is there. The URL is built
//! from the ids of a manifest the provider reads again right now, never from
//! the copy record's text.

use asobia_api::{
    CopyRecord, EntryKind, HostApi, HostError, HostOs, HostPath, InstallState, KnownDir,
    LaunchExpectations, LaunchPlan, LaunchStep, ProviderError, TrackingHint,
};

use crate::EpicConfig;
use crate::item::InstalledGame;

/// How long the launcher may take before the game shows up: it may update
/// the game, check its files or ask the user to sign in first.
const START_TIMEOUT_SECS: u32 = 300;

/// The launcher's program, relative to its folder (`Epic Games\Launcher`).
/// The new launcher (v2) keeps it right in that folder, under the user's
/// local application data; the old one under `Portal\Binaries`, the 64-bit
/// build first (older installs only have the 32-bit one).
const LAUNCHER_PROGRAMS: [&str; 3] = [
    "EpicGamesLauncher.exe",
    "Portal/Binaries/Win64/EpicGamesLauncher.exe",
    "Portal/Binaries/Win32/EpicGamesLauncher.exe",
];

/// The launch URL for `game`, or `None` if the manifest lacks a part or a
/// part is not a valid id.
pub(crate) fn launch_url(game: &InstalledGame) -> Option<String> {
    // The ids were checked when the manifest was read; checking again here
    // keeps this function safe on its own, whatever calls it.
    let ok = |id: &str| crate::names::is_epic_id(id);
    let namespace = game.catalog_namespace.as_deref().filter(|id| ok(id))?;
    let item = game.catalog_item_id.as_deref().filter(|id| ok(id))?;
    let app = Some(game.app_name.as_str()).filter(|id| ok(id))?;
    Some(format!(
        "com.epicgames.launcher://apps/{namespace}%3A{item}%3A{app}?action=launch&silent=true"
    ))
}

/// The plan for `copy`, whose manifest is `game` (read just now).
pub(crate) fn launch_plan(
    host: &dyn HostApi,
    config: &EpicConfig,
    copy: &CopyRecord,
    game: &InstalledGame,
) -> Result<LaunchPlan, ProviderError> {
    let InstallState::Installed(_) = &copy.install else {
        // Downloading, updating, broken or not there: the launcher would
        // start an update or an install, not the game.
        return Err(ProviderError::NotLaunchable);
    };
    let command = launch_command(host, config, game)?;
    Ok(LaunchPlan {
        steps: vec![LaunchStep::ClientCommand {
            client: command.launcher,
            args: vec![command.url],
        }],
        tracking: TrackingHint::InstallDir {
            dirs: vec![game.install_location.clone()],
            exclude: Vec::new(),
        },
        expect: LaunchExpectations {
            start_timeout_secs: START_TIMEOUT_SECS,
            client_may_prompt: true,
        },
    })
}

/// What starts one game, all from one reading of its manifest: the
/// launcher's program, the one argument it gets, and the game's folder
/// (where it is followed and where its saves start). The daemon builds
/// this itself, with its own host, to check a plugin's plan against
/// (`asobia-daemon`'s `plugins.rs`): a plan that asks anything else does
/// not run. Two equal commands a moment apart: nothing of the game's
/// launch changed in between.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchCommand {
    pub launcher: HostPath,
    pub url: String,
    /// The install folder the manifest names; it was there when read.
    pub install_folder: HostPath,
}

/// The command for `game`, whose manifest was read just now: a playable,
/// complete install whose folder is there, all three ids valid, and the
/// launcher found.
pub(crate) fn launch_command(
    host: &dyn HostApi,
    config: &EpicConfig,
    game: &InstalledGame,
) -> Result<LaunchCommand, ProviderError> {
    if game.incomplete || !game.kind.is_playable() {
        return Err(ProviderError::NotLaunchable);
    }
    let url = launch_url(game).ok_or(ProviderError::NotLaunchable)?;
    match host.stat(&game.install_location) {
        Ok(stat) if stat.kind == EntryKind::Dir => {}
        Ok(_) | Err(HostError::NotFound) => return Err(ProviderError::NotLaunchable),
        Err(cause) => return Err(ProviderError::Host { cause }),
    }
    let launcher = find_launcher(host, config)?;
    Ok(LaunchCommand {
        launcher,
        url,
        install_folder: game.install_location.clone(),
    })
}

/// The launcher's program: in the folder the user chose, or in the usual
/// places: the new launcher's under the user's local application data
/// first, then the old one's under `Program Files (x86)` and `Program Files`.
pub(crate) fn find_launcher(
    host: &dyn HostApi,
    config: &EpicConfig,
) -> Result<HostPath, ProviderError> {
    if host.os() != HostOs::Windows {
        return Err(ProviderError::Unsupported);
    }
    let mut folders: Vec<HostPath> = Vec::new();
    if let Some(chosen) = &config.launcher_dir {
        folders.push(chosen.clone());
    } else {
        for which in [
            KnownDir::LocalAppData,
            KnownDir::ProgramFilesX86,
            KnownDir::ProgramFiles,
        ] {
            match host.known_dir(which) {
                Ok(dir) => folders.push(dir.join("Epic Games/Launcher")),
                Err(HostError::NotSupported | HostError::NotFound) => {}
                Err(cause) => return Err(ProviderError::Host { cause }),
            }
        }
    }
    for folder in folders {
        if !crate::names::is_safe_folder_path(&folder, host.os()) {
            continue;
        }
        for program in LAUNCHER_PROGRAMS {
            let path = folder.join(program);
            match host.stat(&path) {
                Ok(stat) if stat.kind == EntryKind::File => return Ok(path),
                Ok(_) | Err(HostError::NotFound) => {}
                Err(cause) => return Err(ProviderError::Host { cause }),
            }
        }
    }
    Err(ProviderError::StoreNotFound)
}
