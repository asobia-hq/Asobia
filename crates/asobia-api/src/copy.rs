//! `CopyRecord`: one copy of a game that a provider found.
//!
//! "Copy" and not "game": the same game can come from two stores. The
//! core turns copies into library cards; a provider only says what it
//! sees in its own store.

use serde::{Deserialize, Serialize};

use crate::ids::{AccountId, ExternalId};
use crate::path::HostPath;

/// One copy of a game (or tool, or DLC) in a store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CopyRecord {
    /// The id inside the store (Steam: app id).
    pub external_id: ExternalId,
    /// The account the copy belongs to, if the store ties copies to one.
    /// Steam installs are shared by every account on the computer: `None`.
    pub account: Option<AccountId>,
    /// The name the store gives it, if known.
    pub title: Option<String>,
    /// Game, tool, DLC and so on. The library shows only games and demos.
    pub kind: AppKind,
    pub install: InstallState,
    /// What the save rules' placeholders mean for this copy.
    pub save_roots: SaveRoots,
    /// Pictures the store client already keeps on disk.
    pub local_assets: Vec<LocalAsset>,
    /// Pictures the store publishes at an address (Epic: the launcher's
    /// catalog cache lists them). The daemon downloads them, only from the
    /// hosts the provider's manifest names (`media_hosts`), never the
    /// provider (`docs/spec/providers.md`, "Remote assets"). Empty for a
    /// provider that has none, and for an older plugin that never sends it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remote_assets: Vec<RemoteAsset>,
    /// Where the store's public page of the game is found (Epic: the catalog
    /// namespace and item of the install manifest). The daemon looks the page
    /// up for the game page's About tab, under its own rules
    /// (`docs/spec/providers.md`, "Store page"). `None` for a provider that has
    /// none, and for an older plugin that never sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_page: Option<StorePageRef>,
    /// The pictures the store names by file on its own servers, and where it sets the logo
    /// (Steam: appinfo's `library_assets_full`, `icon` and `clienticon`). The daemon builds
    /// the addresses itself, on its own fixed hosts, from names it checks again
    /// (`docs/spec/providers.md`, "Store art"). Not kept in the database: the daemon holds
    /// the last scan's. `None` for a provider that has none, and for an older plugin that
    /// never sends it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub store_art: Option<StoreArt>,
    pub cloud: CloudInfo,
    pub flags: CopyFlags,
}

/// What kind of thing a store entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AppKind {
    Game,
    Demo,
    /// Downloadable content of another entry.
    Dlc,
    /// A tool, a runtime or a redistributable (Proton, Steamworks Common
    /// Redistributables, SDKs).
    Tool,
    /// A program that is not a game.
    Application,
    /// Music, video and similar.
    Media,
    /// Something the store names that is none of the above.
    Other,
    /// The store does not say.
    Unknown,
}

impl AppKind {
    /// Whether the library shows it as a playable card.
    pub fn is_playable(self) -> bool {
        matches!(self, AppKind::Game | AppKind::Demo)
    }
}

/// Whether and where the copy is installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum InstallState {
    /// Fully installed and ready to play.
    Installed(Installation),
    /// The store has files for it, but it is not ready: downloading,
    /// updating, or broken. Saves may already exist.
    Incomplete(Installation),
    /// Known to the store, no files on this computer.
    NotInstalled,
    /// The store says it is installed, but its library cannot be reached
    /// (a drive that is not plugged in). It did not disappear.
    Unavailable,
}

impl InstallState {
    /// The installation, if the copy has files on disk.
    pub fn installation(&self) -> Option<&Installation> {
        match self {
            InstallState::Installed(i) | InstallState::Incomplete(i) => Some(i),
            InstallState::NotInstalled | InstallState::Unavailable => None,
        }
    }
}

/// Where an installed copy lives.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installation {
    /// The store library (Steam: a library folder) the copy is in.
    pub library: HostPath,
    /// The copy's own folder.
    pub dir: HostPath,
    /// Size on disk in bytes, as the store reports it.
    pub size_bytes: Option<u64>,
    /// The store's build id, if it has one.
    pub build: Option<String>,
}

/// The values of the save-rule placeholders for this copy. The core puts
/// them into the save engine; see `docs/spec/save-paths.md`.
///
/// `<storeUserId>` is not here: it is the same for every copy of a
/// provider, so it comes once per scan
/// ([`ScanReport::store_user_ids`](crate::provider::ScanReport::store_user_ids)).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct SaveRoots {
    /// `<root>`: the store's own folder (Steam: the Steam install folder,
    /// where `userdata` lives), as the ludusavi manifest uses it.
    pub root: Option<HostPath>,
    /// `<base>`: the copy's own folder, only if it is there on disk.
    pub base: Option<HostPath>,
    /// `<storeGameId>`: the store's id for the game.
    pub store_game_id: Option<String>,
}

/// A picture the store client already keeps on disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalAsset {
    pub kind: AssetKind,
    /// The store's language word for a localized picture (`russian`), or
    /// `None` for the default one. The window picks by its own language.
    pub language: Option<String>,
    /// A double-resolution variant.
    pub high_res: bool,
    pub path: HostPath,
}

/// A picture a store publishes at an address, to be downloaded by the daemon.
/// The address is the provider's word, not a fact: it is checked again
/// against the provider's `media_hosts` before anything is requested.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteAsset {
    pub kind: AssetKind,
    /// An `https:` address.
    pub url: String,
    /// The store's language word for a localized picture, or `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// Size in pixels, if the store says. Informative only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

/// The store's keys of a game's public page: the provider's word, checked
/// again by the daemon before anything is asked (plain ids only).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StorePageRef {
    /// The store's key of the product the page is about (Epic: `CatalogNamespace`).
    pub namespace: String,
    /// The store's id of this item (Epic: `CatalogItemId`), if known: tells two
    /// games of one namespace apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    /// The store's name of the app (Epic: `AppName`), if known; the same use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
}

/// The pictures a store names by file on its own servers, and where it sets the game's logo
/// (Steam: appinfo). The provider's word: names only, never an address; the daemon checks
/// each name and builds the address on the store's hosts it knows itself.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct StoreArt {
    /// The portrait cover's file, as the store names it under the game's folder (Steam:
    /// `library_600x900.jpg`, or `<hash>/library_600x900.jpg`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    /// The wide art's file (Steam: `library_hero.jpg`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    /// The logo's file (Steam: `logo.png`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// The small square icon's name (Steam: the community icon's hash, a JPEG).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The program's icon's name (Steam: `clienticon`, the hash of an ICO file). Not
    /// downloaded yet: the daemon keeps no ICO.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_icon: Option<String>,
    /// Where the store sets the logo on the wide art.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo_position: Option<LogoPosition>,
}

/// Where a store sets a game's logo on its wide art (Steam: `logo_position`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoPosition {
    pub pin: LogoPin,
    /// The logo's box as a share of the art's width and height, in whole percent (100: the
    /// whole art; more is possible). `None`: the store does not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width_pct: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height_pct: Option<u16>,
}

/// The point of the wide art a logo is pinned to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoPin {
    BottomLeft,
    UpperCenter,
    CenterCenter,
    BottomCenter,
    /// A place a newer plugin names that this side does not know: as if none was named.
    #[serde(other)]
    Unknown,
}

/// What a local picture is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AssetKind {
    /// Portrait cover (Steam: 600x900).
    Cover,
    /// Wide background picture.
    Hero,
    /// The game's logo, transparent.
    Logo,
    /// Wide store header.
    Header,
    /// Small square icon.
    Icon,
}

/// What is known about the store's own cloud saves for this copy.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CloudInfo {
    /// `Some(true)` if the store syncs saves for it, `Some(false)` if the
    /// store says it does not, `None` if unknown.
    pub store_cloud: Option<bool>,
    /// The files the store's cloud syncs, as the store writes them (Steam:
    /// `ufs.savefiles` of appinfo, "Auto-Cloud"). Plain text, not checked:
    /// `asobia_saves::steam_cloud` decides what they mean
    /// (`docs/spec/save-paths.md`, "Paths from Steam Cloud").
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub save_files: Vec<CloudSaveFile>,
    /// Where the store moves a root on some systems (Steam:
    /// `ufs.rootoverrides`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub root_overrides: Vec<CloudRootOverride>,
    /// The store lists more entries than a provider reads: `save_files` and
    /// `root_overrides` are then empty, and the saves the store syncs are
    /// not all known.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub too_many_entries: bool,
    /// The store says the game is played only with others (Steam: its
    /// categories list multiplayer and no single-player): such a game
    /// usually keeps nothing on the computer, so a launch with unknown save
    /// paths does not ask about a copy (`docs/spec/launch.md`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub online_only: bool,
}

/// One entry of the files a store's cloud syncs (Steam: one of
/// `ufs.savefiles`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CloudSaveFile {
    /// The store's name of the folder it starts at (`WinAppDataLocal`,
    /// `gameinstall`).
    pub root: String,
    /// The folder inside the root, as written (`/` or `\`, may hold the
    /// store's variables such as `{64BitSteamID}`).
    #[serde(default)]
    pub path: String,
    /// File name pattern (`*.sav`, `*`).
    #[serde(default)]
    pub pattern: String,
    /// The pattern also matches in folders below `path`.
    #[serde(default)]
    pub recursive: bool,
    /// The systems it applies to (`Windows`, `MacOS`, `Linux`, `all`);
    /// empty: every system.
    #[serde(default)]
    pub platforms: Vec<String>,
}

/// One root override (Steam: one of `ufs.rootoverrides`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CloudRootOverride {
    /// The root it moves.
    pub root: String,
    /// The system it is about (`Windows`, `MacOS`, `Linux`).
    #[serde(default)]
    pub os: Option<String>,
    /// `=` (on that system) or `<>` (on every other one).
    #[serde(default)]
    pub os_compare: Option<String>,
    /// The root used instead.
    #[serde(default)]
    pub use_instead: Option<String>,
    /// A folder put between the new root and the entry's path.
    #[serde(default)]
    pub add_path: Option<String>,
    /// Text replaced in the entry's path: `(find, replace)`, in order.
    #[serde(default)]
    pub path_transforms: Vec<(String, String)>,
}

/// Extra facts the core needs for warnings. `None` means unknown.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct CopyFlags {
    /// The game uses anti-cheat. No local Steam file says this reliably,
    /// so the Steam provider leaves it `None` in v0.1.
    pub anti_cheat: Option<bool>,
    /// For DLC: the id of the game it belongs to.
    pub parent: Option<ExternalId>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bare() -> CopyRecord {
        CopyRecord {
            external_id: ExternalId("g".into()),
            account: None,
            title: None,
            kind: AppKind::Game,
            install: InstallState::NotInstalled,
            save_roots: SaveRoots::default(),
            local_assets: Vec::new(),
            remote_assets: Vec::new(),
            store_page: None,
            store_art: None,
            cloud: CloudInfo::default(),
            flags: CopyFlags::default(),
        }
    }

    #[test]
    fn store_art_goes_through_json_and_an_older_plugin_never_sends_it() {
        let mut copy = bare();
        let without = serde_json::to_string(&copy).unwrap();
        assert!(!without.contains("store_art"), "{without}");
        let back: CopyRecord = serde_json::from_str(&without).unwrap();
        assert_eq!(back.store_art, None);
        copy.store_art = Some(StoreArt {
            logo: Some("logo.png".into()),
            logo_position: Some(LogoPosition {
                pin: LogoPin::CenterCenter,
                width_pct: Some(40),
                height_pct: None,
            }),
            ..StoreArt::default()
        });
        let text = serde_json::to_string(&copy).unwrap();
        assert!(
            text.contains(
                r#""store_art":{"logo":"logo.png","logo_position":{"pin":"center_center","width_pct":40}}"#
            ),
            "{text}"
        );
        let back: CopyRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, copy);
    }

    #[test]
    fn a_logo_place_a_newer_plugin_names_reads_as_unknown_not_as_a_broken_answer() {
        let pos: LogoPosition = serde_json::from_str(r#"{"pin":"upper_left"}"#).unwrap();
        assert_eq!(pos.pin, LogoPin::Unknown);
    }

    #[test]
    fn the_store_page_goes_through_json_and_an_older_plugin_never_sends_it() {
        let mut copy = bare();
        let without = serde_json::to_string(&copy).unwrap();
        assert!(!without.contains("store_page"), "{without}");
        let back: CopyRecord = serde_json::from_str(&without).unwrap();
        assert_eq!(back.store_page, None);
        copy.store_page = Some(StorePageRef {
            namespace: "ns".into(),
            item_id: Some("item".into()),
            app_name: None,
        });
        let text = serde_json::to_string(&copy).unwrap();
        assert!(
            text.contains(r#""store_page":{"namespace":"ns","item_id":"item"}"#),
            "{text}"
        );
        let back: CopyRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, copy);
    }

    #[test]
    fn remote_assets_go_through_json_and_an_older_plugin_never_sends_them() {
        let mut copy = bare();
        let without = serde_json::to_string(&copy).unwrap();
        assert!(!without.contains("remote_assets"), "{without}");
        // A plugin of before this field: the answer has none, and reads as none.
        let back: CopyRecord = serde_json::from_str(&without).unwrap();
        assert!(back.remote_assets.is_empty());

        copy.remote_assets = vec![
            RemoteAsset {
                kind: AssetKind::Cover,
                url: "https://cdn.example/a.jpg".into(),
                language: None,
                width: Some(1200),
                height: Some(1600),
            },
            RemoteAsset {
                kind: AssetKind::Hero,
                url: "https://cdn.example/b.jpg".into(),
                language: Some("russian".into()),
                width: None,
                height: None,
            },
        ];
        let text = serde_json::to_string(&copy).unwrap();
        assert!(text.contains(r#""kind":"cover","url":"https://cdn.example/a.jpg""#));
        let back: CopyRecord = serde_json::from_str(&text).unwrap();
        assert_eq!(back, copy);
    }
}
