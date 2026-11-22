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
    /// page's hero): an absolute local path or `file:` URL of a video in the
    /// daemon's media cache, or an `https:` URL. The window ignores anything
    /// else. `None` (or missing, from daemons before this field): no trailer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailer: Option<String>,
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
