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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
    /// Games per page, at most [`LIBRARY_PAGE_MAX`] (also the default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

pub struct GameGet;

impl Method for GameGet {
    const NAME: &'static str = "game.get";
    type Params = GameRef;
    type Result = GameDetails;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LibraryListResult {
    /// The games of this page, in no particular order: the window sorts
    /// and filters.
    pub games: Vec<GameSummary>,
    /// The event number the list was taken at (see `EventEnvelope`). All
    /// pages of one listing carry the same value.
    pub state_seq: u64,
    /// Opaque; pass it back for the next page. `None` on the last page.
    /// When the library changed since the first page, the next page is
    /// refused with `library.cursor_expired`: list again from the start.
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
    /// Key of the cover in the local media cache, not a path. `None`: the
    /// window draws a fallback cover from the title.
    #[serde(default)]
    pub cover: Option<String>,
    /// The cover's source colour (`#rrggbb`), picked once by the daemon.
    /// The window builds its Material colour scheme from it. `None`: the
    /// window uses a hue derived from the title.
    #[serde(default)]
    pub seed_color: Option<String>,
    pub protection: Protection,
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
}

/// Whether the game is running. Changes arrive as `game.state` events.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlayState {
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
