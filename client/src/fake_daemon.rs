//! A stand-in for the daemon, running inside the window process for the smoke test and for
//! development (`ASOBIA_DAEMON=fake`, see `daemon_link.rs`). It speaks the real protocol
//! (`asobia-rpc`) over the in-memory loopback and answers with made-up games. It reads no
//! network, and the disk only for the growing online trailer (`fake_stream.rs`).
//!
//! `ASOBIA_FAKE` picks how it behaves, so the smoke test can try the window against a
//! daemon that is not friendly (see `scripts/smoke.ps1`):
//!
//! | Value | Behaviour |
//! |---|---|
//! | (unset) | eleven ordinary games |
//! | `slow` | the first page of `library.list` takes 3 s |
//! | `fail` | the first `library.list` fails with `rpc.internal`; later ones work |
//! | `hostile` | adds games with markup, control characters and a 5000-character title, a duplicate id, an unknown provider, a broken colour, the largest playtime and trailers the window must not play |
//! | `big` | `ASOBIA_FAKE_GAMES` generated games (default 30000), over many pages; played ones with a playtime and last play of their own, so a sort scatters them |
//!
//! Accounts: two made-up Steam accounts, "Kitsune" and "Mori"; played games list one or both
//! (protocol 1.1), and a not installed game is played on one only. `game.install` never opens
//! anything: it answers like the daemon (not installable for an installed game) and counts the
//! calls (`install_calls`). `game.trailer` answers for one game without a listed trailer
//! (Saltwind Harbor) as a daemon does while it downloads: with the pieces of
//! `assets/trailers/stream` there, a download that grows and plays before it is complete
//! (`fake_stream.rs`, written to `ASOBIA_FAKE_STREAM` or a temp folder); without them,
//! `pending` for 1.5 s and then a clip. `ASOBIA_FAKE_ONLINE_TRAILER` gives another local file
//! there instead, such as a trailer a real daemon downloaded, to watch it play. The hostile
//! mode answers a URL and a `file:` share there, which the window must not play.
//!
//! Epic accounts (protocol 1.17; 1.18: the window way and the browser way): a made-up
//! legendary and sign-in in a few steps (`fake_epic.rs`); nothing is downloaded, no window
//! or browser opens.
//!
//! Adding games (protocol 1.5, `library.inspect` and `library.add`): made-up answers by the
//! path's text, and the games added are kept for the life of the process (`fake_add.rs`).
//! Launches (protocol 1.4): `game.launch` and `jobs.cancel` play made-up sessions that
//! start nothing (`fake_launch.rs`): Quiet Orbit asks to launch without a copy, Saltwind
//! Harbor's copy would be incomplete, the rest play a short session that adds 25 minutes.
//! The card menu's methods (protocol 1.6, `game.set_hidden`, `game.remove`,
//! `game.set_no_saves`) answer like the daemon, kept for the life of the daemon started
//! (`with_actions`): hidden games are out of a listing that does not ask for them, a
//! removed game is gone, and a game said to have no saves answers `protection: "off"` -
//! its launches take no copy and ask nothing.
//!
//! Settings (protocol 1.2): `settings.get` and `settings.set` against the real allowlist
//! (`asobia_rpc::methods::settings`), kept in memory for the life of the process (so a
//! reload or a second connection sees them, a new window starts from the defaults). The
//! trailer cache is made up: [`FAKE_CACHE_BYTES`] in [`FAKE_CACHE_TRAILERS`] trailers until it
//! is cleared. The `fail` mode answers every settings call with `rpc.internal` (the window
//! must show its defaults and say so); the `hostile` mode keeps values of the wrong types
//! for some keys, which the window must read as their defaults, and refuses to keep the
//! colour source (`settings.not_saved`), which the window must take back.
//!
//! Trailers: with `ASOBIA_FAKE_TRAILERS` set to a folder (the synthetic clips of
//! `assets/trailers`, made by `scripts/make-trailers.ps1`; `scripts/env.ps1` sets it), a few
//! games get a trailer there, as the absolute path a daemon's media cache would give. Unset,
//! no game has one. The folder is only named, never read here (but for its `stream` pieces).
//!
//! Covers: with `ASOBIA_FAKE_COVERS` set to a folder (`scripts/smoke.ps1` makes two pictures
//! there), the two games without a colour of their own get a cover from it, so the window
//! takes their colours from the pictures. Saltwind Harbor gets a wide picture and the portrait
//! Steam makes of one, so the window draws it a card. Unset, every game gets a drawn card.
//!
//! The game page's pictures (`game.get`, protocol 1.3): from the same folder, where
//! `scripts/smoke.ps1` also draws heroes and logos of its own (never store art). Lantern Tide
//! and Paper Comet have both, Moss and Iron a hero only (the page writes its title), Saltwind
//! Harbor a logo only (the page draws its header from the game's colour), the rest neither;
//! Willow Pass (Epic) has a tall cover and a wide hero as the daemon's store media give them,
//! and a logo as the daemon gives it from the Epic store page. Paper Comet's logo has Steam's
//! place at the centre, Saltwind Harbor's at the bottom centre (protocol 1.14).
//! The hostile mode answers a URL and a network share there, which the window must not load.

use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_rpc::error::codes;
use asobia_rpc::method::{NoParams, NoResult};
use asobia_rpc::methods::jobs::{JobRef, JobsCancel};
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams};
use asobia_rpc::methods::library::{
    GameAccount, GameDetails, GameGet, GameInstall, GameRemove, GameSetHidden, GameSetNoSaves,
    GameSummary, GameTrailer, GameTrailerParams, GameTrailerResult, InstallBlock, LIBRARY_PAGE_MAX,
    LibraryList, LibraryListParams, LibraryListResult, LogoPin, LogoPosition, PlayState,
    Protection, SetHiddenParams, SetNoSavesParams,
};
use asobia_rpc::methods::media::{
    TrailerCache, TrailerCacheClear, TrailerCacheCleared, TrailerCacheGet,
};
use asobia_rpc::methods::saves::{SavesList, SavesListResult, SnapshotKind, SnapshotSummary};
use asobia_rpc::methods::settings::{
    self as settings, SETTINGS, SettingsGet, SettingsGetParams, SettingsGetResult, SettingsSet,
    SettingsSetParams, SettingsSetResult,
};
use asobia_rpc::methods::{GameId, GameRef, SnapshotId};
use asobia_rpc::transport::MemoryTransport;
use asobia_rpc::{CallContext, EventBus, Limits, Router, RpcError, Server, ServerInfo, loopback};
use jiff::{SignedDuration, Timestamp};
use serde_json::{Map, Value};

use crate::fake_launch::FakeLaunches;
use crate::fake_stream::FakeStream;

#[cfg(test)]
pub use crate::fake_launch::INCOMPLETE_MISSING;

/// A game nobody knows the saves of (Play asks to launch without a copy).
#[cfg(test)]
pub const NO_SAVES_ID: &str = "local-0193a5e2-0001";
/// A game whose copy before the launch would miss files.
#[cfg(test)]
pub const INCOMPLETE_ID: &str = "steam-900005";

/// How the fake daemon behaves (`ASOBIA_FAKE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Slow,
    Fail,
    Hostile,
    Big(usize),
}

impl Mode {
    pub fn from_env() -> Self {
        match std::env::var("ASOBIA_FAKE").unwrap_or_default().as_str() {
            "slow" => Self::Slow,
            "fail" => Self::Fail,
            "hostile" => Self::Hostile,
            "big" => Self::Big(
                std::env::var("ASOBIA_FAKE_GAMES")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(30_000),
            ),
            _ => Self::Normal,
        }
    }
}

/// Starts the fake daemon (in the mode of `ASOBIA_FAKE`) on one end of a loopback and
/// returns the other end.
pub fn start() -> std::io::Result<MemoryTransport> {
    start_in(Mode::from_env()).map(|(transport, _events)| transport)
}

/// Starts the fake daemon in `mode`; also returns its event bus, so tests can emit events.
pub fn start_in(mode: Mode) -> std::io::Result<(MemoryTransport, EventBus)> {
    // Streams of their own for the About tab's first trailer (protocol 1.9), one per quality
    // (1.10), so playing it never moves the online trailer's download along.
    start_full(mode, FakeStream::from_env(), MovieStreams::from_env())
}

/// The About tab's first trailer in each quality: growing downloads of the same pieces, each
/// in a folder of its own, so a switch in the viewer plays the same trailer from where it
/// was (`fake_tabs::movie`).
#[derive(Default, Clone)]
pub struct MovieStreams {
    pub p480: Option<Arc<FakeStream>>,
    pub p720: Option<Arc<FakeStream>>,
    pub p1080: Option<Arc<FakeStream>>,
}

impl MovieStreams {
    fn from_env() -> MovieStreams {
        MovieStreams {
            p480: FakeStream::from_env(),
            p720: FakeStream::from_env(),
            p1080: FakeStream::from_env(),
        }
    }

    /// The stream of a quality ("480", "720", "1080").
    pub fn of(&self, quality: &str) -> Option<&Arc<FakeStream>> {
        match quality {
            "480" => self.p480.as_ref(),
            "1080" => self.p1080.as_ref(),
            _ => self.p720.as_ref(),
        }
    }
}

/// [`start_in`] with the growing online trailer given (`None`: the plain clip).
#[cfg(test)]
pub fn start_with(
    mode: Mode,
    stream: Option<Arc<FakeStream>>,
) -> std::io::Result<(MemoryTransport, EventBus)> {
    start_full(mode, stream, MovieStreams::default())
}

/// [`start_with`] with the About tab's first trailer's own stream too (`None`: the plain
/// clip).
fn start_full(
    mode: Mode,
    stream: Option<Arc<FakeStream>>,
    movie_streams: MovieStreams,
) -> std::io::Result<(MemoryTransport, EventBus)> {
    let (daemon_side, window_side) = loopback(Limits::default());
    let info = ServerInfo {
        name: "asobia-fake-daemon".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        features: vec![
            "saves".into(),
            "install".into(),
            "trailers".into(),
            "settings".into(),
            "trailer_cache".into(),
            "details".into(),
            "launch".into(),
            // Adding games (protocol 1.5): made-up answers, `fake_add.rs`.
            crate::add_game::FEATURE_ADD_GAMES.into(),
            // "Is it X?" (protocol 1.6): made-up guesses, `fake_add.rs`.
            crate::add_game::FEATURE_IDENTIFY.into(),
            // The card menu (protocol 1.6): hiding, removing, "no saves", below.
            "game_actions".into(),
            // The History and About tabs (protocol 1.7): made-up answers, `fake_tabs.rs`.
            crate::daemon_link::FEATURE_HISTORY.into(),
            crate::daemon_link::FEATURE_ABOUT.into(),
            // The game page's folder button (protocol 1.7): recorded, nothing opens.
            crate::daemon_link::FEATURE_OPEN_FOLDER.into(),
            // Screenshots and trailers' stills (protocol 1.8): pictures it draws, `fake_media.rs`.
            crate::daemon_link::FEATURE_MEDIA.into(),
            // The About tab's trailers by id (protocol 1.9): `fake_tabs.rs`.
            crate::daemon_link::FEATURE_MOVIES.into(),
            // The trailer quality (protocol 1.10): the setting, the param and the answer's
            // `quality`, `fake_tabs.rs`.
            crate::daemon_link::FEATURE_TRAILER_QUALITY.into(),
            // The switch where the trailer is (protocol 1.12): `from_ms`, `release` and
            // `start_ms`, `fake_stream.rs`.
            crate::daemon_link::FEATURE_TRAILER_SWITCH.into(),
            // Asobia's own downloads (protocol 1.16): the real queue with the fake engine,
            // `fake_install.rs`.
            crate::install_link::FEATURE_INSTALLS.into(),
            // Epic accounts (protocol 1.17): a made-up legendary and sign-in, `fake_epic.rs`.
            crate::epic_link::FEATURE_EPIC_ACCOUNTS.into(),
            // Its two ways to sign in (protocol 1.18): the window, or the browser and a pasted
            // code, `fake_epic.rs`.
            crate::epic_link::FEATURE_EPIC_SIGN_IN_WAYS.into(),
            // The Download dialog's questions (draft): made-up disks, `fake_install.rs`.
            asobia_rpc::methods::install_plan::FEATURE.into(),
        ],
    };
    let installs = crate::fake_install::FakeInstalls::new();
    let epic = crate::fake_epic::FakeEpic::new(mode);
    let server = Server::new(
        crate::fake_epic::methods(
            router(mode, stream, movie_streams, Arc::clone(&installs)),
            Arc::clone(&epic),
        ),
        info,
    );
    let events = server.events();
    installs.set_events(events.clone());
    epic.set_events(events.clone());
    let connection = server.connection(daemon_side);
    std::thread::Builder::new()
        .name("fake daemon".into())
        .spawn(move || connection.run())?;
    Ok((window_side, events))
}

/// The version of the fake library. A real daemon bumps it whenever games are added,
/// removed or changed; the fake library changes only when a game is added (`fake_add.rs`). Cursors carry it, so a listing
/// expires only when the library changes, not when any event flows.
const LIBRARY_VERSION: u64 = 1;

/// How often `game.install` was answered with success in this process (it opens nothing).
#[cfg(test)]
pub fn install_calls() -> usize {
    INSTALL_CALLS.load(Ordering::Acquire)
}

static INSTALL_CALLS: AtomicUsize = AtomicUsize::new(0);

/// Every game `game.install` was asked about, in order, whatever the answer (the smoke test
/// reads them: a game with no Download must never be asked about).
static INSTALL_ASKS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The games `game.install` was asked about in this process, in order.
pub fn install_asks() -> Vec<String> {
    INSTALL_ASKS.lock().map(|a| a.clone()).unwrap_or_default()
}

/// The made-up trailer cache: its size until it is cleared, and how many trailers.
pub const FAKE_CACHE_BYTES: u64 = 312 * 1024 * 1024 + 417 * 1024;
pub const FAKE_CACHE_TRAILERS: u32 = 7;
/// The real daemon's cap (`trailers::media::Caps`).
const FAKE_CACHE_LIMIT: u64 = 512 * 1024 * 1024;
static CACHE_BYTES: AtomicU64 = AtomicU64::new(FAKE_CACHE_BYTES);

/// The game actions of one fake daemon (protocol 1.6): the games hidden, removed, and
/// said to have no saves, by id. Each started fake daemon has its own (a fresh daemon,
/// fresh choices); the smoke test's daemon lives as long as the process.
#[derive(Default)]
struct Actions {
    hidden: std::collections::HashSet<String>,
    removed: std::collections::HashSet<String>,
    no_saves: std::collections::HashSet<String>,
    /// How many actions were taken (the library's version moves with them, so cursors
    /// expire).
    taken: u64,
}

fn locked(actions: &Mutex<Actions>) -> std::sync::MutexGuard<'_, Actions> {
    actions.lock().unwrap_or_else(|p| p.into_inner())
}

/// `games` with the actions applied: removed games are gone, hidden ones are marked,
/// and a game said to have no saves answers `protection: "off"` (as the real daemon
/// does), so its launch takes no copy.
fn with_actions(games: &[GameSummary], actions: &Mutex<Actions>) -> Vec<GameSummary> {
    let a = locked(actions);
    games
        .iter()
        .filter(|g| !a.removed.contains(&g.id.0))
        .map(|g| {
            let mut game = g.clone();
            game.hidden = a.hidden.contains(&game.id.0);
            if a.no_saves.contains(&game.id.0) {
                game.protection = Protection::Off;
            }
            game
        })
        .collect()
}

/// `game.set_hidden`: hides a game or brings it back.
fn set_hidden(
    library: &Arc<Vec<GameSummary>>,
    actions: &Mutex<Actions>,
    params: &SetHiddenParams,
) -> Result<NoResult, RpcError> {
    if !with_actions(&crate::fake_add::with_added(library), actions)
        .iter()
        .any(|g| g.id == params.game)
    {
        return Err(RpcError::new(codes::UNKNOWN_GAME));
    }
    let mut a = locked(actions);
    if params.hidden {
        a.hidden.insert(params.game.0.clone());
    } else {
        a.hidden.remove(&params.game.0);
    }
    a.taken += 1;
    Ok(NoResult {})
}

/// `game.remove`: removes a game added by hand (a store's game is the store's).
fn remove(
    library: &Arc<Vec<GameSummary>>,
    actions: &Mutex<Actions>,
    params: &GameRef,
) -> Result<NoResult, RpcError> {
    let game = find(
        &with_actions(&crate::fake_add::with_added(library), actions),
        &params.game,
    )?;
    if game.provider != "manual" {
        return Err(RpcError::new(codes::NOT_MANUAL));
    }
    let mut a = locked(actions);
    a.removed.insert(params.game.0.clone());
    a.taken += 1;
    Ok(NoResult {})
}

/// `game.set_no_saves`: the user's word that a game keeps no saves, or its taking back.
fn set_no_saves(
    library: &Arc<Vec<GameSummary>>,
    actions: &Mutex<Actions>,
    params: &SetNoSavesParams,
) -> Result<NoResult, RpcError> {
    if !with_actions(&crate::fake_add::with_added(library), actions)
        .iter()
        .any(|g| g.id == params.game)
    {
        return Err(RpcError::new(codes::UNKNOWN_GAME));
    }
    let mut a = locked(actions);
    if params.no_saves {
        a.no_saves.insert(params.game.0.clone());
    } else {
        a.no_saves.remove(&params.game.0);
    }
    a.taken += 1;
    Ok(NoResult {})
}

/// The settings stored in this process: shared by every fake daemon and connection.
/// The trailer quality the fake daemon's setting has now (`trailers.quality`).
pub(crate) fn trailer_quality_setting() -> String {
    let stored = stored_settings()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(settings::keys::TRAILERS_QUALITY)
        .cloned();
    settings::known(settings::keys::TRAILERS_QUALITY)
        .ok()
        .map(|spec| spec.read(stored.as_ref()))
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "720".into())
}

fn stored_settings() -> &'static Mutex<Map<String, Value>> {
    static STORED: std::sync::OnceLock<Mutex<Map<String, Value>>> = std::sync::OnceLock::new();
    STORED.get_or_init(|| Mutex::new(Map::new()))
}

/// The games' own network switch (`installs.download`, D11) as kept now: on unless a
/// `false` is stored (the fake engine's jobs fail at their start while it is off).
pub(crate) fn game_downloads_on() -> bool {
    stored_settings()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .get(settings::keys::INSTALLS_DOWNLOAD)
        != Some(&Value::Bool(false))
}

/// `settings.get` as the daemon answers it: the stored value, else the default.
fn settings_get(mode: Mode, params: &SettingsGetParams) -> Result<SettingsGetResult, RpcError> {
    if mode == Mode::Fail {
        return Err(RpcError::internal());
    }
    let stored = stored_settings()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    let keys: Vec<&str> = if params.keys.is_empty() {
        SETTINGS.iter().map(|s| s.key).collect()
    } else {
        params.keys.iter().map(String::as_str).collect()
    };
    let mut values = Map::new();
    for key in keys {
        let spec = settings::known(key)?;
        let value = match (mode, spec.key) {
            // Values of the wrong type, as a broken daemon might send: the window must read
            // them as the defaults.
            (Mode::Hostile, settings::keys::THEME) => Value::from(42),
            (Mode::Hostile, settings::keys::HIDDEN_ACCOUNTS) => Value::from("steam-1"),
            (Mode::Hostile, settings::keys::LANGUAGE) => Value::from("<b>ru</b>"),
            (Mode::Hostile, settings::keys::COLOR_SEED) => Value::from("#nope"),
            _ => spec.read(stored.get(spec.key)),
        };
        values.insert(spec.key.to_owned(), value);
    }
    Ok(SettingsGetResult { values })
}

fn settings_set(mode: Mode, params: &SettingsSetParams) -> Result<SettingsSetResult, RpcError> {
    if mode == Mode::Fail {
        return Err(RpcError::internal());
    }
    let value = settings::check(&params.key, &params.value)?;
    // A daemon that cannot keep one of them: the window must take the change back.
    if mode == Mode::Hostile && params.key == settings::keys::COLOR_SOURCE {
        return Err(RpcError::new(codes::SETTING_NOT_SAVED));
    }
    stored_settings()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .insert(params.key.clone(), value.clone());
    Ok(SettingsSetResult { value })
}

/// The game whose trailer only `game.trailer` gives (none in its listing).
pub const ONLINE_TRAILER_ID: &str = "steam-900005";

/// How long `game.trailer` answers `pending` for [`ONLINE_TRAILER_ID`] after it was first
/// asked, as a daemon does while it downloads.
const FAKE_DOWNLOAD: Duration = Duration::from_millis(1500);

/// Whether the fake download of the online trailer still runs (started at the first ask).
fn downloading() -> bool {
    static FIRST_ASKED: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    FIRST_ASKED.get_or_init(Instant::now).elapsed() < FAKE_DOWNLOAD
}

fn router(
    mode: Mode,
    stream: Option<Arc<FakeStream>>,
    movie_streams: MovieStreams,
    installs: Arc<crate::fake_install::FakeInstalls>,
) -> Router {
    let library = Arc::new(games(mode, Timestamp::now()));
    let (list_installs, get_installs, install_queue) = (
        Arc::clone(&installs),
        Arc::clone(&installs),
        Arc::clone(&installs),
    );
    // The card menu's answers of this daemon (protocol 1.6), one set per start.
    let actions = Arc::new(Mutex::new(Actions::default()));
    let failed_once = Arc::new(AtomicBool::new(false));
    let list = Arc::clone(&library);
    let get = Arc::clone(&library);
    let install = Arc::clone(&library);
    let trailer = Arc::clone(&library);
    let launchable = Arc::clone(&library);
    let (hider, remover, un_saver) = (
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
    );
    let (list_actions, get_actions, install_actions, trailer_actions, launch_actions) = (
        Arc::clone(&actions),
        Arc::clone(&actions),
        Arc::clone(&actions),
        Arc::clone(&actions),
        Arc::clone(&actions),
    );
    let (hide_actions, remove_actions, no_saves_actions) = (
        Arc::clone(&actions),
        Arc::clone(&actions),
        Arc::clone(&actions),
    );
    let saves = library;
    let plays = Arc::new(FakeLaunches::default());
    let (list_plays, get_plays, cancel_plays) =
        (Arc::clone(&plays), Arc::clone(&plays), Arc::clone(&plays));
    let saves_page = Arc::clone(&saves);
    let tabs_library = Arc::clone(&saves_page);
    let router = crate::fake_saves::methods(crate::fake_add::methods(Router::new()), saves_page);
    let router = install_methods(router, Arc::clone(&tabs_library), installs);
    crate::fake_tabs::methods(router, tabs_library, mode)
        .method::<GameLaunch, _>(move |params: GameLaunchParams, ctx| {
            let game = find(
                &with_actions(&crate::fake_add::with_added(&launchable), &launch_actions),
                &params.game,
            )?;
            plays.launch(&game, &params, ctx.events())
        })
        .method::<JobsCancel, _>(move |params: JobRef, _| {
            if cancel_plays.cancel(&params.job) {
                Ok(NoResult {})
            } else {
                Err(RpcError::new(codes::UNKNOWN_JOB))
            }
        })
        .method::<GameSetHidden, _>(move |params: SetHiddenParams, _| {
            set_hidden(&hider, &hide_actions, &params)
        })
        .method::<GameRemove, _>(move |params: GameRef, _| {
            remove(&remover, &remove_actions, &params)
        })
        .method::<GameSetNoSaves, _>(move |params: SetNoSavesParams, _| {
            set_no_saves(&un_saver, &no_saves_actions, &params)
        })
        .method::<SettingsGet, _>(move |params: SettingsGetParams, _| settings_get(mode, &params))
        .method::<SettingsSet, _>(move |params: SettingsSetParams, _| settings_set(mode, &params))
        .method::<TrailerCacheGet, _>(|_: NoParams, _| {
            let bytes = CACHE_BYTES.load(Ordering::Acquire);
            Ok(TrailerCache {
                bytes,
                trailers: if bytes == 0 { 0 } else { FAKE_CACHE_TRAILERS },
                limit_bytes: FAKE_CACHE_LIMIT,
            })
        })
        .method::<TrailerCacheClear, _>(|_: NoParams, _| {
            Ok(TrailerCacheCleared {
                freed_bytes: CACHE_BYTES.swap(0, Ordering::AcqRel),
                left_bytes: 0,
            })
        })
        .method::<LibraryList, _>(move |params: LibraryListParams, ctx| {
            if mode == Mode::Fail && !failed_once.swap(true, Ordering::AcqRel) {
                return Err(RpcError::internal());
            }
            if mode == Mode::Slow && params.cursor.is_none() {
                wait(Duration::from_secs(3), ctx)?;
            }
            // With the games added in this process (`fake_add.rs`) and the actions
            // taken: each of both is a new version. Hidden games leave a listing
            // that does not ask for them, as the real daemon does.
            let version = LIBRARY_VERSION
                + crate::fake_add::added_count()
                + locked(&list_actions).taken
                + list_installs.revision();
            let mut all = with_actions(&crate::fake_add::with_added(&list), &list_actions);
            list_installs.apply(&mut all);
            let all: Vec<GameSummary> = match params.include_hidden {
                Some(true) => all,
                _ => all.into_iter().filter(|g| !g.hidden).collect(),
            };
            let mut result = page(&all, &params, version, ctx.events().state_seq())?;
            for game in &mut result.games {
                list_plays.apply(game);
            }
            Ok(result)
        })
        .method::<GameGet, _>(move |params: GameRef, ctx| {
            let state_seq = ctx.events().state_seq();
            let mut games = with_actions(&crate::fake_add::with_added(&get), &get_actions);
            get_installs.apply(&mut games);
            let mut game = find(&games, &params.game)?;
            // The made-up snapshots follow the listing, not this process's sessions.
            let snapshots = snapshots(&game);
            get_plays.apply(&mut game);
            let (hero, logo) = pictures_for(mode, &game.id.0);
            let logo_position = logo.as_ref().and_then(|_| logo_position_for(&game.id.0));
            Ok(GameDetails {
                state: game.state,
                snapshot_count: u32::try_from(snapshots.len()).unwrap_or(u32::MAX),
                last_snapshot: snapshots.into_iter().next(),
                game,
                state_seq,
                hero,
                logo,
                logo_position,
            })
        })
        .method::<GameInstall, _>(move |params: GameRef, _| {
            if let Ok(mut asks) = INSTALL_ASKS.lock() {
                asks.push(params.game.0.clone());
            }
            let mut games = with_actions(&crate::fake_add::with_added(&install), &install_actions);
            install_queue.apply(&mut games);
            let game = find(&games, &params.game)?;
            // Not Steam: a job of Asobia's own queue (protocol 1.16).
            if game.provider != "steam" {
                return install_queue.install(&game);
            }
            if game.installed {
                return Err(RpcError::new(codes::NOT_INSTALLABLE));
            }
            INSTALL_CALLS.fetch_add(1, Ordering::AcqRel);
            Ok(Default::default())
        })
        .method::<GameTrailer, _>(move |params: GameTrailerParams, _| {
            let game = find(
                &with_actions(&crate::fake_add::with_added(&trailer), &trailer_actions),
                &params.game,
            )?;
            // One of the About tab's trailers (protocol 1.9).
            if let Some(movie) = params.movie.as_deref() {
                return crate::fake_tabs::movie(&game, mode, movie, &params, &movie_streams);
            }
            let own = std::env::var("ASOBIA_FAKE_ONLINE_TRAILER")
                .ok()
                .filter(|u| !u.is_empty());
            let trailer = match game.id.0.as_str() {
                // A download that grows: it plays before it is complete (fake_stream.rs).
                ONLINE_TRAILER_ID if own.is_none() && stream.is_some() => {
                    return Ok(stream.as_ref().map(|s| s.answer()).unwrap_or_default());
                }
                // Pending for a moment, as while a daemon downloads it.
                ONLINE_TRAILER_ID if downloading() => {
                    return Ok(GameTrailerResult {
                        pending: true,
                        ..GameTrailerResult::default()
                    });
                }
                // ASOBIA_FAKE_ONLINE_TRAILER: a local file of your own (a trailer a real
                // daemon downloaded, to see it play).
                ONLINE_TRAILER_ID => own.or_else(|| trailer_clip("pattern.mp4")),
                // Locations the window must not play, from a hostile daemon.
                HOSTILE_MARKUP_ID => {
                    Some("https://video.akamai.steamstatic.com/t/online.m3u8".into())
                }
                "local-hostile-long" => Some("file:////192.0.2.1/share/online.m3u8".into()),
                _ => None,
            };
            Ok(GameTrailerResult {
                trailer,
                pending: false,
                ..GameTrailerResult::default()
            })
        })
        .method::<SavesList, _>(move |params: GameRef, ctx| {
            let state_seq = ctx.events().state_seq();
            let game = find(&saves, &params.game)?;
            Ok(SavesListResult {
                snapshots: crate::fake_saves::copies_of(&game),
                state_seq,
            })
        })
}

/// The `installs` methods (protocol 1.16) over the fake queue (`fake_install.rs`).
fn install_methods(
    router: Router,
    library: Arc<Vec<GameSummary>>,
    installs: Arc<crate::fake_install::FakeInstalls>,
) -> Router {
    use asobia_rpc::methods::install_plan::{InstallsPlan, InstallsStart, PlanParams, StartParams};
    use asobia_rpc::methods::installs::{
        GameRepair, GameUninstall, GameUpdate, InstallsCancel, InstallsList, InstallsPause,
        InstallsResume, UninstallParams,
    };
    let shown = move |installs: &crate::fake_install::FakeInstalls, id: &GameId| {
        let mut games = crate::fake_add::with_added(&library);
        installs.apply(&mut games);
        find(&games, id)
    };
    let shown = Arc::new(shown);
    let (i1, i2, i3, i4, i5, i6, i7) = (
        Arc::clone(&installs),
        Arc::clone(&installs),
        Arc::clone(&installs),
        Arc::clone(&installs),
        Arc::clone(&installs),
        Arc::clone(&installs),
        installs,
    );
    let (s1, s2, s3, s4, s5) = (
        Arc::clone(&shown),
        Arc::clone(&shown),
        Arc::clone(&shown),
        Arc::clone(&shown),
        shown,
    );
    let (i8, i9) = (Arc::clone(&i1), Arc::clone(&i1));
    router
        .method::<InstallsPlan, _>(move |params: PlanParams, _| {
            let game = s4(&i8, &params.game)?;
            i8.plan(&game, &params)
        })
        .method::<InstallsStart, _>(move |params: StartParams, _| {
            let game = s5(&i9, &params.game)?;
            i9.start(&game, &params.plan)
        })
        .method::<GameUpdate, _>(move |params: GameRef, _| {
            let game = s1(&i1, &params.game)?;
            i1.update(&game, asobia_install::Verb::Update)
        })
        .method::<GameRepair, _>(move |params: GameRef, _| {
            let game = s2(&i2, &params.game)?;
            i2.update(&game, asobia_install::Verb::Repair)
        })
        .method::<GameUninstall, _>(move |params: UninstallParams, _| {
            let game = s3(&i3, &params.game)?;
            i3.uninstall(&game, &params)
        })
        .method::<InstallsList, _>(move |_: NoParams, ctx| Ok(i4.list(ctx.events())))
        .method::<InstallsPause, _>(move |params: JobRef, _| {
            i5.control("pause", &params.job).map(|()| NoResult {})
        })
        .method::<InstallsResume, _>(move |params: JobRef, _| {
            i6.control("resume", &params.job).map(|()| NoResult {})
        })
        .method::<InstallsCancel, _>(move |params: JobRef, _| {
            i7.control("cancel", &params.job).map(|()| NoResult {})
        })
}

/// The ordinary games, for tests of other modules.
#[cfg(test)]
pub(crate) fn fake_games() -> Vec<GameSummary> {
    games(Mode::Normal, Timestamp::now())
}

/// Sleeps, but stops early (with `rpc.cancelled`) when the caller cancels or hangs up.
fn wait(time: Duration, ctx: &CallContext) -> Result<(), RpcError> {
    let start = Instant::now();
    while start.elapsed() < time {
        if ctx.is_cancelled() {
            return Err(RpcError::cancelled());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// One page of the library. The cursor is `v<library version>:<offset>`. A cursor of
/// another version is expired (the library changed); anything else unreadable, an offset
/// past the end, or `limit: 0` is invalid params.
fn page(
    games: &[GameSummary],
    params: &LibraryListParams,
    version: u64,
    state_seq: u64,
) -> Result<LibraryListResult, RpcError> {
    let invalid = || RpcError::new(codes::INVALID_PARAMS);
    let offset = match &params.cursor {
        None => 0,
        Some(cursor) => {
            let (cursor_version, offset) = cursor
                .strip_prefix('v')
                .and_then(|rest| rest.split_once(':'))
                .and_then(|(v, o)| Some((v.parse::<u64>().ok()?, o.parse::<usize>().ok()?)))
                .ok_or_else(invalid)?;
            if cursor_version != version {
                return Err(RpcError::new(codes::CURSOR_EXPIRED));
            }
            if offset > games.len() {
                return Err(invalid());
            }
            offset
        }
    };
    let limit = match params.limit {
        Some(0) => return Err(invalid()),
        Some(limit) => limit.min(LIBRARY_PAGE_MAX),
        None => LIBRARY_PAGE_MAX,
    } as usize;
    let end = offset.saturating_add(limit).min(games.len());
    let slice = games.get(offset..end).unwrap_or(&[]);
    Ok(LibraryListResult {
        games: slice.to_vec(),
        state_seq,
        next_cursor: (end < games.len()).then(|| format!("v{version}:{end}")),
    })
}

fn find(games: &[GameSummary], id: &GameId) -> Result<GameSummary, RpcError> {
    games
        .iter()
        .find(|g| &g.id == id)
        .cloned()
        .ok_or_else(|| RpcError::new(codes::UNKNOWN_GAME))
}

/// One made-up game: (id, title, provider, installed, hours played, hours since last played,
/// source colour, protection).
type Row = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    u64,
    Option<i64>,
    Option<&'static str>,
    Protection,
);

const GAMES: &[Row] = &[
    (
        "steam-900001",
        "Lantern Tide",
        "steam",
        true,
        61,
        Some(3),
        Some("#2f7f8f"),
        Protection::Protected,
    ),
    (
        "steam-900002",
        "Paper Comet",
        "steam",
        true,
        12,
        Some(30),
        Some("#c2563a"),
        Protection::Stale,
    ),
    (
        "steam-900003",
        "Moss and Iron",
        "steam",
        false,
        140,
        Some(24 * 40),
        Some("#5d7a3a"),
        Protection::Protected,
    ),
    (
        "local-0193a5e2-0001",
        "Quiet Orbit",
        "manual",
        true,
        3,
        Some(24 * 2),
        None,
        Protection::UnknownPaths,
    ),
    (
        "steam-900004",
        "Hollow Bell Station",
        "steam",
        true,
        0,
        None,
        Some("#6b4fa0"),
        Protection::NoSaves,
    ),
    (
        "steam-900005",
        "Saltwind Harbor",
        "steam",
        true,
        27,
        Some(24 * 9),
        Some("#d19a2e"),
        Protection::Partial,
    ),
    (
        "local-0193a5e2-0002",
        "Clockwork Garden",
        "manual",
        true,
        8,
        Some(24 * 400),
        None,
        Protection::Protected,
    ),
    (
        "steam-900006",
        "The Ninth Lighthouse",
        "steam",
        false,
        0,
        None,
        Some("#3a5fc2"),
        Protection::Off,
    ),
    // A game of the Epic launcher (its key as the daemon makes it: the `AppName` made
    // readable and a hash of it).
    (
        "epic-willowpass-5c0f3a9d1e2b4c67",
        "Willow Pass",
        "epic",
        true,
        6,
        Some(24 * 5),
        Some("#b5483b"),
        Protection::Known,
    ),
    // A game the player owns on Epic and has not installed, which Asobia downloads itself
    // (protocol 1.16): the fake engine's game (`fake_install.rs`).
    (
        crate::fake_install::ZINNIA_ID,
        "Zinnia Falls",
        "epic",
        false,
        0,
        None,
        Some("#2f7f8f"),
        Protection::Known,
    ),
    // A game the player owns on Epic and has not installed (the new launcher's owned list):
    // no Download, the page says why (`install_block: later`, protocol 1.15), as a daemon
    // without an engine for it shows it.
    (
        EPIC_OWNED_ID,
        "Zephyr Vale",
        "epic",
        false,
        0,
        None,
        Some("#4a8f6d"),
        Protection::UnknownPaths,
    ),
];

/// The made-up Epic game that is owned and not installed (the smoke test looks for it).
pub const EPIC_OWNED_ID: &str = "epic-zephyrvale-0d4e2c1b9a8f7e65";

/// The games with a trailer and its clip in `ASOBIA_FAKE_TRAILERS`.
const TRAILERS: &[(&str, &str)] = &[
    ("steam-900001", "dusk.mp4"),
    ("steam-900002", "ember.mp4"),
    ("steam-900003", "pattern.mp4"),
    ("local-0193a5e2-0001", "dusk.mp4"),
];

/// The trailer of a made-up game: a path in the `ASOBIA_FAKE_TRAILERS` folder, if set.
fn trailer_for(id: &str) -> Option<String> {
    let (_, clip) = TRAILERS.iter().find(|(game, _)| *game == id)?;
    trailer_clip(clip)
}

/// A clip in the `ASOBIA_FAKE_TRAILERS` folder, if set.
pub(crate) fn trailer_clip(clip: &str) -> Option<String> {
    let folder = std::env::var_os("ASOBIA_FAKE_TRAILERS").filter(|f| !f.is_empty())?;
    Some(
        std::path::Path::new(&folder)
            .join(clip)
            .to_string_lossy()
            .into_owned(),
    )
}

/// The keys of the two made-up accounts, shaped like the daemon's (`steam-` and 10 hex digits).
pub const KITSUNE: &str = "steam-4b1d7c0a9e";
pub const MORI: &str = "steam-c3f08e2d51";

/// The made-up accounts of a game: Steam games played for a while list "Kitsune" with the
/// time, and the long-played ones "Mori" too (with a tenth of it); a game nobody played lists
/// none.
fn accounts_for(game: &GameSummary) -> Vec<GameAccount> {
    if game.provider != "steam" || (game.playtime_s == 0 && game.last_played.is_none()) {
        return Vec::new();
    }
    let account = |key: &str, name: &str, playtime_s: u64| GameAccount {
        key: key.into(),
        name: Some(name.into()),
        played: true,
        playtime_s,
        last_played: game.last_played,
        avatar: avatar_for(key),
    };
    let mut accounts = Vec::new();
    // A game that is not installed was played on the second account only.
    if game.installed {
        accounts.push(account(KITSUNE, "Kitsune", game.playtime_s));
    }
    if !game.installed || game.playtime_s >= 20 * 3600 {
        accounts.push(account(MORI, "Mori", game.playtime_s / 10));
    }
    accounts
}

/// The games with a cover and its picture in `ASOBIA_FAKE_COVERS` (both send no colour).
const COVERS: &[(&str, &str)] = &[
    ("local-0193a5e2-0001", "orbit.jpg"),
    ("local-0193a5e2-0002", "garden.png"),
    // Epic's tall picture (3:4, as the daemon's store media gives it); this game has a colour
    // of its own, so the cover is only shown.
    ("epic-willowpass-5c0f3a9d1e2b4c67", "epic-tall.png"),
    // Steam's made-up portrait: the wide picture below over a plain ground. The window draws
    // this game a card around the wide one instead.
    ("steam-900005", "harbor-made-up.png"),
];

/// The games with a wide picture (1.13) in `ASOBIA_FAKE_COVERS`.
const HEADERS: &[(&str, &str)] = &[("steam-900005", "harbor-wide.png")];

/// The cover of a made-up game: a path in the `ASOBIA_FAKE_COVERS` folder, if set.
fn cover_for(id: &str) -> Option<String> {
    picture_for(COVERS, id)
}

fn picture_for(pictures: &[(&str, &str)], id: &str) -> Option<String> {
    let folder = std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty())?;
    let (_, picture) = pictures.iter().find(|(game, _)| *game == id)?;
    Some(
        std::path::Path::new(&folder)
            .join(picture)
            .to_string_lossy()
            .into_owned(),
    )
}

/// The avatar of a made-up account: Kitsune wears the green cover (a path in the
/// `ASOBIA_FAKE_COVERS` folder, if set), the other has none, so the window shows both kinds.
fn avatar_for(key: &str) -> Option<String> {
    let folder = std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty())?;
    (key == KITSUNE).then(|| {
        std::path::Path::new(&folder)
            .join("garden.png")
            .to_string_lossy()
            .into_owned()
    })
}

/// The game page's pictures in `ASOBIA_FAKE_COVERS`: (game, hero, logo).
const PICTURES: &[(&str, Option<&str>, Option<&str>)] = &[
    (
        "steam-900001",
        Some("lantern-hero.jpg"),
        Some("lantern-logo.png"),
    ),
    (
        "steam-900002",
        Some("comet-hero.jpg"),
        Some("comet-logo.png"),
    ),
    ("steam-900003", Some("moss-hero.jpg"), None),
    ("steam-900005", None, Some("saltwind-logo.png")),
    // Epic's wide picture (16:9) as the hero (its catalog cache), the logo the daemon takes
    // from the Epic store page.
    (
        "epic-willowpass-5c0f3a9d1e2b4c67",
        Some("epic-wide.jpg"),
        Some("willow-logo.png"),
    ),
];

/// The hero and the logo of a made-up game (`game.get`): paths in the `ASOBIA_FAKE_COVERS`
/// folder, if set. The hostile mode's markup game gets locations the window must refuse.
fn pictures_for(mode: Mode, id: &str) -> (Option<String>, Option<String>) {
    if mode == Mode::Hostile && id == HOSTILE_MARKUP_ID {
        return (
            Some("https://cdn.example/library_hero.jpg".into()),
            Some(r"\\192.0.2.1\share\logo.png".into()),
        );
    }
    let Some(folder) = std::env::var_os("ASOBIA_FAKE_COVERS").filter(|f| !f.is_empty()) else {
        return (None, None);
    };
    let Some((_, hero, logo)) = PICTURES.iter().find(|(game, _, _)| *game == id) else {
        return (None, None);
    };
    let path = |name: &&str| {
        std::path::Path::new(&folder)
            .join(name)
            .to_string_lossy()
            .into_owned()
    };
    (hero.as_ref().map(path), logo.as_ref().map(path))
}

/// Where the store sets the logo of the games that have one (protocol 1.14): Paper Comet's at
/// the centre in a box of 40 % x 60 % of the art, Saltwind Harbor's at the bottom centre
/// without a box; Lantern Tide and Willow Pass name none. The window does not use them (its
/// logo always stands above Play): the smoke test checks that both stay there.
fn logo_position_for(id: &str) -> Option<LogoPosition> {
    match id {
        "steam-900002" => Some(LogoPosition {
            pin: LogoPin::CenterCenter,
            width_pct: Some(40),
            height_pct: Some(60),
        }),
        "steam-900005" => Some(LogoPosition {
            pin: LogoPin::BottomCenter,
            width_pct: None,
            height_pct: None,
        }),
        _ => None,
    }
}

/// Ids of the hostile mode's extra games (the smoke test looks for them).
pub const HOSTILE_MARKUP_ID: &str = "local-hostile-markup";

fn games(mode: Mode, now: Timestamp) -> Vec<GameSummary> {
    let mut games: Vec<GameSummary> = GAMES
        .iter()
        .map(
            |&(id, title, provider, installed, hours, since, seed, protection)| GameSummary {
                id: GameId(id.into()),
                title: title.into(),
                sort_title: sort_title(title),
                provider: provider.into(),
                provider_name: match provider {
                    "steam" => Some("Steam".into()),
                    "epic" => Some("Epic Games".into()),
                    _ => None,
                },
                installed,
                playtime_s: hours * 3600,
                last_played: since
                    .and_then(|h| now.checked_sub(SignedDuration::from_hours(h)).ok()),
                cover: cover_for(id),
                seed_color: seed.map(str::to_string),
                protection,
                trailer: trailer_for(id),
                accounts: Vec::new(),
                icon: None,
                header: picture_for(HEADERS, id),
                state: PlayState::Idle,
                hidden: false,
                install_block: None,
                installed_by: None,
            },
        )
        .collect();
    for game in &mut games {
        game.accounts = accounts_for(game);
        if game.id.0 == EPIC_OWNED_ID {
            game.install_block = Some(InstallBlock::Later);
        }
    }
    match mode {
        Mode::Hostile => games.extend(hostile(&games)),
        Mode::Big(n) => games = big(&games, n),
        Mode::Normal | Mode::Slow | Mode::Fail => {}
    }
    games
}

/// Games no real daemon should send, and the window must survive anyway.
fn hostile(base: &[GameSummary]) -> Vec<GameSummary> {
    let template = base.first().cloned();
    let Some(template) = template else {
        return Vec::new();
    };
    let make = |id: &str, title: String| GameSummary {
        id: GameId(id.into()),
        sort_title: title.to_lowercase(),
        title,
        ..template.clone()
    };
    let mut markup = make(
        HOSTILE_MARKUP_ID,
        // A title that would fetch a URL and turn bold if it were read as rich text.
        "<img src='http://127.0.0.1:9/beacon.png'>Evil <b>Bold</b>".into(),
    );
    markup.sort_title = "aaa markup".into();
    markup.seed_color = Some("#+12345".into());
    // Trailers the window must not play: plain http, a script, its own resources.
    markup.trailer = Some("http://127.0.0.1:9/beacon.mp4".into());
    // An icon on a server, which the window must not load.
    markup.icon = Some(r"\\192.0.2.1\share\icon.png".into());
    let mut long = make("local-hostile-long", "W".repeat(5000));
    long.sort_title = "aab long".into();
    long.trailer = Some("javascript:alert(1)".into());
    let mut control = make(
        "local-hostile-control",
        "Line\nbreak\u{0}and\u{7}bell".into(),
    );
    control.sort_title = "aac control".into();
    control.trailer = Some("qrc:/qt/qml/Asobia/Kit/qml/VideoLayer.qml".into());
    let mut duplicate = base[1 % base.len()].clone();
    duplicate.title = "Duplicate id".into();
    // Account names no real daemon sends: markup, a bidi override, line breaks, a huge one,
    // and keys the window must drop (empty, with a line break, the same twice).
    let hostile_account = |key: &str, name: String| GameAccount {
        key: key.into(),
        name: Some(name),
        played: true,
        playtime_s: 3600,
        last_played: None,
        avatar: None,
    };
    markup.accounts = vec![
        hostile_account(
            "steam-1",
            "<b>Bold</b> <img src='http://127.0.0.1:9/a.png'>".into(),
        ),
        hostile_account("steam-3", "Evil\u{202E}gnp.exe\nsecond line".into()),
        hostile_account("steam-4", "N".repeat(5000)),
        hostile_account("", "no key".into()),
        hostile_account("steam\n5", "line break in the key".into()),
        hostile_account("steam-3", "the same key again".into()),
    ];
    let mut future = make("plugin-x-1", "Ёлка Café".into());
    future.provider = "plugin.example".into();
    future.provider_name = Some("<i>Example</i> store".into());
    future.playtime_s = u64::MAX;
    vec![markup, long, control, duplicate, future]
}

/// `n` games made from the ordinary ones, with distinct ids and titles, and played games with
/// a playtime and a last time played of their own (up to an hour off the original's), so a
/// sort by either scatters the games as in a real library instead of keeping the copies of
/// one game together. Every other copy has no cover: the first screen (copies of one game)
/// then shows pictures and drawn cards side by side.
fn big(base: &[GameSummary], n: usize) -> Vec<GameSummary> {
    (0..n)
        .map(|i| {
            let mut game = base[i % base.len()].clone();
            game.id = GameId(format!("local-big-{i}"));
            game.title = format!("{} {i}", game.title);
            game.sort_title = sort_title(&game.title);
            if (i / base.len()) % 2 == 1 {
                game.cover = None;
            }
            let offset = (i as u64).wrapping_mul(7919) % 3600;
            if game.playtime_s > 0 {
                game.playtime_s += offset;
            }
            game.last_played = game.last_played.map(|t| {
                t.checked_sub(SignedDuration::from_secs(offset as i64))
                    .unwrap_or(t)
            });
            game
        })
        .collect()
}

/// Lower case without a leading "the", as the daemon will do it.
fn sort_title(title: &str) -> String {
    let lower = title.to_lowercase();
    lower
        .strip_prefix("the ")
        .map(str::to_string)
        .unwrap_or(lower)
}

/// Two snapshots for every played game, none for the others.
pub fn snapshots(game: &GameSummary) -> Vec<SnapshotSummary> {
    let Some(last) = game.last_played else {
        return Vec::new();
    };
    [(SnapshotKind::PostExit, 0), (SnapshotKind::PreLaunch, 2)]
        .into_iter()
        .enumerate()
        .map(|(i, (kind, hours_before))| SnapshotSummary {
            id: SnapshotId(format!("{}-snap-{i}", game.id.0)),
            kind,
            created_at: last
                .checked_sub(SignedDuration::from_hours(hours_before))
                .unwrap_or(last),
            label: None,
            pinned: false,
            complete: true,
            files: 3,
            bytes: 184_320,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::methods::library::GameGet;
    use asobia_rpc::{CallError, Client};

    fn client(mode: Mode) -> Client {
        client_and_bus(mode).0
    }

    fn client_and_bus(mode: Mode) -> (Client, EventBus) {
        let (transport, bus) = start_in(mode).unwrap();
        let (client, _events) = Client::new(transport).unwrap();
        client.hello("test", "0").unwrap();
        (client, bus)
    }

    #[test]
    fn lists_made_up_games_over_the_real_protocol() {
        let list = client(Mode::Normal)
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        assert_eq!(list.games.len(), GAMES.len());
        assert_eq!(list.next_cursor, None);
        assert!(list.games.iter().any(|g| g.provider == "manual"));
        assert_eq!(sort_title("The Ninth Lighthouse"), "ninth lighthouse");
    }

    #[test]
    fn pages_follow_the_cursor_and_respect_the_cap() {
        let client = client(Mode::Big(4500));
        let first = client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        assert_eq!(first.games.len(), LIBRARY_PAGE_MAX as usize);
        let huge = client
            .call::<LibraryList>(&LibraryListParams {
                cursor: first.next_cursor.clone(),
                limit: Some(u32::MAX),
                include_hidden: None,
            })
            .unwrap();
        assert_eq!(huge.games.len(), LIBRARY_PAGE_MAX as usize);
        let last = client
            .call::<LibraryList>(&LibraryListParams {
                cursor: huge.next_cursor,
                limit: None,
                include_hidden: None,
            })
            .unwrap();
        assert_eq!(last.games.len(), 500);
        assert_eq!(last.next_cursor, None);
    }

    #[test]
    fn a_cursor_of_another_library_version_is_expired_and_garbage_is_invalid() {
        let games = games(Mode::Big(10), Timestamp::now());
        let params = |cursor: &str| LibraryListParams {
            cursor: Some(cursor.into()),
            limit: None,
            include_hidden: None,
        };
        let kind = |cursor: &str| page(&games, &params(cursor), 2, 0).unwrap_err().kind;
        assert_eq!(kind("v1:5"), "library.cursor_expired");
        for forged in ["x", "2:5", "v2", "v2:-1", "v2:99", "v:1", ""] {
            assert_eq!(kind(forged), "rpc.invalid_params", "{forged:?}");
        }
        assert_eq!(page(&games, &params("v2:5"), 2, 0).unwrap().games.len(), 5);
        let zero = LibraryListParams {
            cursor: None,
            limit: Some(0),
            include_hidden: None,
        };
        assert_eq!(
            page(&games, &zero, 2, 0).unwrap_err().kind,
            "rpc.invalid_params"
        );
    }

    #[test]
    fn events_during_paging_do_not_expire_the_listing() {
        use asobia_rpc::methods::events::{JobProgress, JobProgressEvent, JobState};
        use asobia_rpc::methods::jobs::JobId;
        let (client, bus) = client_and_bus(Mode::Big(4500));
        let mut params = LibraryListParams::default();
        let mut seen = 0;
        let mut seqs = Vec::new();
        loop {
            let page = client.call::<LibraryList>(&params).unwrap();
            seen += page.games.len();
            seqs.push(page.state_seq);
            // A job reports progress between the pages.
            bus.emit::<JobProgressEvent>(JobProgress {
                job: JobId("job-1".into()),
                operation: "saves.snapshot".into(),
                game: None,
                state: JobState::Running,
                done: seen as u64,
                total: None,
                result: None,
                error: None,
            })
            .unwrap();
            match page.next_cursor {
                Some(cursor) => params.cursor = Some(cursor),
                None => break,
            }
        }
        assert_eq!(seen, 4500);
        assert_eq!(seqs, [0, 1, 2], "each page carries the seq it was taken at");
    }

    #[test]
    fn fail_mode_fails_once() {
        let client = client(Mode::Fail);
        let err = client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "rpc.internal"));
        client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
    }

    #[test]
    fn game_get_and_unknown_games() {
        let client = client(Mode::Normal);
        let details = client
            .call::<GameGet>(&GameRef {
                game: GameId("steam-900001".into()),
            })
            .unwrap();
        assert_eq!(details.snapshot_count, 2);
        // Pictures only with ASOBIA_FAKE_COVERS (unset in unit tests).
        assert_eq!(pictures_for(Mode::Normal, "steam-900004"), (None, None));
        let (hero, logo) = pictures_for(Mode::Hostile, HOSTILE_MARKUP_ID);
        assert!(
            crate::library_rows::cover_url(&hero.unwrap_or_default()).is_none()
                && crate::library_rows::cover_url(&logo.unwrap_or_default()).is_none(),
            "the hostile pictures are refused by the window"
        );
        let err = client
            .call::<GameGet>(&GameRef {
                game: GameId("steam-1".into()),
            })
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "library.unknown_game"));
    }

    fn game(id: &str) -> GameRef {
        GameRef {
            game: GameId(id.into()),
        }
    }

    fn trailer_of(id: &str) -> GameTrailerParams {
        GameTrailerParams {
            game: GameId(id.into()),
            playing: false,
            movie: None,
            lang: None,
            quality: None,
            from_ms: None,
            release: false,
        }
    }

    #[test]
    fn played_steam_games_list_their_accounts() {
        let list = client(Mode::Normal)
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        let by_id = |id: &str| list.games.iter().find(|g| g.id.0 == id).unwrap();
        let keys = |id: &str| -> Vec<String> {
            by_id(id).accounts.iter().map(|a| a.key.clone()).collect()
        };
        assert_eq!(keys("steam-900001"), [KITSUNE, MORI]);
        assert_eq!(keys("steam-900002"), [KITSUNE]);
        assert_eq!(keys("steam-900003"), [MORI], "not installed: one account");
        assert!(keys("steam-900004").is_empty(), "never played");
        assert!(keys("local-0193a5e2-0001").is_empty(), "not a store game");
    }

    #[test]
    fn settings_are_checked_and_kept_for_the_process() {
        let first = client(Mode::Normal);
        let set = |key: &str, value: Value| {
            first.call::<SettingsSet>(&SettingsSetParams {
                key: key.into(),
                value,
            })
        };
        set("ui.color_source", Value::from("custom")).unwrap();
        let err = set("ui.color_source", Value::from("plaid")).unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "settings.invalid_value"));
        // The colour source's own old name is no longer one to store.
        let err = set("ui.color_source", Value::from("brand")).unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "settings.invalid_value"));
        let err = set("ui.color_seed", Value::from("#12345")).unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "settings.invalid_value"));
        set("ui.color_seed", Value::from("#7A2FA0")).unwrap();
        let err = set("ui.nope", Value::from(true)).unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "settings.unknown_key"));
        // Another connection (a reload) sees it.
        let values = client(Mode::Normal)
            .call::<SettingsGet>(&SettingsGetParams::default())
            .unwrap()
            .values;
        assert_eq!(values.len(), SETTINGS.len());
        assert_eq!(values["ui.color_source"], Value::from("custom"));
        assert_eq!(values["ui.color_seed"], Value::from("#7a2fa0"));
        set("ui.color_source", Value::from("cover")).unwrap();
        set("ui.color_seed", Value::from("#1e50a2")).unwrap();
        let hostile = client(Mode::Hostile)
            .call::<SettingsGet>(&SettingsGetParams::default())
            .unwrap()
            .values;
        assert_eq!(hostile["ui.theme"], Value::from(42));
        assert_eq!(hostile[settings::keys::COLOR_SEED], Value::from("#nope"));
        let err = client(Mode::Fail)
            .call::<SettingsGet>(&SettingsGetParams::default())
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "rpc.internal"));
    }

    #[test]
    fn install_answers_like_the_daemon_and_opens_nothing() {
        let client = client(Mode::Normal);
        let before = install_calls();
        client.call::<GameInstall>(&game("steam-900003")).unwrap();
        assert!(install_calls() > before);
        for (id, kind) in [
            ("steam-900001", "library.not_installable"),
            ("local-0193a5e2-0001", "library.not_installable"),
            ("steam-1", "library.unknown_game"),
        ] {
            let err = client.call::<GameInstall>(&game(id)).unwrap_err();
            assert!(matches!(err, CallError::Rpc(e) if e.kind == kind), "{id}");
        }
    }

    #[test]
    fn the_game_actions_answer_like_the_daemon() {
        use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, PreSnapshotPolicy};
        use asobia_rpc::methods::library::{
            GameRemove, GameSetHidden, GameSetNoSaves, SetHiddenParams, SetNoSavesParams,
        };
        let client = client(Mode::Normal);
        let ids = |include_hidden: bool| -> Vec<String> {
            client
                .call::<LibraryList>(&LibraryListParams {
                    include_hidden: Some(include_hidden),
                    ..LibraryListParams::default()
                })
                .unwrap()
                .games
                .into_iter()
                .map(|g| g.id.0)
                .collect()
        };
        let hide = |id: &str, hidden: bool| {
            client.call::<GameSetHidden>(&SetHiddenParams {
                game: GameId(id.into()),
                hidden,
            })
        };
        let un_save = |id: &str, no_saves: bool| {
            client.call::<GameSetNoSaves>(&SetNoSavesParams {
                game: GameId(id.into()),
                no_saves,
            })
        };
        // Asks for hidden games too: the one looked at may be hidden.
        let listed = |id: &str| {
            client
                .call::<LibraryList>(&LibraryListParams {
                    include_hidden: Some(true),
                    ..LibraryListParams::default()
                })
                .unwrap()
                .games
                .into_iter()
                .find(|g| g.id.0 == id)
                .unwrap()
        };
        let orbit = "local-0193a5e2-0001";
        let before = ids(false);
        // Hidden games are out of a listing that does not ask, marked in one that does.
        hide(orbit, true).unwrap();
        assert!(!ids(false).contains(&orbit.to_owned()));
        assert!(ids(true).contains(&orbit.to_owned()));
        assert!(listed(orbit).hidden);
        hide(orbit, false).unwrap();
        assert_eq!(ids(false), before, "brought back, the listing is as it was");
        assert!(!listed(orbit).hidden);
        // The choice turns the protection off, and a launch takes no copy and asks
        // nothing (the demand would have been refused before it).
        assert_eq!(listed(orbit).protection, Protection::UnknownPaths);
        let err = client
            .call::<GameLaunch>(&GameLaunchParams {
                game: GameId(orbit.into()),
                pre_snapshot: PreSnapshotPolicy::Required,
            })
            .unwrap_err();
        assert!(
            matches!(err, CallError::Rpc(e) if e.kind == "launch.unknown_save_paths"),
            "before the choice the demand is refused"
        );
        un_save(orbit, true).unwrap();
        assert_eq!(listed(orbit).protection, Protection::Off);
        client
            .call::<GameLaunch>(&GameLaunchParams {
                game: GameId(orbit.into()),
                pre_snapshot: PreSnapshotPolicy::Required,
            })
            .unwrap();
        un_save(orbit, false).unwrap();
        assert_ne!(listed(orbit).protection, Protection::Off);
        // Removal: only a game added by hand, and a removed game is gone for good.
        let err = client
            .call::<GameRemove>(&game("steam-900001"))
            .unwrap_err();
        assert!(
            matches!(err, CallError::Rpc(e) if e.kind == "library.not_manual"),
            "a store's game is the store's"
        );
        client
            .call::<GameRemove>(&game("local-0193a5e2-0002"))
            .unwrap();
        assert!(!ids(true).contains(&"local-0193a5e2-0002".to_owned()));
        for call in [
            hide("local-0193a5e2-0002", true),
            un_save("local-0193a5e2-0002", true),
            client.call::<GameRemove>(&game("local-0193a5e2-0002")),
        ] {
            let err = call.unwrap_err();
            assert!(
                matches!(err, CallError::Rpc(e) if e.kind == "library.unknown_game"),
                "a removed game is unknown"
            );
        }
        let err = hide("steam-nope", true).unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "library.unknown_game"));
    }

    #[test]
    fn trailers_online_for_one_game_only() {
        let client = client(Mode::Normal);
        let none = client
            .call::<GameTrailer>(&trailer_of("steam-900004"))
            .unwrap();
        assert_eq!(none.trailer, None);
        let err = client
            .call::<GameTrailer>(&trailer_of("steam-1"))
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "library.unknown_game"));
    }

    #[test]
    fn the_online_trailer_is_pending_first_and_the_link_follows_it() {
        use crate::daemon_link::{TRAILER_WAIT, TrailerState, follow_trailer};
        // The plain clip (no growing stream): pending for a moment, then the clip.
        let (transport, _bus) = start_with(Mode::Normal, None).unwrap();
        let link = crate::daemon_link::connect_over(transport).unwrap();
        let mut seen = Vec::new();
        let last = follow_trailer(
            &link,
            ONLINE_TRAILER_ID,
            TRAILER_WAIT,
            &|| false,
            &mut |s| seen.push(s.clone()),
        )
        .unwrap();
        assert!(last.is_final(), "{last:?}");
        // The first ask of this process started the fake download (it may have run already).
        assert!(
            matches!(seen.first(), Some(TrailerState::Pending(_))) || seen.len() == 1,
            "{seen:?}"
        );
        let raw = client(Mode::Normal)
            .call::<GameTrailer>(&trailer_of(ONLINE_TRAILER_ID))
            .unwrap();
        assert!(raw.trailer.is_none() || !raw.pending);
    }
}
