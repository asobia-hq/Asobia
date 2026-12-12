//! The library scan: puts libraries, manifests, appinfo, accounts and
//! pictures together into copy records.
//!
//! What becomes a copy:
//! - every readable manifest in a reachable library: `Installed` or
//!   `Incomplete` by its `StateFlags` (and `Incomplete` if its folder is
//!   gone);
//! - every app a library that cannot be reached lists: `Unavailable` (the
//!   drive is not plugged in; the game must not silently disappear);
//! - on request, games that are not installed but were played on at least
//!   one account of this computer (`localconfig.vdf`): `NotInstalled`.
//!
//! Appinfo also names the store's art (`store_art`: file names on Steam's
//! servers and where the logo sits); the daemon downloads what the picture
//! cache lacks.
//!
//! The picture cache (`appcache/librarycache`) gives pictures only. It once
//! stood for "owned" too, but Steam keeps pictures of everything it showed
//! (store pages, friends' games), so it listed games the user never had.
//!
//! Tools, redistributables and DLC are returned too, with their kind; the
//! core shows only playable kinds as cards.

use std::collections::{BTreeMap, BTreeSet};

use asobia_api::{
    AppKind, CloudInfo, CopyFlags, CopyRecord, EntryKind, ExternalId, HostApi, HostError, HostPath,
    InstallState, Installation, Issue, IssueKind, ProviderHealth, SaveRoots, ScanReport,
    ScanRequest, StoreArt,
};

use crate::accounts::{placeholder_values, read_accounts};
use crate::appinfo::{AppInfo, read_appinfo};
use crate::assets::{cached_app_ids, local_assets};
use crate::issues::Issues;
use crate::libraries::{Library, read_libraries};
use crate::limits::MAX_UNAVAILABLE_COPIES;
use crate::manifests::{AppManifest, read_manifests};
use crate::playtime::{played_app_ids, read_playtime};

/// What every copy record of one scan shares.
struct Shared<'a> {
    host: &'a dyn HostApi,
    steam: &'a HostPath,
    appinfo: &'a BTreeMap<u32, AppInfo>,
    cached: &'a BTreeSet<u32>,
}

fn game(appid: u32) -> ExternalId {
    ExternalId(appid.to_string())
}

pub(crate) fn scan(host: &dyn HostApi, steam: &HostPath, request: &ScanRequest) -> ScanReport {
    let mut issues = Issues::default();
    let libraries = read_libraries(host, steam, &mut issues);
    // The Steam folder as library 0 spells it (the same folder).
    let steam = libraries.first().map_or(steam, |lib| &lib.path);
    let accounts = read_accounts(host, steam, &mut issues);
    let user_ids = placeholder_values(&accounts, &mut issues);
    let appinfo = read_appinfo(host, steam, &mut issues);
    let cached = cached_app_ids(host, steam, &mut issues);
    let shared = Shared {
        host,
        steam,
        appinfo: &appinfo,
        cached: &cached,
    };

    let mut copies: BTreeMap<u32, CopyRecord> = BTreeMap::new();
    let found = manifests_by_app(host, &libraries, &mut issues);
    let incomplete = !found.complete;
    for (appid, found_in) in found.by_app {
        let broken = found.broken_where_listed.contains(&appid);
        if let Some(record) = pick_installed_copy(&shared, appid, found_in, broken, &mut issues) {
            copies.insert(appid, record);
        }
    }
    add_unavailable(&shared, &libraries, &mut copies, &mut issues);
    if request.include_not_installed {
        let played = played_app_ids(&read_playtime(host, steam, &accounts, &mut issues));
        add_not_installed(&shared, &played, &mut copies, &mut issues);
    }

    ScanReport {
        copies: copies.into_values().collect(),
        accounts,
        store_user_ids: user_ids.values,
        accounts_left_out: user_ids.left_out,
        health: ProviderHealth::from_issues(issues.into_vec()),
        // A library that could not be listed, or a manifest the host could not read:
        // the caller must not take the games it did not see as gone.
        incomplete,
        not_installed_incomplete: false,
        not_installed_kept: Vec::new(),
    }
}

/// The manifests of every reachable library.
struct FoundManifests<'l> {
    /// The good manifests, grouped by app id.
    by_app: BTreeMap<u32, Vec<(&'l Library, AppManifest)>>,
    /// Apps whose manifest in the library that lists them is there but
    /// could not be read or trusted (an issue already names them).
    broken_where_listed: BTreeSet<u32>,
    /// Every reachable library was listed and its manifests read (see
    /// `LibraryManifests::complete`).
    complete: bool,
}

/// The manifests of every reachable library. An app a library lists
/// without a manifest file there is an issue.
fn manifests_by_app<'l>(
    host: &dyn HostApi,
    libraries: &'l [Library],
    issues: &mut Issues,
) -> FoundManifests<'l> {
    let mut out = FoundManifests {
        by_app: BTreeMap::new(),
        broken_where_listed: BTreeSet::new(),
        complete: true,
    };
    for library in libraries.iter().filter(|l| l.reachable) {
        let found = read_manifests(host, library, issues);
        out.complete &= found.complete;
        for &appid in library.listed_apps.difference(&found.files) {
            let subject = library.subject(&format!("steamapps/appmanifest_{appid}.acf"));
            issues.push(Issue::new(IssueKind::Missing, subject).for_game(game(appid)));
        }
        let good: BTreeSet<u32> = found.manifests.iter().map(|m| m.appid).collect();
        out.broken_where_listed.extend(
            found
                .files
                .iter()
                .filter(|id| library.listed_apps.contains(id) && !good.contains(id)),
        );
        for manifest in found.manifests {
            out.by_app
                .entry(manifest.appid)
                .or_default()
                .push((library, manifest));
        }
    }
    out
}

/// One copy from the manifests of one app. Steam uses one; another is a
/// leftover. The library whose `apps` list in `libraryfolders.vdf` names
/// the app wins; if none or several do, the first library in Steam's
/// order. Every other manifest is an issue.
///
/// If the manifest in the listing library is broken (`broken_where_listed`)
/// and only leftovers elsewhere are good, no copy is made: a leftover
/// would claim the wrong folder as `<base>`. The broken manifest's issue
/// names the app, so the core keeps its card as "unknown".
fn pick_installed_copy(
    shared: &Shared<'_>,
    appid: u32,
    found_in: Vec<(&Library, AppManifest)>,
    broken_where_listed: bool,
    issues: &mut Issues,
) -> Option<CopyRecord> {
    let listed = found_in
        .iter()
        .position(|(library, _)| library.listed_apps.contains(&appid));
    let pick = match (listed, broken_where_listed) {
        (Some(i), _) => Some(i),
        (None, false) => Some(0),
        (None, true) => None,
    };
    let mut picked = None;
    for (i, (library, manifest)) in found_in.into_iter().enumerate() {
        if Some(i) == pick {
            picked = Some(installed_copy(shared, library, &manifest, issues));
        } else {
            let subject = library.subject(&format!("steamapps/appmanifest_{appid}.acf"));
            issues.push(Issue::new(IssueKind::EntrySkipped, subject).for_game(game(appid)));
        }
    }
    picked
}

/// Copies for the apps of libraries that cannot be reached, up to
/// [`MAX_UNAVAILABLE_COPIES`] (the lists come from a user-writable file).
fn add_unavailable(
    shared: &Shared<'_>,
    libraries: &[Library],
    copies: &mut BTreeMap<u32, CopyRecord>,
    issues: &mut Issues,
) {
    let mut added = 0;
    for library in libraries.iter().filter(|l| !l.reachable) {
        for &appid in &library.listed_apps {
            if copies.contains_key(&appid) {
                continue;
            }
            if added == MAX_UNAVAILABLE_COPIES {
                issues.add(IssueKind::TooLarge, "app lists of unreachable libraries");
                return;
            }
            let record = other_copy(shared, appid, InstallState::Unavailable, issues);
            copies.insert(appid, record);
            added += 1;
        }
    }
}

/// Games that are not installed but were played on an account of this
/// computer. Only playable kinds with a name from appinfo are listed: a
/// tool, or an app appinfo does not know, never becomes a card.
fn add_not_installed(
    shared: &Shared<'_>,
    played: &BTreeSet<u32>,
    copies: &mut BTreeMap<u32, CopyRecord>,
    issues: &mut Issues,
) {
    for &appid in played {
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

/// A copy from a manifest. Its folder is checked: a game Steam calls
/// installed but whose folder is gone is `Incomplete`, with an issue, and
/// gets no `<base>`.
fn installed_copy(
    shared: &Shared<'_>,
    library: &Library,
    manifest: &AppManifest,
    issues: &mut Issues,
) -> CopyRecord {
    let rel = format!("steamapps/common/{}", manifest.install_dir);
    let dir = library.path.join(&rel);
    let present = folder_is_there(shared.host, &dir, &library.subject(&rel), issues);
    if manifest.fully_installed && !present {
        let subject = library.subject(&rel);
        issues.push(Issue::new(IssueKind::Missing, subject).for_game(game(manifest.appid)));
    }
    let installation = Installation {
        library: library.path.clone(),
        dir: dir.clone(),
        size_bytes: manifest.size_bytes,
        build: manifest.build.clone(),
    };
    let install = if manifest.fully_installed && present {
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
    record.save_roots.base = present.then_some(dir);
    record
}

fn folder_is_there(host: &dyn HostApi, dir: &HostPath, subject: &str, issues: &mut Issues) -> bool {
    match host.stat(dir) {
        Ok(stat) => stat.kind == EntryKind::Dir,
        Err(HostError::NotFound) => false,
        Err(error) => {
            issues.host(error, subject);
            false
        }
    }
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
        external_id: game(appid),
        account: None,
        title: info.and_then(|i| i.name.clone()),
        kind: app_kind(info.and_then(|i| i.kind.as_deref())),
        install,
        save_roots: SaveRoots {
            // `<root>` is the Steam folder for every Steam game: the
            // ludusavi manifest's Steam rules are
            // `<root>/userdata/<storeUserId>/...`, and `userdata` lives
            // only there. Paths inside a library go through `<base>`.
            root: Some(shared.steam.clone()),
            base: None,
            store_game_id: Some(appid.to_string()),
        },
        local_assets,
        remote_assets: Vec::new(),
        store_page: None,
        // Names only: the daemon builds the addresses on Steam's hosts itself.
        store_art: info
            .map(|i| i.art.clone())
            .filter(|art| *art != StoreArt::default()),
        cloud: CloudInfo {
            store_cloud: info.and_then(|i| i.cloud),
            save_files: info.map(|i| i.save_files.clone()).unwrap_or_default(),
            root_overrides: info.map(|i| i.root_overrides.clone()).unwrap_or_default(),
            too_many_entries: info.is_some_and(|i| i.too_many_entries),
            online_only: info.is_some_and(|i| i.online_only),
        },
        flags: CopyFlags {
            anti_cheat: None,
            parent: info.and_then(|i| i.parent).map(game),
        },
    }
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
