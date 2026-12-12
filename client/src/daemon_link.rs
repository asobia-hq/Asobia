//! The window's connection to the daemon, without Qt: connect (starting the daemon when it
//! does not run), greet, fetch.
//!
//! Which daemon (`ASOBIA_DAEMON`):
//!
//! | Value | Daemon |
//! |---|---|
//! | (unset) | the real one; but the fake when `ASOBIA_SMOKE` or `ASOBIA_FAKE` is set, so the smoke test never meets a real daemon or the real Steam |
//! | `real` | the real one, also in the smoke test (a look at a real library) |
//! | `fake` | the stand-in in this process (`fake_daemon`, its mode from `ASOBIA_FAKE`) |
//!
//! The real daemon listens on the user's channel, or on `ASOBIA_CHANNEL` (development and
//! tests, so they never meet the user's daemon). When nobody answers there, `asobia-daemon`
//! from the window's own folder is started in the background (no console, no focus, no busy
//! cursor; `asobia-platform`'s `spawn_background`) and the channel is tried again for up to
//! [`DAEMON_START_WAIT`]. Two windows starting at once each start one; the second daemon
//! finds the channel taken and exits, and both windows talk to the first.
//!
//! All calls here block, so the bridge runs them on a background thread.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_platform::background::spawn_background;
use asobia_platform::channel::{ChannelError, ChannelName, Stream, read_redirect};
use asobia_rpc::error::{codes, looks_like_method_name};
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::handshake::HelloResult;
use asobia_rpc::methods::library::{
    GameDetails, GameGet, GameInstall, GameOpenFolder, GameSummary, GameTrailer, GameTrailerParams,
    GameTrailerResult, LibraryList, LibraryListParams, LibraryListResult, TrailerQuality,
};
use asobia_rpc::methods::media::{
    TrailerCache, TrailerCacheClear, TrailerCacheCleared, TrailerCacheGet,
};
use asobia_rpc::methods::settings::{
    SettingsGet, SettingsGetParams, SettingsSet, SettingsSetParams,
};
use asobia_rpc::methods::tabs::{
    GameAbout, GameAboutParams, GameAboutResult, GameMedia, GameMediaParams, GameMediaResult,
    GameSessions, GameSessionsParams, GameSessionsResult, MediaSize, SESSIONS_MAX,
};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, StreamTransport, Transport};
use serde_json::{Map, Value};

use crate::fake_daemon;

/// The hello feature of a daemon that answers `game.install` (protocol 1.1).
pub const FEATURE_INSTALL: &str = "install";
/// The hello feature of a daemon that answers `game.trailer` (protocol 1.1).
pub const FEATURE_TRAILERS: &str = "trailers";

/// The hello feature of a daemon that answers `settings.get` and `settings.set` (1.2).
pub const FEATURE_SETTINGS: &str = "settings";
/// The hello feature of a daemon that answers `trailers.cache.get` and `.clear` (1.2).
pub const FEATURE_TRAILER_CACHE: &str = "trailer_cache";
/// The hello feature of a daemon that answers `game.get` with the page's pictures (1.3).
pub const FEATURE_DETAILS: &str = "details";
/// The hello feature of a daemon that answers `game.launch` and `jobs.cancel` (1.4).
pub const FEATURE_LAUNCH: &str = "launch";
/// The hello feature of a daemon that answers `game.set_hidden`, `game.remove` and
/// `game.set_no_saves`, and lists hidden games when asked (1.6).
pub const FEATURE_GAME_ACTIONS: &str = "game_actions";
/// The minor version of the `game_actions` methods (1.6).
pub const GAME_ACTIONS_MINOR: u32 = 6;

/// The hello feature of a daemon that answers `game.sessions` (protocol 1.7).
pub const FEATURE_HISTORY: &str = "history";
/// The hello feature of a daemon that answers `game.about` (protocol 1.7).
pub const FEATURE_ABOUT: &str = "about";
/// The hello feature of a daemon that answers `game.open_folder` (protocol 1.7).
pub const FEATURE_OPEN_FOLDER: &str = "open_folder";
/// The minor version of `game.sessions`, `game.about` and `game.open_folder` (1.7).
pub const TABS_MINOR: u32 = 7;
/// The hello feature of a daemon that answers `game.media` and lists screenshots and
/// trailers in `game.about` (protocol 1.8).
pub const FEATURE_MEDIA: &str = "media";
/// The minor version of `game.media` (1.8).
pub const MEDIA_MINOR: u32 = 8;
/// The hello feature of a daemon that plays a store movie by id (`game.trailer`'s `movie`)
/// and takes `game.media`'s `retry` (protocol 1.9).
pub const FEATURE_MOVIES: &str = "movies";
/// The minor version of the movies by id (1.9).
pub const MOVIES_MINOR: u32 = 9;
/// The hello feature of a daemon with the `trailers.quality` setting, `game.trailer`'s
/// `quality` and the answer's `quality` (protocol 1.10).
pub const FEATURE_TRAILER_QUALITY: &str = "trailer_quality";
/// The minor version of the trailer quality (1.10).
pub const TRAILER_QUALITY_MINOR: u32 = 10;
/// The hello feature of a daemon that switches a trailer's quality where it plays:
/// `game.trailer`'s `from_ms` and `release`, the answer's `start_ms` (protocol 1.12).
pub const FEATURE_TRAILER_SWITCH: &str = "trailer_switch";
/// The minor version of the trailer switch (1.12).
pub const TRAILER_SWITCH_MINOR: u32 = 12;

/// Whether the daemon has an optional part of protocol 1.1: its minor is 1 or more (a client
/// uses only what both sides have, `docs/spec/ipc.md`) and its hello names the feature.
pub fn supports(link: &Link, feature: &str) -> bool {
    supports_since(link, 1, feature)
}

/// [`supports`] for a feature of minor `minor` (1.2: `minor` 2).
pub fn supports_since(link: &Link, minor: u32, feature: &str) -> bool {
    supports_hello(&link.hello, minor, feature)
}

fn supports_hello(hello: &HelloResult, minor: u32, feature: &str) -> bool {
    hello.protocol.minor >= minor && hello.features.iter().any(|f| f == feature)
}

/// `settings.get` of every key: the stored values, or the defaults (protocol 1.2).
pub fn settings(link: &Link) -> Result<Map<String, Value>, LinkError> {
    link.client
        .call::<SettingsGet>(&SettingsGetParams::default())
        .map(|r| r.values)
        .map_err(LinkError::Call)
}

/// `settings.set`: the value as the daemon stored it.
pub fn set_setting(link: &Link, key: &str, value: Value) -> Result<Value, LinkError> {
    let params = SettingsSetParams {
        key: key.to_owned(),
        value,
    };
    link.client
        .call::<SettingsSet>(&params)
        .map(|r| r.value)
        .map_err(LinkError::Call)
}

/// `trailers.cache.get`: what the daemon's trailer cache holds.
pub fn trailer_cache(link: &Link) -> Result<TrailerCache, LinkError> {
    link.client
        .call::<TrailerCacheGet>(&NoParams {})
        .map_err(LinkError::Call)
}

/// `trailers.cache.clear`: deletes the daemon's trailer files.
pub fn clear_trailer_cache(link: &Link) -> Result<TrailerCacheCleared, LinkError> {
    link.client
        .call::<TrailerCacheClear>(&NoParams {})
        .map_err(LinkError::Call)
}

/// `game.install`: the daemon opens the store's download of the game (Steam), or (protocol
/// 1.16) queues a job of its own downloads, whose id it answers.
pub fn install(link: &Link, id: &str) -> Result<Option<String>, LinkError> {
    let params = GameRef {
        game: GameId(id.to_owned()),
    };
    link.client
        .call::<GameInstall>(&params)
        .map(|started| started.job.map(|job| job.0))
        .map_err(LinkError::Call)
}

/// Whether the daemon shows a game's folder (protocol 1.7, feature `open_folder`).
pub fn can_open_folder(link: &Link) -> bool {
    supports_since(link, TABS_MINOR, FEATURE_OPEN_FOLDER)
}

/// `game.open_folder`: the daemon shows the game's install folder in the file manager.
pub fn open_folder(link: &Link, id: &str) -> Result<(), LinkError> {
    let params = GameRef {
        game: GameId(id.to_owned()),
    };
    link.client
        .call::<GameOpenFolder>(&params)
        .map(drop)
        .map_err(LinkError::Call)
}

/// `game.get`: what the game's page shows besides the listing (protocol 1.3).
pub fn details(link: &Link, id: &str) -> Result<GameDetails, LinkError> {
    let params = GameRef {
        game: GameId(id.to_owned()),
    };
    link.client
        .call::<GameGet>(&params)
        .map_err(LinkError::Call)
}

/// Whether the daemon answers the game page's History tab (protocol 1.7, feature `history`).
pub fn can_history(link: &Link) -> bool {
    supports_since(link, TABS_MINOR, FEATURE_HISTORY)
}

/// Whether the daemon answers the game page's About tab (protocol 1.7, feature `about`).
pub fn can_about(link: &Link) -> bool {
    supports_since(link, TABS_MINOR, FEATURE_ABOUT)
}

/// Whether the daemon gives the About tab's pictures (protocol 1.8, feature `media`).
pub fn can_media(link: &Link) -> bool {
    supports_since(link, MEDIA_MINOR, FEATURE_MEDIA)
}

/// Whether the daemon plays the About tab's trailers by id (protocol 1.9, feature `movies`).
pub fn can_movies(link: &Link) -> bool {
    supports_since(link, MOVIES_MINOR, FEATURE_MOVIES)
}

/// Whether the daemon takes a trailer quality (the setting and `game.trailer`'s `quality`)
/// and says the quality it gave (protocol 1.10, feature `trailer_quality`).
pub fn can_trailer_quality(link: &Link) -> bool {
    supports_since(link, TRAILER_QUALITY_MINOR, FEATURE_TRAILER_QUALITY)
}

/// Whether the daemon plays a trailer of another quality from where the viewer is, and lets
/// a download go when asked (protocol 1.12, feature `trailer_switch`).
pub fn can_trailer_switch(link: &Link) -> bool {
    supports_since(link, TRAILER_SWITCH_MINOR, FEATURE_TRAILER_SWITCH)
}

/// The quality an answer says its file has, when it reads as one: the height in lines as
/// digits (`"360"`, `"1080"`), at most 4 of them. Anything else is not known.
pub fn trailer_quality_of(answer: &GameTrailerResult) -> Option<String> {
    answer
        .quality
        .as_deref()
        .filter(|q| !q.is_empty() && q.len() <= 4 && q.bytes().all(|b| b.is_ascii_digit()))
        .filter(|q| !q.starts_with('0'))
        .map(str::to_owned)
}

/// `game.media`: a picture `game.about` listed (`s<n>` or `t<n>`), as a local file. `lang` is
/// the tag `game.about` was asked with ("" for none). `retry`: the user asked for it again
/// (sent only to a daemon of 1.9, which then forgets a failure it remembered of it). The
/// window sends no URL.
pub fn media(
    link: &Link,
    id: &str,
    media_id: &str,
    size: MediaSize,
    lang: &str,
    retry: bool,
) -> Result<GameMediaResult, LinkError> {
    let params = GameMediaParams {
        game: GameId(id.to_owned()),
        id: media_id.to_owned(),
        size,
        lang: Some(lang.to_owned()).filter(|l| !l.is_empty()),
        retry: retry && can_movies(link),
    };
    link.client
        .call::<GameMedia>(&params)
        .map_err(LinkError::Call)
}

/// `game.sessions`: the game's newest play sessions and the totals over all of them. As many
/// as the daemon gives at once ([`SESSIONS_MAX`]): the History tab's calendar and its tiles
/// count the sessions of up to a year, and the daemon's default page (200) can end well
/// within it.
pub fn sessions(link: &Link, id: &str) -> Result<GameSessionsResult, LinkError> {
    let params = GameSessionsParams {
        game: GameId(id.to_owned()),
        // Not every session of a year when there are more than 1000 (about three a day): the
        // History tab's "Year" then counts only the newest 1000. Exact sums for long periods
        // need totals by day from the daemon (decided 03.12.2026: not now).
        limit: Some(SESSIONS_MAX),
    };
    link.client
        .call::<GameSessions>(&params)
        .map_err(LinkError::Call)
}

/// `game.about`: a Steam game's store text as plain text, in `lang` (a language tag, the
/// store's English when empty or unknown).
pub fn about(link: &Link, id: &str, lang: &str) -> Result<GameAboutResult, LinkError> {
    let params = GameAboutParams {
        game: GameId(id.to_owned()),
        lang: Some(lang.to_owned()).filter(|l| !l.is_empty()),
    };
    link.client
        .call::<GameAbout>(&params)
        .map_err(LinkError::Call)
}

/// What `game.sessions` answered as the compact JSON the QML parses: the daemon's own
/// result, or `{"error":"<kind>"}`.
pub fn history_json(answer: Result<GameSessionsResult, LinkError>) -> String {
    tab_json(answer.map(|v| serde_json::to_string(&v)))
}

/// What `game.about` answered, as [`history_json`].
pub fn about_json(answer: Result<GameAboutResult, LinkError>) -> String {
    tab_json(answer.map(|v| serde_json::to_string(&v)))
}

/// The error is the machine key only (no game id, no path).
fn tab_json(answer: Result<serde_json::Result<String>, LinkError>) -> String {
    let error = |kind: &str| serde_json::json!({ "error": kind }).to_string();
    match answer {
        Ok(Ok(json)) => json,
        Ok(Err(_)) => error("rpc.internal"),
        Err(e) => error(&e.kind()),
    }
}

/// Whether the daemon hides, removes and un-saves games on the window's word (protocol
/// 1.6, feature `game_actions`).
pub fn can_game_actions(link: &Link) -> bool {
    supports_since(link, GAME_ACTIONS_MINOR, FEATURE_GAME_ACTIONS)
}

/// `game.set_hidden`: hides a game from the library, or brings it back.
pub fn set_hidden(link: &Link, id: &str, hidden: bool) -> Result<(), LinkError> {
    let params = asobia_rpc::methods::library::SetHiddenParams {
        game: GameId(id.to_owned()),
        hidden,
    };
    link.client
        .call::<asobia_rpc::methods::library::GameSetHidden>(&params)
        .map(drop)
        .map_err(LinkError::Call)
}

/// `game.remove`: removes a game the user added by hand.
pub fn remove_game(link: &Link, id: &str) -> Result<(), LinkError> {
    let params = GameRef {
        game: GameId(id.to_owned()),
    };
    link.client
        .call::<asobia_rpc::methods::library::GameRemove>(&params)
        .map(drop)
        .map_err(LinkError::Call)
}

/// `game.set_no_saves`: the user's word that a game keeps no saves, or its taking back.
pub fn set_no_saves(link: &Link, id: &str, no_saves: bool) -> Result<(), LinkError> {
    let params = asobia_rpc::methods::library::SetNoSavesParams {
        game: GameId(id.to_owned()),
        no_saves,
    };
    link.client
        .call::<asobia_rpc::methods::library::GameSetNoSaves>(&params)
        .map(drop)
        .map_err(LinkError::Call)
}

/// How long the window follows a trailer the daemon is downloading.
pub const TRAILER_WAIT: Duration = Duration::from_secs(150);

/// How often it asks again meanwhile.
pub const TRAILER_POLL: Duration = Duration::from_millis(1000);

/// How often while nothing plays yet: the trailer starts at most this long after the daemon has
/// enough of it (a call on the local channel is cheap).
pub const TRAILER_POLL_PENDING: Duration = Duration::from_millis(250);

/// What the window knows of a game's online trailer at one moment (`game.trailer`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrailerState {
    /// Being downloaded, nothing to play yet; how much in percent, once the daemon knows.
    Pending(Option<u8>),
    /// A local file that plays while the rest downloads (it grows), and the whole trailer's
    /// play time in ms when the daemon says it (protocol 1.9; the growing file does not).
    /// `start_ms`: where the file starts in the trailer, when it was asked to play from later
    /// (protocol 1.12): its player counts from there.
    Partial {
        path: String,
        progress: Option<u8>,
        length_ms: Option<u32>,
        start_ms: Option<u32>,
    },
    /// The whole trailer.
    Complete(String),
    /// No trailer.
    None,
}

impl TrailerState {
    fn of(answer: GameTrailerResult) -> Self {
        let progress = answer.progress.map(|p| p.min(100));
        match answer.trailer {
            Some(path) if answer.is_complete() => Self::Complete(path),
            Some(path) => Self::Partial {
                path,
                progress,
                length_ms: answer.length_ms.filter(|&ms| ms > 0),
                start_ms: answer.start_ms.filter(|&ms| ms > 0),
            },
            None if answer.pending => Self::Pending(progress),
            None => Self::None,
        }
    }

    /// Nothing more comes: the daemon has the whole trailer, or none.
    pub fn is_final(&self) -> bool {
        matches!(self, Self::Complete(_) | Self::None)
    }
}

/// `game.trailer`, followed: asks again every [`TRAILER_POLL_PENDING`] while the trailer is
/// pending and every [`TRAILER_POLL`] while it is partial, for up to `wait`, and hands every
/// change to `report` (the first answer too).
/// Returns the last state: complete or none, or what it was when `wait` ran out or `stop`
/// said so. A failure is an error, also after a partial answer (the download stopped: the
/// window shows no trailer).
pub fn follow_trailer(
    link: &Link,
    id: &str,
    wait: Duration,
    stop: &dyn Fn() -> bool,
    report: &mut dyn FnMut(&TrailerState),
) -> Result<TrailerState, LinkError> {
    let params = GameTrailerParams {
        game: GameId(id.to_owned()),
        playing: false,
        movie: None,
        lang: None,
        quality: None,
        from_ms: None,
        release: false,
    };
    follow(link, params, wait, stop, &mut |state, _| report(state)).map(|(state, _)| state)
}

/// [`follow_trailer`] of one of the store's movies of the game (`m<n>` from `game.about`'s
/// list, protocol 1.9), the one the user opened or points at. `lang` is the tag `game.about`
/// was asked with ("" for none). An error says why there is none (`net.unavailable` also
/// while the network is switched off and the movie is not in the cache). `quality` asks for
/// one quality instead of the setting's (protocol 1.10; give it only to a daemon that
/// [`can_trailer_quality`]). `report` also gets the quality the daemon says the file has
/// ([`trailer_quality_of`]), and so does the result. `from_ms`: play from there (the viewer
/// switching quality where the trailer is; protocol 1.12, sent only to a daemon that
/// [`can_trailer_switch`]): a growing file then starts at the piece that holds that time.
#[expect(
    clippy::too_many_arguments,
    reason = "each is one part of the ask; a struct would only rename them"
)]
pub fn follow_movie(
    link: &Link,
    id: &str,
    movie: &str,
    lang: &str,
    quality: Option<TrailerQuality>,
    from_ms: Option<u32>,
    wait: Duration,
    stop: &dyn Fn() -> bool,
    report: &mut dyn FnMut(&TrailerState, Option<&str>),
) -> Result<(TrailerState, Option<String>), LinkError> {
    let params = GameTrailerParams {
        game: GameId(id.to_owned()),
        playing: false,
        movie: Some(movie.to_owned()),
        lang: Some(lang.to_owned()).filter(|l| !l.is_empty()),
        quality,
        from_ms: from_ms.filter(|&ms| ms > 0 && can_trailer_switch(link)),
        release: false,
    };
    follow(link, params, wait, stop, report)
}

/// The window follows the download of a store movie no more (it switched to another quality
/// or left the trailer): `game.trailer` with `release` (protocol 1.12), so the daemon stops a
/// download nobody follows within seconds instead of after its patience. Only to a daemon
/// that [`can_trailer_switch`]; nothing to do for any other.
pub fn release_movie(
    link: &Link,
    id: &str,
    movie: &str,
    lang: &str,
    quality: Option<TrailerQuality>,
) -> Result<(), LinkError> {
    if !can_trailer_switch(link) {
        return Ok(());
    }
    let params = GameTrailerParams {
        game: GameId(id.to_owned()),
        playing: false,
        movie: Some(movie.to_owned()),
        lang: Some(lang.to_owned()).filter(|l| !l.is_empty()),
        quality,
        from_ms: None,
        release: true,
    };
    link.client
        .call::<GameTrailer>(&params)
        .map(drop)
        .map_err(LinkError::Call)
}

fn follow(
    link: &Link,
    mut params: GameTrailerParams,
    wait: Duration,
    stop: &dyn Fn() -> bool,
    report: &mut dyn FnMut(&TrailerState, Option<&str>),
) -> Result<(TrailerState, Option<String>), LinkError> {
    let deadline = Instant::now() + wait;
    let mut last: Option<TrailerState> = None;
    let mut last_quality: Option<String> = None;
    loop {
        let answer = link
            .client
            .call::<GameTrailer>(&params)
            .map_err(LinkError::Call)?;
        let quality = trailer_quality_of(&answer);
        let state = TrailerState::of(answer);
        // Once a file plays, the window only asks how the download stands: the daemon makes
        // it no new file (a later partial answer names the daemon's newest; the window keeps
        // the one it opened).
        params.playing = matches!(state, TrailerState::Partial { .. });
        if last.as_ref() != Some(&state) || quality != last_quality {
            report(&state, quality.as_deref());
        }
        if state.is_final() || Instant::now() >= deadline || link.client.is_closed() || stop() {
            return Ok((state, quality));
        }
        let pause = match &state {
            TrailerState::Pending(_) => TRAILER_POLL_PENDING,
            _ => TRAILER_POLL,
        };
        last = Some(state);
        last_quality = quality;
        std::thread::sleep(pause);
        if stop() {
            return Ok((last.unwrap_or(TrailerState::None), last_quality));
        }
    }
}

/// The name the window gives in `core.hello`.
pub const CLIENT_NAME: &str = "asobia-ui";

/// How long the window waits for a daemon it started to open the channel.
pub const DAEMON_START_WAIT: Duration = Duration::from_secs(2);

/// How long a connect may wait while every instance of the channel is busy.
const CONNECT_WAIT: Duration = Duration::from_secs(1);

/// The daemon's program, next to the window's.
const DAEMON_PROGRAM: &str = "asobia-daemon";

#[derive(Debug)]
pub enum LinkError {
    /// The connection could not be opened (a thread could not start).
    Connect(std::io::Error),
    /// The channel could not be opened, or belongs to someone else.
    Channel(ChannelError),
    /// The daemon is not running and its program is not next to the window.
    NoDaemon,
    /// The daemon's program could not be started.
    Start(std::io::Error),
    /// The daemon was started but did not open the channel in time.
    StartTimeout,
    /// The daemon answered with an error, or the connection broke.
    Call(CallError),
    /// The library went on past [`MAX_LIBRARY_PAGES`] pages or [`MAX_LIBRARY_GAMES`] games.
    TooLarge,
}

impl std::error::Error for LinkError {}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "cannot connect to the daemon: {e}"),
            Self::Channel(e) => write!(f, "cannot open the daemon's channel: {}", e.kind()),
            Self::NoDaemon => write!(f, "the daemon program is not next to the window"),
            Self::Start(e) => write!(f, "cannot start the daemon: {}", e.kind()),
            Self::StartTimeout => write!(f, "the daemon did not open its channel in time"),
            Self::Call(e) => write!(f, "daemon call failed: {e}"),
            Self::TooLarge => write!(f, "the library is larger than the window takes"),
        }
    }
}

impl LinkError {
    /// The stable machine key for the window to translate (never free text). Every way of
    /// not reaching the daemon is one key for the window; [`LinkError::detail`] tells them
    /// apart in the log.
    pub fn kind(&self) -> String {
        match self {
            Self::Channel(ChannelError::NotOurs) => "link.channel_taken".into(),
            Self::TooLarge => "link.library_too_large".into(),
            Self::Connect(_)
            | Self::Channel(_)
            | Self::NoDaemon
            | Self::Start(_)
            | Self::StartTimeout => "link.connect_failed".into(),
            // Only a key the window could translate: anything else from the daemon is
            // a fixed key (it is logged and shown, so it must stay a short machine word).
            Self::Call(CallError::Rpc(e)) if looks_like_method_name(&e.kind) => e.kind.clone(),
            Self::Call(CallError::Rpc(_)) => "rpc.bad_kind".into(),
            Self::Call(CallError::Timeout(_)) => "link.timeout".into(),
            Self::Call(CallError::Disconnected) => "link.disconnected".into(),
            Self::Call(_) => "link.protocol".into(),
        }
    }

    /// A finer machine key for the log (`channel.not_ours`, `link.no_daemon`, ...).
    pub fn detail(&self) -> String {
        match self {
            Self::Channel(e) => e.kind().into(),
            Self::NoDaemon => "link.no_daemon".into(),
            Self::Start(_) => "link.start_failed".into(),
            Self::StartTimeout => "link.start_timeout".into(),
            other => other.kind(),
        }
    }
}

/// An open, greeted connection. Cheap to clone; the connection closes when the last clone
/// is dropped.
#[derive(Clone)]
pub struct Link {
    pub client: Client,
    pub hello: HelloResult,
    /// The daemon's events, until someone takes them ([`take_events`]): the window follows
    /// launches (`launch_link.rs`). Untaken, the client drops what does not fit its queue.
    events: Arc<Mutex<Option<EventStream>>>,
}

/// A number that differs between two connections (and is the same for every copy of one
/// link): what the window keeps per connection starts over on a new one.
pub fn connection_key(link: &Link) -> usize {
    Arc::as_ptr(&link.events) as usize
}

/// The connection's events, once: the first caller gets them, every later one `None`.
pub fn take_events(link: &Link) -> Option<EventStream> {
    link.events.lock().ok().and_then(|mut slot| slot.take())
}

/// Where the window's daemon comes from; see the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Fake,
    Real,
}

fn source(env: impl Fn(&str) -> Option<String>) -> Source {
    let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
    match env("ASOBIA_DAEMON").as_deref() {
        Some("fake") => Source::Fake,
        Some("real") => Source::Real,
        _ if set("ASOBIA_SMOKE") || set("ASOBIA_FAKE") => Source::Fake,
        _ => Source::Real,
    }
}

/// Whether this window talks to the fake daemon (the smoke test, development).
pub fn uses_fake_daemon() -> bool {
    source(|name| std::env::var(name).ok()) == Source::Fake
}

/// Opens the connection and does the handshake.
pub fn connect() -> Result<Link, LinkError> {
    match source(|name| std::env::var(name).ok()) {
        Source::Fake => connect_over(fake_daemon::start().map_err(LinkError::Connect)?),
        Source::Real => {
            let (channel, custom) = match std::env::var("ASOBIA_CHANNEL") {
                Ok(name) if !name.is_empty() => {
                    (ChannelName::new(&name).map_err(LinkError::Channel)?, true)
                }
                _ => (
                    ChannelName::for_current_user().map_err(LinkError::Channel)?,
                    false,
                ),
            };
            // A channel of one's own is passed on, so the daemon listens there.
            let args: Vec<OsString> = if custom {
                vec!["--channel".into(), channel.as_str().into()]
            } else {
                Vec::new()
            };
            let target = Target {
                channel,
                program: daemon_program()?,
                data_dir: data_dir(),
            };
            connect_or_start(&target, || start_daemon(&target.program, &args))
        }
    }
}

/// The daemon's program: `ASOBIA_DAEMON_PROGRAM` (development), or the one in the window's
/// own folder. The window starts it, and talks only to a server running it.
fn daemon_program() -> Result<PathBuf, LinkError> {
    let program = match std::env::var_os("ASOBIA_DAEMON_PROGRAM").filter(|p| !p.is_empty()) {
        Some(program) => PathBuf::from(program),
        None => {
            let exe = std::env::current_exe().map_err(LinkError::Start)?;
            let dir = exe.parent().ok_or(LinkError::NoDaemon)?;
            dir.join(format!("{DAEMON_PROGRAM}{}", std::env::consts::EXE_SUFFIX))
        }
    };
    if program.is_absolute() && program.is_file() {
        Ok(program)
    } else {
        Err(LinkError::NoDaemon)
    }
}

/// The daemon's data folder (`ASOBIA_DATA_DIR`, as the daemon reads it), where it records
/// an alternative channel when its own is held by someone else.
pub fn data_dir() -> Option<PathBuf> {
    match std::env::var_os("ASOBIA_DATA_DIR").filter(|d| !d.is_empty()) {
        Some(dir) => Some(PathBuf::from(dir)).filter(|d| d.is_absolute()),
        None => asobia_platform::asobia_data_dir(),
    }
}

/// Starts the daemon in the background, in its own folder, and lets it run.
fn start_daemon(program: &Path, args: &[OsString]) -> Result<(), LinkError> {
    spawn_background(program, args, program.parent())
        .map(drop)
        .map_err(LinkError::Start)
}

/// Where the window looks for the daemon.
struct Target {
    channel: ChannelName,
    /// The program the server must run (checked before anything is sent).
    program: PathBuf,
    data_dir: Option<PathBuf>,
}

/// What one look at the channel found.
enum Reach {
    Found(Stream),
    /// No daemon. `held`: the name is held by someone else, and the daemon is not at the
    /// alternative it would record either.
    Nobody {
        held: bool,
    },
    Failed(ChannelError),
}

/// One look: the channel, or (when someone else holds it) the alternative the daemon
/// recorded in the data folder.
fn reach(target: &Target) -> Reach {
    match Stream::connect(&target.channel, CONNECT_WAIT, &target.program) {
        Ok(stream) => Reach::Found(stream),
        Err(ChannelError::NotRunning) => Reach::Nobody { held: false },
        Err(ChannelError::NotOurs) => {
            let alternative = target
                .data_dir
                .as_deref()
                .and_then(|dir| read_redirect(dir, &target.channel));
            match alternative.map(|alt| Stream::connect(&alt, CONNECT_WAIT, &target.program)) {
                Some(Ok(stream)) => Reach::Found(stream),
                None | Some(Err(ChannelError::NotRunning | ChannelError::NotOurs)) => {
                    Reach::Nobody { held: true }
                }
                Some(Err(e)) => Reach::Failed(e),
            }
        }
        Err(e) => Reach::Failed(e),
    }
}

/// Connects; when no daemon answers, calls `start` once and tries again for up to
/// [`DAEMON_START_WAIT`]. A daemon that hangs up during the handshake was stopping (it
/// lingers 30 s without clients): the same, once.
fn connect_or_start(
    target: &Target,
    start: impl FnOnce() -> Result<(), LinkError>,
) -> Result<Link, LinkError> {
    let mut start = Some(start);
    let mut deadline = None;
    let mut retried = false;
    loop {
        let mut start_now = || -> Result<(), LinkError> {
            if let Some(start) = start.take() {
                start()?;
                deadline = Some(Instant::now() + DAEMON_START_WAIT);
            }
            Ok(())
        };
        match reach(target) {
            Reach::Found(stream) => match connect_stream(stream) {
                Err(LinkError::Call(CallError::Disconnected)) if !retried => {
                    retried = true;
                    start_now()?;
                }
                other => return other,
            },
            Reach::Nobody { held } => {
                start_now()?;
                if deadline.is_none_or(|d| Instant::now() >= d) {
                    return Err(if held {
                        LinkError::Channel(ChannelError::NotOurs)
                    } else {
                        LinkError::StartTimeout
                    });
                }
                std::thread::sleep(Duration::from_millis(25));
            }
            Reach::Failed(e) => return Err(LinkError::Channel(e)),
        }
    }
}

fn connect_stream(stream: Stream) -> Result<Link, LinkError> {
    // The closer is not needed: dropping the writer (with the client) closes the channel.
    let (reader, writer, _closer) = stream.into_parts();
    connect_over(StreamTransport::new(reader, writer, Limits::default()))
}

/// The handshake over an open transport.
pub(crate) fn connect_over(transport: impl Transport) -> Result<Link, LinkError> {
    let (client, events) = Client::new(transport).map_err(LinkError::Connect)?;
    let hello = client
        .hello(CLIENT_NAME, env!("CARGO_PKG_VERSION"))
        .map_err(LinkError::Call)?;
    // Only a daemon that launches sends events the window follows; for any other the
    // stream is dropped, which tells the client to drop events instead of keeping them.
    let events = supports_hello(&hello, 4, FEATURE_LAUNCH).then_some(events);
    Ok(Link {
        client,
        hello,
        events: Arc::new(Mutex::new(events)),
    })
}

/// How often a listing starts over when the library changes between its pages.
const LISTING_ATTEMPTS: usize = 3;

/// The whole library, as the daemon has it: every page of `library.list`. When the library
/// changes between pages (`library.cursor_expired`), the listing starts over. With
/// `include_hidden` (a daemon of protocol 1.6 with `game_actions`), the games the user hid
/// come too, each marked: the window filters them, and its "show hidden" filter shows them.
pub fn library(link: &Link) -> Result<Library, LinkError> {
    let include_hidden = can_game_actions(link);
    let mut attempt = 1;
    loop {
        match list_all_pages(link, include_hidden) {
            Err(LinkError::Call(CallError::Rpc(e)))
                if e.kind == codes::CURSOR_EXPIRED.kind && attempt < LISTING_ATTEMPTS =>
            {
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// Every game of one listing.
pub struct Library {
    pub games: Vec<GameSummary>,
    /// The first page's `state_seq`: events newer than this apply to the rows (pages taken
    /// later may already show some of them; events carry new state, so that is harmless).
    pub state_seq: u64,
}

/// The most pages one listing follows: 2000 games each, so 2 million games; a daemon that
/// hands out cursors forever is cut off.
pub const MAX_LIBRARY_PAGES: usize = 1000;

/// The most games the window takes in one listing.
pub const MAX_LIBRARY_GAMES: usize = 1_000_000;

fn list_all_pages(link: &Link, include_hidden: bool) -> Result<Library, LinkError> {
    list_capped(link, include_hidden, MAX_LIBRARY_PAGES, MAX_LIBRARY_GAMES)
}

fn list_capped(
    link: &Link,
    include_hidden: bool,
    max_pages: usize,
    max_games: usize,
) -> Result<Library, LinkError> {
    let mut params = LibraryListParams {
        include_hidden: Some(include_hidden),
        ..LibraryListParams::default()
    };
    let mut games = Vec::new();
    let mut first_seq = None;
    for _ in 0..max_pages {
        let page: LibraryListResult = link
            .client
            .call::<LibraryList>(&params)
            .map_err(LinkError::Call)?;
        let state_seq = *first_seq.get_or_insert(page.state_seq);
        if games.len().saturating_add(page.games.len()) > max_games {
            return Err(LinkError::TooLarge);
        }
        games.extend(page.games);
        match page.next_cursor {
            Some(cursor) => params.cursor = Some(cursor),
            None => {
                return Ok(Library { games, state_seq });
            }
        }
    }
    Err(LinkError::TooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_platform::channel::{Listener, ListenerStopper};

    fn fake() -> Link {
        connect_over(fake_daemon::start().unwrap()).unwrap()
    }

    /// The fake daemon with its growing online trailer written to `dir`.
    fn fake_with_stream(dir: &Path) -> Link {
        let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/trailers/stream");
        let stream = crate::fake_stream::FakeStream::new(&source, dir, crate::fake_stream::EVERY);
        assert!(stream.is_some(), "assets/trailers/stream is missing");
        let (transport, _events) =
            fake_daemon::start_with(fake_daemon::Mode::Normal, stream).unwrap();
        connect_over(transport).unwrap()
    }

    #[test]
    fn the_smoke_test_and_fake_modes_never_reach_a_real_daemon() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert_eq!(source(env(&[])), Source::Real);
        assert_eq!(source(env(&[("ASOBIA_SMOKE", "1")])), Source::Fake);
        assert_eq!(source(env(&[("ASOBIA_FAKE", "slow")])), Source::Fake);
        assert_eq!(source(env(&[("ASOBIA_FAKE", "")])), Source::Real);
        assert_eq!(source(env(&[("ASOBIA_DAEMON", "fake")])), Source::Fake);
        assert_eq!(
            source(env(&[("ASOBIA_SMOKE", "1"), ("ASOBIA_DAEMON", "real")])),
            Source::Real
        );
    }

    #[test]
    fn a_reused_link_keeps_one_connection_and_dropping_it_closes() {
        let link = fake();
        let again = link.clone();
        library(&again).unwrap();
        let client = link.client.clone();
        drop(link);
        drop(again);
        assert!(!client.is_closed(), "one handle is still alive");
        client.close();
        assert!(client.is_closed());
    }

    #[test]
    fn a_big_library_arrives_over_many_pages() {
        let (transport, _events) = fake_daemon::start_in(fake_daemon::Mode::Big(4321)).unwrap();
        let link = connect_over(transport).unwrap();
        let library = library(&link).unwrap();
        assert_eq!(library.games.len(), 4321);
        assert_eq!(library.games[4320].id.0, "local-big-4320");
    }

    #[test]
    fn connects_greets_and_lists() {
        let link = fake();
        assert_eq!(link.hello.server.name, "asobia-fake-daemon");
        assert_eq!(link.hello.protocol.major, 1);
        assert!(!library(&link).unwrap().games.is_empty());
    }

    #[test]
    fn the_1_1_methods_are_used_only_when_the_daemon_has_them() {
        let mut link = fake();
        assert!(supports(&link, FEATURE_INSTALL) && supports(&link, FEATURE_TRAILERS));
        let mut seen = Vec::new();
        let last = follow_trailer(&link, "steam-900004", TRAILER_WAIT, &|| false, &mut |s| {
            seen.push(s.clone())
        })
        .unwrap();
        assert_eq!((last, seen), (TrailerState::None, vec![TrailerState::None]));
        let err = install(&link, "steam-900001").unwrap_err();
        assert_eq!(err.kind(), "library.not_installable");
        // A daemon of protocol 1.0 names no such features, and one that names them under
        // minor 0 is not believed.
        link.hello.protocol.minor = 0;
        assert!(!supports(&link, FEATURE_INSTALL));
        link.hello.protocol.minor = 1;
        link.hello.features.clear();
        assert!(!supports(&link, FEATURE_TRAILERS));
    }

    #[test]
    fn the_game_page_asks_for_details_only_from_protocol_1_3() {
        let mut link = fake();
        assert!(supports_since(&link, 3, FEATURE_DETAILS));
        let d = details(&link, "steam-900001").unwrap();
        assert_eq!(d.game.id.0, "steam-900001");
        assert_eq!(
            details(&link, "nope").unwrap_err().kind(),
            "library.unknown_game"
        );
        link.hello.protocol.minor = 2;
        assert!(!supports_since(&link, 3, FEATURE_DETAILS));
    }

    #[test]
    fn the_tabs_ask_only_from_protocol_1_7_and_answer_as_json() {
        let mut link = fake();
        assert!(can_history(&link) && can_about(&link));
        let h = sessions(&link, "steam-900001").unwrap();
        assert_eq!(h.count, 40);
        let json: Value = serde_json::from_str(&history_json(Ok(h))).unwrap();
        assert_eq!(json["count"], 40);
        assert!(json["sessions"][0]["started_at"].is_string());
        // A text in the game's language, plain; an unknown game is an error as JSON.
        let a = about(&link, "steam-900001", "ru_RU").unwrap();
        assert!(a.about.is_some());
        let none = about_json(about(&link, "steam-900003", "en"));
        assert_eq!(none, "{}");
        let err: Value = serde_json::from_str(&history_json(sessions(&link, "nope"))).unwrap();
        assert_eq!(err, serde_json::json!({"error": "library.unknown_game"}));
        let err: Value =
            serde_json::from_str(&about_json(about(&link, "steam-900005", ""))).unwrap();
        assert_eq!(err, serde_json::json!({"error": "net.unavailable"}));
        link.hello.protocol.minor = 6;
        assert!(!can_history(&link) && !can_about(&link));
        link.hello.protocol.minor = 7;
        link.hello.features.clear();
        assert!(!can_history(&link) && !can_about(&link));
    }

    #[test]
    fn the_pictures_are_listed_by_id_and_asked_for_only_from_protocol_1_8() {
        let mut link = fake();
        assert!(can_media(&link));
        let a = about(&link, "steam-900001", "").unwrap();
        assert_eq!(a.screenshots.len(), 6);
        assert_eq!(a.movies[0].thumb_id.as_deref(), Some("t1"));
        // The list holds ids only, never a URL or a path.
        let wire = about_json(Ok(a));
        assert!(!wire.contains("http") && !wire.contains(".png"), "{wire}");
        let shot = media(&link, "steam-900001", "s0", MediaSize::Thumb, "", false).unwrap();
        let bytes = std::fs::read(&shot.path).unwrap();
        assert_eq!(&bytes[1..4], b"PNG");
        let full = media(&link, "steam-900001", "s0", MediaSize::Full, "ru", false).unwrap();
        assert!(std::fs::metadata(&full.path).unwrap().len() > bytes.len() as u64);
        assert!(media(&link, "steam-900001", "t1", MediaSize::Thumb, "", true).is_ok());
        // An id the game does not list, another game, a game with no pictures: errors.
        for (game, id) in [
            ("steam-900001", "s6"),
            ("steam-900001", "m1"),
            ("steam-900001", "../s0"),
            ("steam-900001", "https://example.test/a.png"),
            ("steam-900003", "s0"),
        ] {
            let e = media(&link, game, id, MediaSize::Thumb, "", false).unwrap_err();
            assert_eq!(e.kind(), "rpc.invalid_params", "{game} {id}");
        }
        let e = media(&link, "nope", "s0", MediaSize::Thumb, "", false).unwrap_err();
        assert_eq!(e.kind(), "library.unknown_game");
        // The game whose pictures fail on purpose.
        assert!(media(&link, "steam-900002", "s0", MediaSize::Thumb, "", false).is_ok());
        let e = media(&link, "steam-900002", "s1", MediaSize::Thumb, "", false).unwrap_err();
        assert_eq!(e.kind(), "net.unavailable");
        let e = media(&link, "steam-900002", "s2", MediaSize::Full, "", false).unwrap_err();
        assert_eq!(e.kind(), "net.rate_limited");
        link.hello.protocol.minor = 7;
        assert!(!can_media(&link));
        link.hello.protocol.minor = 8;
        link.hello.features.clear();
        assert!(!can_media(&link));
    }

    #[test]
    fn a_trailer_quality_is_asked_and_said_only_from_protocol_1_10() {
        let mut link = fake();
        assert!(can_trailer_quality(&link));
        // Asked at 480: the fake's clip of that quality, said so (with the clips; without
        // them there is no file and no quality).
        let (last, quality) = follow_movie(
            &link,
            "steam-900001",
            "m1",
            "en",
            Some(TrailerQuality::P480),
            None,
            TRAILER_WAIT,
            &|| false,
            &mut |_, _| {},
        )
        .unwrap();
        match last {
            TrailerState::Complete(_) => assert_eq!(quality.as_deref(), Some("480")),
            other => assert_eq!((other, quality), (TrailerState::None, None)),
        }
        // What the answer says is taken only as a height in digits.
        let said = |q: &str| {
            trailer_quality_of(&GameTrailerResult {
                quality: Some(q.into()),
                ..GameTrailerResult::default()
            })
        };
        assert_eq!(said("360").as_deref(), Some("360"));
        assert_eq!(said("1080").as_deref(), Some("1080"));
        for odd in ["", "0", "720p", "12345", "<b>", "-1", "1e3"] {
            assert_eq!(said(odd), None, "{odd:?}");
        }
        link.hello.protocol.minor = 9;
        assert!(!can_trailer_quality(&link));
        link.hello.protocol.minor = 10;
        link.hello.features.retain(|f| f != FEATURE_TRAILER_QUALITY);
        assert!(!can_trailer_quality(&link));
    }

    #[test]
    fn a_trailer_by_id_is_followed_only_from_protocol_1_9() {
        let mut link = fake();
        assert!(can_movies(&link));
        let follow = |game: &str, movie: &str| {
            follow_movie(
                &link,
                game,
                movie,
                "en",
                None,
                None,
                TRAILER_WAIT,
                &|| false,
                &mut |_, _| {},
            )
        };
        // The second of Lantern Tide's trailers cannot be had; an id the game does not list
        // and a game without trailers are refused.
        assert_eq!(
            follow("steam-900001", "m2").unwrap_err().kind(),
            "net.unavailable"
        );
        for (game, movie) in [
            ("steam-900001", "m3"),
            ("steam-900001", "s0"),
            ("steam-900001", "https://example.test/a.m3u8"),
            ("steam-900002", "m1"),
        ] {
            let e = follow(game, movie).unwrap_err();
            assert_eq!(e.kind(), "rpc.invalid_params", "{game} {movie}");
        }
        // The first one: the dusk clip when the test has the clips, else none, never an error.
        let (first, _) = follow("steam-900001", "m1").unwrap();
        assert!(first.is_final(), "{first:?}");
        link.hello.protocol.minor = 8;
        assert!(!can_movies(&link));
        link.hello.protocol.minor = 9;
        link.hello.features.retain(|f| f != FEATURE_MOVIES);
        assert!(!can_movies(&link));
    }

    #[test]
    fn the_folder_button_asks_only_from_protocol_1_7_and_only_for_an_installed_game() {
        let mut link = fake();
        assert!(can_open_folder(&link));
        open_folder(&link, "steam-900001").unwrap();
        assert!(crate::fake_tabs::folder_calls().contains(&"steam-900001".to_owned()));
        assert_eq!(
            open_folder(&link, "steam-900003").unwrap_err().kind(),
            "library.not_installed"
        );
        assert_eq!(
            open_folder(&link, "nope").unwrap_err().kind(),
            "library.unknown_game"
        );
        assert!(!crate::fake_tabs::folder_calls().contains(&"steam-900003".to_owned()));
        link.hello.protocol.minor = 6;
        assert!(!can_open_folder(&link));
        link.hello.protocol.minor = 7;
        link.hello.features.clear();
        assert!(!can_open_folder(&link));
    }

    /// Red team: an error kind from the daemon that is no key is not passed on.
    #[test]
    fn only_key_shaped_error_kinds_are_passed_on() {
        let call = |kind: &str| {
            LinkError::Call(CallError::Rpc(asobia_rpc::RpcError {
                code: 1,
                kind: kind.into(),
                retryable: false,
                params: serde_json::Map::new(),
            }))
            .kind()
        };
        assert_eq!(call("settings.not_saved"), "settings.not_saved");
        let long = "k".repeat(65);
        for odd in [
            "a/b",
            "line\nbreak",
            "",
            long.as_str(),
            "<b>x</b>",
            "spa ce",
        ] {
            assert_eq!(call(odd), "rpc.bad_kind", "{odd:?}");
        }
    }

    #[test]
    fn trailer_answers_read_as_states_and_old_daemons_mean_complete() {
        let answer = |trailer: Option<&str>, pending, complete, progress| {
            TrailerState::of(GameTrailerResult {
                trailer: trailer.map(str::to_owned),
                pending,
                complete,
                progress,
                ..GameTrailerResult::default()
            })
        };
        // A daemon before streaming answered only whole trailers, without `complete`.
        let whole = TrailerState::Complete("C:\\t.m3u8".into());
        assert_eq!(answer(Some("C:\\t.m3u8"), false, None, None), whole);
        assert_eq!(answer(Some("C:\\t.m3u8"), false, Some(true), None), whole);
        assert_eq!(
            answer(Some("C:\\v.m3u8"), false, Some(false), Some(250)),
            TrailerState::Partial {
                path: "C:\\v.m3u8".into(),
                progress: Some(100),
                length_ms: None,
                start_ms: None,
            }
        );
        // A growing file that starts later in the trailer (1.12); a zero is the start.
        let later = |start_ms| {
            TrailerState::of(GameTrailerResult {
                trailer: Some("C:\\v.m3u8".into()),
                complete: Some(false),
                start_ms,
                ..GameTrailerResult::default()
            })
        };
        assert!(matches!(
            later(Some(12_000)),
            TrailerState::Partial {
                start_ms: Some(12_000),
                ..
            }
        ));
        assert!(matches!(
            later(Some(0)),
            TrailerState::Partial { start_ms: None, .. }
        ));
        // The whole trailer's length with a growing file (1.9); a zero is no length.
        let growing = |length_ms| {
            TrailerState::of(GameTrailerResult {
                trailer: Some("C:\\v.m3u8".into()),
                complete: Some(false),
                length_ms,
                ..GameTrailerResult::default()
            })
        };
        assert!(matches!(
            growing(Some(95_000)),
            TrailerState::Partial {
                length_ms: Some(95_000),
                ..
            }
        ));
        assert!(matches!(
            growing(Some(0)),
            TrailerState::Partial {
                length_ms: None,
                ..
            }
        ));
        assert_eq!(answer(None, true, None, None), TrailerState::Pending(None));
        assert_eq!(
            answer(None, true, None, Some(40)),
            TrailerState::Pending(Some(40))
        );
        assert_eq!(answer(None, false, None, None), TrailerState::None);
        assert!(TrailerState::None.is_final() && !TrailerState::Pending(None).is_final());
    }

    #[test]
    fn the_online_trailer_grows_then_completes_and_a_stop_ends_the_following() {
        let dir = crate::fake_stream::TestDir::new("stream");
        let link = fake_with_stream(dir.path());
        let mut seen = Vec::new();
        let last = follow_trailer(
            &link,
            fake_daemon::ONLINE_TRAILER_ID,
            TRAILER_WAIT,
            &|| false,
            &mut |s| seen.push(s.clone()),
        )
        .unwrap();
        assert!(matches!(last, TrailerState::Complete(_)), "{last:?}");
        assert!(
            matches!(seen.first(), Some(TrailerState::Pending(_))),
            "{seen:?}"
        );
        assert!(
            seen.iter()
                .any(|s| matches!(s, TrailerState::Partial { .. })),
            "it plays before it is complete: {seen:?}"
        );
        // Stopped: no more asks.
        let other = crate::fake_stream::TestDir::new("stream-stopped");
        let link = fake_with_stream(other.path());
        let mut asked = 0;
        let last = follow_trailer(
            &link,
            fake_daemon::ONLINE_TRAILER_ID,
            TRAILER_WAIT,
            &|| true,
            &mut |_| asked += 1,
        )
        .unwrap();
        assert_eq!(asked, 1);
        assert!(!last.is_final() || matches!(last, TrailerState::Complete(_)));
    }

    #[test]
    fn nobody_listening_and_nothing_started_is_a_start_timeout() {
        let channel = test_channel("none");
        let target = here(channel);
        let started = Instant::now();
        let err = connect_or_start(&target, || Ok(())).err().unwrap();
        assert_eq!(err.detail(), "link.start_timeout");
        assert_eq!(err.kind(), "link.connect_failed");
        assert!(started.elapsed() >= DAEMON_START_WAIT);
        let err = connect_or_start(&target, || Err(LinkError::NoDaemon))
            .err()
            .unwrap();
        assert_eq!(err.detail(), "link.no_daemon");
    }

    /// A target served by this test process (its listeners run here).
    fn here(channel: ChannelName) -> Target {
        Target {
            channel,
            program: std::env::current_exe().unwrap(),
            data_dir: None,
        }
    }

    /// An rpc server of this process on `channel`, as a daemon would serve it.
    fn serve(channel: &ChannelName, router: fn() -> asobia_rpc::Router) -> ListenerStopper {
        let mut listener = Listener::bind(channel, 4).unwrap();
        let stopper = listener.stopper();
        std::thread::spawn(move || {
            let info = asobia_rpc::ServerInfo {
                name: "test-daemon".into(),
                version: "0".into(),
                features: Vec::new(),
            };
            let server = std::sync::Arc::new(asobia_rpc::Server::new(router(), info));
            while let Ok(stream) = listener.accept() {
                let (reader, writer, _) = stream.into_parts();
                let connection =
                    server.connection(StreamTransport::new(reader, writer, Limits::default()));
                std::thread::spawn(move || connection.run());
            }
        });
        stopper
    }

    /// Red team (linger race): a daemon that hangs up during the handshake was stopping.
    /// The window starts one and tries again, once.
    #[test]
    fn a_daemon_that_hangs_up_during_the_hello_is_started_again() {
        let channel = test_channel("linger");
        // A dying daemon: takes connections and drops them at once.
        let mut dying = Listener::bind(&channel, 4).unwrap();
        let dying_stop = dying.stopper();
        let dying_thread = std::thread::spawn(move || {
            while let Ok(stream) = dying.accept() {
                drop(stream);
            }
        });
        let target = here(channel.clone());
        let mut starts = 0;
        let mut good = None;
        let link = connect_or_start(&target, || {
            // What starting a daemon does here: the dying one is gone, a good one serves.
            starts += 1;
            dying_stop.stop();
            dying_thread.join().map_err(|_| LinkError::NoDaemon)?;
            good = Some(serve(&channel, asobia_rpc::Router::new));
            Ok(())
        })
        .unwrap();
        assert_eq!(starts, 1);
        assert_eq!(link.hello.server.name, "test-daemon");
        drop(good);
    }

    /// Red team: a daemon that hands out cursors forever must not keep the window paging.
    #[test]
    fn a_listing_that_never_ends_is_cut_off() {
        use asobia_rpc::methods::library::{GameSummary, LibraryListResult, Protection};
        let router = || {
            asobia_rpc::Router::new().method::<LibraryList, _>(|_, _| {
                Ok(LibraryListResult {
                    games: vec![GameSummary {
                        id: asobia_rpc::methods::GameId("steam-1".into()),
                        title: "T".into(),
                        sort_title: "t".into(),
                        provider: "steam".into(),
                        provider_name: None,
                        installed: true,
                        playtime_s: 0,
                        last_played: None,
                        cover: None,
                        seed_color: None,
                        protection: Protection::UnknownPaths,
                        trailer: None,
                        accounts: Vec::new(),
                        icon: None,
                        header: None,
                        state: Default::default(),
                        hidden: false,
                        install_block: None,
                        installed_by: None,
                    }],
                    state_seq: 0,
                    next_cursor: Some("again".into()),
                })
            })
        };
        let channel = test_channel("endless");
        let stopper = serve(&channel, router);
        let link = connect_or_start(&here(channel), || Ok(())).unwrap();
        assert!(matches!(
            list_capped(&link, false, 50, 1000),
            Err(LinkError::TooLarge)
        ));
        assert!(matches!(
            list_capped(&link, false, 1000, 20),
            Err(LinkError::TooLarge)
        ));
        assert_eq!(LinkError::TooLarge.kind(), "link.library_too_large");
        stopper.stop();
    }

    /// Red team M2: someone else holds the name and the daemon recorded no alternative
    /// (or is not there): a clear key for the window.
    #[test]
    fn a_name_held_by_another_program_is_told_as_such() {
        let channel = test_channel("held");
        // A squatter that serves (a server of this test program, not the daemon's).
        let squatter = serve(&channel, asobia_rpc::Router::new);
        let target = Target {
            program: std::env::temp_dir().join("asobia-test-not-the-daemon"),
            ..here(channel)
        };
        std::fs::write(&target.program, b"x").unwrap();
        let err = connect_or_start(&target, || Ok(())).err().unwrap();
        assert_eq!(err.kind(), "link.channel_taken");
        squatter.stop();
        let _ = std::fs::remove_file(&target.program);
    }

    fn test_channel(tag: &str) -> ChannelName {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        ChannelName::new(&format!(
            "asobia-test-ui-{tag}-{}-{nanos}",
            std::process::id()
        ))
        .unwrap()
    }

    /// The real daemon, started by the link on a channel of its own (never the user's), with
    /// a data folder of its own and an empty Steam folder (so it never reads the real one).
    #[test]
    #[ignore = "needs a built asobia-daemon: set ASOBIA_TEST_DAEMON to its path (client/README.md)"]
    fn starts_the_real_daemon_and_lists_through_it() {
        let program = PathBuf::from(std::env::var_os("ASOBIA_TEST_DAEMON").unwrap());
        let channel = test_channel("real");
        let root = std::env::temp_dir().join(channel.as_str());
        let (data, steam) = (root.join("data"), root.join("no-steam"));
        std::fs::create_dir_all(&steam).unwrap();
        let args: Vec<OsString> = vec![
            "--channel".into(),
            channel.as_str().into(),
            "--data-dir".into(),
            data.clone().into(),
            "--steam-dir".into(),
            steam.into(),
            "--linger-ms".into(),
            "300".into(),
        ];
        let started = Instant::now();
        let target = Target {
            channel: channel.clone(),
            program: program.clone(),
            data_dir: Some(data.clone()),
        };
        let link = connect_or_start(&target, || start_daemon(&program, &args)).unwrap();
        assert!(started.elapsed() < DAEMON_START_WAIT + CONNECT_WAIT);
        assert_eq!(link.hello.server.name, "asobia-daemon");
        assert!(library(&link).unwrap().games.is_empty(), "no Steam there");
        // A second window finds the running daemon and starts nothing.
        let second = connect_or_start(&target, || panic!("started a second daemon")).unwrap();
        library(&second).unwrap();
        drop((link, second));
        // Without clients it stops on its own and frees the channel.
        let deadline = Instant::now() + Duration::from_secs(10);
        // Each look is a connection of its own, so look less often than the daemon lingers.
        while Stream::connect(&channel, CONNECT_WAIT, &program).is_ok() {
            assert!(Instant::now() < deadline, "the daemon did not stop");
            std::thread::sleep(Duration::from_millis(700));
        }
        let log = std::fs::read_to_string(data.join("logs/daemon.log")).unwrap();
        assert!(log.contains("stopped"), "{log}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
