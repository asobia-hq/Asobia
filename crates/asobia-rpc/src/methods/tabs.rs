//! `game.sessions` and `game.about` (protocol 1.7): what the game page's
//! "History" and "About" tabs show.
//!
//! Both are plain reads. `game.sessions` answers from the daemon's own
//! database and asks no network; `game.about` gives a Steam game's store
//! text, turned into plain text by the daemon (see `docs/spec/ipc.md`,
//! "Game history" and "About a game").

use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::GameId;
use crate::method::Method;

/// The most sessions one `game.sessions` answer carries; more is clamped.
pub const SESSIONS_MAX: u32 = 1000;
/// How many it carries when the window names no `limit`.
pub const SESSIONS_DEFAULT: u32 = 200;

/// The play sessions of a game, newest first (protocol 1.7, feature
/// `history`). Errors: `library.unknown_game`.
pub struct GameSessions;

impl Method for GameSessions {
    const NAME: &'static str = "game.sessions";
    type Params = GameSessionsParams;
    type Result = GameSessionsResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSessionsParams {
    pub game: GameId,
    /// At most this many sessions ([`SESSIONS_DEFAULT`] when missing,
    /// clamped to [`SESSIONS_MAX`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

impl GameSessionsParams {
    /// The number of sessions to give: the default, clamped.
    pub fn page_size(&self) -> u32 {
        self.limit.unwrap_or(SESSIONS_DEFAULT).min(SESSIONS_MAX)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaySession {
    pub started_at: Timestamp,
    /// Missing while the session still runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<Timestamp>,
    /// Seconds the game really ran (sleep left out).
    pub played_s: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameSessionsResult {
    /// Newest first, at most the page size.
    pub sessions: Vec<PlaySession>,
    /// Over all the game's sessions, not only this page.
    pub count: u32,
    pub total_s: u64,
    pub longest_s: u64,
}

/// A Steam game's store text (protocol 1.7, feature `about`). Errors:
/// `library.unknown_game`, `net.unavailable`, `net.rate_limited`.
pub struct GameAbout;

impl Method for GameAbout {
    const NAME: &'static str = "game.about";
    type Params = GameAboutParams;
    type Result = GameAboutResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameAboutParams {
    pub game: GameId,
    /// A BCP 47 language tag (`ru`, `en`, `pt-BR`): the text comes in that
    /// language when the store has it. Missing or unknown: English.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameAboutResult {
    /// Missing for a game that is not a Steam game, and for one the store
    /// does not know (or has switched off the network, with nothing cached).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<AboutText>,
    /// Reserved: the daemon asks the store inside the call and never sends it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pending: bool,
}

/// All of it plain text: no tag of the store's HTML, no URL of a tag's
/// attribute, no control or invisible characters but line breaks (the
/// daemon cleans the store's HTML). A `<` the store wrote as text stays a
/// `<`, so a window shows these texts as plain text, never as rich text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AboutText {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default)]
    pub developers: Vec<String>,
    #[serde(default)]
    pub publishers: Vec<String>,
    /// As the store writes it ("12 Nov, 2026"), not a date to parse.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub release: Option<String>,
    #[serde(default)]
    pub genres: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements_min: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requirements_rec: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_page_size_defaults_and_clamps() {
        let p = |limit| GameSessionsParams {
            game: GameId("steam-1".into()),
            limit,
        };
        assert_eq!(p(None).page_size(), SESSIONS_DEFAULT);
        assert_eq!(p(Some(5)).page_size(), 5);
        assert_eq!(p(Some(u32::MAX)).page_size(), SESSIONS_MAX);
    }

    #[test]
    fn an_empty_about_answer_is_an_empty_object() {
        assert_eq!(
            serde_json::to_string(&GameAboutResult::default()).unwrap(),
            "{}"
        );
        let r: GameAboutResult = serde_json::from_str("{}").unwrap();
        assert!(r.about.is_none() && !r.pending);
    }

    #[test]
    fn a_running_session_has_no_end() {
        let s = PlaySession {
            started_at: "2026-11-01T10:00:00Z".parse().unwrap(),
            ended_at: None,
            played_s: 3,
        };
        assert_eq!(
            serde_json::to_string(&s).unwrap(),
            r#"{"started_at":"2026-11-01T10:00:00Z","played_s":3}"#
        );
    }
}
