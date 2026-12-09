//! Epic Games Store provider, layer A: the games the Epic launcher has
//! installed on this computer, read-only.
//!
//! No account, no network, no program of Epic's or anyone else's is run.
//! It reads the launcher's own install manifests through [`HostApi`] only
//! (so it can later run as a plugin process) and never writes. Its launch
//! plan only describes how the launcher starts a game; the core runs it.
//! What it reads, and what is not covered, is in `docs/spec/provider-epic.md`.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `scan` | reads `Manifests/*.item` and `LauncherInstalled.dat`, builds copy records |
//! | `catalog` | the pictures of installed games, from the launcher's catalog cache |
//! | `item` | one manifest: JSON in, checked [`InstalledGame`] out |
//! | `launch` | the launch plan: the launcher's URL scheme, followed by install folder |
//! | `stamp` | the change stamp: has anything a scan reads changed? |
//! | `names` | refuses odd ids, network and device paths, odd folder names |
//! | `limits` | size and count limits against hostile files |
//! | `issues` | collects what went wrong |
//!
//! # How the core uses it
//!
//! ```text
//! let epic = EpicProvider::new(EpicConfig::default());
//! let report = epic.scan(&host, &ScanRequest::default())?;
//! for copy in report.copies.iter().filter(|c| c.kind.is_playable()) { ... }
//! ```

#![forbid(unsafe_code)]

mod catalog;
mod issues;
mod item;
mod launch;
mod limits;
mod names;
mod scan;
mod stamp;

#[cfg(test)]
mod tests;

use asobia_api::{
    AccountsReport, Capability, CopyRecord, EntryKind, FolderRoot, HealthState, HostApi, HostError,
    HostPath, Issue, IssueKind, KnownDir, LaunchPlan, LibraryProvider, Permission,
    ProviderDescriptor, ProviderError, ProviderHealth, ProviderId, ScanReport, ScanRequest,
};

pub use crate::catalog::MEDIA_HOSTS;
pub use crate::item::InstalledGame;
pub use crate::launch::LaunchCommand;

use crate::issues::Issues;
use crate::names::is_safe_folder_path;

/// The provider's id.
pub const EPIC_PROVIDER_ID: &str = "epic";

/// Settings of the Epic provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpicConfig {
    /// Epic's data folder (`ProgramData\Epic`) if it is somewhere else
    /// (tests, a copied folder). When set, no other place is looked at.
    pub data_dir: Option<HostPath>,
    /// The launcher's own folder (`Program Files\Epic Games\Launcher`) if
    /// it is somewhere else. When set, no other place is looked at.
    pub launcher_dir: Option<HostPath>,
}

/// The Epic provider.
#[derive(Debug, Clone, Default)]
pub struct EpicProvider {
    config: EpicConfig,
}

impl EpicProvider {
    pub fn new(config: EpicConfig) -> Self {
        Self { config }
    }

    /// Epic's data folder, if its manifest folder is there.
    fn find_epic(&self, host: &dyn HostApi) -> Result<HostPath, ProviderError> {
        let root = match &self.config.data_dir {
            Some(chosen) if is_safe_folder_path(chosen, host.os()) => chosen.clone(),
            Some(_) => return Err(ProviderError::StoreNotFound),
            None => match host.known_dir(KnownDir::ProgramData) {
                Ok(dir) => dir.join("Epic"),
                // No such folder on this system (Linux), or none known.
                Err(HostError::NotSupported | HostError::NotFound) => {
                    return Err(ProviderError::StoreNotFound);
                }
                Err(cause) => return Err(ProviderError::Host { cause }),
            },
        };
        match host.stat(&scan::manifests_dir(&root)) {
            Ok(stat) if stat.kind == EntryKind::Dir => Ok(root),
            Ok(_) | Err(HostError::NotFound) => Err(ProviderError::StoreNotFound),
            Err(cause) => Err(ProviderError::Host { cause }),
        }
    }

    /// Every entry of the launcher's manifests that could be read and
    /// trusted, with what went wrong on the way. The richer view the scan
    /// is built from (it keeps the launch executable, the catalog ids and
    /// the DLC link that a copy record has no place for).
    pub fn list_installed(&self, host: &dyn HostApi) -> Result<InstalledList, ProviderError> {
        let root = self.find_epic(host)?;
        let mut issues = Issues::default();
        let games = scan::read_installed(host, &root, &mut issues)
            .map_err(|cause| ProviderError::Host { cause })?
            .games;
        Ok(InstalledList {
            games,
            health: ProviderHealth::from_issues(issues.into_vec()),
        })
    }
}

impl EpicProvider {
    /// The launcher's command for the installed game `app_name`, from its
    /// manifest read again now: the launcher's program and the launch URL.
    /// `not_launchable` when the game is not there, not complete, not a
    /// game, or one of its ids is not valid. The daemon builds this with
    /// its own host to admit a plugin's plan (`docs/spec/provider-epic.md`).
    pub fn launch_command(
        &self,
        host: &dyn HostApi,
        app_name: &str,
    ) -> Result<LaunchCommand, ProviderError> {
        let game = self.installed_game(host, app_name)?;
        launch::launch_command(host, &self.config, &game)
    }

    /// The install folder of `app_name` as its manifest says it now, if the
    /// folder is there. The daemon takes it as the game's `<base>` instead
    /// of a plugin's word.
    pub fn install_folder(
        &self,
        host: &dyn HostApi,
        app_name: &str,
    ) -> Result<Option<HostPath>, ProviderError> {
        let game = self.installed_game(host, app_name)?;
        match host.stat(&game.install_location) {
            Ok(stat) if stat.kind == EntryKind::Dir => Ok(Some(game.install_location)),
            Ok(_) | Err(HostError::NotFound) => Ok(None),
            Err(cause) => Err(ProviderError::Host { cause }),
        }
    }

    /// Whether Epic's data folder (its manifest folder) is on this computer.
    pub fn is_present(&self, host: &dyn HostApi) -> bool {
        self.find_epic(host).is_ok()
    }

    /// The manifest of `app_name`, read again now.
    fn installed_game(
        &self,
        host: &dyn HostApi,
        app_name: &str,
    ) -> Result<InstalledGame, ProviderError> {
        self.list_installed(host)?
            .games
            .into_iter()
            .find(|game| game.app_name == app_name)
            .ok_or(ProviderError::NotLaunchable)
    }
}

/// The permissions the provider needs, and no more (`docs/spec/provider-epic.md`,
/// "Permissions"): where the known folders are; Epic's data folder under
/// `ProgramData` to read (walked by handle when it runs as a plugin); and
/// `stat` anywhere, for the install folders the manifests name (on any
/// drive) and the launcher's program. No listing or reading outside Epic's
/// data folder, no registry, no network.
pub fn permissions() -> Vec<Permission> {
    vec![
        Permission::KnownDirs,
        Permission::ReadFolders {
            roots: vec![FolderRoot {
                known: KnownDir::ProgramData,
                path: "Epic".into(),
            }],
        },
        Permission::StatPaths,
    ]
}

/// The answer of [`EpicProvider::list_installed`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledList {
    /// Sorted by `AppName`.
    pub games: Vec<InstalledGame>,
    pub health: ProviderHealth,
}

impl LibraryProvider for EpicProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId(EPIC_PROVIDER_ID.to_owned()),
            capabilities: vec![Capability::Launch, Capability::ChangeStamp],
            permissions: permissions(),
        }
    }

    /// Only whether the launcher's manifest folder can be found: `ok`,
    /// `needs_setup` if it is not there, `unavailable` if access was
    /// refused. The scan gives the full picture.
    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        match self.find_epic(host) {
            Ok(_) => ProviderHealth::ok(),
            Err(error) => not_found_health(error),
        }
    }

    /// Layer A has no accounts: the launcher's files do not say whose games
    /// they are (the login is in a file this provider never reads).
    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        self.find_epic(host)?;
        Ok(AccountsReport {
            accounts: Vec::new(),
            health: ProviderHealth::ok(),
        })
    }

    /// The installed entries. `include_not_installed` changes nothing:
    /// games that are owned but not installed are in no local file.
    fn scan(
        &self,
        host: &dyn HostApi,
        _request: &ScanRequest,
    ) -> Result<ScanReport, ProviderError> {
        let root = self.find_epic(host)?;
        let mut issues = Issues::default();
        // A manifest folder that cannot be listed fails the scan: an empty
        // answer would say every Epic game is gone.
        let installed = scan::read_installed(host, &root, &mut issues)
            .map_err(|cause| ProviderError::Host { cause })?;
        let wanted = scan::pictures_wanted(&installed.games);
        let pictures = catalog::read_pictures(host, &root, &wanted, &mut issues);
        let copies = installed
            .games
            .iter()
            .map(|game| {
                let mut copy = scan::copy_of(host, game, &mut issues);
                copy.remote_assets = scan::pictures_of_game(&pictures, game);
                copy
            })
            .collect();
        Ok(ScanReport {
            copies,
            accounts: Vec::new(),
            store_user_ids: Vec::new(),
            accounts_left_out: Vec::new(),
            health: ProviderHealth::from_issues(issues.into_vec()),
            incomplete: !installed.complete,
        })
    }

    /// The launcher's URL scheme (`launch.rs`), with the ids read again
    /// from the manifest of `copy`.
    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        let game = self.installed_game(host, &copy.external_id.0)?;
        launch::launch_plan(host, &self.config, copy, &game)
    }

    /// The manifest folder's listing and each manifest's size and time, and
    /// the install list's (`stamp.rs`): no file is read.
    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        let root = self.find_epic(host)?;
        Ok(stamp::stamp(host, &root))
    }
}

/// Health when the launcher was not found, matching the error: a refusal
/// on the way is `unavailable`, nothing there at all is `needs_setup`.
fn not_found_health(error: ProviderError) -> ProviderHealth {
    match error {
        ProviderError::Host { cause } => ProviderHealth {
            state: HealthState::Unavailable,
            issues: vec![Issue::from_host(cause, "Epic data folder")],
        },
        _ => ProviderHealth {
            state: HealthState::NeedsSetup,
            issues: vec![Issue {
                kind: IssueKind::StoreNotFound,
                subject: None,
                cause: None,
                external_id: None,
            }],
        },
    }
}
