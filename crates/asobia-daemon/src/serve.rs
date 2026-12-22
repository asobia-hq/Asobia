//! One run of the daemon, from taking the channel to a clean stop.
//!
//! ```text
//! bind the channel  ── taken ──> AlreadyRunning (another daemon serves)
//!   │
//! open asobia.db, the view of the last run
//!   │
//! scan thread: Steam, the games added by hand -> store -> view, then "ready"
//! accept thread: one connection thread per client (at most MAX_CONNECTIONS)
//! main thread: closes connections that do not greet in time, and stops
//!              once no client was connected for `linger` and no launch or
//!              download runs
//!   │
//! stop: no more accepts, downloads stop (to go on at the next start),
//!       launches let go of their games, every connection
//!       closed, store closed -> Stopped
//! ```
//!
//! The channel comes first, so a second daemon gives up before it touches
//! the database.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::LibraryProvider;
use asobia_install::InstallEngine;
use asobia_net::{Fetch, HttpsClient};
use asobia_platform::LocalHost;
use asobia_platform::channel::{ChannelError, Closer, Listener, Stream, write_redirect};
use asobia_platform::opener::{Opener, SystemOpener};
use asobia_platform::processes::{QuietOs, SystemQuiet};
use asobia_rpc::methods::events::{LibraryChanged, LibraryChangedEvent};
use asobia_rpc::methods::library::Protection;
use asobia_rpc::{Limits, Server, ServerInfo, StreamTransport};
use asobia_store::Store;

use crate::config::Config;
use crate::epic::{Epic, Tooling};
use crate::install::{InstallSetup, Installs};
use crate::launch::{LaunchSetup, LaunchWorld, Launcher, Providers, default_vault_dir};
use crate::library::{Library, sync_steam, sync_store};
use crate::live::{Live, LiveTiming, SteamWorld, steam_stamp};
use crate::log::Log;
use crate::manual::{ManualGames, ManualLaunches};
use crate::methods::{self, Services};
use crate::quiet::QuietSteam;
use crate::save_sources::SaveSources;
use crate::settings::Settings;
use crate::store_media::StoreMedia;
use crate::trailers::Trailers;

/// The database file in the data folder, shared with the command line.
pub const DATABASE_FILE: &str = "asobia.db";

/// The name the daemon gives in `core.hello`.
pub const SERVER_NAME: &str = "asobia-daemon";

/// How long stopping waits for the connections to end.
const CLOSE_WAIT: Duration = Duration::from_secs(3);

/// The whole stop's budget: every wait of the stop comes out of it.
const STOP_WITHIN: Duration = Duration::from_secs(10);

/// The least a step of the stop is given when the budget is spent, so the
/// last steps still get their chance to end cleanly.
const LAST_WAIT: Duration = Duration::from_millis(500);

/// How a run ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// No client for `linger`, or asked to stop: everything closed.
    Stopped,
    /// Another daemon owns the channel; nothing was touched.
    AlreadyRunning,
    /// It could not start; the key says why (`daemon.data_dir`,
    /// `store.sqlite`, `channel.io`, ...).
    Failed(&'static str),
}

/// What the daemon reaches outside itself besides files: the system's
/// handler of store links, the network, and the system's way to lower the
/// priority of Steam's helpers. Tests hand in fakes, so they never start a
/// store, send a request, or change a process they did not start.
#[derive(Clone)]
pub struct Outside {
    pub opener: Arc<dyn Opener>,
    pub fetch: Arc<dyn Fetch>,
    /// Steam's helpers made quiet while a game runs; tests: [`NoQuiet`](crate::NoQuiet).
    pub quiet: Arc<dyn QuietOs>,
}

impl Outside {
    /// The real ones: the system's link handler and the HTTPS client.
    pub fn system() -> Self {
        Self {
            opener: Arc::new(SystemOpener),
            fetch: Arc::new(HttpsClient::new()),
            quiet: Arc::new(SystemQuiet),
        }
    }
}

/// Runs the daemon until it stops; see the module docs.
pub fn run(config: &Config, log_to_stderr: bool) -> Outcome {
    run_until(config, log_to_stderr, &AtomicBool::new(false))
}

/// [`run`], which also stops when `stop` becomes true (checked about
/// every second, and at every change of the connections).
pub fn run_until(config: &Config, log_to_stderr: bool, stop: &AtomicBool) -> Outcome {
    run_with(config, log_to_stderr, stop, Outside::system())
}

/// [`run_until`] with the outside world given (tests: fakes).
pub fn run_with(
    config: &Config,
    log_to_stderr: bool,
    stop: &AtomicBool,
    outside: Outside,
) -> Outcome {
    run_with_launch(config, log_to_stderr, stop, outside, LaunchWorld::system())
}

/// [`run_with`] with the launches' clocks and processes given too (tests: a fast clock
/// and processes that start nothing). legendary is the pinned program for this computer
/// (none with `EpicRuns::Off`).
pub fn run_with_launch(
    config: &Config,
    log_to_stderr: bool,
    stop: &AtomicBool,
    outside: Outside,
    world: LaunchWorld,
) -> Outcome {
    let tooling = if config.epic_runs == crate::config::EpicRuns::Off {
        Tooling::Off
    } else {
        Tooling::System
    };
    run_with_parts(
        config,
        log_to_stderr,
        stop,
        outside,
        world,
        Vec::new(),
        tooling,
    )
}

/// [`run_with_launch`] with the install engines given (`install/`) and no legendary: tests
/// hand in the fake engine.
pub fn run_with_installs(
    config: &Config,
    log_to_stderr: bool,
    stop: &AtomicBool,
    outside: Outside,
    world: LaunchWorld,
    engines: Vec<Arc<dyn InstallEngine>>,
) -> Outcome {
    run_with_parts(
        config,
        log_to_stderr,
        stop,
        outside,
        world,
        engines,
        Tooling::Off,
    )
}

/// [`run_with_installs`] with legendary given too (tests: the fake legendary), whose engine
/// comes after the given ones.
pub fn run_with_parts(
    config: &Config,
    log_to_stderr: bool,
    stop: &AtomicBool,
    outside: Outside,
    world: LaunchWorld,
    mut engines: Vec<Arc<dyn InstallEngine>>,
    tooling: Tooling,
) -> Outcome {
    let (listener, moved) = match take_channel(config) {
        Ok(taken) => taken,
        Err(outcome) => return outcome,
    };
    let log = Arc::new(Log::open(&config.data_dir, log_to_stderr));
    log.line(&format!("started, version {}", env!("CARGO_PKG_VERSION")));
    if moved {
        log.line("the channel is held by another program: listening on an alternative one");
    }
    let store = match Store::open(&config.data_dir.join(DATABASE_FILE)) {
        Ok(store) => store,
        Err(e) => {
            log.line(&format!("cannot open the database: {}", e.key()));
            return Outcome::Failed(e.key());
        }
    };
    let host = LocalHost::new();
    let sources = Arc::new(SaveSources::new(asobia_platform::host_os()));
    let library = Arc::new(Library::new(store.clone(), Arc::new(host)));
    // Before the first scan: it asks for the pictures stores list, and they go through the
    // trailers' network switch.
    let identify_fetch = Arc::clone(&outside.fetch);
    let ludusavi_fetch = Arc::clone(&outside.fetch);
    let trailers = Arc::new(Trailers::new(
        outside.fetch,
        Some(&config.data_dir),
        Arc::clone(&log),
    ));
    let store_media = {
        let switch = Arc::clone(&trailers);
        Arc::new(
            StoreMedia::new(
                trailers.gated_fetch(),
                &config.data_dir,
                Arc::clone(&log),
                Arc::new(move || switch.downloads_on()),
            )
            .with_switch(Arc::clone(trailers.switch())),
        )
    };
    library.set_store_media(Arc::clone(&store_media));
    // The logo of a game whose only store page is Epic's (`trailers/epic.rs`).
    library.set_epic_store(Arc::clone(trailers.epic()));
    // The first scan asks for pictures: the stored switch is in force before it starts, not
    // after (it was read later, with the other settings, and a switch left off still let
    // the first pass out).
    trailers.set_downloads(crate::settings::stored_downloads_on(&store, &log));
    // In its own process unless the config says otherwise (`plugins.rs`).
    let crate::plugins::Steam {
        provider: steam,
        plugin: steam_plugin,
        ..
    } = crate::plugins::steam_parts(&config.steam_runs, config.steam_dir.as_deref(), &log);
    // The other stores whose data folder is on this computer (Epic), each in its own
    // process as the config says (`plugins.rs`).
    let others: Vec<crate::plugins::Parts> =
        crate::plugins::epic_parts(&config.epic_runs, &host, &log)
            .into_iter()
            .collect();
    let other_providers: Vec<Arc<dyn LibraryProvider>> =
        others.iter().map(|o| Arc::clone(&o.provider)).collect();
    for other in &others {
        store_media.set_hosts(&other.provider.descriptor().id.0, other.media_hosts.clone());
    }
    let other_plugins: Vec<Arc<asobia_plugin::ProcessProvider>> =
        others.iter().filter_map(|o| o.plugin.clone()).collect();
    // Epic not served this run (off, or its data folder not there): its copies stay in
    // the database with their history, show as not installed, launch nothing, and its
    // files are never read for them.
    let epic_served = other_providers
        .iter()
        .any(|p| p.descriptor().id.0 == asobia_provider_epic::EPIC_PROVIDER_ID);
    let epic_config = epic_served.then(crate::plugins::EpicConfig::default);
    if !epic_served {
        // Its copies stay in the library, and so do their pictures (`plugins::epic_media_hosts`).
        store_media.set_hosts(
            asobia_provider_epic::EPIC_PROVIDER_ID,
            crate::plugins::epic_media_hosts(),
        );
        library.set_inactive_providers(
            [asobia_provider_epic::EPIC_PROVIDER_ID.to_owned()]
                .into_iter()
                .collect(),
        );
    }
    // The last run's library, once it is known which stores this run serves.
    match library.refresh() {
        Ok(n) => log.line(&format!("library from the last run: {n} games")),
        Err(e) => log.line(&format!("cannot read the library: {}", e.key())),
    }
    let manual = Arc::new(ManualGames::new(
        &config.data_dir,
        store.clone(),
        Arc::new(host),
    ));
    // The providers whose games the daemon launches: one line each.
    let mut launching: Vec<Arc<dyn LibraryProvider>> = vec![Arc::clone(&steam)];
    launching.extend(other_providers.iter().cloned());
    // The games added by hand, as the games file says now.
    launching.push(Arc::new(ManualLaunches::new(Arc::clone(&manual))));
    let providers = Providers::new(launching);
    let launcher = Arc::new(Launcher::new(LaunchSetup {
        store: store.clone(),
        library: Arc::clone(&library),
        host: Arc::new(host),
        providers,
        data_dir: config.data_dir.clone(),
        vault_dir: config
            .vault_dir
            .clone()
            .unwrap_or_else(|| default_vault_dir(&config.data_dir)),
        world,
        sources: Arc::clone(&sources),
        log: Arc::clone(&log),
        plan_gates: crate::plugins::plan_gates(
            config.steam_dir.as_deref(),
            epic_config.clone(),
            host,
        ),
        save_roots: crate::trust::trusted_roots(config.steam_dir.as_deref(), epic_config, host),
    }));
    // Once the first scan is in (it brings the Steam account ids the placeholders need):
    // restores a crash cut off are settled, so no game stays refused.
    let recovering = Arc::clone(&launcher);
    // No picture of a store is downloaded while a game runs.
    {
        // A weak hand: the launcher holds the library, the library the store media, and the
        // store media this closure; a strong one would be a ring that is never freed.
        let playing = Arc::downgrade(&launcher);
        store_media.set_busy(Arc::new(move || {
            crate::store_media::busy_when_gone(&playing, |launcher| launcher.busy())
        }));
    }
    // Taken before the first scan, so a change that lands during it is seen afterwards. The
    // scan's thread takes it: Steam may be a plugin to start first, and the channel must
    // not wait for that.
    let first_stamp = Arc::new(OnceLock::new());
    let watched_steam = Arc::clone(&steam);
    let watched_others = other_providers.clone();
    spawn_scan(
        store.clone(),
        (steam, other_providers, Arc::clone(&first_stamp)),
        host,
        Arc::clone(&manual),
        Arc::clone(&library),
        Arc::clone(&sources),
        Arc::clone(&log),
        config.data_dir.clone(),
        Box::new(move || recovering.recover_unfinished_restores()),
    );

    spawn_ludusavi(
        config.data_dir.clone(),
        ludusavi_fetch,
        Arc::clone(&sources),
        Arc::clone(&log),
        (store.clone(), Arc::clone(&library)),
    );
    // Steam's helpers, quiet while a game runs; read from the setting just below.
    let quiet = Arc::new(QuietSteam::new(outside.quiet, Arc::clone(&log), true));
    let settings = Arc::new(Settings::new(
        store.clone(),
        Arc::clone(&trailers),
        Arc::clone(&quiet),
        Arc::clone(&log),
    ));
    // Before the first client: a network switched off stays off from the start.
    settings.apply_stored();
    let playing = Arc::clone(&launcher);
    quiet.start(move || playing.running_games());
    // legendary, the engine of Epic games behind the network switch, and Epic's accounts.
    let tools = crate::epic::legendary(tooling, &config.data_dir, &log);
    let online: Arc<dyn Fn() -> bool + Send + Sync> = {
        let switch = Arc::clone(&trailers);
        Arc::new(move || switch.downloads_on())
    };
    // The games' own switch (`installs.download`, D11): off, a download stops and a new one
    // waits; the accounts' sign-ins and listings stay behind the trailers' switch.
    let games_online: Arc<dyn Fn() -> bool + Send + Sync> = {
        let switch = settings.games_switch();
        Arc::new(move || switch.load(std::sync::atomic::Ordering::Acquire))
    };
    let epic = tools.map(|tools| {
        let vault = config
            .vault_dir
            .clone()
            .unwrap_or_else(|| default_vault_dir(&config.data_dir));
        let games = crate::epic::games_folder(config.epic_games_dir.as_deref())
            .filter(|games| crate::epic::games_folder_allowed(games, &[&config.data_dir, &vault]));
        if games.is_none() {
            log.line("epic: no folder for new games (none, or inside Asobia's own folders)");
        }
        engines.push(Arc::new(crate::epic::engine(
            &tools.legendary,
            games,
            games_online,
        )));
        Epic::new(
            tools,
            Arc::clone(&library),
            trailers.gated_fetch(),
            Arc::clone(&online),
            Arc::clone(&log),
        )
    });
    let installs = Installs::new(InstallSetup {
        library: Arc::clone(&library),
        launcher: Arc::clone(&launcher),
        opener: Arc::clone(&outside.opener),
        log: Arc::clone(&log),
        data_dir: config.data_dir.clone(),
        engines,
    });
    if let Err(e) = library.refresh() {
        log.line(&format!("cannot read the library: {}", e.key()));
    }
    if let Some(epic) = &epic {
        epic.set_installs(&installs);
    }
    let services = Services {
        epic: epic.clone(),
        installs: Arc::clone(&installs),
        opener: outside.opener,
        trailers,
        settings,
        launcher: Arc::clone(&launcher),
        log: Arc::clone(&log),
        manual,
        identifier: Arc::new(crate::identify::Identifier::new(
            Arc::clone(&sources),
            Arc::clone(&identify_fetch),
        )),
    };
    let server = Arc::new(
        Server::new(
            methods::router(Arc::clone(&library), services),
            ServerInfo {
                name: SERVER_NAME.into(),
                version: env!("CARGO_PKG_VERSION").into(),
                features: methods::FEATURES.iter().map(|f| (*f).to_owned()).collect(),
            },
        )
        .with_log(log.for_rpc()),
    );
    // The library follows Steam from now on (`live.rs`); a change reaches the windows as
    // `library.changed`.
    let events = server.events();
    installs.set_events(events.clone());
    if let Some(epic) = &epic {
        epic.set_events(events.clone());
    }
    installs.start();
    let announced = events.clone();
    store_media.set_announce(Arc::new(move || {
        let _ = announced.emit::<LibraryChangedEvent>(LibraryChanged {});
    }));
    let busy_launcher = Arc::clone(&launcher);
    let mut live = Live::start(
        Arc::new(SteamWorld {
            steam: watched_steam,
            others: watched_others,
            host,
            store: store.clone(),
            library: Arc::clone(&library),
            sources: Arc::clone(&sources),
            log: Arc::clone(&log),
            data_dir: config.data_dir.clone(),
            playing: Box::new(move || busy_launcher.busy()),
            announce: Box::new(move || {
                let _ = events.emit::<LibraryChangedEvent>(LibraryChanged {});
            }),
        }),
        LiveTiming::default(),
        first_stamp,
    );
    if live.is_none() {
        log.line("cannot start the library watch; the library changes at the next start");
    }
    let connections = Arc::new(Connections::default());
    let stopper = listener.stopper();
    let accepting = {
        let connections = Arc::clone(&connections);
        let log = Arc::clone(&log);
        let max = config.max_connections;
        thread::Builder::new()
            .name("channel accept".into())
            .spawn(move || accept_loop(listener, &server, &connections, max, &log))
    };
    let Ok(accepting) = accepting else {
        log.line("cannot start the accept thread");
        quiet.shutdown();
        store_media.shutdown();
        if let Some(epic) = &epic {
            epic.shutdown();
        }
        installs.shutdown(CLOSE_WAIT);
        for plugin in steam_plugin.iter().chain(&other_plugins) {
            plugin.shutdown();
        }
        if let Some(live) = live.as_mut() {
            live.shutdown(CLOSE_WAIT);
        }
        let _ = store.close();
        return Outcome::Failed("daemon.thread");
    };

    watch(config, &connections, &log, stop, &|| {
        launcher.busy() || installs.busy() || epic.as_ref().is_some_and(|e| e.busy())
    });

    stopper.stop();
    // Every wait of the stop comes out of one budget, so a disk that does not
    // answer can hold the stop up only that long, whatever it holds.
    let stop_by = Instant::now() + STOP_WITHIN;
    let left = || {
        stop_by
            .saturating_duration_since(Instant::now())
            .max(LAST_WAIT)
    };
    // The plugins first: a call stuck in one would hold the library watch, and
    // the launches' plans, until its time ran out.
    for plugin in steam_plugin.iter().chain(&other_plugins) {
        plugin.shutdown();
    }
    if let Some(live) = live.as_mut()
        && !live.shutdown(CLOSE_WAIT.min(left()))
    {
        log.line(
            "the library watch did not end in time (a scan held by a disk?); stopping without it",
        );
    }
    // Downloads stop to go on at the next start; an uninstall that copies saves holds the
    // game's lock, so before the launches.
    // A sign-in on its way: Asobia's sign-in window closes, the account is not kept.
    if let Some(epic) = &epic {
        epic.shutdown();
    }
    if !installs.shutdown(CLOSE_WAIT.min(left())) {
        log.line("stopping while a download did not stop in time; it goes on at the next start");
    }
    if !launcher.stop_all(CLOSE_WAIT.min(left())) {
        log.line("stopping while a launch did not let go of its game in time");
    }
    // Steam's helpers are put back whatever the games did.
    quiet.shutdown();
    store_media.shutdown();
    let _ = accepting.join();
    connections.close_all();
    if !connections.wait_empty(CLOSE_WAIT.min(left())) {
        log.line("stopping with connections that did not end in time");
    }
    // The database last, with what is left: a commit held by a disk that does
    // not answer is let go (the file closes when it ends), never waited for.
    match store.close_within(left()) {
        Ok(true) => {}
        Ok(false) => log.line("the database's last write did not end in time; stopping without it"),
        Err(e) => log.line(&format!("closing the database failed: {}", e.key())),
    }
    log.line("stopped");
    Outcome::Stopped
}

/// Takes the channel. When it is held, asks who holds it: this daemon's
/// program (another copy of it serves already: `AlreadyRunning`), or
/// someone else (another user's or program's squatter). Then this daemon
/// listens on an alternative name and records it in the data folder for
/// the clients (`channel::write_redirect`); `true` says so.
fn take_channel(config: &Config) -> Result<(Listener, bool), Outcome> {
    let connections = config.max_connections.saturating_add(1);
    match Listener::bind(&config.channel, connections) {
        Ok(listener) => {
            data_dir(config)?;
            return Ok((listener, false));
        }
        Err(ChannelError::Taken | ChannelError::NotOurs) => {}
        Err(e) => return Err(Outcome::Failed(e.kind())),
    }
    let program = std::env::current_exe().map_err(|_| Outcome::Failed("daemon.program"))?;
    match Stream::connect(&config.channel, Duration::from_secs(1), &program) {
        Err(ChannelError::NotOurs) => {}
        // Our program answers, or is too busy to: it serves.
        _ => return Err(Outcome::AlreadyRunning),
    }
    data_dir(config)?;
    let alternative = config.channel.alternative();
    let listener =
        Listener::bind(&alternative, connections).map_err(|e| Outcome::Failed(e.kind()))?;
    write_redirect(&config.data_dir, &config.channel, &alternative)
        .map_err(|_| Outcome::Failed("daemon.redirect"))?;
    Ok((listener, true))
}

fn data_dir(config: &Config) -> Result<(), Outcome> {
    std::fs::create_dir_all(&config.data_dir).map_err(|_| Outcome::Failed("daemon.data_dir"))
}

/// Tells the library what the save layers say of each game (`launch::locate`), so a game
/// without a copy yet says `known` or `online` instead of `unknown_paths`.
pub(crate) fn note_known_saves(
    store: &Store,
    data_dir: &Path,
    sources: &SaveSources,
    library: &Library,
) {
    let keys = store
        .read(|r| Ok(r.games()?.into_iter().map(|g| g.key).collect::<Vec<_>>()))
        .unwrap_or_default();
    let mut states = std::collections::HashMap::new();
    for key in keys {
        let Ok((info, located)) = crate::launch::locate(store, data_dir, &key, sources) else {
            continue;
        };
        let steam_app = info.ext.get("steam");
        let state = if !located.is_empty() {
            Protection::Known
        } else if steam_app.is_some_and(|app| sources.online_only(app)) {
            Protection::Online
        } else {
            continue;
        };
        states.insert(key.as_str().to_owned(), state);
    }
    library.set_save_states(states);
}

/// The ludusavi manifest, on its own thread (a download and seconds of reading):
/// launches meanwhile use Steam Cloud alone.
fn spawn_ludusavi(
    data_dir: PathBuf,
    fetch: Arc<dyn Fetch>,
    sources: Arc<SaveSources>,
    log: Arc<Log>,
    (store, library): (Store, Arc<Library>),
) {
    let thread_log = Arc::clone(&log);
    let spawned = thread::Builder::new()
        .name("ludusavi".into())
        .spawn(move || {
            crate::ludusavi::remove_old_drafts(&data_dir);
            crate::ludusavi::refresh_and_load(
                &data_dir,
                fetch.as_ref(),
                &sources,
                &thread_log,
                jiff::Timestamp::now(),
            );
            // The manifest knows more games now: their cards say so.
            note_known_saves(&store, &data_dir, &sources, &library);
            if let Err(e) = library.refresh() {
                thread_log.line(&format!("cannot read the library: {}", e.key()));
            }
        });
    if spawned.is_err() {
        log.line("cannot start the ludusavi thread; saves are found by Steam Cloud alone");
    }
}

/// One scan of another store (Epic) into the store, read-only towards it. Logs one line
/// without paths or titles, named by the provider's id. Used by the first scan and by
/// every rescan (`live.rs`). False when the scan failed.
///
/// A store confirmed absent (its data folder gone: `provider.store_not_found`) is a look
/// that worked: its games stay with their copies and history, shown as not installed
/// ([`Library::set_provider_active`]), until a later scan finds the store again. Any
/// other failure is temporary: what is shown stays, and the scan is tried again.
pub(crate) fn scan_store(
    store: &Store,
    provider: &dyn LibraryProvider,
    host: &dyn asobia_api::HostApi,
    log: &Log,
    library: &Arc<Library>,
) -> bool {
    let started = Instant::now();
    let name = provider.descriptor().id.0;
    match sync_store(store, provider, host) {
        Err(crate::library::SyncError::Provider(asobia_api::ProviderError::StoreNotFound)) => {
            log.line(&format!(
                "{name}: its data folder is not there now; its games show as not installed"
            ));
            library.set_provider_active(&name, false);
            true
        }
        Ok(s) => {
            library.set_provider_active(&name, true);
            // The pictures the store lists, in the background (`store_media.rs`). A
            // provider with a daemon owner's name has no pictures of its own to fetch.
            if !crate::store_media::StoreMedia::is_daemon_owner(&name) {
                library.fetch_store_media(&name);
            }
            log.line(&format!(
                "{name} scan: {} games, {} skipped, {} removed, {} issues, health {:?}, {} ms",
                s.games,
                s.skipped,
                s.removed,
                s.issues,
                s.health,
                started.elapsed().as_millis()
            ));
            true
        }
        Err(e) => {
            log.line(&format!("{name} scan failed: {}", e.key()));
            false
        }
    }
}

/// One Steam scan into the store, read-only towards Steam; what Steam Cloud and the
/// accounts say goes to the save sources, and the store's art (`steam_art.rs`) to the
/// library: what the games' `librarycache` lacks is queued for Steam's CDN, and where each
/// logo sits is kept for the game page. Logs one line without paths or titles. Used by the
/// first scan and by every rescan (`live.rs`). False when the scan failed.
pub(crate) fn scan_steam(
    store: &Store,
    steam: &dyn LibraryProvider,
    host: &LocalHost,
    (sources, library): (&SaveSources, &Arc<Library>),
    log: &Log,
) -> bool {
    let started = Instant::now();
    match sync_steam(store, steam, host) {
        Ok(s) => {
            log.line(&format!(
                "steam scan: {} games, {} accounts, {} play time counts, {} skipped,                  {} removed, {} issues, health {:?}, {} with Steam Cloud, {} ms",
                s.games,
                s.accounts,
                s.playtimes,
                s.skipped,
                s.removed,
                s.issues,
                s.health,
                s.cloud.len(),
                started.elapsed().as_millis()
            ));
            sources.set_steam_cloud(s.cloud);
            crate::steam_art::hand_to_library(library, &s.steam_art);
            // Values that are not plain account ids never reach a path.
            sources.set_steam_user_ids(
                s.store_user_ids
                    .into_iter()
                    .filter(|id| crate::trust::plain_id(&id.value))
                    .collect(),
            );
        }
        Err(e) => {
            log.line(&format!("steam scan failed: {}", e.key()));
            return false;
        }
    }
    true
}

/// What the first scan scans: Steam, the other stores (Epic), and where it puts the stamp
/// the library watch starts from.
type ScannedStores = (
    Arc<dyn LibraryProvider>,
    Vec<Arc<dyn LibraryProvider>>,
    Arc<OnceLock<Option<u64>>>,
);

/// The first scan, on its own thread: listings wait for it (up to
/// `methods::FIRST_SCAN_WAIT`) while the channel already answers. Before the scan it takes
/// the change stamp the library watch starts from (`first_stamp`). `after` runs on the
/// same thread once the library is ready (the start-up recovery of restores).
#[expect(
    clippy::too_many_arguments,
    reason = "one call site; the scan's parts, a struct would only move the list"
)]
fn spawn_scan(
    store: Store,
    (steam, others, first_stamp): ScannedStores,
    host: LocalHost,
    manual: Arc<ManualGames>,
    library: Arc<Library>,
    sources: Arc<SaveSources>,
    log: Arc<Log>,
    data_dir: PathBuf,
    after: Box<dyn FnOnce() + Send>,
) {
    let scan_log = Arc::clone(&log);
    let scan_library = Arc::clone(&library);
    let spawned = thread::Builder::new()
        .name("store scan".into())
        .spawn(move || {
            let stamp = steam_stamp(steam.as_ref(), &host);
            let mut scanned = scan_steam(
                &store,
                steam.as_ref(),
                &host,
                (&sources, &scan_library),
                &scan_log,
            );
            for other in &others {
                scanned &= scan_store(&store, other.as_ref(), &host, &scan_log, &scan_library);
            }
            // The games added by hand (the games file), and their old icons.
            match manual.sync(&scan_library) {
                Ok(s) => scan_log.line(&format!(
                    "games added by hand: {} games, {} skipped, {} removed, {} issues, icons \
                     pruned {}",
                    s.games,
                    s.skipped,
                    s.removed,
                    s.issues,
                    manual.prune_icons()
                )),
                Err(e) => scan_log.line(&format!("games added by hand: not read: {}", e.key())),
            }
            note_known_saves(&store, &data_dir, &sources, &scan_library);
            let refreshed = match scan_library.refresh() {
                Ok(n) => {
                    scan_log.line(&format!("library: {n} games"));
                    true
                }
                Err(e) => {
                    scan_log.line(&format!("cannot read the library: {}", e.key()));
                    false
                }
            };
            // The stamp counts as seen only once the scan is in the store and the view: a
            // failed one leaves the watch nothing seen, so it scans again.
            let _ = first_stamp.set(stamp.filter(|_| scanned && refreshed));
            scan_library.mark_ready();
            after();
        });
    if spawned.is_err() {
        log.line("cannot start the scan thread; serving the last run's library");
        library.mark_ready();
    }
}

fn accept_loop(
    mut listener: Listener,
    server: &Arc<Server>,
    connections: &Arc<Connections>,
    max: usize,
    log: &Log,
) {
    let mut failures_in_a_row = 0u32;
    loop {
        let stream = match listener.accept() {
            Ok(stream) => stream,
            Err(ChannelError::Stopped) => break,
            Err(e) => {
                failures_in_a_row += 1;
                log.line(&format!("accept failed: {}", e.kind()));
                if failures_in_a_row >= 20 {
                    log.line("accepting gave up");
                    break;
                }
                thread::sleep(Duration::from_millis(100));
                continue;
            }
        };
        failures_in_a_row = 0;
        serve_one(stream, server, connections, max, log);
    }
    connections.accepting_ended();
}

fn serve_one(
    stream: Stream,
    server: &Arc<Server>,
    connections: &Arc<Connections>,
    max: usize,
    log: &Log,
) {
    let (reader, writer, closer) = stream.into_parts();
    if connections.count() >= max {
        closer.close();
        log.line("connection refused: too many open");
        return;
    }
    let limits = Limits::default();
    let connection = server.connection(StreamTransport::new(reader, writer, limits));
    let id = connections.add(closer.clone(), connection.greeted_flag());
    let done = Arc::clone(connections);
    let spawned = thread::Builder::new()
        .name("rpc connection".into())
        .spawn(move || {
            let _ = connection.run();
            closer.close();
            done.remove(id);
        });
    if spawned.is_err() {
        log.line("cannot start a connection thread; connection closed");
        connections.close_and_remove(id);
    }
}

/// Waits for the end: closes connections that did not greet in time, and
/// returns once no client was connected for `linger` while nothing kept the
/// daemon `busy` (a launch follows a game), the accept thread ended, or
/// `stop` was set.
fn watch(
    config: &Config,
    connections: &Connections,
    log: &Log,
    stop: &AtomicBool,
    busy: &dyn Fn() -> bool,
) {
    let Ok(mut state) = connections.state.lock() else {
        return;
    };
    loop {
        if stop.load(Ordering::Acquire) || !state.accepting {
            return;
        }
        let now = Instant::now();
        let mut late = 0;
        for entry in state.open.iter_mut() {
            if !entry.greeted.load(Ordering::Acquire)
                && !entry.closed
                && now.duration_since(entry.since) >= config.hello_within
            {
                entry.closer.close();
                entry.closed = true;
                late += 1;
            }
        }
        if late > 0 {
            log.line(&format!(
                "closed {late} connections that did not greet in time"
            ));
        }
        if state.open.is_empty() && now.duration_since(state.idle_since) >= config.linger {
            if !busy() {
                log.line("no client for a while: stopping");
                return;
            }
            // A game is followed: the daemon stays, and the wait starts over once it ends.
            state.idle_since = now;
        }
        // Wake for the next deadline, a change of the connections, or the
        // stop flag (at least once a second).
        let mut wake = Duration::from_secs(1);
        if state.open.is_empty() {
            wake = wake.min((state.idle_since + config.linger).saturating_duration_since(now));
        }
        for entry in state.open.iter().filter(|e| !e.closed) {
            if !entry.greeted.load(Ordering::Acquire) {
                wake = wake.min((entry.since + config.hello_within).saturating_duration_since(now));
            }
        }
        state = match connections
            .changed
            .wait_timeout(state, wake.max(Duration::from_millis(10)))
        {
            Ok((state, _)) => state,
            Err(_) => return,
        };
    }
}

/// The open connections, for the hello deadline, the count limit and the
/// idle stop.
struct Connections {
    state: Mutex<ConnState>,
    changed: Condvar,
}

struct ConnState {
    next_id: u64,
    open: Vec<Entry>,
    /// When the last connection ended (or the daemon started).
    idle_since: Instant,
    accepting: bool,
}

struct Entry {
    id: u64,
    closer: Closer,
    greeted: Arc<AtomicBool>,
    since: Instant,
    closed: bool,
}

impl Default for Connections {
    fn default() -> Self {
        Self {
            state: Mutex::new(ConnState {
                next_id: 0,
                open: Vec::new(),
                idle_since: Instant::now(),
                accepting: true,
            }),
            changed: Condvar::new(),
        }
    }
}

impl Connections {
    fn count(&self) -> usize {
        self.state.lock().map_or(usize::MAX, |s| s.open.len())
    }

    fn add(&self, closer: Closer, greeted: Arc<AtomicBool>) -> u64 {
        let id = match self.state.lock() {
            Ok(mut state) => {
                state.next_id += 1;
                let id = state.next_id;
                state.open.push(Entry {
                    id,
                    closer,
                    greeted,
                    since: Instant::now(),
                    closed: false,
                });
                id
            }
            Err(_) => {
                closer.close();
                0
            }
        };
        self.changed.notify_all();
        id
    }

    fn remove(&self, id: u64) {
        if let Ok(mut state) = self.state.lock() {
            state.open.retain(|e| e.id != id);
            if state.open.is_empty() {
                state.idle_since = Instant::now();
            }
        }
        self.changed.notify_all();
    }

    fn close_and_remove(&self, id: u64) {
        if let Ok(state) = self.state.lock() {
            for entry in state.open.iter().filter(|e| e.id == id) {
                entry.closer.close();
            }
        }
        self.remove(id);
    }

    fn accepting_ended(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.accepting = false;
        }
        self.changed.notify_all();
    }

    fn close_all(&self) {
        if let Ok(mut state) = self.state.lock() {
            for entry in state.open.iter_mut() {
                entry.closer.close();
                entry.closed = true;
            }
        }
    }

    /// True when every connection ended within `timeout`.
    fn wait_empty(&self, timeout: Duration) -> bool {
        let Ok(state) = self.state.lock() else {
            return false;
        };
        self.changed
            .wait_timeout_while(state, timeout, |s| !s.open.is_empty())
            .is_ok_and(|(state, _)| state.open.is_empty())
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::fake_host::FakeHost;
    use asobia_api::{HostOs, KnownDir};

    use super::*;

    const MANIFESTS: &str = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";

    fn fake_epic() -> FakeHost {
        let mut host = FakeHost::new(HostOs::Windows);
        host.set_known_dir(KnownDir::ProgramData, r"C:\ProgramData");
        host.set_known_dir(KnownDir::Home, r"C:\Profiles\u");
        let item = serde_json::json!({
            "AppName": "one",
            "DisplayName": "One",
            "InstallLocation": r"D:\Games\One",
            "AppCategories": ["games"],
            "CatalogNamespace": "ns",
            "CatalogItemId": "item",
        });
        host.add_file(&format!(r"{MANIFESTS}\1.item"), item.to_string());
        host.add_dir(r"D:\Games\One");
        host
    }

    /// A store confirmed absent (its data folder gone) is a look that worked: its games
    /// stay, shown as not installed, until it is back. A failure on the way is
    /// temporary: what is shown stays, and the scan reports a failure to retry.
    #[test]
    fn an_absent_store_hides_its_installs_and_a_failure_changes_nothing() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let log = Log::open(dir.path(), false);
        let epic = asobia_provider_epic::EpicProvider::default();
        let mut host = fake_epic();
        let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
        let installed = |library: &Library| {
            library.refresh().unwrap_or_else(|e| panic!("{e}"));
            let view = library.view();
            assert_eq!(view.games.len(), 1, "the game stays listed");
            view.games[0].installed
        };
        assert!(scan_store(&store, &epic, &host, &log, &library));
        assert!(installed(&library));

        // Access refused on the way: temporary, nothing changes.
        host.deny(MANIFESTS);
        assert!(!scan_store(&store, &epic, &host, &log, &library));
        assert!(installed(&library));

        // The data folder gone: confirmed absent.
        let mut gone = FakeHost::new(HostOs::Windows);
        gone.set_known_dir(KnownDir::ProgramData, r"C:\ProgramData");
        gone.add_dir(r"D:\Games\One");
        assert!(scan_store(&store, &epic, &gone, &log, &library));
        assert!(!installed(&library));

        // Back again.
        assert!(scan_store(&store, &epic, &fake_epic(), &log, &library));
        assert!(installed(&library));
    }
}
