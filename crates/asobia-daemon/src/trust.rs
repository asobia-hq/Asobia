//! What the daemon believes of a provider's answer about saves.
//!
//! A provider may be a plugin in its own process, so what its scan says
//! about where saves are is a proposal, not a fact. Saves are copied from
//! those places before every launch and written back on a restore, so the
//! daemon takes only what it can check itself:
//!
//! | From the scan | Taken when |
//! |---|---|
//! | `<root>` of a Steam copy | never: the daemon puts the Steam folder **it** finds (the provider inside the daemon, through the daemon's host) |
//! | `<base>` of a Steam copy | never: the daemon puts the app's install folder as Steam's own files say it (the library `libraryfolders.vdf` lists it in, the app's `appmanifest_<id>.acf` and its `installdir`), read by the provider inside the daemon |
//! | `<root>`, `<base>` of a game added by hand | always (built in: the user's own data) |
//! | `<base>` of an Epic copy | never: the daemon puts the install folder the game's manifest names now (`Manifests/*.item`), read by the Epic provider inside the daemon through the daemon's host, when that folder is there. Epic has no `<root>` and no `<storeGameId>` |
//! | `<base>` of a game an install engine of Asobia installed | never from the scan: the launcher puts the folder the engine keeps for it (legendary's `install_path`), when it is local, absolute and not a root (`launch::EngineFiles`, `install/`); with none, the store's own folder, else what needs it is refused |
//! | `<root>`, `<base>` of any other provider | never, for now |
//! | Steam Cloud entries (`CloudInfo`) | within the provider's own caps: at most 64 entries of each kind, 16 platforms or transforms each, 1 KiB a text; over a cap, no entries at all (`too_many_entries`, as the provider says it itself) |
//! | `<storeUserId>` values | digits only, at most 20 |
//! | Steam's store art (`store_art`: picture names, where the logo sits) | only names in the shapes Steam writes, for a digits-only app id; the daemon builds the addresses on its own fixed hosts (`steam_art.rs`). Not a word about saves: it only picks pictures |
//!
//! What the entries mean stays the save engine's job (`asobia-saves`'s
//! `steam_cloud`: known roots only, no `..`, no whole folders). Whether an
//! entry's folder belongs to this game is the same trust as before the
//! provider moved out (it read appinfo's `ufs` inside the daemon too): for
//! a third-party plugin that is stage 2 (`docs/spec/plugins.md`).

use std::path::Path;
use std::sync::Arc;

use asobia_api::{CloudInfo, CopyRecord, HostPath, ProviderId, SaveRoots, StorePageRef};
use asobia_platform::LocalHost;
use asobia_provider_epic::{EPIC_PROVIDER_ID, EpicConfig, EpicProvider};
use asobia_provider_manual::MANUAL_PROVIDER_ID;
use asobia_provider_steam::{STEAM_PROVIDER_ID, SteamConfig, SteamProvider};

/// The save roots of a copy the daemon accepts (see the module docs).
pub type TrustedRoots = Arc<dyn Fn(&ProviderId, &CopyRecord) -> SaveRoots + Send + Sync>;

/// The pictures by address kept of one copy, and the longest address
/// (`docs/spec/providers.md`, "Remote assets").
const MAX_REMOTE_ASSETS: usize = 8;
const MAX_REMOTE_URL: usize = 2048;

/// The copy with its `remote_assets` cut to what the database keeps: at most
/// [`MAX_REMOTE_ASSETS`], each an `https:` address of at most [`MAX_REMOTE_URL`]
/// characters, the language word short and plain. Which hosts may be asked is decided
/// again when a picture is downloaded (`store_media.rs`), against the plugin's manifest.
pub fn with_sane_remote_assets(copy: &CopyRecord) -> CopyRecord {
    let mut copy = copy.clone();
    copy.remote_assets.retain(|a| {
        a.url.len() <= MAX_REMOTE_URL
            && a.url
                .get(..8)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
            && a.language.as_ref().is_none_or(|l| {
                l.len() <= 32
                    && l.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            })
    });
    copy.remote_assets.truncate(MAX_REMOTE_ASSETS);
    copy
}

/// The longest key of a store page kept.
const MAX_PAGE_KEY: usize = 64;

/// The copy with its `store_page` as the database keeps it: each key a plain id (ASCII
/// letters and digits, `-`, `_`, `.`, starting with a letter or digit, at most
/// [`MAX_PAGE_KEY`]). A namespace that is not one drops the whole reference; an item id or
/// app name that is not one is left out (the page is then shown only if it names neither).
/// The keys go into a store's URL and a cache file's name only through the store page's own
/// checks again (`trailers/epic/`).
pub fn with_sane_store_page(mut copy: CopyRecord) -> CopyRecord {
    copy.store_page = copy.store_page.take().and_then(|page| {
        plain_page_key(&page.namespace).then(|| StorePageRef {
            item_id: page.item_id.filter(|id| plain_page_key(id)),
            app_name: page.app_name.filter(|name| plain_page_key(name)),
            namespace: page.namespace,
        })
    });
    copy
}

/// A store page's key as [`with_sane_store_page`] keeps it.
pub fn plain_page_key(key: &str) -> bool {
    key.len() <= MAX_PAGE_KEY
        && key
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// The most entries of each kind, platforms or transforms per entry, and
/// bytes per text: the Steam provider's own caps (`docs/spec/providers.md`).
const MAX_ENTRIES: usize = 64;
const MAX_LIST: usize = 16;
const MAX_TEXT: usize = 1024;

/// The checks of the module docs, with Steam's and Epic's folders found by
/// the daemon itself at each call (Steam may move, a game may be moved).
/// `epic`: `None` when Epic is not served this run (off, or its data folder not there):
/// Epic copies then get no roots, and Epic's files are never read.
pub fn trusted_roots(
    steam_dir: Option<&Path>,
    epic: Option<EpicConfig>,
    host: LocalHost,
) -> TrustedRoots {
    let steam = SteamProvider::new(SteamConfig {
        steam_dir: steam_dir.and_then(Path::to_str).map(HostPath::new),
    });
    let epic = epic.map(EpicProvider::new);
    Arc::new(move |provider: &ProviderId, copy: &CopyRecord| {
        let proposed = &copy.save_roots;
        match provider.0.as_str() {
            MANUAL_PROVIDER_ID => proposed.clone(),
            STEAM_PROVIDER_ID => {
                let id = &copy.external_id.0;
                if !plain_id(id) {
                    return SaveRoots::default();
                }
                SaveRoots {
                    root: steam.steam_folder(&host).ok(),
                    base: steam.install_folder(&host, id).ok().flatten(),
                    store_game_id: Some(id.clone()),
                }
            }
            EPIC_PROVIDER_ID => SaveRoots {
                root: None,
                base: epic
                    .as_ref()
                    .and_then(|epic| epic.install_folder(&host, &copy.external_id.0).ok())
                    .flatten(),
                store_game_id: None,
            },
            _ => SaveRoots::default(),
        }
    })
}

/// Digits only, not empty, at most 20.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

/// Steam Cloud entries within the caps, or none (see the module docs).
/// Looked at before anything is copied.
pub fn sane_cloud(cloud: &CloudInfo) -> CloudInfo {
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
        return cloud.clone();
    }
    CloudInfo {
        store_cloud: cloud.store_cloud,
        save_files: Vec::new(),
        root_overrides: Vec::new(),
        too_many_entries: true,
        online_only: cloud.online_only,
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
            remote_assets: Vec::new(),
            store_page: None,
            store_art: None,
            cloud: CloudInfo::default(),
            flags: asobia_api::CopyFlags::default(),
        }
    }

    fn text(p: &Path) -> HostPath {
        HostPath::new(p.to_str().unwrap_or_default())
    }

    #[test]
    fn a_store_page_keeps_only_plain_keys() {
        let page = |namespace: &str, item: Option<&str>, app: Option<&str>| {
            let mut c = copy(Path::new("x"), "g", SaveRoots::default());
            c.store_page = Some(StorePageRef {
                namespace: namespace.into(),
                item_id: item.map(str::to_owned),
                app_name: app.map(str::to_owned),
            });
            with_sane_store_page(c).store_page
        };
        let good = page("ns01", Some("item.1"), Some("App_Name-2"));
        assert_eq!(
            good,
            Some(StorePageRef {
                namespace: "ns01".into(),
                item_id: Some("item.1".into()),
                app_name: Some("App_Name-2".into()),
            })
        );
        let long = "a".repeat(MAX_PAGE_KEY + 1);
        for bad in [
            "",
            "../x",
            "a/b",
            "a?b=1",
            "a b",
            ".a",
            "-a",
            "\u{e9}t\u{e9}",
            "a%2F",
            &long,
        ] {
            assert_eq!(page(bad, Some("i"), None), None, "{bad:?}");
            let kept = page("ns", Some(bad), Some(bad)).unwrap();
            assert_eq!((kept.item_id, kept.app_name), (None, None), "{bad:?}");
        }
        assert!(plain_page_key(&"a".repeat(MAX_PAGE_KEY)));
    }

    #[test]
    fn steams_roots_are_the_daemons_own_whatever_the_plugin_says() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let steam = dir.path().join("Steam");
        let game = steam.join("steamapps").join("common").join("Ten");
        std::fs::create_dir_all(&game).unwrap_or_else(|e| panic!("{e}"));
        let quoted = steam.to_str().unwrap_or_default().replace('\\', "\\\\");
        std::fs::write(
            steam.join("steamapps").join("libraryfolders.vdf"),
            format!("\"libraryfolders\"\n{{\n\"0\"\n{{\n\"path\" \"{quoted}\"\n\"apps\"\n{{\n\"10\" \"1\"\n}}\n}}\n}}\n"),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            steam.join("steamapps").join("appmanifest_10.acf"),
            "\"AppState\"\n{\n\"appid\" \"10\"\n\"installdir\" \"Ten\"\n\"StateFlags\" \"4\"\n}\n",
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let elsewhere = dir.path().join("Documents");
        std::fs::create_dir_all(&elsewhere).unwrap_or_else(|e| panic!("{e}"));
        let trust = trusted_roots(Some(&steam), None, LocalHost::new());
        let steam_id = ProviderId(STEAM_PROVIDER_ID.into());

        // A plugin that lies about both: the daemon's own answer stands.
        let lying = copy(
            dir.path(),
            "10",
            SaveRoots {
                root: Some(text(&elsewhere)),
                base: Some(text(&elsewhere)),
                store_game_id: Some("20".into()),
            },
        );
        let roots = trust(&steam_id, &lying);
        assert_eq!(roots.root, Some(text(&steam)));
        assert_eq!(roots.base, Some(text(&steam).join("steamapps/common/Ten")));
        assert_eq!(roots.store_game_id, Some("10".into()));
        // An app Steam's files do not install: no base. An id that is not
        // one: nothing.
        assert_eq!(
            trust(&steam_id, &copy(dir.path(), "20", SaveRoots::default())).base,
            None
        );
        assert_eq!(
            trust(&steam_id, &copy(dir.path(), "../10", SaveRoots::default())),
            SaveRoots::default()
        );

        // Games added by hand keep theirs; an unknown provider gets none.
        let manual = ProviderId(MANUAL_PROVIDER_ID.into());
        assert_eq!(trust(&manual, &lying), lying.save_roots);
        assert_eq!(
            trust(&ProviderId("gog".into()), &lying),
            SaveRoots::default()
        );
    }

    #[test]
    fn epics_base_is_the_folder_its_manifest_names_whatever_the_plugin_says() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let data = dir.path().join("Epic");
        let manifests = data
            .join("EpicGamesLauncher")
            .join("Data")
            .join("Manifests");
        std::fs::create_dir_all(&manifests).unwrap_or_else(|e| panic!("{e}"));
        let game = dir.path().join("Games").join("Thing");
        std::fs::create_dir_all(&game).unwrap_or_else(|e| panic!("{e}"));
        let item = serde_json::json!({
            "AppName": "ThingApp",
            "DisplayName": "Thing",
            "InstallLocation": game.to_str().unwrap_or_default(),
            "AppCategories": ["games"],
            "CatalogNamespace": "ns1",
            "CatalogItemId": "item1",
        });
        std::fs::write(manifests.join("A.item"), item.to_string())
            .unwrap_or_else(|e| panic!("{e}"));
        let elsewhere = dir.path().join("Documents");
        let epic = EpicConfig {
            data_dir: Some(text(&data)),
            v2_dir: None,
            launcher_dir: None,
        };
        let trust = trusted_roots(None, Some(epic.clone()), LocalHost::new());
        let epic_id = ProviderId(EPIC_PROVIDER_ID.into());
        let lying = copy(
            dir.path(),
            "ThingApp",
            SaveRoots {
                root: Some(text(&elsewhere)),
                base: Some(text(&elsewhere)),
                store_game_id: Some("x".into()),
            },
        );
        assert_eq!(
            trust(&epic_id, &lying),
            SaveRoots {
                root: None,
                base: Some(text(&game)),
                store_game_id: None,
            }
        );
        // A game the manifests do not have, or whose folder is gone: no base.
        assert_eq!(
            trust(
                &epic_id,
                &copy(dir.path(), "OtherApp", SaveRoots::default())
            ),
            SaveRoots::default()
        );
        // Epic not served this run: no base, and its files are not read.
        let off = trusted_roots(None, None, LocalHost::new());
        assert_eq!(off(&epic_id, &lying), SaveRoots::default());
        std::fs::remove_dir(&game).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(trust(&epic_id, &lying), SaveRoots::default());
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
        assert_eq!(sane_cloud(&fine), fine);
        let many = CloudInfo {
            save_files: vec![entry.clone(); 65],
            ..fine.clone()
        };
        let cut = sane_cloud(&many);
        assert!(cut.save_files.is_empty() && cut.too_many_entries);
        assert_eq!(cut.store_cloud, Some(true));
        let long = CloudInfo {
            save_files: vec![CloudSaveFile {
                path: "x".repeat(2000),
                ..entry
            }],
            ..fine
        };
        assert!(sane_cloud(&long).save_files.is_empty());
        assert!(plain_id("76561197960266729"));
        assert!(!plain_id("../1") && !plain_id("") && !plain_id(&"1".repeat(21)));
    }
}
