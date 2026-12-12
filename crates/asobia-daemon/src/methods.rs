//! The protocol methods this daemon answers, so far what the window asks:
//! `library.list`, (protocol 1.1) `game.install` and `game.trailer`,
//! (protocol 1.2) `settings.get`, `settings.set`, `trailers.cache.get` and
//! `trailers.cache.clear`, (protocol 1.3) `game.get`, (protocol 1.4)
//! `game.launch` and `jobs.cancel` (`launch/`), (protocol 1.5)
//! `library.inspect` and `library.add` (`manual.rs`), and (protocol 1.6)
//! `game.set_hidden`, `game.remove` and `game.set_no_saves` (`library.rs`,
//! `manual.rs`; the handshake is the server's own), and (protocol 1.7)
//! `game.sessions` and `game.about`. Every other method is
//! `rpc.method_not_found`; the hello names the optional features
//! [`FEATURES`], so the window offers only what is there.

use std::sync::Arc;
use std::time::Duration;

use asobia_platform::opener::Opener;
use asobia_rpc::error::codes;
use asobia_rpc::method::{NoParams, NoResult};
use asobia_rpc::methods::GameRef;
use asobia_rpc::methods::add::{
    AddParams, InspectParams, LibraryAdd, LibraryIdentify, LibraryInspect,
};
use asobia_rpc::methods::installs::{
    GameRepair, GameUninstall, GameUpdate, InstallsCancel, InstallsList, InstallsPause,
    InstallsResume, UninstallParams,
};
use asobia_rpc::methods::jobs::{JobRef, JobsCancel};
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams};
use asobia_rpc::methods::library::{
    GameDetails, GameGet, GameInstall, GameOpenFolder, GameRemove, GameSetHidden, GameSetNoSaves,
    GameTrailer, GameTrailerParams, GameTrailerResult, LIBRARY_PAGE_MAX, LibraryList,
    LibraryListParams, LibraryListResult, SetHiddenParams, SetNoSavesParams,
};
use asobia_rpc::methods::media::{
    TrailerCache, TrailerCacheClear, TrailerCacheCleared, TrailerCacheGet,
};
use asobia_rpc::methods::saves::{
    PinParams, RestoreParams, RestoreTarget, SavesList, SavesLocations, SavesOverview, SavesPin,
    SavesRestore, SavesRestorePlan, SavesSnapshot, SavesUndo, SnapshotParams,
};
use asobia_rpc::methods::settings::{
    SettingsGet, SettingsGetParams, SettingsGetResult, SettingsSet, SettingsSetParams,
    SettingsSetResult, keys,
};
use asobia_rpc::methods::tabs::{
    GameAbout, GameAboutParams, GameAboutResult, GameMedia, GameMediaParams, GameMediaResult,
    GameSessions, GameSessionsParams, GameSessionsResult,
};
use asobia_rpc::{CallContext, Router, RpcError};

use crate::install::Installs;
use crate::launch::Launcher;
use crate::library::{Library, StorePage, View};
use crate::log::Log;
use crate::manual::ManualGames;
use crate::settings::Settings;
use crate::trailers::{MovieAsk, TrailerAnswer, Trailers};

/// How long a listing waits for the first scan of a fresh start. A real
/// library scans in about a second; past this the listing answers what
/// the store had from the last run.
pub const FIRST_SCAN_WAIT: Duration = Duration::from_secs(15);

/// The hello's features: `game.install` and `game.trailer` (1.1),
/// `settings.*` and `trailers.cache.*` (1.2), `game.get` with the page's
/// pictures (1.3), `game.launch` with `jobs.cancel` (1.4), `library.inspect`
/// and `library.add` (1.5) are answered.
pub const FEATURES: &[&str] = &[
    "install",
    "trailers",
    "settings",
    "trailer_cache",
    "details",
    "launch",
    // 1.5: `library.inspect` and `library.add` (manual.rs).
    "add_games",
    // 1.6: `saves.overview`, `saves.list`, `saves.locations`, `saves.pin`,
    // `saves.restore.plan`, `saves.restore`, `saves.undo`, `saves.snapshot`
    // (launch/copies.rs).
    "saves",
    // 1.6: `library.identify` (identify.rs, a prototype).
    "identify",
    // 1.6: `game.set_hidden`, `game.remove` and `game.set_no_saves`, and
    // `library.list`'s `include_hidden` (library.rs, manual.rs).
    "game_actions",
    // 1.7: `game.sessions` (library.rs).
    "history",
    // 1.7: `game.about` (trailers/store/about.rs).
    "about",
    // 1.7: `game.open_folder` (folder.rs).
    "open_folder",
    // 1.8: `game.media` and the media lists of `game.about`
    // (trailers/pictures.rs, trailers/store/media_list.rs).
    "media",
    // 1.9: `game.trailer`'s `movie` (a store movie by id, trailers/mod.rs) and
    // `game.media`'s `retry` (trailers/pictures.rs).
    "movies",
    // 1.10: `game.trailer`'s `quality` and `quality` in its answer, the `trailers.quality`
    // setting (trailers/hls.rs, trailers/mod.rs, settings.rs).
    "trailer_quality",
    // 1.11: the `library.changed` event (live.rs).
    "live_library",
    // 1.12: `game.trailer`'s `from_ms` and `release`, and `start_ms` in its answer (a quality
    // switch in the media viewer where the trailer is; trailers/media/views.rs).
    "trailer_switch",
    // 1.16: Asobia's own downloads: `game.install` answers a job, `game.update`,
    // `game.repair`, `game.uninstall`, `installs.*`, `install.changed`,
    // `GameSummary.installed_by` (install/).
    "installs",
    // 1.17: Epic's accounts through legendary: `epic.accounts`, `epic.sign_in`,
    // `epic.sign_in_cancel`, `epic.sign_out`, `epic.changed`; `install_block: sign_in`;
    // the jobs' `install.signed_out`, `install.not_owned`, `install.network_off` (epic/).
    "epic_accounts",
    // 1.18: two ways to the sign-in code: `epic.sign_in`'s `way`, `waiting_code` with
    // `browser_url`, `epic.sign_in_code`; Asobia's own sign-in window (epic/window.rs).
    "epic_sign_in_ways",
];

/// What the methods reach outside the library: the system's handler of
/// store links and the trailer lookup (with its network client).
#[derive(Clone)]
pub struct Services {
    pub opener: Arc<dyn Opener>,
    pub trailers: Arc<Trailers>,
    pub settings: Arc<Settings>,
    pub launcher: Arc<Launcher>,
    pub log: Arc<Log>,
    /// The games added by hand: `library.inspect`, `library.add`.
    pub manual: Arc<ManualGames>,
    /// `library.identify` (1.6, a prototype).
    pub identifier: Arc<crate::identify::Identifier>,
    /// `game.install` and Asobia's own downloads (1.16).
    pub installs: Arc<Installs>,
    /// Epic's accounts through legendary (1.17); `None`: no Epic this run (`EpicRuns::Off`).
    pub epic: Option<Arc<crate::epic::Epic>>,
}

pub fn router(library: Arc<Library>, services: Services) -> Router {
    let router = add_game_methods(Arc::clone(&library), &services);
    let router = game_action_methods(router, Arc::clone(&library), &services);
    let router = saves_methods(router, Arc::clone(&library), &services);
    let router = tab_methods(router, Arc::clone(&library), &services);
    let router = install_methods(router, Arc::clone(&library), &services);
    let router = epic_methods(router, &services);
    base_router(router, library, services)
}

/// The `epic_accounts` methods (protocol 1.17) and `epic.sign_in_code` (1.18): Epic's
/// accounts through legendary (`epic/`). Without Epic this run, the state says
/// `unsupported` and the rest refuse.
fn epic_methods(router: Router, services: &Services) -> Router {
    use asobia_rpc::methods::epic::{
        EpicAccountRef, EpicAccounts, EpicSignIn, EpicSignInCancel, EpicSignInCode,
        EpicSignInCodeParams, EpicSignInParams, EpicSignOut,
    };
    let (getter, signer, canceller, leaver, paster) = (
        services.epic.clone(),
        services.epic.clone(),
        services.epic.clone(),
        services.epic.clone(),
        services.epic.clone(),
    );
    let unsupported = || RpcError::new(codes::EPIC_UNSUPPORTED);
    router
        .method::<EpicAccounts, _>(move |_: NoParams, _| {
            Ok(getter
                .as_ref()
                .map_or_else(crate::epic::unsupported, |e| e.state()))
        })
        .method::<EpicSignIn, _>(move |params: EpicSignInParams, _| {
            let epic = signer.as_ref().ok_or_else(unsupported)?;
            epic.sign_in(&params).map(|()| NoResult {})
        })
        .method::<EpicSignInCancel, _>(move |_: NoParams, _| {
            if let Some(epic) = &canceller {
                epic.cancel();
            }
            Ok(NoResult {})
        })
        .method::<EpicSignOut, _>(move |params: EpicAccountRef, _| {
            let epic = leaver.as_ref().ok_or_else(unsupported)?;
            epic.sign_out(&params.account).map(|()| NoResult {})
        })
        // The pasted text is a secret: it goes to the sign-in only, never to a log.
        .method::<EpicSignInCode, _>(move |params: EpicSignInCodeParams, _| {
            let epic = paster.as_ref().ok_or_else(unsupported)?;
            epic.sign_in_code(&params.text).map(|()| NoResult {})
        })
}

/// The `installs` methods (protocol 1.16): Asobia's own downloads (`install/`).
fn install_methods(router: Router, library: Arc<Library>, services: &Services) -> Router {
    let (updater, repairer, remover, lister) = (
        Arc::clone(&services.installs),
        Arc::clone(&services.installs),
        Arc::clone(&services.installs),
        Arc::clone(&services.installs),
    );
    let (pauser, resumer, canceller) = (
        Arc::clone(&services.installs),
        Arc::clone(&services.installs),
        Arc::clone(&services.installs),
    );
    let (update_library, repair_library, remove_library) =
        (Arc::clone(&library), Arc::clone(&library), library);
    router
        .method::<GameUpdate, _>(move |params: GameRef, ctx| {
            ready(&update_library, ctx)?;
            updater.update(&params.game, asobia_install::Verb::Update)
        })
        .method::<GameRepair, _>(move |params: GameRef, ctx| {
            ready(&repair_library, ctx)?;
            repairer.update(&params.game, asobia_install::Verb::Repair)
        })
        .method::<GameUninstall, _>(move |params: UninstallParams, ctx| {
            ready(&remove_library, ctx)?;
            remover.uninstall(&params)
        })
        .method::<InstallsList, _>(move |_: NoParams, ctx| Ok(lister.list(ctx.events())))
        .method::<InstallsPause, _>(move |params: JobRef, _| {
            pauser.pause(&params.job).map(|()| NoResult {})
        })
        .method::<InstallsResume, _>(move |params: JobRef, _| {
            resumer.resume(&params.job).map(|()| NoResult {})
        })
        .method::<InstallsCancel, _>(move |params: JobRef, _| {
            canceller.cancel(&params.job).map(|()| NoResult {})
        })
}

/// The `game_actions` methods (protocol 1.6): the card menu's hide, remove
/// and "no saves" (`library.rs`, `manual.rs`).
fn game_action_methods(router: Router, library: Arc<Library>, services: &Services) -> Router {
    let (hider, saver) = (Arc::clone(&library), Arc::clone(&library));
    let (remover, remove_log) = (Arc::clone(&library), Arc::clone(&services.log));
    let manual = Arc::clone(&services.manual);
    router
        .method::<GameSetHidden, _>(move |params: SetHiddenParams, ctx| {
            ready(&hider, ctx)?;
            hider
                .set_hidden(&params.game, params.hidden)
                .map(|()| NoResult {})
        })
        .method::<GameRemove, _>(move |params: GameRef, ctx| {
            ready(&remover, ctx)?;
            manual
                .remove(&remover, &params.game, &remove_log)
                .map(|()| NoResult {})
        })
        .method::<GameSetNoSaves, _>(move |params: SetNoSavesParams, ctx| {
            ready(&saver, ctx)?;
            saver
                .set_no_saves(&params.game, params.no_saves)
                .map(|()| NoResult {})
        })
}

/// `game.sessions`, `game.about` and `game.open_folder` (protocol 1.7): what the game
/// page's history and about tabs show, and its folder button; `game.media` (1.8): the
/// pictures the about tab lists.
fn tab_methods(router: Router, library: Arc<Library>, services: &Services) -> Router {
    let history = Arc::clone(&library);
    let folder_library = Arc::clone(&library);
    let (folder_opener, folder_log) = (Arc::clone(&services.opener), Arc::clone(&services.log));
    let history_log = Arc::clone(&services.log);
    let (about_library, about_services) = (Arc::clone(&library), services.clone());
    let (media_library, media_services) = (library, services.clone());
    router
        .method::<GameMedia, _>(move |params: GameMediaParams, ctx| {
            ready(&media_library, ctx)?;
            let trailers = &media_services.trailers;
            let cancelled = || ctx.is_cancelled();
            let path = match media_library.store_page(&params.game) {
                Ok(StorePage::Steam(app)) => trailers.media_of_steam_app(
                    &app.appid,
                    params.lang.as_deref(),
                    &params.id,
                    params.size,
                    params.retry,
                    &cancelled,
                )?,
                Ok(StorePage::Epic(page)) => trailers.epic().media(
                    &page,
                    params.lang.as_deref(),
                    &params.id,
                    params.size,
                    params.retry,
                    &cancelled,
                )?,
                // A game with no store page has no store pictures.
                Ok(StorePage::None) => return Err(RpcError::new(codes::INVALID_PARAMS)),
                Err(None) => return Err(RpcError::new(codes::UNKNOWN_GAME)),
                Err(Some(e)) => {
                    media_services
                        .log
                        .line(&format!("media: cannot read the library: {}", e.key()));
                    return Err(RpcError::internal());
                }
            };
            match path.to_str() {
                Some(path) => Ok(GameMediaResult {
                    path: path.to_owned(),
                }),
                None => {
                    media_services
                        .log
                        .line("media: the data folder's path is not text");
                    Err(RpcError::internal())
                }
            }
        })
        .method::<GameOpenFolder, _>(move |params: GameRef, ctx| {
            ready(&folder_library, ctx)?;
            crate::folder::open_folder(&folder_library, &*folder_opener, &folder_log, &params.game)
                .map(|()| NoResult {})
        })
        .method::<GameSessions, _>(move |params: GameSessionsParams, ctx| {
            ready(&history, ctx)?;
            match history.sessions(&params.game, params.page_size()) {
                Ok(result) => Ok::<GameSessionsResult, RpcError>(result),
                Err(None) => Err(RpcError::new(codes::UNKNOWN_GAME)),
                Err(Some(e)) => {
                    history_log.line(&format!("history: cannot read the store: {}", e.key()));
                    Err(RpcError::internal())
                }
            }
        })
        .method::<GameAbout, _>(move |params: GameAboutParams, ctx| {
            ready(&about_library, ctx)?;
            let trailers = &about_services.trailers;
            let lang = params.lang.as_deref();
            let cancelled = || ctx.is_cancelled();
            let (about, screenshots, movies) = match about_library.store_page(&params.game) {
                Ok(StorePage::Steam(app)) => {
                    let answer = trailers.about_of_steam_app(&app.appid, lang, &cancelled)?;
                    let (screenshots, movies) = answer.media.refs();
                    (answer.about, screenshots, movies)
                }
                // The Epic store page lists no trailer the daemon can play (`trailers/epic.rs`).
                Ok(StorePage::Epic(page)) => {
                    let answer = trailers.epic().about(&page, lang, &cancelled)?;
                    (answer.about, answer.screenshots, Vec::new())
                }
                Ok(StorePage::None) => Default::default(),
                Err(None) => return Err(RpcError::new(codes::UNKNOWN_GAME)),
                Err(Some(e)) => {
                    about_services
                        .log
                        .line(&format!("about: cannot read the library: {}", e.key()));
                    return Err(RpcError::internal());
                }
            };
            Ok(GameAboutResult {
                about,
                pending: false,
                screenshots,
                movies,
            })
        })
}

/// `saves.*` (protocol 1.6, `launch/copies.rs`): the copies, where the saves are,
/// pins, restore, undo and a copy on request.
fn saves_methods(router: Router, library: Arc<Library>, services: &Services) -> Router {
    let launcher = &services.launcher;
    let snapshotter = Arc::clone(launcher);
    let snapshot_library = Arc::clone(&library);
    let (overview, list, locations, pin) = (
        Arc::clone(launcher),
        Arc::clone(launcher),
        Arc::clone(launcher),
        Arc::clone(launcher),
    );
    let (planner, restorer, undoer) = (
        Arc::clone(launcher),
        Arc::clone(launcher),
        Arc::clone(launcher),
    );
    let (l1, l2, l3, l4, l5, l6) = (
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        library,
    );
    router
        .method::<SavesOverview, _>(move |_: NoParams, ctx| {
            ready(&l1, ctx)?;
            overview.saves_overview()
        })
        .method::<SavesList, _>(move |params: GameRef, ctx| {
            ready(&l2, ctx)?;
            list.saves_list(&params.game)
        })
        .method::<SavesLocations, _>(move |params: GameRef, ctx| {
            ready(&l3, ctx)?;
            locations.saves_locations(&params.game)
        })
        .method::<SavesPin, _>(move |params: PinParams, ctx| {
            ready(&l4, ctx)?;
            pin.saves_pin(&params).map(|()| NoResult {})
        })
        .method::<SavesRestorePlan, _>(move |params: RestoreTarget, ctx| {
            ready(&l5, ctx)?;
            planner.restore_plan(&params)
        })
        .method::<SavesRestore, _>(move |params: RestoreParams, ctx| {
            restorer.restore(&params, ctx.events())
        })
        .method::<SavesUndo, _>(move |params: GameRef, ctx| {
            ready(&l6, ctx)?;
            undoer.undo(&params.game, ctx.events())
        })
        .method::<SavesSnapshot, _>(move |params: SnapshotParams, ctx| {
            ready(&snapshot_library, ctx)?;
            snapshotter.snapshot(&params, ctx.events())
        })
}

/// `library.inspect` and `library.add` (protocol 1.5, `manual.rs`).
fn add_game_methods(library: Arc<Library>, services: &Services) -> Router {
    let (inspector, adder) = (Arc::clone(&library), library);
    let (inspect, add) = (Arc::clone(&services.manual), Arc::clone(&services.manual));
    let (inspect_log, add_log) = (Arc::clone(&services.log), Arc::clone(&services.log));
    let identifier = Arc::clone(&services.identifier);
    Router::new()
        .method::<LibraryInspect, _>(move |params: InspectParams, ctx| {
            ready(&inspector, ctx)?;
            inspect.inspect(&inspector, &params.path, &inspect_log)
        })
        .method::<LibraryAdd, _>(move |params: AddParams, ctx| {
            ready(&adder, ctx)?;
            add.add(&adder, &params, &add_log)
        })
        .method::<LibraryIdentify, _>(move |params: InspectParams, _| {
            identifier.identify(&params.path)
        })
}

/// The methods of protocol 1.0 to 1.4, added to `router`.
fn base_router(router: Router, library: Arc<Library>, services: Services) -> Router {
    let lister = Arc::clone(&library);
    let installer = Arc::clone(&library);
    let getter = Arc::clone(&library);
    let launch_library = Arc::clone(&library);
    let settings_library = Arc::clone(&library);
    let looker = library;
    let get_log = Arc::clone(&services.log);
    let installs = Arc::clone(&services.installs);
    let list_installs = Arc::clone(&services.installs);
    let get_installs = Arc::clone(&services.installs);
    let reader = Arc::clone(&services.settings);
    let writer = Arc::clone(&services.settings);
    let sizer = Arc::clone(&services.trailers);
    let clearer = Arc::clone(&services.trailers);
    let launcher = Arc::clone(&services.launcher);
    let starter = Arc::clone(&services.launcher);
    let canceller = Arc::clone(&services.launcher);
    let get_states = Arc::clone(&services.launcher);
    router
        .method::<GameLaunch, _>(move |params: GameLaunchParams, ctx| {
            ready(&launch_library, ctx)?;
            starter.start(&params, ctx.events())
        })
        .method::<JobsCancel, _>(move |params: JobRef, _| {
            canceller.cancel(&params.job).map(|()| NoResult {})
        })
        .method::<SettingsGet, _>(move |params: SettingsGetParams, _| {
            reader
                .get(&params.keys)
                .map(|values| SettingsGetResult { values })
        })
        .method::<SettingsSet, _>(move |params: SettingsSetParams, _| {
            let stored = writer
                .set(&params.key, &params.value)
                .map(|value| SettingsSetResult { value })?;
            // Hidden accounts are left out of a game's total (`accounts.rs`): the listing
            // is built again so the next `library.list` shows the new totals. A failed
            // rebuild leaves the old listing, and the next scan builds it again.
            if params.key == keys::HIDDEN_ACCOUNTS {
                let _ = settings_library.refresh();
            }
            Ok(stored)
        })
        .method::<TrailerCacheGet, _>(move |_: NoParams, _| {
            let usage = sizer.cache_usage();
            Ok(TrailerCache {
                bytes: usage.bytes,
                trailers: usage.trailers,
                limit_bytes: sizer.cache_limit(),
            })
        })
        .method::<TrailerCacheClear, _>(move |_: NoParams, _| {
            let cleared = clearer.clear_cache();
            Ok(TrailerCacheCleared {
                freed_bytes: cleared.freed_bytes,
                left_bytes: cleared.left_bytes,
            })
        })
        .method::<LibraryList, _>(move |params: LibraryListParams, ctx| {
            ready(&lister, ctx)?;
            // Read before the state (see EventBus::state_seq).
            let state_seq = ctx.events().state_seq();
            let mut result = page(&lister.view(), &params, state_seq)?;
            launcher.mark(&mut result.games);
            list_installs.mark(&mut result.games);
            Ok(result)
        })
        .method::<GameGet, _>(move |params: GameRef, ctx| {
            ready(&getter, ctx)?;
            // Read before the state (see EventBus::state_seq).
            let state_seq = ctx.events().state_seq();
            match getter.details(&params.game) {
                Ok(mut d) => Ok(GameDetails {
                    state: {
                        get_installs.mark(std::slice::from_mut(&mut d.game));
                        d.game.state = get_states.state_of(&params.game);
                        d.game.state
                    },
                    game: d.game,
                    snapshot_count: d.snapshot_count,
                    last_snapshot: d.last_snapshot,
                    state_seq,
                    hero: d.hero,
                    logo: d.logo,
                    logo_position: d.logo_position,
                }),
                Err(None) => Err(RpcError::new(codes::UNKNOWN_GAME)),
                Err(Some(e)) => {
                    get_log.line(&format!("game page: cannot read the library: {}", e.key()));
                    Err(RpcError::internal())
                }
            }
        })
        .method::<GameInstall, _>(move |params: GameRef, ctx| {
            ready(&installer, ctx)?;
            installs.install(&params.game)
        })
        .method::<GameTrailer, _>(move |params: GameTrailerParams, ctx| {
            ready(&looker, ctx)?;
            let answer = match (looker.steam_app(&params.game), params.movie.as_deref()) {
                (Ok(Some(app)), None) => services.trailers.of_steam_app(
                    &app.appid,
                    params.quality,
                    params.playing,
                    &|| ctx.is_cancelled(),
                )?,
                // A store movie by id (1.9), looked up in the game's stored answer.
                (Ok(Some(app)), Some(movie)) => services.trailers.movie_of_steam_app(
                    &app.appid,
                    params.lang.as_deref(),
                    movie,
                    MovieAsk {
                        quality: params.quality,
                        playing: params.playing,
                        from_ms: params.from_ms,
                        release: params.release,
                    },
                    &|| ctx.is_cancelled(),
                )?,
                (Ok(None), None) => TrailerAnswer::None,
                // A game with no Steam copy has no store movies.
                (Ok(None), Some(_)) => return Err(RpcError::new(codes::INVALID_PARAMS)),
                (Err(None), _) => return Err(RpcError::new(codes::UNKNOWN_GAME)),
                (Err(Some(e)), _) => {
                    services
                        .log
                        .line(&format!("trailer: cannot read the library: {}", e.key()));
                    return Err(RpcError::internal());
                }
            };
            Ok(match answer {
                TrailerAnswer::None => GameTrailerResult::default(),
                TrailerAnswer::Ready {
                    path,
                    complete,
                    progress,
                    length_ms,
                    quality,
                    start_ms,
                } => GameTrailerResult {
                    trailer: Some(path),
                    pending: false,
                    complete: Some(complete),
                    progress: if complete { None } else { progress },
                    length_ms: if complete { None } else { length_ms },
                    quality,
                    start_ms: if complete { None } else { start_ms },
                },
                TrailerAnswer::Pending { progress } => GameTrailerResult {
                    trailer: None,
                    pending: true,
                    complete: None,
                    progress,
                    length_ms: None,
                    quality: None,
                    start_ms: None,
                },
            })
        })
}

/// Waits for the first scan (see [`FIRST_SCAN_WAIT`]); a cancelled call
/// stops waiting.
fn ready(library: &Library, ctx: &CallContext) -> Result<(), RpcError> {
    library.wait_ready(FIRST_SCAN_WAIT, || ctx.is_cancelled());
    if ctx.is_cancelled() {
        return Err(RpcError::cancelled());
    }
    Ok(())
}

/// One page. The cursor is `v<view version>:<offset>`: one of another
/// version is expired (the library changed since the first page);
/// anything else unreadable, an offset past the end, or `limit: 0` is
/// invalid params. Hidden games are out of the page unless the caller asks
/// for them (`include_hidden`, protocol 1.6); the cursor's offset counts
/// them too, so a page that skips some starts where it stopped either way.
pub fn page(
    view: &View,
    params: &LibraryListParams,
    state_seq: u64,
) -> Result<LibraryListResult, RpcError> {
    let invalid = || RpcError::new(codes::INVALID_PARAMS);
    let offset = match &params.cursor {
        None => 0,
        Some(cursor) => {
            let (version, offset) = cursor
                .strip_prefix('v')
                .and_then(|rest| rest.split_once(':'))
                .filter(|(v, o)| is_number(v) && is_number(o))
                .and_then(|(v, o)| Some((v.parse::<u64>().ok()?, o.parse::<usize>().ok()?)))
                .ok_or_else(invalid)?;
            if version != view.version {
                return Err(RpcError::new(codes::CURSOR_EXPIRED));
            }
            if offset > view.games.len() {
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
    let include_hidden = params.include_hidden.unwrap_or(false);
    let mut games: Vec<asobia_rpc::methods::library::GameSummary> = Vec::new();
    let mut next = None;
    for (at, game) in view.games.iter().enumerate().skip(offset) {
        if game.hidden && !include_hidden {
            continue;
        }
        if games.len() == limit {
            // The raw index of the game that did not fit: the next page.
            next = Some(at);
            break;
        }
        games.push(game.clone());
    }
    Ok(LibraryListResult {
        games,
        state_seq,
        next_cursor: next.map(|at| format!("v{}:{at}", view.version)),
    })
}

/// Plain digits only: `+5` and ` 5` are not cursors this daemon made.
fn is_number(text: &str) -> bool {
    !text.is_empty() && text.len() <= 20 && text.bytes().all(|b| b.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::methods::GameId;
    use asobia_rpc::methods::library::{GameSummary, Protection};

    fn view(n: usize, version: u64) -> View {
        View {
            version,
            games: (0..n)
                .map(|i| GameSummary {
                    id: GameId(format!("steam-{i}")),
                    title: format!("Game {i}"),
                    sort_title: format!("game {i}"),
                    provider: "steam".into(),
                    provider_name: Some("Steam".into()),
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
                })
                .collect(),
        }
    }

    fn params(cursor: Option<&str>, limit: Option<u32>) -> LibraryListParams {
        LibraryListParams {
            cursor: cursor.map(str::to_owned),
            limit,
            include_hidden: None,
        }
    }

    #[test]
    fn pages_follow_the_cursor() {
        let view = view(4500, 3);
        let first = page(&view, &params(None, None), 7).unwrap();
        assert_eq!(first.games.len(), 2000);
        assert_eq!(first.state_seq, 7);
        let second = page(
            &view,
            &params(first.next_cursor.as_deref(), Some(u32::MAX)),
            7,
        )
        .unwrap();
        assert_eq!(second.games.len(), 2000);
        let last = page(&view, &params(second.next_cursor.as_deref(), None), 7).unwrap();
        assert_eq!(last.games.len(), 500);
        assert_eq!(last.next_cursor, None);
        assert_eq!(last.games[499].id.0, view.games[4499].id.0);
    }

    #[test]
    fn hidden_games_leave_a_page_that_does_not_ask_for_them() {
        let mut view = view(5, 2);
        view.games[1].hidden = true;
        view.games[3].hidden = true;
        // A listing that does not ask: the hidden games are out, and the
        // cursor counts them (each page starts where the one before ended).
        let mut asking = params(None, Some(2));
        asking.include_hidden = Some(false);
        let first = page(&view, &asking, 0).unwrap();
        assert_eq!(
            first
                .games
                .iter()
                .map(|g| g.id.0.as_str())
                .collect::<Vec<_>>(),
            ["steam-0", "steam-2"]
        );
        assert_eq!(first.next_cursor.as_deref(), Some("v2:4"));
        let mut rest = params(first.next_cursor.as_deref(), None);
        rest.include_hidden = Some(false);
        let last = page(&view, &rest, 0).unwrap();
        assert_eq!(last.games.len(), 1);
        assert_eq!(last.games[0].id.0, "steam-4");
        assert_eq!(last.next_cursor, None);
        // A listing that asks: they are there, marked.
        let mut show = params(None, None);
        show.include_hidden = Some(true);
        let all = page(&view, &show, 0).unwrap();
        assert_eq!(all.games.len(), 5);
        assert!(!all.games[0].hidden && all.games[1].hidden && all.games[3].hidden);
    }

    #[test]
    fn odd_cursors_and_limits() {
        let view = view(10, 2);
        let kind = |cursor: &str| {
            page(&view, &params(Some(cursor), None), 0)
                .unwrap_err()
                .kind
        };
        assert_eq!(kind("v1:5"), "library.cursor_expired");
        for forged in [
            "x", "2:5", "v2", "v2:-1", "v2:11", "v:1", "", "v2:+1", "v+2:1", "v2: 1",
        ] {
            assert_eq!(kind(forged), "rpc.invalid_params", "{forged:?}");
        }
        assert_eq!(
            page(&view, &params(Some("v2:10"), None), 0)
                .unwrap()
                .games
                .len(),
            0
        );
        assert_eq!(
            page(&view, &params(None, Some(0)), 0).unwrap_err().kind,
            "rpc.invalid_params"
        );
    }
}
