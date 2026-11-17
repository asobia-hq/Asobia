//! The library scan: puts libraries, manifests, appinfo, accounts and
//! pictures together into copy records.
//!
//! What becomes a copy:
//! - every readable manifest in a reachable library: `Installed` or
//!   `Incomplete` by its `StateFlags`;
//! - every app a missing library lists: `Unavailable` (the drive is not
//!   plugged in; the game must not silently disappear);
//! - on request, games Steam has pictures for but that are not installed:
//!   `NotInstalled`.
//!
//! Tools, redistributables and DLC are returned too, with their kind; the
//! core shows only playable kinds as cards.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use asobia_api::{
    AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, HostApi, HostPath, InstallState,
    Installation, IssueKind, ProviderHealth, SaveRoots, ScanReport, ScanRequest, StoreUserId,
};

use crate::accounts::read_accounts;
use crate::appinfo::{self, AppInfo, AppInfoError};
use crate::assets::{cached_app_ids, local_assets};
use crate::issues::Issues;
use crate::libraries::{Library, read_libraries};
use crate::limits::APPINFO_MAX_BYTES;
use crate::manifests::{AppManifest, read_manifests};

pub(crate) const APPINFO_FILE: &str = "appcache/appinfo.vdf";

/// What every copy record of one scan shares.
struct Shared<'a> {
    host: &'a dyn HostApi,
    steam: &'a HostPath,
    appinfo: &'a BTreeMap<u32, AppInfo>,
    cached: &'a BTreeSet<u32>,
    user_ids: &'a [StoreUserId],
}

pub(crate) fn scan(host: &dyn HostApi, steam: &HostPath, request: &ScanRequest) -> ScanReport {
    let mut issues = Issues::default();
    let libraries = read_libraries(host, steam, &mut issues);
    // From here on, the Steam folder as `libraryfolders.vdf` spells it.
    let steam = libraries.first().map_or(steam, |lib| &lib.path);
    let accounts = read_accounts(host, steam, &mut issues);
    let appinfo = read_appinfo(host, steam, &mut issues);
    let cached = cached_app_ids(host, steam, &mut issues);
    let user_ids: Vec<StoreUserId> = accounts
        .iter()
        .flat_map(|a| a.store_user_ids.iter().cloned())
        .collect();
    let shared = Shared {
        host,
        steam,
        appinfo: &appinfo,
        cached: &cached,
        user_ids: &user_ids,
    };

    let mut copies: BTreeMap<u32, CopyRecord> = BTreeMap::new();
    for library in libraries.iter().filter(|l| l.reachable) {
        for manifest in read_manifests(host, library, &mut issues) {
            if copies.contains_key(&manifest.appid) {
                // The same app in two libraries: Steam uses one, the other
                // is a leftover. The first library wins, like Steam's list.
                issues.add(IssueKind::EntrySkipped, format!("app {}", manifest.appid));
                continue;
            }
            let record = installed_copy(&shared, library, &manifest, &mut issues);
            copies.insert(manifest.appid, record);
        }
    }
    for library in libraries.iter().filter(|l| !l.reachable) {
        for &appid in &library.listed_apps {
            if let Entry::Vacant(slot) = copies.entry(appid) {
                slot.insert(other_copy(
                    &shared,
                    appid,
                    InstallState::Unavailable,
                    &mut issues,
                ));
            }
        }
    }
    if request.include_not_installed {
        add_not_installed(&shared, &mut copies, &mut issues);
    }

    ScanReport {
        copies: copies.into_values().collect(),
        accounts,
        health: ProviderHealth::from_issues(issues.into_vec()),
    }
}

/// Games with pictures in the library cache that are not installed. Steam
/// keeps pictures for owned games, so this is a good guess at "owned", not
/// a proof. Only playable kinds with a name are listed.
fn add_not_installed(
    shared: &Shared<'_>,
    copies: &mut BTreeMap<u32, CopyRecord>,
    issues: &mut Issues,
) {
    for &appid in shared.cached {
        if copies.contains_key(&appid) {
            continue;
        }
        let Some(info) = shared.appinfo.get(&appid) else {
            continue;
        };
        if info.name.is_none() || !app_kind(info.kind.as_deref()).is_playable() {
            continue;
        }
        let record = other_copy(shared, appid, InstallState::NotInstalled, issues);
        copies.insert(appid, record);
    }
}

fn installed_copy(
    shared: &Shared<'_>,
    library: &Library,
    manifest: &AppManifest,
    issues: &mut Issues,
) -> CopyRecord {
    let dir = library
        .path
        .join(&format!("steamapps/common/{}", manifest.install_dir));
    let installation = Installation {
        library: library.path.clone(),
        dir: dir.clone(),
        size_bytes: manifest.size_bytes,
        build: manifest.build.clone(),
    };
    let install = if manifest.fully_installed {
        InstallState::Installed(installation)
    } else {
        InstallState::Incomplete(installation)
    };
    let mut record = other_copy(shared, manifest.appid, install, issues);
    // The manifest's name is what the user sees in Steam; appinfo's is a
    // fallback.
    if manifest.name.is_some() {
        record.title.clone_from(&manifest.name);
    }
    record.save_roots.roots = roots(shared, Some(&library.path));
    record.save_roots.base = Some(dir);
    record
}

/// A copy from what appinfo and the library cache know.
fn other_copy(
    shared: &Shared<'_>,
    appid: u32,
    install: InstallState,
    issues: &mut Issues,
) -> CopyRecord {
    let info = shared.appinfo.get(&appid);
    let local_assets = if shared.cached.contains(&appid) {
        local_assets(shared.host, shared.steam, appid, issues)
    } else {
        Vec::new()
    };
    CopyRecord {
        external_id: ExternalId(appid.to_string()),
        account: None,
        title: info.and_then(|i| i.name.clone()),
        kind: app_kind(info.and_then(|i| i.kind.as_deref())),
        install,
        save_roots: SaveRoots {
            roots: roots(shared, None),
            base: None,
            store_user_ids: shared.user_ids.to_vec(),
            store_game_id: Some(appid.to_string()),
        },
        local_assets,
        cloud: CloudInfo {
            store_cloud: info.and_then(|i| i.cloud),
        },
        flags: CopyFlags {
            anti_cheat: None,
            parent: info
                .and_then(|i| i.parent)
                .map(|p| ExternalId(p.to_string())),
        },
    }
}

/// `<root>` candidates: the Steam folder first (the ludusavi manifest's
/// Steam rules are almost all `<root>/userdata/<storeUserId>/...`, and
/// `userdata` exists only there), then the game's own library if it is
/// another folder (for rules like `<root>/steamapps/common/...`).
fn roots(shared: &Shared<'_>, library: Option<&HostPath>) -> Vec<HostPath> {
    let os = shared.host.os();
    let mut out = vec![shared.steam.clone()];
    if let Some(library) = library
        && library.comparison_key(os) != shared.steam.comparison_key(os)
    {
        out.push(library.clone());
    }
    out
}

/// Steam's `common.type` as a kind.
pub(crate) fn app_kind(kind: Option<&str>) -> AppKind {
    let Some(kind) = kind else {
        return AppKind::Unknown;
    };
    match kind.to_ascii_lowercase().as_str() {
        "game" => AppKind::Game,
        "demo" => AppKind::Demo,
        "dlc" => AppKind::Dlc,
        "tool" | "config" => AppKind::Tool,
        "application" => AppKind::Application,
        "music" | "video" | "series" | "episode" | "media" => AppKind::Media,
        _ => AppKind::Other,
    }
}

/// The apps in `appinfo.vdf`. Without the file every kind is `Unknown`
/// and names come from manifests only; that is degraded, not fatal.
fn read_appinfo(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> BTreeMap<u32, AppInfo> {
    let bytes = match host.read_file(&steam.join(APPINFO_FILE), APPINFO_MAX_BYTES) {
        Ok(bytes) => bytes,
        Err(error) => {
            issues.host(error, APPINFO_FILE);
            return BTreeMap::new();
        }
    };
    match appinfo::parse(&bytes) {
        Ok(file) => {
            if file.truncated || file.bad_records > 0 {
                issues.add(IssueKind::Malformed, APPINFO_FILE);
            }
            file.apps
        }
        Err(AppInfoError::UnknownVersion) => {
            issues.add(IssueKind::UnknownFormat, APPINFO_FILE);
            BTreeMap::new()
        }
        Err(AppInfoError::Malformed) => {
            issues.add(IssueKind::Malformed, APPINFO_FILE);
            BTreeMap::new()
        }
    }
}
