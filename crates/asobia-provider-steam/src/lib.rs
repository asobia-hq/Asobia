//! Built-in Steam provider: reads the local Steam library, read-only.
//!
//! It talks to the outside world only through [`HostApi`], so it runs the
//! same on a real computer, on the in-memory fake host of the tests, and
//! through JSON in the loop test. It never writes a file, never starts
//! Steam and never uses the network. Its launch plan only describes how
//! Steam starts a game; the core runs it. What it reads, and how the result
//! maps to save rules, is in `docs/spec/providers.md`.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `locate` | finds the Steam folder (setting, registry, usual places) |
//! | `libraries` | library folders from `steamapps/libraryfolders.vdf` |
//! | `manifests` | installed apps from `appmanifest_*.acf` |
//! | `appinfo` | names and kinds from Steam's binary appinfo: `appcache/appinfo.vdf` (v40, v41) or the shards `appcache/appinfo/appinfo_XX.vdf` (v42) |
//! | `accounts` | accounts from `userdata/` and `config/loginusers.vdf`, and their avatars from `config/avatarcache/` |
//! | `assets` | pictures in `appcache/librarycache/<appid>/` |
//! | `playtime` | play time from each account's `localconfig.vdf` |
//! | `launch` | the launch plan: `steam -silent steam://rungameid/<id>`, followed by install folder |
//! | `client_log` | what Steam says about a launch, from its console log |
//! | `scan` | puts it all together into copy records |
//! | `watch` | the change stamp: one cheap number that moves when what a scan reads has changed |
//! | `vdf_text` | the text KeyValues parser |
//! | `kv` | the tree a text VDF file is read into |
//! | `issues` | collects what went wrong; reads files into issues |
//! | `paths` | refuses network, device and relative paths and odd folder names |
//! | `numbers` | reads ids strictly (one spelling per id) |
//! | `limits` | size, depth and count limits against hostile files |
//!
//! # How the core uses it
//!
//! ```text
//! let steam = SteamProvider::new(SteamConfig::default());
//! let report = steam.scan(&host, &ScanRequest::default())?;
//! for copy in report.copies.iter().filter(|c| c.kind.is_playable()) { ... }
//! ```
//!
//! The CLI calls it the same way with the host from `asobia-platform`.

#![forbid(unsafe_code)]

mod accounts;
mod appinfo;
mod assets;
mod client_log;
mod issues;
mod kv;
mod launch;
mod libraries;
mod limits;
mod locate;
mod manifests;
mod numbers;
mod paths;
mod playtime;
mod scan;
mod vdf_text;
mod watch;

#[cfg(test)]
mod tests;

/// Test fixtures for other crates (feature `test-support`): writes
/// synthetic appinfo files (`appinfo.vdf` and v42 shards), so a test can
/// build a fake Steam folder on disk. Never real files: those describe someone's library.
#[cfg(feature = "test-support")]
pub mod test_support {
    pub use crate::appinfo::writer::{
        Node, Record, app, file, shard, shard_from_parts, shard_name, shard_of, shards, tree,
        with_categories, with_cloud, with_common, with_parent, with_section, with_ufs,
        with_ufs_tree,
    };
}

use asobia_api::{
    AccountsReport, Capability, ClientCursor, ClientNews, CopyRecord, HealthState, HostApi,
    HostPath, Issue, IssueKind, LaunchPlan, LibraryProvider, Permission, PlaytimeReport,
    ProviderDescriptor, ProviderError, ProviderHealth, ProviderId, ScanReport, ScanRequest,
};

use crate::issues::Issues;

/// The provider's id.
pub const STEAM_PROVIDER_ID: &str = "steam";

/// Settings of the Steam provider.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SteamConfig {
    /// The Steam folder the user chose. When set, no other place is
    /// searched.
    pub steam_dir: Option<HostPath>,
}

/// The Steam provider.
#[derive(Debug, Clone, Default)]
pub struct SteamProvider {
    config: SteamConfig,
}

impl SteamProvider {
    pub fn new(config: SteamConfig) -> Self {
        Self { config }
    }

    /// The Steam folder (`<root>` of the save rules), found through `host`.
    /// The daemon asks this of the provider inside itself, with its own
    /// host, to check what a Steam plugin says (`asobia-daemon`'s
    /// `plugins.rs`).
    pub fn steam_folder(&self, host: &dyn HostApi) -> Result<HostPath, ProviderError> {
        self.find_steam(host)
    }

    /// The Steam client program its launch plans name, found through
    /// `host`; see [`SteamProvider::steam_folder`].
    pub fn client(&self, host: &dyn HostApi) -> Result<HostPath, ProviderError> {
        let steam = self.find_steam(host)?;
        launch::client_path(host, &steam)
    }

    /// The install folder of app `appid`, as Steam's own files say: the
    /// library `libraryfolders.vdf` lists it in (any reachable library
    /// after those), and the app's manifest's `installdir`. `None` when no
    /// library holds a trusted manifest of it with its folder there. Like
    /// [`SteamProvider::steam_folder`], for the daemon to check a plugin.
    pub fn install_folder(
        &self,
        host: &dyn HostApi,
        appid: &str,
    ) -> Result<Option<HostPath>, ProviderError> {
        use manifests::OneManifest;
        let app = numbers::parse_id(appid).ok_or(ProviderError::NotLaunchable)?;
        let steam = self.find_steam(host)?;
        let mut issues = Issues::default();
        let libraries = libraries::read_libraries(host, &steam, &mut issues);
        // The manifest is chosen as the scan chooses it (`scan.rs`,
        // `pick_installed_copy`), and only the chosen one's folder is looked
        // at: a game moved to another drive, its old manifest and folder
        // left behind, never resolves to the old place.
        let mut good = Vec::new();
        let mut broken_where_listed = false;
        for library in libraries.iter().filter(|l| l.reachable) {
            match manifests::one_manifest(host, library, app) {
                OneManifest::Good(manifest) => good.push((library, manifest)),
                OneManifest::Broken if library.listed_apps.contains(&app) => {
                    broken_where_listed = true;
                }
                OneManifest::Broken | OneManifest::Absent => {}
            }
        }
        let listed = good
            .iter()
            .position(|(library, _)| library.listed_apps.contains(&app));
        let pick = match (listed, broken_where_listed) {
            (Some(i), _) => Some(i),
            (None, false) => Some(0),
            (None, true) => None,
        };
        Ok(pick
            .and_then(|i| good.get(i))
            .and_then(|(library, manifest)| manifests::folder_of(host, library, manifest)))
    }

    fn find_steam(&self, host: &dyn HostApi) -> Result<HostPath, ProviderError> {
        locate::find_steam(host, self.config.steam_dir.as_ref())
            .map_err(|found| not_found_error(&found))
    }
}

impl LibraryProvider for SteamProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId(STEAM_PROVIDER_ID.to_owned()),
            capabilities: vec![
                Capability::Playtime,
                Capability::Launch,
                Capability::ChangeStamp,
            ],
            permissions: vec![
                Permission::ReadRegistry {
                    key: locate::steam_path_key(),
                },
                Permission::KnownDirs,
                Permission::ReadStoreFolders,
            ],
        }
    }

    /// Only whether Steam can be found: `ok`, `needs_setup` if it is not
    /// there, `unavailable` if access was refused on the way. The scan
    /// gives the full picture.
    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        match locate::find_steam(host, self.config.steam_dir.as_ref()) {
            Ok(_) => ProviderHealth::ok(),
            Err(found) => not_found_health(found),
        }
    }

    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        let steam = self.find_steam(host)?;
        let mut issues = Issues::default();
        let accounts = accounts::read_accounts(host, &steam, &mut issues);
        Ok(AccountsReport {
            accounts,
            health: ProviderHealth::from_issues(issues.into_vec()),
        })
    }

    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError> {
        let steam = self.find_steam(host)?;
        Ok(scan::scan(host, &steam, request))
    }

    fn playtime(&self, host: &dyn HostApi) -> Result<PlaytimeReport, ProviderError> {
        let steam = self.find_steam(host)?;
        let mut issues = Issues::default();
        let accounts = accounts::read_accounts(host, &steam, &mut issues);
        let records = playtime::read_playtime(host, &steam, &accounts, &mut issues);
        Ok(PlaytimeReport {
            records,
            health: ProviderHealth::from_issues(issues.into_vec()),
        })
    }

    /// `steam -silent steam://rungameid/<id>`, with the Steam program from
    /// the Steam folder this provider finds (the same `<root>` its scan
    /// gives), and tracking by the copy's install folder.
    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        let steam = self.find_steam(host)?;
        launch::launch_plan(host, &steam, copy)
    }

    /// What Steam's console log says about the copy's app since `since`
    /// (`client_log.rs`).
    fn launch_news(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
        since: Option<ClientCursor>,
    ) -> Result<ClientNews, ProviderError> {
        let app = numbers::parse_id(&copy.external_id.0).ok_or(ProviderError::NotLaunchable)?;
        let steam = self.find_steam(host)?;
        client_log::launch_news(host, &steam, app, since)
    }

    /// Never fails: a Steam folder that is not there has a stamp too
    /// (`watch.rs`).
    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        Ok(self.stamp(host))
    }
}

/// The error for "Steam was not found", matching what health says: a
/// refusal on the way (Steam may be there) is a host failure (4002,
/// health `unavailable`); nothing there at all is "not found" (4001,
/// health `needs_setup`).
fn not_found_error(found: &Issues) -> ProviderError {
    match found.refusal() {
        Some(cause) => ProviderError::Host { cause },
        None => ProviderError::StoreNotFound,
    }
}

/// Health when Steam was not found; see [`not_found_error`].
fn not_found_health(found: Issues) -> ProviderHealth {
    let state = match found.refusal() {
        Some(_) => HealthState::Unavailable,
        None => HealthState::NeedsSetup,
    };
    let mut issues = vec![Issue {
        kind: IssueKind::StoreNotFound,
        subject: None,
        cause: None,
        external_id: None,
    }];
    issues.extend(found.into_vec());
    ProviderHealth { state, issues }
}
