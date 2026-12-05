//! What the daemon believes of a provider's answer about saves.
//!
//! A provider may be a plugin in its own process, so what its scan says
//! about where saves are is a proposal, not a fact. Saves are copied from
//! those places before every launch and written back on a restore, so the
//! daemon takes only what it can check itself:
//!
//! | From the scan | Taken when |
//! |---|---|
//! | `<root>` of a Steam copy | it is the very folder the daemon finds as Steam's own (the provider inside the daemon, through the daemon's host) |
//! | `<base>` of a Steam copy | it is the copy's install folder, a plain folder named `<library>/steamapps/common/<name>` (where Steam installs games; a plugin cannot make folders, so this keeps `<base>` among Steam's game folders; which game's, the daemon cannot tell without reading the library itself) |
//! | `<root>`, `<base>` of a game added by hand | always (built in: the user's own data) |
//! | `<root>`, `<base>` of any other provider | never, for now |
//! | Steam Cloud entries (`CloudInfo`) | within the provider's own caps: at most 64 entries of each kind, 16 platforms or transforms each, 1 KiB a text; over a cap, no entries at all (`too_many_entries`, as the provider says it itself) |
//! | `<storeUserId>` values | digits only, at most 20 |
//!
//! What the entries mean stays the save engine's job (`asobia-saves`'s
//! `steam_cloud`: known roots only, no `..`, no whole folders).

use std::path::Path;
use std::sync::Arc;

use asobia_api::{CloudInfo, CopyRecord, EntryKind, HostApi, HostPath, ProviderId, SaveRoots};
use asobia_platform::LocalHost;
use asobia_platform::same_place;
use asobia_provider_manual::MANUAL_PROVIDER_ID;
use asobia_provider_steam::{STEAM_PROVIDER_ID, SteamConfig, SteamProvider};

/// The save roots of a copy the daemon accepts (see the module docs).
pub type TrustedRoots = Arc<dyn Fn(&ProviderId, &CopyRecord) -> SaveRoots + Send + Sync>;

/// The most entries of each kind, platforms or transforms per entry, and
/// bytes per text: the Steam provider's own caps (`docs/spec/providers.md`).
const MAX_ENTRIES: usize = 64;
const MAX_LIST: usize = 16;
const MAX_TEXT: usize = 1024;

/// The checks of the module docs, with the Steam folder found by the
/// daemon itself at each call (Steam may move).
pub fn trusted_roots(steam_dir: Option<&Path>, host: LocalHost) -> TrustedRoots {
    let steam = SteamProvider::new(SteamConfig {
        steam_dir: steam_dir.and_then(Path::to_str).map(HostPath::new),
    });
    Arc::new(move |provider: &ProviderId, copy: &CopyRecord| {
        let proposed = &copy.save_roots;
        match provider.0.as_str() {
            MANUAL_PROVIDER_ID => proposed.clone(),
            STEAM_PROVIDER_ID => SaveRoots {
                root: proposed
                    .root
                    .clone()
                    .filter(|root| steam_root(&steam, &host, root)),
                base: proposed
                    .base
                    .clone()
                    .filter(|base| steam_base(&host, copy, base)),
                store_game_id: proposed
                    .store_game_id
                    .clone()
                    .filter(|id| *id == copy.external_id.0 && plain_id(id)),
            },
            _ => SaveRoots::default(),
        }
    })
}

fn steam_root(steam: &SteamProvider, host: &LocalHost, root: &HostPath) -> bool {
    steam
        .steam_folder(host)
        .is_ok_and(|ours| same_place::same_file(Path::new(root.as_str()), Path::new(ours.as_str())))
}

fn steam_base(host: &LocalHost, copy: &CopyRecord, base: &HostPath) -> bool {
    let os = host.os();
    let Some(installation) = copy.install.installation() else {
        return false;
    };
    if base.comparison_key(os) != installation.dir.comparison_key(os)
        || !plain_id(&copy.external_id.0)
    {
        return false;
    }
    let path = Path::new(base.as_str());
    let named = |p: Option<&Path>, name: &str| {
        p.and_then(Path::file_name)
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.eq_ignore_ascii_case(name))
    };
    let common = path.parent();
    let steamapps = common.and_then(Path::parent);
    if !named(common, "common") || !named(steamapps, "steamapps") {
        return false;
    }
    host.stat(base)
        .is_ok_and(|stat| stat.kind == EntryKind::Dir)
}

/// Digits only, not empty, at most 20.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

/// Steam Cloud entries within the caps, or none (see the module docs).
pub fn sane_cloud(cloud: CloudInfo) -> CloudInfo {
    let text = |s: &str| s.len() <= MAX_TEXT;
    let files_ok = cloud.save_files.len() <= MAX_ENTRIES
        && cloud.save_files.iter().all(|f| {
            text(&f.root)
                && text(&f.path)
                && text(&f.pattern)
                && f.platforms.len() <= MAX_LIST
                && f.platforms.iter().all(|p| text(p))
        });
    let overrides_ok = cloud.root_overrides.len() <= MAX_ENTRIES
        && cloud.root_overrides.iter().all(|o| {
            text(&o.root)
                && [&o.os, &o.os_compare, &o.use_instead, &o.add_path]
                    .iter()
                    .all(|t| t.as_deref().is_none_or(text))
                && o.path_transforms.len() <= MAX_LIST
                && o.path_transforms.iter().all(|(a, b)| text(a) && text(b))
        });
    if files_ok && overrides_ok {
        return cloud;
    }
    CloudInfo {
        save_files: Vec::new(),
        root_overrides: Vec::new(),
        too_many_entries: true,
        ..cloud
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::{CloudSaveFile, InstallState, Installation};

    use super::*;

    fn copy(dir: &Path, id: &str, roots: SaveRoots) -> CopyRecord {
        CopyRecord {
            external_id: asobia_api::ExternalId(id.into()),
            account: None,
            title: None,
            kind: asobia_api::AppKind::Game,
            install: InstallState::Installed(Installation {
                library: HostPath::new(dir.to_str().unwrap_or_default()),
                dir: roots.base.clone().unwrap_or_else(|| HostPath::new("")),
                size_bytes: None,
                build: None,
            }),
            save_roots: roots,
            local_assets: Vec::new(),
            cloud: CloudInfo::default(),
            flags: asobia_api::CopyFlags::default(),
        }
    }

    fn text(p: &Path) -> HostPath {
        HostPath::new(p.to_str().unwrap_or_default())
    }

    #[test]
    fn steams_roots_are_taken_only_when_the_disk_agrees() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let steam = dir.path().join("Steam");
        let game = steam.join("steamapps").join("common").join("Ten");
        std::fs::create_dir_all(&game).unwrap_or_else(|e| panic!("{e}"));
        let elsewhere = dir.path().join("Documents");
        std::fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("{e}"));
        let trust = trusted_roots(Some(&steam), LocalHost::new());
        let steam_id = ProviderId(STEAM_PROVIDER_ID.into());

        let honest = copy(
            dir.path(),
            "10",
            SaveRoots {
                root: Some(text(&steam)),
                base: Some(text(&game)),
                store_game_id: Some("10".into()),
            },
        );
        assert_eq!(trust(&steam_id, &honest), honest.save_roots);

        // A root that is not Steam's, a base that is not a Steam install of
        // this app, an id that is not the copy's.
        let lying = copy(
            dir.path(),
            "10",
            SaveRoots {
                root: Some(text(&elsewhere)),
                base: Some(text(&elsewhere)),
                store_game_id: Some("20".into()),
            },
        );
        assert_eq!(trust(&steam_id, &lying), SaveRoots::default());
        // A base that is not the copy's own install folder.
        let mut moved = honest.clone();
        moved.save_roots.base = Some(text(&steam.join("steamapps").join("common")));
        assert_eq!(trust(&steam_id, &moved).base, None);

        // Games added by hand keep theirs; an unknown provider gets none.
        let manual = ProviderId(MANUAL_PROVIDER_ID.into());
        assert_eq!(trust(&manual, &lying), lying.save_roots);
        assert_eq!(
            trust(&ProviderId("epic".into()), &honest),
            SaveRoots::default()
        );
    }

    #[test]
    fn cloud_entries_over_the_caps_are_dropped_whole() {
        let entry = CloudSaveFile {
            root: "gameinstall".into(),
            path: "saves".into(),
            pattern: "*.sav".into(),
            ..CloudSaveFile::default()
        };
        let fine = CloudInfo {
            store_cloud: Some(true),
            save_files: vec![entry.clone(); 3],
            ..CloudInfo::default()
        };
        assert_eq!(sane_cloud(fine.clone()), fine);
        let many = CloudInfo {
            save_files: vec![entry.clone(); 65],
            ..fine.clone()
        };
        let cut = sane_cloud(many);
        assert!(cut.save_files.is_empty() && cut.too_many_entries);
        assert_eq!(cut.store_cloud, Some(true));
        let long = CloudInfo {
            save_files: vec![CloudSaveFile {
                path: "x".repeat(2000),
                ..entry
            }],
            ..fine
        };
        assert!(sane_cloud(long).save_files.is_empty());
        assert!(plain_id("76561197960266729"));
        assert!(!plain_id("../1") && !plain_id("") && !plain_id(&"1".repeat(21)));
    }
}
