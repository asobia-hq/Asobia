//! `library.list` and `game.get`: what the library holds.

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::saves::SnapshotSummary;
use super::{GameId, GameRef};
use crate::method::Method;

/// The library, one page at a time. A page holds at most
/// [`LIBRARY_PAGE_MAX`] games; `next_cursor` asks for the next page.
pub struct LibraryList;

impl Method for LibraryList {
    const NAME: &'static str = "library.list";
    type Params = LibraryListParams;
    type Result = LibraryListResult;
}

/// The most games one `library.list` page holds, whatever `limit` asks.
pub const LIBRARY_PAGE_MAX: u32 = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryListParams {
    /// From a previous page's `next_cursor`; `None` for the first page.
    /// Opaque: a cursor the daemon did not make is `rpc.invalid_params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Games per page: 1 to [`LIBRARY_PAGE_MAX`] (also the default); more
    /// is cut to the maximum, 0 is `rpc.invalid_params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
    /// (1.6, feature `game_actions`) also the games the user hid: each
    /// comes with `hidden: true`. Without it (the default, and what
    /// daemons before it send) hidden games stay out of the listing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_hidden: Option<bool>,
}

pub struct GameGet;

impl Method for GameGet {
    const NAME: &'static str = "game.get";
    type Params = GameRef;
    type Result = GameDetails;
}

/// Hides a game from the library, or brings it back (protocol 1.6, feature
/// `game_actions`). A hidden game leaves every listing that does not ask
/// for hidden games; a listing that does (and the game's page) still shows
/// it, so the window can offer "bring it back". Nothing else changes: its
/// saves, its copies and its play time stay.
pub struct GameSetHidden;

impl Method for GameSetHidden {
    const NAME: &'static str = "game.set_hidden";
    type Params = SetHiddenParams;
    type Result = crate::method::NoResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetHiddenParams {
    pub game: GameId,
    /// True: hide it; false: bring it back.
    pub hidden: bool,
}

/// Removes a game the user added by hand (protocol 1.6, feature
/// `game_actions`): its entry goes from the games file of the data folder,
/// so the library stops listing it and it no longer starts. Its copies of
/// the saves stay (the vault and the Saves page keep them), and the game
/// can be added again. Only a game of the `manual` provider; a game of a
/// store comes from the store.
pub struct GameRemove;

impl Method for GameRemove {
    const NAME: &'static str = "game.remove";
    type Params = GameRef;
    type Result = crate::method::NoResult;
}

/// The user's word that a game has no saves (protocol 1.6, feature
/// `game_actions`): its launches take no copy and ask nothing, and the
/// library says its protection is `off`. Taken back with `no_saves:
/// false`, which returns the game to the daemon's own judgement.
pub struct GameSetNoSaves;

impl Method for GameSetNoSaves {
    const NAME: &'static str = "game.set_no_saves";
    type Params = SetNoSavesParams;
    type Result = crate::method::NoResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetNoSavesParams {
    pub game: GameId,
    /// True: this game has no saves; false: it may have (the daemon looks).
    pub no_saves: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryListResult {
    /// The games of this page, in no particular order: the window sorts
    /// and filters.
    pub games: Vec<GameSummary>,
    /// The event number this page was taken at (see `EventEnvelope`).
    /// Pages of one listing may differ (events flow meanwhile); the client
    /// applies events newer than the first page's.
    pub state_seq: u64,
    /// Opaque; pass it back for the next page. `None` on the last page.
    /// Only a change of the library itself (games added, removed or
    /// changed) expires it, never other events such as job progress: the
    /// next page is then refused with `library.cursor_expired` and the
    /// client lists again from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_cursor: Option<String>,
}

/// One game as the library grid shows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameSummary {
    pub id: GameId,
    /// As shown to the user.
    pub title: String,
    /// For sorting: lower case, without articles and marks such as "TM".
    pub sort_title: String,
    /// Where the game comes from: `steam`, `manual`, later plugin ids.
    pub provider: String,
    /// The provider as people call it (`Steam`, a plugin's own name), for a
    /// provider the window does not know. Plain text, never markup.
    #[serde(default)]
    pub provider_name: Option<String>,
    pub installed: bool,
    /// Seconds played, as far as Asobia knows.
    #[serde(default)]
    pub playtime_s: u64,
    #[serde(default)]
    pub last_played: Option<Timestamp>,
    /// The cover: the absolute local path of a picture (one the store keeps
    /// on disk, later one of the daemon's media cache). Never a URL; the
    /// window refuses network shares and device paths. `None`: the window
    /// draws a fallback cover from the title. See `docs/spec/ipc.md`,
    /// "Covers".
    #[serde(default)]
    pub cover: Option<String>,
    /// The cover's source colour (`#rrggbb`), picked once by the daemon.
    /// The window builds its Material colour scheme from it. `None`: the
    /// window uses a hue derived from the title.
    #[serde(default)]
    pub seed_color: Option<String>,
    pub protection: Protection,
    /// A short trailer the window plays muted (a lit card's preview, the game
    /// page's hero): the absolute local path of a video in the daemon's
    /// media cache. The window plays nothing else (no URL of any scheme: it
    /// opens no network connection). `None` (or missing, from daemons
    /// before this field): no trailer.
    /// A trailer the daemon looks up online comes from [`GameTrailer`]
    /// instead, when the game's page opens.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer: Option<String>,
    /// The store accounts of this computer that have the game (protocol
    /// 1.1): Steam lists an account when its `localconfig.vdf` names the
    /// app. Played ones first, then by play time; at most
    /// [`MAX_GAME_ACCOUNTS`]. Empty (or missing, from older daemons): none
    /// known.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accounts: Vec<GameAccount>,
    /// The program's icon of a game added by hand (protocol 1.5): the
    /// absolute local path of a PNG in the daemon's data folder, under the
    /// rules of [`GameSummary::cover`]. A game without a cover gets a
    /// generated one with this icon on it, in [`GameSummary::seed_color`].
    /// `None` (or missing, from older daemons): none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The store's wide picture (1.13; Steam's `header`, 460 x 215): an absolute
    /// local path under the rules of [`GameSummary::cover`]. The window draws
    /// its own card around it for a game without a real portrait cover (see
    /// `docs/spec/ipc.md`, "Covers"). `None` (or missing, from older
    /// daemons): none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    /// Whether Asobia is launching or following the game now (protocol 1.4). Missing
    /// (from older daemons, and for every game nothing runs of): `idle`.
    #[serde(default, skip_serializing_if = "PlayState::is_idle")]
    pub state: PlayState,
    /// The user hid the game from the library (protocol 1.6, feature
    /// `game_actions`). Sent only when true, and only to a listing that
    /// asked for hidden games (`library.list`'s `include_hidden`): the
    /// menu offers to bring it back. The daemon hides and unhides a game
    /// with `game.set_hidden`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub hidden: bool,
    /// Why Download cannot be offered for a game that is not installed (protocol
    /// 1.15): the window shows its button off, with a line that says why, and never
    /// calls `game.install`. `None` (or missing, from older daemons): the game is
    /// installed, or Download is offered as before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_block: Option<InstallBlock>,
    /// The install engine of Asobia that installed the game (protocol 1.16, feature
    /// `installs`), such as `legendary`: only it updates, repairs and removes the game, and
    /// the menu offers "Uninstall" only then. `None` (or missing): no engine of Asobia
    /// installed it (its store's own launcher did, or it is not installed).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_by: Option<String>,
}

/// Why a game that is not installed has no Download (protocol 1.15).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InstallBlock {
    /// Asobia cannot download games of this store yet (Epic, until its own
    /// downloads come).
    Later,
    /// The store says the game is installed, but its folder cannot be reached
    /// (a drive that is not plugged in, or the folder was moved or deleted).
    FolderMissing,
    /// The game's files are there but not whole (the store was downloading or
    /// updating it).
    Unfinished,
    /// The store said the game's files are there, but the store is not
    /// served this run (its launcher is gone from this computer, or turned
    /// off): the game can neither start nor be downloaded from here now.
    StoreMissing,
    /// (1.17) Asobia downloads this store's games itself, once an account of the store is
    /// signed in (Epic: in the settings, "Epic accounts").
    SignIn,
    /// (1.17) With `installed`: an install engine of Asobia downloaded the game, but Asobia
    /// cannot start it yet (the launch through that engine is not built). The window keeps
    /// Play off and says why. Older windows read it as [`InstallBlock::Other`], which they
    /// show only for games that are not installed.
    StartLater,
    /// A reason of a newer daemon: still no Download.
    #[serde(other)]
    Other,
}

/// The most accounts one game lists (a library page must stay small).
pub const MAX_GAME_ACCOUNTS: usize = 16;

/// One store account that has a game on this computer.
///
/// The name is personal data: it travels to the window, which shows it,
/// and goes into no log, error or file of the daemon.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct GameAccount {
    /// Opaque, the same for one account across the games of one listing
    /// (the window filters by it). Never the store's account id.
    pub key: String,
    /// As the store shows it (Steam's persona name): plain text, at most
    /// 64 characters, no control or bidirectional formatting characters.
    /// `None`: the store gives no name for this account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The account played the game (a play time or a last play time).
    #[serde(default)]
    pub played: bool,
    /// Seconds the store counted for this account.
    #[serde(default)]
    pub playtime_s: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_played: Option<Timestamp>,
    /// The account's avatar (1.6): the absolute local path of a small
    /// picture the store keeps on disk (Steam's
    /// `avatarcache/<SteamID64>.png`), under the rules of
    /// [`GameSummary::cover`]. `None` (or missing, from older daemons):
    /// none, and the window shows the name alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<String>,
}

/// Never prints the name (it may reach a log through `{:?}`).
impl std::fmt::Debug for GameAccount {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GameAccount")
            .field("key", &self.key)
            .field("name", &self.name.as_ref().map(|_| "<hidden>"))
            .field("played", &self.played)
            .field("playtime_s", &self.playtime_s)
            .field("last_played", &self.last_played)
            .field("avatar", &self.avatar.as_ref().map(|_| "<hidden>"))
            .finish()
    }
}

/// Downloads a game that is not installed (protocol 1.1, feature `install`). For Steam:
/// `steam://install/<appid>`, which starts the Steam client if it does not run and shows
/// its install dialog (Steam's games are Steam's to download). From 1.16 (feature
/// `installs`), a game of a store Asobia downloads itself gets a job of Asobia's queue
/// instead (`docs/spec/install.md`), and the answer names it. The window calls it only
/// when the user presses Download.
pub struct GameInstall;

impl Method for GameInstall {
    const NAME: &'static str = "game.install";
    type Params = GameRef;
    /// `{}` before 1.16 and for a store's own dialog; `{job}` for a job of the queue.
    type Result = super::installs::InstallStarted;
}

/// Opens the game's install folder in the system's file manager (protocol 1.7, feature
/// `open_folder`). Params: [`GameRef`]. Errors: `library.unknown_game`,
/// `library.not_installed`, `library.folder_missing`, `library.folder_refused`,
/// `library.folder_not_opened`.
pub struct GameOpenFolder;

impl Method for GameOpenFolder {
    const NAME: &'static str = "game.open_folder";
    type Params = GameRef;
    type Result = crate::method::NoResult;
}

/// The game's trailer from the store's public data (protocol 1.1, feature
/// `trailers`), asked for when the game's page opens. The daemon downloads
/// it into its media cache: `pending` until a few seconds of it are there,
/// then the local file with `complete: false` (it plays while the rest
/// downloads), and with `complete: true` once it is whole. The window asks
/// again while the answer is pending or not complete. Errors:
/// `library.unknown_game`, `net.unavailable`, `net.rate_limited` (both
/// retryable).
pub struct GameTrailer;

impl Method for GameTrailer {
    const NAME: &'static str = "game.trailer";
    type Params = GameTrailerParams;
    type Result = GameTrailerResult;
}

/// Params of [`GameTrailer`]: [`GameRef`]'s, and whether the window already plays a file
/// of this trailer (a daemon before it ignores the field).
///
/// With `movie` (protocol 1.9, feature `movies`): one of the store's movies that
/// `game.about` lists (`m<n>`) instead of the game's own trailer, answered the same way.
/// An id the game's stored answer does not list is `rpc.invalid_params`, as is a game with no
/// Steam copy; with the network switch off, a movie not in the cache is `net.unavailable`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameTrailerParams {
    pub game: GameId,
    /// The window plays a file of a trailer still downloading and asks only how it stands:
    /// the daemon makes no new file for it (each new one costs a rewrite per piece).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub playing: bool,
    /// A movie of `game.about`'s list (`m<n>`), 1.9. Missing: the game's own trailer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub movie: Option<String>,
    /// With `movie`: the tag `game.about` was asked with (it picks the stored answer the id
    /// is looked up in, as `game.media`'s `lang`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
    /// The quality wanted for this request (1.10, feature `trailer_quality`), overriding the
    /// `trailers.quality` setting (the media viewer's own switch). Missing: the setting. A
    /// value that is not one of [`TrailerQuality`]'s is `rpc.invalid_params`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<TrailerQuality>,
    /// 1.12 (feature `trailer_switch`): the window wants to play from this time on, in
    /// milliseconds (the media viewer switching to another quality where the trailer is). A
    /// download under way fetches from there first, and a file of it that still grows starts
    /// at the piece that holds this time (the answer's `start_ms`). A whole file is the
    /// whole file (the window seeks in it). Missing: from the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_ms: Option<u32>,
    /// 1.12 (feature `trailer_switch`): the window follows this download no more (it
    /// switched to another quality or left the trailer). Unless an ask comes again soon
    /// (another window may follow it), the download stops and its pieces go. The answer is
    /// `{}`; nothing is looked up or started.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub release: bool,
}

/// A trailer quality asked for: the tallest picture the daemon may take, in lines. The wire
/// form is the number as text, the same as the `trailers.quality` setting's values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TrailerQuality {
    #[serde(rename = "480")]
    P480,
    #[serde(rename = "720")]
    P720,
    #[serde(rename = "1080")]
    P1080,
}

impl TrailerQuality {
    /// The values of the `trailers.quality` setting, lowest first.
    pub const TAGS: [&'static str; 3] = ["480", "720", "1080"];

    /// What the setting has when nothing is stored.
    pub const DEFAULT: Self = Self::P720;

    /// The wire form: the height in lines, as text.
    pub fn tag(self) -> &'static str {
        match self {
            Self::P480 => "480",
            Self::P720 => "720",
            Self::P1080 => "1080",
        }
    }

    pub fn from_tag(tag: &str) -> Option<Self> {
        match tag {
            "480" => Some(Self::P480),
            "720" => Some(Self::P720),
            "1080" => Some(Self::P1080),
            _ => None,
        }
    }

    /// The tallest picture taken, in lines.
    pub fn height(self) -> u32 {
        match self {
            Self::P480 => 480,
            Self::P720 => 720,
            Self::P1080 => 1080,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameTrailerResult {
    /// The absolute local path of the trailer in the daemon's media cache
    /// (for Steam an HLS playlist of local files only). `None`: none, or
    /// not yet (see `pending`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer: Option<String>,
    /// The trailer is being downloaded: ask again in a moment.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
    /// With `trailer`: `false` while the rest still downloads (the file
    /// plays, and grows; ask again until `true`). Missing (daemons before
    /// it, which answered only whole trailers): complete.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub complete: Option<bool>,
    /// How much of the trailer is there, in percent (0 to 100), while it
    /// downloads, once the daemon knows its length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<u8>,
    /// 1.9: with `complete: false`, the whole trailer's play time in
    /// milliseconds, read from its playlists (the growing file is a live
    /// stream to the player and does not say it). Missing otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length_ms: Option<u32>,
    /// With `trailer` (1.10, feature `trailer_quality`): the height in lines of the picture
    /// the file really has, as text (`"1080"`, `"720"`, `"480"`, or Steam's lowest, `"360"`).
    /// It is the quality asked for, or the nearest lower one the movie has (or one the link
    /// or the cache's size allowed); missing when the daemon does not know it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    /// 1.12: with `complete: false`, where the file starts on the trailer's timeline, in
    /// milliseconds, when it does not start at its beginning (asked with `from_ms`): a player
    /// counts its position from there. Missing: from the beginning.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<u32>,
}

impl GameTrailerResult {
    /// A trailer is there and whole (a missing `complete` counts as whole).
    pub fn is_complete(&self) -> bool {
        self.trailer.is_some() && self.complete != Some(false)
    }
}

/// How well the game's saves are protected. The window shows it as text
/// and an icon; colour only adds to that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Protection {
    /// The newest snapshot matches the files on disk.
    Protected,
    /// The files changed since the newest snapshot.
    Stale,
    /// Some rules worked, some did not.
    Partial,
    /// Asobia does not know where the saves are.
    UnknownPaths,
    /// The rules are known but no save file exists yet.
    NoSaves,
    /// A rule matched too much and waits for the user to confirm it.
    NeedsConfirm,
    Error,
    /// The user turned protection off for this game.
    Off,
    /// (1.6) Asobia knows where the saves are (the user's rules, Steam Cloud or the
    /// ludusavi manifest) but has no copy yet: the next launch makes one.
    Known,
    /// (1.6) A game played only with others (the store's categories): it keeps no saves to
    /// copy, as far as Asobia knows, and a launch does not ask about a copy.
    Online,
    /// A value this client does not know yet (from a newer daemon).
    #[serde(other)]
    Unknown,
}

/// One game with what its page needs.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameDetails {
    pub game: GameSummary,
    pub state: PlayState,
    #[serde(default)]
    pub snapshot_count: u32,
    #[serde(default)]
    pub last_snapshot: Option<SnapshotSummary>,
    pub state_seq: u64,
    /// The wide art across the top of the game's page (protocol 1.3,
    /// feature `details`): the absolute local path of a picture, under the
    /// same rules as [`GameSummary::cover`] (Steam's `library_hero.jpg`).
    /// `None` (or missing, from older daemons): the window draws the
    /// header from the cover or the game's colour.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hero: Option<String>,
    /// The game's logo, a picture with transparency the window sets over
    /// the hero (protocol 1.3, feature `details`; Steam's `logo.png`), under
    /// the same rules as the cover. `None`: the window writes the title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
    /// Where the store sets the logo on its wide art (protocol 1.14; Steam's
    /// `logo_position`), only with a logo of that store. `None` (or missing, from older
    /// daemons): the window's own place, at the bottom left above Play. A place this window
    /// cannot read is read as none: it never fails the whole answer (the page would lose its
    /// art and snapshots for a logo's place).
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_place"
    )]
    pub logo_position: Option<LogoPosition>,
}

/// Where a store sets a game's logo on its wide art (protocol 1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogoPosition {
    pub pin: LogoPin,
    /// The logo's box as a share of the width and the height of the hero's box (the area the
    /// art is drawn to fill, cropped as it must be), in whole percent (100: the whole box;
    /// more is possible). Missing: the store does not say. Read leniently: a number with a
    /// fraction is rounded, anything else is as if not said.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_pct"
    )]
    pub width_pct: Option<u16>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "lenient_pct"
    )]
    pub height_pct: Option<u16>,
}

/// [`GameDetails::logo_position`]: a place that does not read is none.
fn lenient_place<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<LogoPosition>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    Ok(value.and_then(|v| serde_json::from_value(v).ok()))
}

/// A percent of [`LogoPosition`]: a number from 0 to 65535, rounded; anything else is none.
fn lenient_pct<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u16>, D::Error> {
    let value = Option::<serde_json::Value>::deserialize(d)?;
    Ok(value
        .and_then(|v| v.as_f64())
        .map(f64::round)
        .filter(|n| (0.0..=f64::from(u16::MAX)).contains(n))
        // Within 0..=65535 after the check, so the cast cannot wrap.
        .map(|n| n as u16))
}

/// The point of the wide art a logo is pinned to (protocol 1.14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LogoPin {
    BottomLeft,
    UpperCenter,
    CenterCenter,
    BottomCenter,
    /// A place this client does not know yet (from a newer daemon): as if none was named.
    #[serde(other)]
    Unknown,
}

/// Whether the game is running. Changes arrive as `game.state` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayState {
    #[default]
    Idle,
    /// Asobia is preparing the launch (snapshot before launch, ...).
    Launching,
    Running,
    /// The game exited; Asobia waits for the files to settle and takes the
    /// snapshot after exit.
    Exiting,
    #[serde(other)]
    Unknown,
}

impl PlayState {
    pub fn is_idle(&self) -> bool {
        *self == Self::Idle
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_trailer_answer_without_complete_is_whole_and_new_fields_stay_off_the_wire() {
        // A daemon before streaming: only whole trailers, no `complete`.
        let old: GameTrailerResult = serde_json::from_str(r#"{"trailer":"C:\\t.m3u8"}"#).unwrap();
        assert!(old.is_complete());
        let partial: GameTrailerResult =
            serde_json::from_str(r#"{"trailer":"C:\\v.m3u8","complete":false,"progress":12}"#)
                .unwrap();
        assert!(!partial.is_complete() && partial.progress == Some(12));
        let pending: GameTrailerResult = serde_json::from_str(r#"{"pending":true}"#).unwrap();
        assert!(!pending.is_complete());
        assert_eq!(
            serde_json::to_string(&GameTrailerResult::default()).unwrap(),
            "{}"
        );
        // The window's `playing` is left out when false: an older daemon sees the old params.
        let params = GameTrailerParams {
            game: GameId("steam-1".into()),
            playing: false,
            movie: None,
            lang: None,
            quality: None,
            from_ms: None,
            release: false,
        };
        assert_eq!(
            serde_json::to_string(&params).unwrap(),
            r#"{"game":"steam-1"}"#
        );
        let read: GameTrailerParams = serde_json::from_str(r#"{"game":"steam-1"}"#).unwrap();
        assert!(!read.playing && read.movie.is_none() && read.lang.is_none());
        // A movie by id (1.9): an older daemon ignores the fields.
        let movie = GameTrailerParams {
            movie: Some("m256".into()),
            lang: Some("ru".into()),
            ..params
        };
        assert_eq!(
            serde_json::to_string(&movie).unwrap(),
            r#"{"game":"steam-1","movie":"m256","lang":"ru"}"#
        );
        // A switch where the trailer is (1.12): an older daemon ignores the fields, and an
        // older window's answer reads without `start_ms`.
        let switch = GameTrailerParams {
            from_ms: Some(42_000),
            release: true,
            ..movie
        };
        assert_eq!(
            serde_json::to_string(&switch).unwrap(),
            r#"{"game":"steam-1","movie":"m256","lang":"ru","from_ms":42000,"release":true}"#
        );
        let read: GameTrailerParams =
            serde_json::from_str(r#"{"game":"steam-1","movie":"m256"}"#).unwrap();
        assert!(read.from_ms.is_none() && !read.release);
        let later: GameTrailerResult =
            serde_json::from_str(r#"{"trailer":"v.m3u8","complete":false,"start_ms":12000}"#)
                .unwrap();
        assert_eq!(later.start_ms, Some(12_000));
        assert_eq!(partial.start_ms, None);
    }

    #[test]
    fn a_trailer_quality_is_one_of_three_texts() {
        // 1.10: the quality is a text on the wire; any other value is refused.
        let read = |q: &str| {
            serde_json::from_str::<GameTrailerParams>(&format!(
                r#"{{"game":"steam-1","quality":{q}}}"#
            ))
        };
        assert_eq!(
            read(r#""1080""#).unwrap().quality,
            Some(TrailerQuality::P1080)
        );
        assert_eq!(
            read(r#""480""#).unwrap().quality,
            Some(TrailerQuality::P480)
        );
        for bad in [r#""4k""#, r#""1081""#, "720", r#""""#] {
            assert!(read(bad).is_err(), "{bad}");
        }
        // Missing or null: the setting.
        assert_eq!(read("null").unwrap().quality, None);
        let sent = GameTrailerParams {
            game: GameId("steam-1".into()),
            playing: false,
            movie: None,
            lang: None,
            quality: Some(TrailerQuality::P720),
            from_ms: None,
            release: false,
        };
        assert_eq!(
            serde_json::to_string(&sent).unwrap(),
            r#"{"game":"steam-1","quality":"720"}"#
        );
        for tag in TrailerQuality::TAGS {
            let q = TrailerQuality::from_tag(tag).unwrap();
            assert_eq!(q.tag(), tag);
            assert_eq!(q.height().to_string(), tag);
        }
        assert_eq!(TrailerQuality::from_tag("1440"), None);
    }

    #[test]
    fn the_trailer_is_optional_both_ways() {
        // A daemon from before the field: no trailer.
        let old = r#"{"id":"steam-1","title":"T","sort_title":"t","provider":"steam",
                      "installed":true,"protection":"protected"}"#;
        let game: GameSummary = serde_json::from_str(old).unwrap();
        assert_eq!(game.trailer, None);
        // Without a trailer nothing new goes over the wire: older windows read the same.
        let sent = serde_json::to_value(&game).unwrap();
        assert!(sent.get("trailer").is_none());
        let with: GameSummary = serde_json::from_value(serde_json::json!({
            "id": "steam-1", "title": "T", "sort_title": "t", "provider": "steam",
            "installed": true, "protection": "protected",
            "trailer": "file:///media/trailers/steam-1.mp4",
        }))
        .unwrap();
        assert_eq!(
            with.trailer.as_deref(),
            Some("file:///media/trailers/steam-1.mp4")
        );
    }

    #[test]
    fn hero_and_logo_are_optional_both_ways() {
        let summary = serde_json::json!({
            "id": "steam-1", "title": "T", "sort_title": "t", "provider": "steam",
            "installed": true, "protection": "protected",
        });
        // A daemon before 1.3: no pictures.
        let old: GameDetails = serde_json::from_value(serde_json::json!({
            "game": summary, "state": "idle", "snapshot_count": 2, "state_seq": 7,
        }))
        .unwrap();
        assert_eq!((old.hero.as_deref(), old.logo.as_deref()), (None, None));
        // Without them nothing new goes over the wire: older windows read the same.
        let sent = serde_json::to_value(&old).unwrap();
        assert!(sent.get("hero").is_none() && sent.get("logo").is_none());
        let with: GameDetails = serde_json::from_value(serde_json::json!({
            "game": summary, "state": "idle", "snapshot_count": 0, "state_seq": 7,
            "hero": r"C:\S\library_hero.jpg", "logo": r"C:\S\logo.png",
        }))
        .unwrap();
        assert_eq!(with.hero.as_deref(), Some(r"C:\S\library_hero.jpg"));
        assert_eq!(with.logo.as_deref(), Some(r"C:\S\logo.png"));
    }

    #[test]
    fn a_logos_place_that_does_not_read_is_none_and_never_fails_the_page() {
        let summary = serde_json::json!({
            "id": "steam-1", "title": "T", "sort_title": "t", "provider": "steam",
            "installed": true, "protection": "protected",
        });
        let read = |place: serde_json::Value| {
            let mut details = serde_json::json!({
                "game": summary, "state": "idle", "snapshot_count": 2, "state_seq": 7,
                "logo": r"C:\S\logo.png",
            });
            if !place.is_null() {
                details["logo_position"] = place;
            }
            serde_json::from_value::<GameDetails>(details)
                .map(|d| d.logo_position)
                .map_err(|e| e.to_string())
        };
        // A daemon before 1.14: none, and none goes over the wire either.
        assert_eq!(read(serde_json::Value::Null), Ok(None));
        let none: GameDetails = serde_json::from_value(serde_json::json!({
            "game": summary, "state": "idle", "state_seq": 7,
        }))
        .unwrap();
        assert!(
            serde_json::to_value(&none)
                .unwrap()
                .get("logo_position")
                .is_none()
        );
        let place = |pin, width_pct, height_pct| {
            Ok(Some(LogoPosition {
                pin,
                width_pct,
                height_pct,
            }))
        };
        assert_eq!(
            read(serde_json::json!({"pin": "center_center", "width_pct": 40, "height_pct": 60})),
            place(LogoPin::CenterCenter, Some(40), Some(60))
        );
        // A pin of a newer daemon: as if none was named (the window's own place).
        assert_eq!(
            read(serde_json::json!({"pin": "upper_left"})),
            place(LogoPin::Unknown, None, None)
        );
        // A percent with a fraction is rounded; one that is no percent is not said.
        assert_eq!(
            read(
                serde_json::json!({"pin": "bottom_left", "width_pct": 36.06, "height_pct": "wide"})
            ),
            place(LogoPin::BottomLeft, Some(36), None)
        );
        assert_eq!(
            read(serde_json::json!({"pin": "bottom_left", "width_pct": -1, "height_pct": 1e9})),
            place(LogoPin::BottomLeft, None, None)
        );
        // A place that does not read at all is none, and the rest of the page still comes.
        for odd in [
            serde_json::json!({"pin": 5}),
            serde_json::json!({"width_pct": 30}),
            serde_json::json!("center_center"),
            serde_json::json!([1, 2]),
        ] {
            assert_eq!(read(odd.clone()), Ok(None), "{odd}");
        }
    }

    #[test]
    fn accounts_are_optional_and_their_names_never_print() {
        let old = r#"{"id":"steam-1","title":"T","sort_title":"t","provider":"steam",
                      "installed":false,"protection":"protected"}"#;
        let mut game: GameSummary = serde_json::from_str(old).unwrap();
        assert!(game.accounts.is_empty());
        assert!(
            serde_json::to_value(&game)
                .unwrap()
                .get("accounts")
                .is_none()
        );
        // A daemon before 1.6: the account has no avatar.
        let old_account: GameAccount =
            serde_json::from_str(r#"{"key":"steam-1","name":"Secret Persona","played":true}"#)
                .unwrap();
        assert_eq!(old_account.avatar, None);
        game.accounts.push(GameAccount {
            key: "steam-1".into(),
            name: Some("Secret Persona".into()),
            played: true,
            playtime_s: 60,
            last_played: None,
            avatar: Some(r"C:\Steam\config\avatarcache\76561198000000001.png".into()),
        });
        let sent = serde_json::to_value(&game).unwrap();
        assert_eq!(sent["accounts"][0]["name"], "Secret Persona");
        assert_eq!(
            sent["accounts"][0]["avatar"],
            r"C:\Steam\config\avatarcache\76561198000000001.png"
        );
        let back: GameSummary = serde_json::from_value(sent).unwrap();
        assert_eq!(back, game);
        let debug = format!("{game:?}");
        assert!(!debug.contains("Secret"));
        assert!(!debug.contains("avatarcache"), "{debug}");
        // Without one nothing new goes over the wire: older windows read the same.
        let none = GameAccount {
            key: "steam-1".into(),
            name: None,
            played: false,
            playtime_s: 0,
            last_played: None,
            avatar: None,
        };
        assert!(serde_json::to_value(&none).unwrap().get("avatar").is_none());
    }

    #[test]
    fn hidden_is_optional_both_ways_and_only_true_travels() {
        // A daemon before the field: not hidden.
        let old = r#"{"id":"steam-1","title":"T","sort_title":"t","provider":"steam",
                      "installed":true,"protection":"protected"}"#;
        let game: GameSummary = serde_json::from_str(old).unwrap();
        assert!(!game.hidden);
        // A game that is not hidden says nothing: older windows read the same listing.
        assert!(serde_json::to_value(&game).unwrap().get("hidden").is_none());
        let hidden = GameSummary {
            hidden: true,
            install_block: None,
            ..game
        };
        let sent = serde_json::to_value(&hidden).unwrap();
        assert_eq!(sent["hidden"], true);
        // The new parameter of `library.list` is left out when not asked for.
        assert_eq!(
            serde_json::to_string(&LibraryListParams::default()).unwrap(),
            "{}"
        );
        let asked: LibraryListParams =
            serde_json::from_str(r#"{"include_hidden":true,"limit":10}"#).unwrap();
        assert_eq!(asked.include_hidden, Some(true));
        assert_eq!(asked.limit, Some(10));
        let params = LibraryListParams {
            include_hidden: Some(true),
            ..LibraryListParams::default()
        };
        assert_eq!(
            serde_json::to_string(&params).unwrap(),
            r#"{"include_hidden":true}"#
        );
    }

    #[test]
    fn the_game_action_params_are_checked() {
        let read = |text: &str| serde_json::from_str::<SetHiddenParams>(text).is_ok();
        assert!(read(r#"{"game":"steam-1","hidden":true}"#));
        assert!(!read(r#"{"game":"steam-1"}"#), "a missing bool is refused");
        assert!(!read(r#"{"hidden":true}"#), "a missing game is refused");
        let no_saves = |text: &str| serde_json::from_str::<SetNoSavesParams>(text).is_ok();
        assert!(no_saves(r#"{"game":"local-1","no_saves":false}"#));
        assert!(!no_saves(r#"{"game":"local-1"}"#));
        assert_eq!(GameSetHidden::NAME, "game.set_hidden");
        assert_eq!(GameRemove::NAME, "game.remove");
        assert_eq!(GameSetNoSaves::NAME, "game.set_no_saves");
    }
}
