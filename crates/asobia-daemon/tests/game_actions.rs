//! The `game_actions` methods (protocol 1.6): hiding a game, removing a game
//! added by hand, and the per-game "no saves" choice, against a daemon over
//! the real channel.
//!
//! Every test uses a channel of its own (never the user's), a data folder in
//! a temporary folder and a small fake Steam folder there: app 10 "Fake Ten"
//! installed (its folder holds `saves/slot1.sav`), app 70 "Fake Seventy" not
//! installed but played (so the library lists it). The program added by hand
//! is built by the tests (`asobia_platform::game_file::test_support`);
//! nothing is ever started: the processes port of the launch test records
//! the step and plays a game that runs until the test lets it exit, with a
//! clock as fast as the pipeline sleeps.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::LaunchStep;
use asobia_core::launch::{Clock, PortError, Processes, Sample, Timings, Tracker, Watch};
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with, run_with_launch,
};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::game_file::test_support::red_game;
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_steam::test_support::{app, file};
use asobia_rpc::method::NoResult;
use asobia_rpc::methods::add::{AddParams, LibraryAdd};
use asobia_rpc::methods::events::{GameStateChanged, JobProgress, JobState};
use asobia_rpc::methods::jobs::JobId;
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, LaunchResult, PreSnapshotPolicy};
use asobia_rpc::methods::library::{
    GameGet, GameRemove, GameSetHidden, GameSetNoSaves, GameSummary, LibraryList,
    LibraryListParams, LibraryListResult, PlayState, Protection, SetHiddenParams, SetNoSavesParams,
};
use asobia_rpc::methods::saves::{SavesList, SavesListResult};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, StreamTransport};
use asobia_saves::{GameKey, SaveRule};
use asobia_store::{Game, SaveConfig, Store};
use jiff::Timestamp;

/// Opens nothing and fetches nothing: these tests need neither.
struct Nothing;

impl Opener for Nothing {
    fn open(&self, _link: &StoreLink) -> std::io::Result<()> {
        Err(std::io::Error::other("tests open no links"))
    }
}

impl Fetch for Nothing {
    fn get(&self, _url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        Err(NetError::Unreachable)
    }
}

fn write(path: &Path, content: impl AsRef<[u8]>) -> String {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    path.to_str().unwrap().to_owned()
}

/// The fake Steam folder under `root` (see the module docs). Steam's own
/// program is a file that is never run.
fn fake_steam(root: &Path) -> PathBuf {
    let steam = root.join("Steam");
    let escaped = steam.to_str().unwrap().replace('\\', "\\\\");
    write(
        &steam.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{escaped}\"\n\
             \t\t\"apps\"\n\t\t{{\n\t\t\t\"10\"\t\t\"1\"\n\t\t}}\n\t}}\n}}\n"
        ),
    );
    write(
        &steam.join("steamapps/appmanifest_10.acf"),
        "\"AppState\"\n{\n\t\"appid\"\t\t\"10\"\n\t\"name\"\t\t\"Fake Ten\"\n\
         \t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Fake Ten\"\n\t\"SizeOnDisk\"\t\t\"1000\"\n}\n",
    );
    write(
        &steam.join("steamapps/common/Fake Ten/saves/slot1.sav"),
        "level 1",
    );
    write(
        &steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[app(10, "Fake Ten", "Game"), app(70, "Fake Seventy", "Game")],
        ),
    );
    write(
        &steam.join("config/loginusers.vdf"),
        "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
         \t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1700000500\"\n\t}\n}\n",
    );
    write(
        &steam.join("userdata/1001/config/localconfig.vdf"),
        "\"UserLocalConfigStore\"\n{\"Software\"\n{\"Valve\"\n{\"Steam\"\n{\"Apps\"\n{\n\
         \"10\"\n{\"LastPlayed\"\t\"1700000000\"\n\"Playtime\"\t\"1\"}\n\
         \"70\"\n{\"LastPlayed\"\t\"1700000300\"\n\"Playtime\"\t\"0\"}\n}}}}}\n",
    );
    write(&steam.join("steam.exe"), b"not a program");
    write(&steam.join("steam.sh"), b"not a program");
    steam
}

fn unique_channel(tag: &str) -> ChannelName {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    ChannelName::new(&format!(
        "asobia-test-act-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

struct Setup {
    _root: tempfile::TempDir,
    data: PathBuf,
    config: Config,
}

fn setup(tag: &str) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let config = Config {
        channel: unique_channel(tag),
        data_dir: data.clone(),
        steam_dir: Some(steam.clone()),
        vault_dir: None,
        linger: Duration::from_secs(60),
        hello_within: Duration::from_secs(5),
        max_connections: 16,
        steam_runs: SteamRuns::InProcess,
        // Never the computer's own Epic.
        epic_runs: EpicRuns::Off,
        epic_games_dir: None,
    };
    Setup {
        _root: root,
        data,
        config,
    }
}

/// Gives a game save rules in the database before the daemon starts.
fn add_rules(s: &Setup, key: &str, title: &str, rules: &[&str]) {
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let key = GameKey::new(key).unwrap();
    let config = SaveConfig {
        rules: rules.iter().map(|r| SaveRule::parse(r).unwrap()).collect(),
        ..SaveConfig::default()
    };
    let title = title.to_owned();
    store
        .write(move |w| {
            w.put_game(&Game::new(key.clone(), title, Timestamp::now()))?;
            w.set_save_config(&key, &config, Timestamp::now())
        })
        .unwrap();
    store.close().unwrap();
}

fn outside() -> Outside {
    Outside {
        opener: Arc::new(Nothing),
        fetch: Arc::new(Nothing),
        quiet: Arc::new(NoQuiet),
    }
}

fn start(s: &Setup) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let handle = thread::spawn(move || run_with(&config, false, &flag, outside()));
    (stop, handle)
}

/// Runs as fast as the pipeline sleeps: every sleep moves both clocks on at once.
struct FastClock {
    start: Timestamp,
    nanos: AtomicU64,
}

impl Clock for FastClock {
    fn monotonic(&self) -> Duration {
        Duration::from_nanos(self.nanos.load(Ordering::SeqCst))
    }

    fn wall(&self) -> Timestamp {
        self.start
            .checked_add(jiff::SignedDuration::try_from(self.monotonic()).unwrap())
            .unwrap()
    }

    fn sleep(&self, duration: Duration) {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        self.nanos.fetch_add(nanos, Ordering::SeqCst);
        thread::sleep(Duration::from_millis(1));
    }
}

/// A game that runs from the moment its step is "run" until `exit`. Only
/// records the step; starts nothing.
#[derive(Clone, Default)]
struct FakeGame {
    running: Arc<AtomicBool>,
    steps: Arc<Mutex<Vec<LaunchStep>>>,
}

impl FakeGame {
    fn world(&self) -> LaunchWorld {
        let game = self.clone();
        LaunchWorld {
            clock: Arc::new(FastClock {
                start: Timestamp::now(),
                nanos: AtomicU64::new(0),
            }),
            processes: Arc::new(move || Box::new(game.clone())),
            steam_running: Arc::new(|_| Ok(false)),
            timings: Timings::default(),
        }
    }

    fn exit(&self) {
        self.running.store(false, Ordering::SeqCst);
    }
}

impl Processes for FakeGame {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(false)
    }

    fn start(&mut self, step: &LaunchStep, _watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        self.steps.lock().unwrap().push(step.clone());
        self.running.store(true, Ordering::SeqCst);
        Ok(Box::new(FakeTracker {
            running: Arc::clone(&self.running),
        }))
    }
}

struct FakeTracker {
    running: Arc<AtomicBool>,
}

impl Tracker for FakeTracker {
    fn sample(&mut self) -> Result<Sample, PortError> {
        // A store's game: seen in its install folder, never in a tree of ours.
        Ok(Sample {
            tree: None,
            in_dirs: usize::from(self.running.load(Ordering::SeqCst)),
        })
    }
}

fn start_launching(
    s: &Setup,
    world: LaunchWorld,
) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let handle = thread::spawn(move || run_with_launch(&config, false, &flag, outside(), world));
    (stop, handle)
}

fn stop(daemon: (Arc<AtomicBool>, thread::JoinHandle<Outcome>)) {
    daemon.0.store(true, Ordering::Release);
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
}

/// Connects to the daemon in this process (retrying while it starts) and greets.
fn connect(s: &Setup) -> (Client, EventStream) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let program = std::env::current_exe().unwrap();
    let stream = loop {
        match Stream::connect(&s.config.channel, Duration::from_secs(2), &program) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("no daemon on the channel: {}", e.kind()),
        }
    };
    let (reader, writer, _closer) = stream.into_parts();
    let (client, events) =
        Client::new(StreamTransport::new(reader, writer, Limits::default())).unwrap();
    let hello = client.hello("asobia-test", "0").unwrap();
    assert!(hello.features.iter().any(|f| f == "game_actions"));
    (client, events)
}

fn list(client: &Client) -> Vec<GameSummary> {
    client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .games
}

fn list_hidden(client: &Client) -> Vec<GameSummary> {
    client
        .call::<LibraryList>(&LibraryListParams {
            include_hidden: Some(true),
            ..LibraryListParams::default()
        })
        .unwrap()
        .games
}

fn hidden(client: &Client, id: &str, hidden: bool) -> Result<NoResult, CallError> {
    client.call::<GameSetHidden>(&SetHiddenParams {
        game: GameId(id.into()),
        hidden,
    })
}

fn no_saves(client: &Client, id: &str, no_saves: bool) -> Result<NoResult, CallError> {
    client.call::<GameSetNoSaves>(&SetNoSavesParams {
        game: GameId(id.into()),
        no_saves,
    })
}

fn remove(client: &Client, id: &str) -> Result<NoResult, CallError> {
    client.call::<GameRemove>(&GameRef {
        game: GameId(id.into()),
    })
}

fn game(id: &str) -> GameRef {
    GameRef {
        game: GameId(id.into()),
    }
}

fn launch(id: &str, pre_snapshot: PreSnapshotPolicy) -> GameLaunchParams {
    GameLaunchParams {
        game: GameId(id.into()),
        pre_snapshot,
    }
}

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

/// What the events of a launch told, gathered as they come.
#[derive(Default)]
struct Heard {
    states: Vec<GameStateChanged>,
    jobs: Vec<JobProgress>,
}

impl Heard {
    /// Reads events until `done` says so, or panics after 20 s.
    fn until(&mut self, events: &EventStream, done: impl Fn(&Heard) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "the events never came; states so far: {:?}, jobs: {:?}",
                self.states,
                self.jobs
            );
            let Ok(event) = events.recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            let params = serde_json::Value::Object(event.params);
            match event.method.as_str() {
                "game.state" => self.states.push(serde_json::from_value(params).unwrap()),
                "job.progress" => self.jobs.push(serde_json::from_value(params).unwrap()),
                _ => {}
            }
        }
    }

    fn last_state(&self) -> Option<PlayState> {
        self.states.last().map(|s| s.state)
    }

    fn end_of(&self, job: &JobId) -> Option<&JobProgress> {
        self.jobs
            .iter()
            .find(|j| &j.job == job && j.state.is_final())
    }

    /// The launch states (everything but the final `idle`), as `copy` told them.
    fn copies_of_launch(&self) -> Vec<Option<bool>> {
        self.states
            .iter()
            .filter(|s| s.state != PlayState::Idle)
            .map(|s| s.copy)
            .collect()
    }
}

/// One page of one game, to see a cursor expire when the library changes.
fn page_of_one(client: &Client, cursor: Option<String>) -> Result<LibraryListResult, CallError> {
    client.call::<LibraryList>(&LibraryListParams {
        cursor,
        limit: Some(1),
        ..LibraryListParams::default()
    })
}

#[test]
fn games_are_hidden_listed_on_request_and_brought_back() {
    let s = setup("hidden");
    let daemon = start(&s);
    let (client, _events) = connect(&s);

    // The library holds both games of the fake Steam.
    let ids =
        |games: &[GameSummary]| -> Vec<String> { games.iter().map(|g| g.id.0.clone()).collect() };
    assert_eq!(ids(&list(&client)), ["steam-10", "steam-70"]);

    // A cursor of the listing as it is, for the hide that follows.
    let first = page_of_one(&client, None).unwrap();
    assert_eq!(first.games.len(), 1);
    assert!(first.next_cursor.is_some());

    // Hide one: it is out of the listing, and a listing that asks still
    // shows it, marked, so the window can offer to bring it back.
    hidden(&client, "steam-10", true).unwrap();
    assert_eq!(ids(&list(&client)), ["steam-70"]);
    let asked = list_hidden(&client);
    assert_eq!(ids(&asked), ["steam-10", "steam-70"]);
    assert!(asked[0].hidden && !asked[1].hidden);
    assert!(
        client
            .call::<GameGet>(&game("steam-10"))
            .unwrap()
            .game
            .hidden,
        "the page of a hidden game still answers"
    );

    // The listing that spans the change expires: its cursor's library
    // version is gone with the game that changed.
    assert_eq!(
        error_kind(page_of_one(&client, first.next_cursor.clone())),
        "library.cursor_expired"
    );

    // Bring it back, then the other way round: both are listed again, and
    // nothing is marked hidden.
    hidden(&client, "steam-10", false).unwrap();
    hidden(&client, "steam-70", true).unwrap();
    assert_eq!(ids(&list(&client)), ["steam-10"]);
    hidden(&client, "steam-70", false).unwrap();
    let back = list(&client);
    assert_eq!(ids(&back), ["steam-10", "steam-70"]);
    assert!(back.iter().all(|g| !g.hidden));
    assert!(list_hidden(&client).iter().all(|g| !g.hidden));

    // A game nobody has is unknown, whatever shape its id has.
    for odd in ["steam-999", "nope", ""] {
        assert_eq!(
            error_kind(hidden(&client, odd, true)),
            "library.unknown_game",
            "{odd}"
        );
        assert_eq!(
            error_kind(no_saves(&client, odd, true)),
            "library.unknown_game",
            "{odd}"
        );
        assert_eq!(
            error_kind(remove(&client, odd)),
            "library.unknown_game",
            "{odd}"
        );
    }
    stop(daemon);
}

#[test]
fn the_no_saves_choice_stops_the_copies_and_the_question_and_comes_back() {
    let s = setup("no-saves");
    // Rules the daemon knows: without the choice, a launch copies the saves.
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves"]);
    let fake = FakeGame::default();
    let daemon = start_launching(&s, fake.world());
    let (client, events) = connect(&s);
    let mut heard = Heard::default();

    // The choice turns the protection off, whatever the rules say.
    assert_eq!(
        list(&client)
            .iter()
            .find(|g| g.id.0 == "steam-10")
            .unwrap()
            .protection,
        Protection::Known
    );
    no_saves(&client, "steam-10", true).unwrap();
    let listed = list(&client)
        .into_iter()
        .find(|g| g.id.0 == "steam-10")
        .unwrap();
    assert_eq!(listed.protection, Protection::Off);
    assert!(!listed.hidden, "the choice hides nothing");

    // A launch with the default demand takes no copy and asks nothing: as
    // for a game played only with others.
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    fake.exit();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    let result: LaunchResult = serde_json::from_value(end.result.clone().unwrap()).unwrap();
    assert!(result.played_s > 0, "{result:?}");
    assert_eq!(
        result.after_complete, None,
        "no copy was taken after the game"
    );
    assert!(
        heard
            .copies_of_launch()
            .iter()
            .all(|copy| *copy == Some(false))
    );
    let saves = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots
        .len();
    assert_eq!(saves, 0, "the vault keeps no copy of it");

    // Taken back: the game returns to the daemon's own judgement, and the
    // next launch copies the saves again.
    no_saves(&client, "steam-10", false).unwrap();
    let listed = list(&client)
        .into_iter()
        .find(|g| g.id.0 == "steam-10")
        .unwrap();
    assert_ne!(listed.protection, Protection::Off);
    heard.states.clear();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    fake.exit();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    let result: LaunchResult = serde_json::from_value(end.result.clone().unwrap()).unwrap();
    assert_eq!(result.after_complete, Some(true), "{result:?}");
    assert!(
        heard
            .copies_of_launch()
            .iter()
            .filter(|copy| copy.is_some())
            .all(|copy| *copy == Some(true))
    );
    let saves: SavesListResult = client.call::<SavesList>(&game("steam-10")).unwrap();
    assert!(!saves.snapshots.is_empty(), "the copies are back");
    stop(daemon);
}

#[test]
fn a_game_added_by_hand_is_removed_and_a_stores_game_is_refused() {
    let s = setup("remove");
    let exe = write(
        &s.data.parent().unwrap().join("Games/Ember Saga/ember.exe"),
        red_game(Some("Ember Saga"), None),
    );
    let daemon = start(&s);
    let (client, _events) = connect(&s);

    let added = client
        .call::<LibraryAdd>(&AddParams {
            path: exe.clone(),
            title: "Ember Saga".into(),
            args: None,
            guess: None,
        })
        .unwrap()
        .game;
    assert_eq!(added.provider, "manual");
    assert!(list(&client).iter().any(|g| g.id == added.id));

    // A store's game is not the user's to remove.
    assert_eq!(
        error_kind(remove(&client, "steam-10")),
        "library.not_manual"
    );
    // The game added by hand goes: its entry leaves the games file.
    remove(&client, &added.id.0).unwrap();
    assert!(
        !list(&client).iter().any(|g| g.id == added.id),
        "out of the library"
    );
    assert!(
        !list_hidden(&client).iter().any(|g| g.id == added.id),
        "also out of a listing that asks for hidden games: its copies are gone"
    );
    let games = std::fs::read(s.data.join("games.json")).unwrap();
    assert!(!games.is_empty(), "the file is written whole");
    let file = asobia_provider_manual::games_file::GamesFile::from_json(&games).unwrap();
    assert!(!file.games.contains_key(&added.id.0));
    // A second removal knows it is gone.
    assert_eq!(
        error_kind(remove(&client, &added.id.0)),
        "library.unknown_game"
    );

    // The game's row stays for its saves, but hidden: bring one back from
    // the vault would show it again, the library does not.
    stop(daemon);
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let row = store
        .read(|r| r.game(&GameKey::new(added.id.0.clone()).unwrap()))
        .unwrap()
        .unwrap();
    assert!(row.hidden, "the row is marked hidden");
    store.close().unwrap();
}

#[test]
fn a_new_game_never_takes_a_removed_games_key() {
    // Titles without Latin letters all make the key `local-game`: a game
    // added after another was removed must not inherit its row (hidden, "no
    // saves") or its copies.
    let s = setup("readd");
    let games = s.data.parent().unwrap().join("Games");
    let first = write(&games.join("Ёлка/elka.exe"), red_game(Some("Ёлка"), None));
    let second = write(
        &games.join("Зайка/zaika.exe"),
        red_game(Some("Зайка"), None),
    );
    let daemon = start(&s);
    let (client, _events) = connect(&s);
    let add = |path: &str, title: &str| {
        client
            .call::<LibraryAdd>(&AddParams {
                path: path.to_owned(),
                title: title.into(),
                args: None,
                guess: None,
            })
            .unwrap()
            .game
    };

    let removed = add(&first, "Ёлка");
    no_saves(&client, &removed.id.0, true).unwrap();
    remove(&client, &removed.id.0).unwrap();

    let next = add(&second, "Зайка");
    assert_ne!(next.id, removed.id, "a key of its own");
    let listed = list(&client);
    let shown = listed.iter().find(|g| g.id == next.id);
    assert!(shown.is_some(), "in the library, not hidden: {listed:?}");
    assert!(
        shown.is_some_and(|g| !g.hidden && g.protection != Protection::Off),
        "nothing of the removed game: {shown:?}"
    );

    // The same game added again is a new game too.
    let again = add(&first, "Ёлка");
    assert_ne!(again.id, removed.id);
    assert!(list(&client).iter().any(|g| g.id == again.id));
    stop(daemon);
}
