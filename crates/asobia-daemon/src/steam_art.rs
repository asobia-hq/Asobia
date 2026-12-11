//! Steam's own pictures for the player's Steam games that lack them: the names appinfo gives
//! (`CopyRecord::store_art`) become wants of the daemon owner `steam-store`, on Steam's CDN.
//!
//! ```text
//! a Steam scan -> each playable copy's store_art (appinfo: file names, the icon's hash,
//!                 where the logo sits) and the kinds its librarycache already has (ArtScan)
//!   -> found(): what the daemon keeps of them (names checked here, never an address)
//!   -> wants(): for each kind the copy has no local picture of, one address this module
//!               builds itself on Steam's hosts -> Library::replace_media("steam-store")
//!   -> logo_positions(): where each game's logo sits -> Library (game.get, protocol 1.14)
//! ```
//!
//! **What one scan replaces.** The pictures held for `steam-store` and the logos' places are
//! the last scans' word, game by game:
//!
//! | The scan saw the game | What was held for it, and its logo's place |
//! |---|---|
//! | with art from appinfo (even if no name of it was taken) | what this scan says, in place of it (nothing left to fill: it goes) |
//! | without any art (appinfo not read, a broken record, an app appinfo does not know) | kept: an unreadable appinfo is not "no pictures" |
//! | not at all, and the scan was whole | gone: the game has no playable Steam copy now |
//! | not at all, and the scan was incomplete (a library or manifest not read) | kept, as its copy is |
//!
//! **What may be asked.** The provider (maybe a plugin) gives names only, and a name is taken
//! only when it is one of the shapes Steam writes: a file `<name>.jpg` or `<name>.png`
//! (letters, digits, `_`, `-`, at most 64), alone or under a folder of 40 hex digits; an icon
//! is 40 hex digits. The app id is digits only. The addresses are built here, on
//! [`STEAM_STORE_HOSTS`](crate::store_media::STEAM_STORE_HOSTS) only:
//!
//! | Kind | Address |
//! |---|---|
//! | cover, hero, logo | `https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/<app>/<file>` |
//! | icon | `https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/<app>/<hash>.jpg` |
//!
//! The program's icon (`clienticon`, an ICO) is not asked: the cache keeps only JPEG and PNG.
//!
//! **Only the gaps.** A kind the copy's `librarycache` already has a picture of (any
//! language, any size) is not asked for: the media plan shows the local file first anyway.
//!
//! **Steam's made-up portrait** (its wide picture over a blur, for many older games) is not a
//! gap this module can fill: appinfo then names no cover, or one that Steam's servers may
//! serve made up as well, and nothing in appinfo tells the two apart. Whether it comes from the
//! `librarycache` or from here, the window tells it by comparing it with the game's header
//! and draws a card of its own instead (`client/src/card_art/portrait.rs`), as before.
//!
//! What the network switch, a running game, the budgets and the cache do with the wants is
//! the store media's (`store_media.rs`, `docs/spec/store-media.md`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use asobia_api::{AssetKind, LogoPin, LogoPosition, StoreArt};
use asobia_rpc::methods::library as wire;

use crate::library::Library;
use crate::store_media::{STEAM_STORE_OWNER, Want};

/// The store's art of one Steam game the scan saw, as the daemon keeps it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundArt {
    /// The game's key in the library.
    pub game: String,
    /// The Steam app id (digits only).
    pub app: String,
    /// The names, each already checked ([`sane`]).
    pub art: StoreArt,
    /// The kinds the copy's `librarycache` already has a picture of.
    pub local: Vec<AssetKind>,
}

/// Where the store's art of an app is: its folder, then the file.
const STORE_ASSETS: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/";
/// Where an app's community icon is: its folder, then `<hash>.jpg`.
const COMMUNITY_ICONS: &str =
    "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/";

/// The longest file name taken (before `.jpg` / `.png`).
const MAX_FILE_STEM: usize = 64;

/// What one Steam scan said of the store's art (module docs, "What one scan replaces").
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtScan {
    /// Each playable copy appinfo named art for, as the daemon keeps it (maybe no name left).
    pub found: Vec<FoundArt>,
    /// The games of playable copies the scan saw without any art from appinfo.
    pub unnamed: Vec<String>,
    /// The scan saw every copy (its report was not incomplete).
    pub whole: bool,
}

impl ArtScan {
    /// One playable copy the scan saw, of game `game` (its key) and Steam app `app`, with the
    /// art appinfo named for it, if any, and the kinds its `librarycache` has.
    pub fn saw(&mut self, game: &str, app: &str, art: Option<&StoreArt>, local: &[AssetKind]) {
        match art {
            Some(art) => self.found.extend(found(game, app, art, local)),
            None => self.unnamed.push(game.to_owned()),
        }
    }

    /// Whether what was held for `game` (its pictures, its logo's place) stays after this
    /// scan when the scan itself gives it nothing.
    fn keeps(&self, named: &HashSet<&str>, unnamed: &HashSet<&str>, game: &str) -> bool {
        unnamed.contains(game) || (!self.whole && !named.contains(game))
    }
}

/// What the daemon keeps of one copy's art: the names in a shape Steam writes, the rest
/// dropped (all of them maybe: the game then needs nothing from here); `None` when the app id
/// is not digits.
pub fn found(game: &str, app: &str, art: &StoreArt, local: &[AssetKind]) -> Option<FoundArt> {
    if !crate::trust::plain_id(app) {
        return None;
    }
    Some(FoundArt {
        game: game.to_owned(),
        app: app.to_owned(),
        art: sane(art),
        local: local.to_vec(),
    })
}

/// The art with every name that is not in a shape Steam writes left out (module docs).
pub fn sane(art: &StoreArt) -> StoreArt {
    let file = |name: &Option<String>| name.clone().filter(|n| store_file(n));
    let hash = |name: &Option<String>| name.clone().filter(|n| hex40(n));
    StoreArt {
        cover: file(&art.cover),
        hero: file(&art.hero),
        logo: file(&art.logo),
        icon: hash(&art.icon),
        client_icon: hash(&art.client_icon),
        logo_position: art
            .logo_position
            .filter(|p| p.pin != LogoPin::Unknown)
            .map(|p| LogoPosition {
                width_pct: p.width_pct.filter(|pct| (1..=MAX_PCT).contains(pct)),
                height_pct: p.height_pct.filter(|pct| (1..=MAX_PCT).contains(pct)),
                ..p
            }),
    }
}

/// The largest percent of the logo's box kept (the provider keeps no more either).
const MAX_PCT: u16 = 1000;

/// A file of the app's folder: `<stem>.jpg|png`, alone or under a folder of 40 hex digits.
fn store_file(name: &str) -> bool {
    let file = match name.split_once('/') {
        Some((folder, file)) => {
            if !hex40(folder) {
                return false;
            }
            file
        }
        None => name,
    };
    let Some((stem, ext)) = file.rsplit_once('.') else {
        return false;
    };
    matches!(ext, "jpg" | "png")
        && !stem.is_empty()
        && stem.len() <= MAX_FILE_STEM
        && stem
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// 40 lower case hex digits (a SHA-1, as Steam names its art's folders and icons).
fn hex40(text: &str) -> bool {
    text.len() == 40
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The wants of `steam-store` for what the scan found: per game, an address for each kind its
/// `librarycache` lacks (covers first, as the media plan asks them); and the games that need
/// none now (what was held for them goes).
pub fn wants(found: &[FoundArt]) -> (Vec<Want>, Vec<String>) {
    let mut wants = Vec::new();
    let mut complete = Vec::new();
    for one in found {
        let before = wants.len();
        let art = &one.art;
        let mut want = |kind: AssetKind, url: Option<String>| {
            if let Some(url) = url
                && !one.local.contains(&kind)
            {
                wants.push(Want {
                    kind,
                    url,
                    game: one.game.clone(),
                });
            }
        };
        let file = |name: &Option<String>| {
            name.as_ref()
                .map(|file| format!("{STORE_ASSETS}{}/{file}", one.app))
        };
        want(AssetKind::Cover, file(&art.cover));
        want(
            AssetKind::Icon,
            art.icon
                .as_ref()
                .map(|hash| format!("{COMMUNITY_ICONS}{}/{hash}.jpg", one.app)),
        );
        want(AssetKind::Logo, file(&art.logo));
        want(AssetKind::Hero, file(&art.hero));
        if wants.len() == before {
            complete.push(one.game.clone());
        }
    }
    (wants, complete)
}

/// What one Steam scan found, to the library: where each logo sits (for the game page), then
/// the gaps for `steam-store`, in place of what was held, in one call (which starts its pass
/// when they changed). What stays of before: module docs, "What one scan replaces".
pub fn hand_to_library(library: &Arc<Library>, scan: &ArtScan) {
    let named: HashSet<&str> = scan.found.iter().map(|f| f.game.as_str()).collect();
    let unnamed: HashSet<&str> = scan.unnamed.iter().map(String::as_str).collect();
    let keep = |game: &str| scan.keeps(&named, &unnamed, game);
    library.update_logo_positions(&keep, logo_positions(&scan.found));
    // The games that need nothing now are named by no want, and are not kept: they go.
    let (wants, _complete) = wants(&scan.found);
    library.replace_media(STEAM_STORE_OWNER, wants, &keep);
}

/// Where each game's logo sits, by game key, as the window's protocol says it.
pub fn logo_positions(found: &[FoundArt]) -> HashMap<String, wire::LogoPosition> {
    found
        .iter()
        .filter_map(|one| Some((one.game.clone(), to_wire(one.art.logo_position?)?)))
        .collect()
}

fn to_wire(position: LogoPosition) -> Option<wire::LogoPosition> {
    let pin = match position.pin {
        LogoPin::BottomLeft => wire::LogoPin::BottomLeft,
        LogoPin::UpperCenter => wire::LogoPin::UpperCenter,
        LogoPin::CenterCenter => wire::LogoPin::CenterCenter,
        LogoPin::BottomCenter => wire::LogoPin::BottomCenter,
        LogoPin::Unknown => return None,
    };
    Some(wire::LogoPosition {
        pin,
        width_pct: position.width_pct,
        height_pct: position.height_pct,
    })
}

#[cfg(test)]
mod tests;
