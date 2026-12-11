//! Epic Games Store provider, layer A: the games the Epic launcher has
//! installed on this computer, and (new launcher) the games the player owns
//! that are not installed, from the launcher's own cache. Read-only.
//!
//! No account, no network, no program of Epic's or anyone else's is run.
//! It reads the launcher's own install lists through [`HostApi`] only
//! (so it can run as a plugin process) and never writes. Its launch
//! plan only describes how the launcher starts a game; the core runs it.
//! What it reads, and what is not covered, is in `docs/spec/provider-epic.md`.
//!
//! Two launchers are read: the old one (v1, manifests under `ProgramData`)
//! and the new one (v2, `com.epicgames.eglv2` under the user's local
//! application data, from December 2026). `layout` says which one is here;
//! the new one wins when both left data.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `layout` | which launcher's data is here (v1 or v2) |
//! | `scan` | v1: reads `Manifests/*.item` and `LauncherInstalled.dat`; builds copy records for both |
//! | `v2` | v2: reads `installations.jsonl` (never its `.prev`), titles, kinds, local pictures |
//! | `catalog` | v1: the pictures of installed games, from the launcher's catalog cache |
//! | `catalog_v2` | v2: titles, categories and pictures from `catalog-cache.json` |
//! | `owned` | v2: the owned games, installed or not, from the newest account folder's `library-cache.json` |
//! | `sha1` | the name of a picture the new launcher keeps (`images/heroes/<sha1>.jpg`) |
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
mod catalog_v2;
mod issues;
mod item;
mod launch;
mod layout;
mod limits;
mod names;
mod owned;
mod scan;
mod sha1;
mod stamp;
mod v2;

#[cfg(test)]
mod tests;

use std::collections::BTreeSet;

use asobia_api::{
    AccountsReport, Capability, CopyRecord, EntryKind, FolderRoot, HealthState, HostApi, HostError,
    HostPath, Issue, IssueKind, KnownDir, LaunchPlan, LibraryProvider, Permission,
    ProviderDescriptor, ProviderError, ProviderHealth, ProviderId, ScanReport, ScanRequest,
};

use crate::layout::{Layout, find_layout};

pub use crate::catalog::MEDIA_HOSTS;
pub use crate::item::InstalledGame;
pub use crate::launch::LaunchCommand;

use crate::issues::Issues;

/// The provider's id.
pub const EPIC_PROVIDER_ID: &str = "epic";

/// Settings of the Epic provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpicConfig {
    /// The old launcher's data folder (`ProgramData\Epic`) if it is
    /// somewhere else (tests, a copied folder).
    pub data_dir: Option<HostPath>,
    /// The new launcher's data folder (`%LOCALAPPDATA%\com.epicgames.eglv2`)
    /// if it is somewhere else (tests, a copied folder). When this or
    /// `data_dir` is set, only the folders set are looked at for data.
    pub v2_dir: Option<HostPath>,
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

    /// Which launcher's data is on this computer (`layout.rs`).
    fn find_epic(&self, host: &dyn HostApi) -> Result<Layout, ProviderError> {
        find_layout(host, &self.config)
    }

    /// Every entry of the launcher's install list that could be read and
    /// trusted, with what went wrong on the way. The richer view the scan
    /// is built from (it keeps the launch executable, the catalog ids and
    /// the DLC link that a copy record has no place for).
    pub fn list_installed(&self, host: &dyn HostApi) -> Result<InstalledList, ProviderError> {
        let mut issues = Issues::default();
        let games = match self.find_epic(host)? {
            Layout::V1 { root } => {
                scan::read_installed(host, &root, &mut issues)
                    .map_err(|cause| ProviderError::Host { cause })?
                    .games
            }
            Layout::V2 { root, .. } => {
                v2::read_installed(host, &root, &BTreeSet::new(), &mut issues)?
                    .games
                    .into_iter()
                    .map(|game| game.game)
                    .collect()
            }
        };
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

    /// Whether either launcher's data is on this computer: the new one's
    /// install list or the old one's manifest folder. The daemon asks once,
    /// at its start.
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
/// "Permissions"): where the known folders are; the old launcher's data
/// folder under `ProgramData` to read; of the new launcher's folder only
/// two files (its install list and its catalog cache), two folders (its old
/// manifests, its pictures) and two named files of each account folder
/// (the owned list, which games run here; never the play time, which
/// holds the account's id), never the folder itself, which also holds its login (all walked by handle when it runs as
/// a plugin); and `stat` anywhere, for the install folders the lists name
/// (on any drive) and the launcher's program. No other listing or reading,
/// no registry, no network.
pub fn permissions() -> Vec<Permission> {
    let v2 = |path: &str| FolderRoot {
        known: KnownDir::LocalAppData,
        path: format!("{}/{path}", v2::V2_FOLDER),
    };
    vec![
        Permission::KnownDirs,
        Permission::ReadFolders {
            roots: vec![
                FolderRoot {
                    known: KnownDir::ProgramData,
                    path: "Epic".into(),
                },
                v2(v2::V1_ITEMS_DIR),
                v2(v2::IMAGES_DIR),
            ],
        },
        Permission::ReadFiles {
            files: vec![v2(v2::LIST_FILE), v2(catalog_v2::CATALOG_FILE)],
        },
        Permission::AccountFiles {
            root: v2(owned::ACCOUNTS_DIR),
            files: vec![owned::LIBRARY_FILE.into(), owned::AVAILABILITY_FILE.into()],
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

    /// Only whether the launcher's data can be found: `ok`, `needs_setup`
    /// if it is not there, `unavailable` if access was refused. The scan
    /// gives the full picture.
    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        match self.find_epic(host) {
            Ok(Layout::V2 {
                old_data_left: true,
                ..
            }) => ProviderHealth::from_issues(vec![old_data_issue()]),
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

    /// The installed entries; with `include_not_installed`, on the new
    /// launcher, also the owned games that are not installed (`owned.rs`).
    /// The old launcher keeps no owned list: there it changes nothing.
    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError> {
        let mut issues = Issues::default();
        let mut not_installed_whole = true;
        let mut not_installed_kept = Vec::new();
        let (copies, complete) = match self.find_epic(host)? {
            Layout::V1 { root } => {
                // A manifest folder that cannot be listed fails the scan: an
                // empty answer would say every Epic game is gone.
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
                (copies, installed.complete)
            }
            Layout::V2 {
                root,
                old_data_left,
            } => {
                let owned = request
                    .include_not_installed
                    .then(|| owned::read_owned(host, &root, &mut issues));
                let more_items = owned
                    .iter()
                    .flat_map(|o| &o.entries)
                    .map(|e| e.item_id.clone())
                    .collect();
                // A list that is no list fails the scan, as above.
                let installed = v2::read_installed(host, &root, &more_items, &mut issues)?;
                if old_data_left {
                    issues.push(old_data_issue());
                }
                let mut copies: Vec<CopyRecord> = installed
                    .games
                    .iter()
                    .map(|game| {
                        let mut copy = scan::copy_of(host, &game.game, &mut issues);
                        copy.remote_assets = game.remote.clone();
                        copy.local_assets = v2::local_pictures(host, &root, game);
                        copy
                    })
                    .collect();
                match owned {
                    // An install line that could not be read may be one of the
                    // owned games: its copy is not given as not installed.
                    Some(_) if !installed.complete => not_installed_whole = false,
                    Some(owned) => {
                        // Installed under any kind: an installed add-on is no
                        // owned game to download either.
                        let names: BTreeSet<&str> = installed
                            .games
                            .iter()
                            .map(|g| g.game.app_name.as_str())
                            .collect();
                        let more = owned::not_installed_copies(
                            host,
                            &root,
                            &owned,
                            &names,
                            &installed.catalog,
                            &mut issues,
                        );
                        not_installed_whole = more.complete;
                        not_installed_kept = more.kept;
                        copies.extend(more.copies);
                        copies.sort_by(|a, b| a.external_id.0.cmp(&b.external_id.0));
                    }
                    None => not_installed_whole = false,
                }
                (copies, installed.complete)
            }
        };
        Ok(ScanReport {
            copies,
            accounts: Vec::new(),
            store_user_ids: Vec::new(),
            accounts_left_out: Vec::new(),
            health: ProviderHealth::from_issues(issues.into_vec()),
            incomplete: !complete,
            not_installed_incomplete: !not_installed_whole,
            not_installed_kept,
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

    /// v1: the manifest folder's listing and each manifest's size and
    /// time, and the install list's; v2: the install list's size and time
    /// (`stamp.rs`). No file is read.
    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        Ok(match self.find_epic(host)? {
            Layout::V1 { root } => stamp::stamp(host, &root),
            Layout::V2 { root, .. } => stamp::stamp_v2(host, &root),
        })
    }
}

/// The old launcher's manifests are still there next to the new launcher's
/// data: they are not read (the new launcher took the installs over).
fn old_data_issue() -> Issue {
    Issue::new(
        IssueKind::EntrySkipped,
        "Manifests (old launcher, not read)",
    )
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
