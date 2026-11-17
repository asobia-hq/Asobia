//! Built-in Steam provider: reads the local Steam library, read-only.
//!
//! It talks to the outside world only through [`HostApi`], so it runs the
//! same on a real computer, on the in-memory fake host of the tests, and
//! through JSON in the loop test. It never writes a file, never starts
//! Steam and never uses the network. What it reads, and how the result
//! maps to save rules, is in `docs/spec/providers.md`.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `locate` | finds the Steam folder (setting, registry, usual places) |
//! | `libraries` | library folders from `steamapps/libraryfolders.vdf` |
//! | `manifests` | installed apps from `appmanifest_*.acf` |
//! | `appinfo` | names and kinds from the binary `appcache/appinfo.vdf` |
//! | `accounts` | accounts from `userdata/` and `config/loginusers.vdf` |
//! | `assets` | pictures in `appcache/librarycache/<appid>/` |
//! | `playtime` | play time from each account's `localconfig.vdf` |
//! | `scan` | puts it all together into copy records |
//! | `vdf_text` | the text KeyValues parser |
//! | `kv` | the tree both VDF formats are read into |
//! | `issues` | collects what went wrong; reads files into issues |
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
mod issues;
mod kv;
mod libraries;
mod limits;
mod locate;
mod manifests;
mod playtime;
mod scan;
mod vdf_text;

#[cfg(test)]
mod tests;

use asobia_api::{
    AccountsReport, Capability, HealthState, HostApi, HostError, HostPath, Issue, IssueKind,
    LibraryProvider, Permission, PlaytimeReport, ProviderDescriptor, ProviderError, ProviderHealth,
    ProviderId, ScanReport, ScanRequest,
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

    fn find_steam(&self, host: &dyn HostApi) -> Result<HostPath, ProviderError> {
        locate::find_steam(host, self.config.steam_dir.as_ref())
            .map_err(|_| ProviderError::StoreNotFound)
    }
}

impl LibraryProvider for SteamProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId(STEAM_PROVIDER_ID.to_owned()),
            capabilities: vec![Capability::Playtime],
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
}

/// Health when Steam was not found: `unavailable` if the system refused
/// access somewhere on the way (Steam may be there), `needs_setup`
/// otherwise.
fn not_found_health(found: Issues) -> ProviderHealth {
    let mut issues = vec![Issue {
        kind: IssueKind::StoreNotFound,
        subject: None,
        cause: None,
    }];
    issues.extend(found.into_vec());
    let refused = issues
        .iter()
        .any(|i| i.cause.is_some_and(|c| c != HostError::NotFound));
    let state = if refused {
        HealthState::Unavailable
    } else {
        HealthState::NeedsSetup
    };
    ProviderHealth { state, issues }
}
