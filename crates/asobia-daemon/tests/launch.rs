//! `game.launch` and `jobs.cancel` against a fake Steam folder, over the real channel,
//! with the real pipeline, store and vault, but fake processes and a fast clock.
//!
//! Nothing is ever started: the processes port of these tests records the step it is
//! asked to run (Steam's `-silent steam://rungameid/<id>`) and plays a game that runs
//! until the test lets it exit. The clock moves as fast as the pipeline sleeps (a poll
//! of 2 s takes a millisecond), so a session of minutes takes a fraction of a second.
//! Each test has a channel of its own (never the user's) and a data folder, a vault and a
//! Steam folder in a temporary folder.
//!
//! The fake Steam: app 10 "Fake Ten" installed (its folder holds `saves/slot1.sav`), app
//! 70 "Fake Seventy" not installed but played (so the library lists it), and Steam's
//! program (`steam.exe`, `steam.sh`) as a file that is never run, unless a test leaves it
//! out.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::LaunchStep;
use asobia_core::launch::{Clock, PortError, Processes, Sample, Timings, Tracker, Watch};
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with_launch,
};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_steam::test_support::{Node, app, file, tree, with_categories, with_ufs_tree};
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::events::{GameStateChanged, JobProgress, JobState};
use asobia_rpc::methods::jobs::{JobId, JobRef, JobsCancel};
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, LaunchResult, PreSnapshotPolicy};
use asobia_rpc::methods::library::{
    GameGet, GameSummary, LibraryList, LibraryListParams, PlayState, Protection,
};
use asobia_rpc::methods::saves::{
    LocationSource, LocationsFrom, PinParams, RestoreParams, RestoreTarget, SavesList,
    SavesLocations, SavesOverview, SavesPin, SavesRestore, SavesRestorePlan, SavesSnapshot,
    SavesUndo, SnapshotKind as WireKind, SnapshotParams,
};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, StreamTransport};
use asobia_saves::{GameKey, SaveRule, SnapshotKind, Vault};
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

/// A game that runs from the moment its step is "run" until [`FakeGame::exit`]. Only
/// records the step; starts nothing.
#[derive(Clone, Default)]
struct FakeGame {
    running: Arc<AtomicBool>,
    steps: Arc<Mutex<Vec<LaunchStep>>>,
    /// Steam's console log: when set, "running" the step writes Steam's refusal there
    /// (the signed-in account does not own the game) and the game never runs.
    refused_in: Option<PathBuf>,
    /// Whether "Steam runs" for a restore's question (D27); never a real process.
    steam_runs: Arc<AtomicBool>,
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
            steam_running: {
                let runs = Arc::clone(&self.steam_runs);
                Arc::new(move |_| Ok(runs.load(Ordering::SeqCst)))
            },
            timings: Timings::default(),
        }
    }

    fn exit(&self) {
        self.running.store(false, Ordering::SeqCst);
    }

    fn steps(&self) -> Vec<LaunchStep> {
        self.steps.lock().unwrap().clone()
    }
}

impl Processes for FakeGame {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(false)
    }

    fn start(&mut self, step: &LaunchStep, _watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        self.steps.lock().unwrap().push(step.clone());
        if let Some(log) = &self.refused_in {
            use std::io::Write as _;
            let mut file = std::fs::OpenOptions::new().append(true).open(log).unwrap();
            file.write_all(
                b"[2026-11-27 01:08:25] GameAction [AppID 10, ActionID 2] : LaunchApp failed with AppError_5 with \"\"\n",
            )
            .unwrap();
            return Ok(Box::new(FakeTracker {
                running: Arc::new(AtomicBool::new(false)),
            }));
        }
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

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

/// The fake Steam folder under `root` (see the module docs).
fn fake_steam(root: &Path, with_program: bool) -> PathBuf {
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
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"10\"\n{\n\"LastPlayed\"\t\"1700000000\"\n\"Playtime\"\t\"1\"\n}\n\
         \"70\"\n{\n\"LastPlayed\"\t\"1700000300\"\n\"Playtime\"\t\"0\"\n}\n}\n}\n}\n}\n}\n",
    );
    if with_program {
        // Never run: the processes of these tests start nothing.
        write(&steam.join("steam.exe"), b"not a program");
        write(&steam.join("steam.sh"), b"not a program");
    }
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
        "asobia-test-l-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

struct Setup {
    _root: tempfile::TempDir,
    data: PathBuf,
    steam: PathBuf,
    config: Config,
}

fn setup(tag: &str, with_program: bool) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path(), with_program);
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
        steam,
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

fn start(s: &Setup, world: LaunchWorld) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let outside = Outside {
        opener: Arc::new(Nothing),
        fetch: Arc::new(Nothing),
        quiet: Arc::new(NoQuiet),
    };
    let handle = thread::spawn(move || run_with_launch(&config, false, &flag, outside, world));
    (stop, handle)
}

fn stop(stop: &AtomicBool, daemon: thread::JoinHandle<Outcome>) {
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

/// Connects to the daemon in this process (retrying while it starts) and greets.
fn connect(channel: &ChannelName) -> (Client, EventStream) {
    let deadline = Instant::now() + Duration::from_secs(10);
    let program = std::env::current_exe().unwrap();
    let stream = loop {
        match Stream::connect(channel, Duration::from_secs(2), &program) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => thread::sleep(Duration::from_millis(20)),
            Err(e) => panic!("no daemon on the channel: {}", e.kind()),
        }
    };
    let (reader, writer, _closer) = stream.into_parts();
    let (client, events) =
        Client::new(StreamTransport::new(reader, writer, Limits::default())).unwrap();
    client.hello("asobia-test", "0").unwrap();
    (client, events)
}

fn launch(id: &str, pre_snapshot: PreSnapshotPolicy) -> GameLaunchParams {
    GameLaunchParams {
        game: GameId(id.into()),
        pre_snapshot,
    }
}

fn game(id: &str) -> GameRef {
    GameRef {
        game: GameId(id.into()),
    }
}

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

fn listed(client: &Client, id: &str) -> GameSummary {
    client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .games
        .into_iter()
        .find(|g| g.id.0 == id)
        .unwrap()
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
            assert!(Instant::now() < deadline, "the events never came");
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

    /// The play states in order, without repeats.
    fn path(&self) -> Vec<PlayState> {
        let mut path: Vec<PlayState> = Vec::new();
        for state in &self.states {
            if path.last() != Some(&state.state) {
                path.push(state.state);
            }
        }
        path
    }
}

#[test]
fn a_game_with_save_rules_gets_a_copy_before_and_after_and_its_play_time() {
    let s = setup("copies", true);
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves"]);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();

    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    assert_eq!(
        client.call::<GameGet>(&game("steam-10")).unwrap().state,
        PlayState::Running
    );
    assert_eq!(listed(&client, "steam-10").state, PlayState::Running);
    assert_eq!(listed(&client, "steam-70").state, PlayState::Idle);
    assert_eq!(
        error_kind(client.call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))),
        "launch.already_running",
        "one launch of a game at a time"
    );
    // Steam's plan, recorded and never run.
    match fake.steps().as_slice() {
        [LaunchStep::ClientCommand { client, args }] => {
            assert!(
                client.as_str().ends_with("steam.exe") || client.as_str().ends_with("steam.sh")
            );
            assert_eq!(
                args,
                &["-silent".to_owned(), "steam://rungameid/10".to_owned()]
            );
        }
        other => panic!("not Steam's plan: {other:?}"),
    }

    // Some minutes of play, in a fraction of a second.
    thread::sleep(Duration::from_millis(150));
    fake.exit();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.operation, "game.launch");
    let result: LaunchResult = serde_json::from_value(end.result.clone().unwrap()).unwrap();
    assert!(result.played_s > 0, "{result:?}");
    assert_eq!(result.after_complete, Some(true));
    assert!(!result.game_may_still_run);
    assert_eq!(
        heard.path(),
        [
            PlayState::Launching,
            PlayState::Running,
            PlayState::Exiting,
            PlayState::Idle
        ]
    );
    let idle = heard.states.last().unwrap();
    assert!(idle.session.is_none());
    // Every state of the launch says that it takes copies (protocol 1.6).
    let launch_states = &heard.states[..heard.states.len() - 1];
    assert!(
        launch_states.iter().all(|s| s.copy == Some(true)),
        "{launch_states:?}"
    );
    assert_eq!(idle.copy, None);
    // Steam counted a minute; Asobia's own count is larger now and shown.
    assert!(idle.playtime_s.unwrap() >= result.played_s);
    assert_eq!(idle.playtime_s, Some(result.playtime_s));
    let ten = listed(&client, "steam-10");
    assert_eq!(
        (ten.state, ten.playtime_s),
        (PlayState::Idle, result.playtime_s)
    );
    assert!(ten.last_played.is_some());
    client.close();
    stop(&stop_flag, daemon);

    // The copies before and after, in the vault of the data folder.
    let vault = Vault::open(&s.data.join("vault")).unwrap();
    let key = GameKey::new("steam-10").unwrap();
    let kinds: Vec<SnapshotKind> = vault
        .list_game_manifests(&key)
        .unwrap()
        .iter()
        .map(|m| vault.read_manifest(m).unwrap().kind)
        .collect();
    assert_eq!(kinds, [SnapshotKind::PreLaunch, SnapshotKind::PostExit]);
    // The session row is closed with the time played.
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let sessions = store.read(|r| r.sessions_of_game(&key)).unwrap();
    assert_eq!(sessions.len(), 1);
    assert!(sessions[0].ended_at.is_some());
    assert_eq!(sessions[0].played_s, result.played_s);
    store.close().unwrap();
    // The game's folder is as the game left it, and the lock is free again.
    assert!(
        s.steam
            .join("steamapps/common/Fake Ten/saves/slot1.sav")
            .is_file()
    );
    assert!(asobia_launch_host::take_game_lock(&s.data, &key).is_ok());
}

/// App 10 with a Steam Cloud setup: Auto-Cloud files in its install folder and
/// Steam's storage API folder of account 1001 (made-up data).
fn with_steam_cloud(s: &Setup) {
    let entry = tree(vec![
        ("root", Node::Str("gameinstall".into())),
        ("path", Node::Str("saves".into())),
        ("pattern", Node::Str("*.sav".into())),
    ]);
    let ufs = vec![
        ("quota", Node::I32(1_000_000)),
        ("maxnumfiles", Node::I32(10)),
        ("savefiles", tree(vec![("0", entry)])),
    ];
    write(
        &s.steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[
                with_ufs_tree(app(10, "Fake Ten", "Game"), ufs),
                app(70, "Fake Seventy", "Game"),
            ],
        ),
    );
    write(
        &s.steam.join("userdata/1001/10/remote/profile.dat"),
        "cloud data",
    );
}

#[test]
fn a_steam_game_without_rules_is_copied_where_steam_cloud_keeps_its_files() {
    let s = setup("cloud", true);
    with_steam_cloud(&s);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    fake.exit();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    client.close();
    stop(&stop_flag, daemon);

    let vault = Vault::open(&s.data.join("vault")).unwrap();
    let key = GameKey::new("steam-10").unwrap();
    let manifests = vault.list_game_manifests(&key).unwrap();
    let before = vault.read_manifest(&manifests[0]).unwrap();
    assert_eq!(before.kind, SnapshotKind::PreLaunch);
    assert!(before.complete, "{:?}", before.skipped);
    let mut found: Vec<(String, String)> = before
        .entries
        .iter()
        .map(|e| (e.root.as_str().to_owned(), e.path.as_str().to_owned()))
        .collect();
    found.sort();
    assert_eq!(
        found,
        [
            ("base".to_owned(), "saves/slot1.sav".to_owned()),
            (
                "root".to_owned(),
                "userdata/1001/10/remote/profile.dat".to_owned()
            ),
        ]
    );
}

/// Waits for the end of a job and returns it.
fn job_end(heard: &mut Heard, events: &EventStream, job: &JobId) -> JobProgress {
    heard.until(events, |h| h.end_of(job).is_some());
    heard.end_of(job).unwrap().clone()
}

#[test]
fn the_saves_page_lists_copies_pins_them_and_puts_one_back_undoably() {
    let s = setup("restore", true);
    with_steam_cloud(&s);
    let save = s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav");
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ten = GameId("steam-10".into());

    // Where the saves are, and who says so.
    let places = client.call::<SavesLocations>(&game("steam-10")).unwrap();
    assert_eq!(places.from, LocationsFrom::Guessed);
    let rules: Vec<&str> = places.rules.iter().map(|r| r.rule.as_str()).collect();
    assert_eq!(
        rules,
        [
            "<root>/userdata/<storeUserId>/<storeGameId>/remote",
            "<base>/saves/*.sav"
        ]
    );
    assert!(
        places
            .rules
            .iter()
            .all(|r| r.sources == [LocationSource::SteamCloud])
    );
    assert_eq!(
        client.call::<SavesOverview>(&NoParams {}).unwrap().games,
        []
    );

    // One launch: a copy before, then the game changes its save, a copy after.
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    std::fs::write(&save, "level 2").unwrap();
    fake.exit();
    assert_eq!(
        job_end(&mut heard, &events, &ticket.job).state,
        JobState::Done
    );

    let overview = client.call::<SavesOverview>(&NoParams {}).unwrap();
    assert_eq!(overview.games.len(), 1);
    assert_eq!(
        (overview.games[0].game.clone(), overview.games[0].copies),
        (ten.clone(), 2)
    );
    let list = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots;
    let kinds: Vec<_> = list.iter().map(|c| c.kind).collect();
    assert_eq!(
        kinds,
        [WireKind::PostExit, WireKind::PreLaunch],
        "newest first"
    );
    let before = list[1].id.clone();

    // Pin and unpin.
    let pin = |pinned| PinParams {
        game: ten.clone(),
        snapshot: before.clone(),
        pinned,
    };
    client.call::<SavesPin>(&pin(true)).unwrap();
    assert!(
        client
            .call::<SavesList>(&game("steam-10"))
            .unwrap()
            .snapshots[1]
            .pinned
    );
    client.call::<SavesPin>(&pin(false)).unwrap();
    assert!(
        !client
            .call::<SavesList>(&game("steam-10"))
            .unwrap()
            .snapshots[1]
            .pinned
    );

    // Back to the copy before the launch.
    let target = RestoreTarget {
        game: ten.clone(),
        snapshot: before.clone(),
    };
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.replace, 1, "{plan:?}");
    assert_eq!(plan.changes[0].path, "saves/slot1.sav");
    // Steam is "closed" and its cloud file did not change: nothing to say about it.
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    assert_eq!(plan.totals.unchanged, 1, "the cloud file");
    // A plan whose files changed since is refused.
    std::fs::write(&save, "level 3").unwrap();
    let stale = client
        .call::<SavesRestore>(&RestoreParams {
            game: ten.clone(),
            snapshot: before.clone(),
            plan: plan.plan.clone(),
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &stale.job);
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(end.error.unwrap().kind, "saves.plan_changed");
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 3");
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    let done = client
        .call::<SavesRestore>(&RestoreParams {
            game: ten.clone(),
            snapshot: before.clone(),
            plan: plan.plan,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &done.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.operation, "saves.restore");
    assert_eq!(end.result.unwrap()["partial"], false);
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 1");

    // Undo gives the files of just before the restore back.
    let undo = client.call::<SavesUndo>(&game("steam-10")).unwrap();
    let end = job_end(&mut heard, &events, &undo.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 3");
    let kinds: Vec<_> = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots
        .iter()
        .map(|c| c.kind)
        .collect();
    assert_eq!(
        kinds.iter().filter(|k| **k == WireKind::PreRestore).count(),
        2
    );

    assert_eq!(
        error_kind(client.call::<SavesList>(&game("steam-99"))),
        "library.unknown_game"
    );
    client.close();
    stop(&stop_flag, daemon);
}

/// D27: a Steam game's cloud folder is put back only while Steam is closed. While it runs,
/// the rest is put back, the plan and the job's end say how many files wait, and the same
/// copy put back again once Steam is closed brings them back too.
#[test]
fn steam_clouds_files_wait_while_steam_runs_and_come_back_once_it_is_closed() {
    let s = setup("cloud-restore", true);
    with_steam_cloud(&s);
    let save = s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav");
    let cloud = s.steam.join("userdata/1001/10/remote/profile.dat");
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ten = GameId("steam-10".into());

    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    std::fs::write(&save, "level 2").unwrap();
    std::fs::write(&cloud, "cloud, later").unwrap();
    fake.exit();
    assert_eq!(
        job_end(&mut heard, &events, &ticket.job).state,
        JobState::Done
    );
    let list = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots;
    let before = list[1].id.clone();
    let target = RestoreTarget {
        game: ten.clone(),
        snapshot: before.clone(),
    };

    // Steam runs: the cloud file waits, the plan says so.
    fake.steam_runs.store(true, Ordering::SeqCst);
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.replace, 1, "{plan:?}");
    let waiting = plan
        .warnings
        .iter()
        .find(|w| w.kind == "saves.waiting_for_steam")
        .unwrap_or_else(|| panic!("{:?}", plan.warnings));
    assert_eq!(waiting.params["files"], 1);
    let done = client
        .call::<SavesRestore>(&RestoreParams {
            game: ten.clone(),
            snapshot: before.clone(),
            plan: plan.plan,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &done.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.result.unwrap()["waiting_for_steam"], 1);
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 1");
    assert_eq!(std::fs::read_to_string(&cloud).unwrap(), "cloud, later");

    // Steam closed: the same copy again brings the cloud file back.
    fake.steam_runs.store(false, Ordering::SeqCst);
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.replace, 1, "{plan:?}");
    assert_eq!(plan.changes[0].root, "root");
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    let done = client
        .call::<SavesRestore>(&RestoreParams {
            game: ten.clone(),
            snapshot: before,
            plan: plan.plan,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &done.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.result.unwrap()["waiting_for_steam"], 0);
    assert_eq!(std::fs::read_to_string(&cloud).unwrap(), "cloud data");

    // Undo takes the cloud file back too (Steam still closed).
    let undo = client.call::<SavesUndo>(&game("steam-10")).unwrap();
    let end = job_end(&mut heard, &events, &undo.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(std::fs::read_to_string(&cloud).unwrap(), "cloud, later");
    client.close();
    stop(&stop_flag, daemon);
}

/// One launch of app 10 with a save written while it runs: two copies (before, after).
fn play_once(
    client: &Client,
    events: &EventStream,
    heard: &mut Heard,
    fake: &FakeGame,
    save: &Path,
) {
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(events, |h| h.last_state() == Some(PlayState::Running));
    std::fs::write(save, "level 2").unwrap();
    fake.exit();
    assert_eq!(job_end(heard, events, &ticket.job).state, JobState::Done);
}

/// `saves.snapshot`: refused while the game runs; a copy of kind "manual" with its label;
/// none when nothing changed since the newest copy.
#[test]
fn a_copy_on_request_is_made_with_its_label_and_never_while_the_game_runs() {
    let s = setup("snapshot", true);
    with_steam_cloud(&s);
    let save = s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav");
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ten = GameId("steam-10".into());
    let ask = |label: Option<&str>| SnapshotParams {
        game: ten.clone(),
        label: label.map(str::to_owned),
    };

    // While Asobia follows the game: refused at once.
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    assert_eq!(
        error_kind(client.call::<SavesSnapshot>(&ask(None))),
        "saves.game_running"
    );
    std::fs::write(&save, "level 2").unwrap();
    fake.exit();
    assert_eq!(
        job_end(&mut heard, &events, &ticket.job).state,
        JobState::Done
    );

    // The files changed since the copy after the session? No: nothing to copy.
    let same = client.call::<SavesSnapshot>(&ask(Some("again"))).unwrap();
    let end = job_end(&mut heard, &events, &same.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.operation, "saves.snapshot");
    assert_eq!(end.result.unwrap()["snapshot"], serde_json::Value::Null);

    std::fs::write(&save, "level 3").unwrap();
    let made = client
        .call::<SavesSnapshot>(&ask(Some("before the boss")))
        .unwrap();
    let end = job_end(&mut heard, &events, &made.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    let result = end.result.unwrap();
    assert_eq!(result["snapshot"]["kind"], "manual");
    assert_eq!(result["snapshot"]["label"], "before the boss");
    let newest = &client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots[0];
    assert_eq!(
        (newest.kind, newest.label.as_deref()),
        (WireKind::Manual, Some("before the boss"))
    );
    assert_eq!(
        error_kind(client.call::<SavesSnapshot>(&ask(Some("bad\u{7}label")))),
        "rpc.invalid_params"
    );
    assert_eq!(
        error_kind(client.call::<SavesSnapshot>(&SnapshotParams {
            game: GameId("steam-99".into()),
            label: None
        })),
        "library.unknown_game"
    );
    client.close();
    stop(&stop_flag, daemon);
}

/// `saves.snapshot` with every save gone (the game's own folder and Steam Cloud's): the job
/// fails with `saves.no_saves_found` and no empty copy is kept. Found on the author's library,
/// 03.12.2026: a game not installed got a copy of 0 files, announced as made.
#[test]
fn a_copy_on_request_with_no_save_file_is_refused_not_kept_empty() {
    let s = setup("nosaves", true);
    with_steam_cloud(&s);
    std::fs::remove_file(s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav")).unwrap();
    std::fs::remove_file(s.steam.join("userdata/1001/10/remote/profile.dat")).unwrap();
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let asked = client
        .call::<SavesSnapshot>(&SnapshotParams {
            game: GameId("steam-10".into()),
            label: None,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &asked.job);
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(
        end.error.map(|e| e.kind),
        Some("saves.no_saves_found".to_owned())
    );
    assert!(
        client
            .call::<SavesList>(&game("steam-10"))
            .unwrap()
            .snapshots
            .is_empty()
    );
    client.close();
    stop(&stop_flag, daemon);
}

/// A restore cut off by a crash leaves its journal in the vault. The daemon settles it
/// at start (after the first scan), so the game is never left refused.
#[test]
fn an_unfinished_restore_is_settled_when_the_daemon_starts() {
    let s = setup("recover", true);
    with_steam_cloud(&s);
    let save = s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav");
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    play_once(&client, &events, &mut heard, &fake, &save);
    client.close();
    stop(&stop_flag, daemon);

    // A journal as a restore writes it before it makes anything (`docs/spec/restore.md`,
    // "The journal"), naming the two copies; nothing was made yet.
    let vault_dir = s.data.join("vault");
    let key = GameKey::new("steam-10").unwrap();
    let ids: Vec<String> = {
        let vault = Vault::open(&vault_dir).unwrap();
        vault
            .list_game_manifests(&key)
            .unwrap()
            .iter()
            .map(|m| vault.read_manifest(m).unwrap().id.to_string())
            .collect()
    };
    let op = uuid::Uuid::now_v7();
    let journal = serde_json::json!({
        "format": 1, "op": op.to_string(), "game": "steam-10",
        "target": ids[0], "pre_restore": ids[1], "state": "staging",
        "roots": {"base": {"resolved": "<base>"}},
        "steps": [{"action": "add", "root": "base", "path": "saves/slot2.sav",
                   "new": format!("b3:{}", "0".repeat(64))}]
    });
    let folder = vault_dir.join("restores").join("steam-10");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join(format!("{op}.json")),
        serde_json::to_vec(&journal).unwrap(),
    )
    .unwrap();
    assert_eq!(
        Vault::open(&vault_dir)
            .unwrap()
            .pending_restores()
            .unwrap()
            .len(),
        1
    );

    let (stop_flag, daemon) = start(&s, fake.world());
    let log = s.data.join("logs").join("daemon.log");
    let deadline = Instant::now() + Duration::from_secs(10);
    while !std::fs::read_to_string(&log)
        .unwrap_or_default()
        .contains("an unfinished restore was looked at: Cleared")
    {
        assert!(
            Instant::now() < deadline,
            "the daemon never settled the restore"
        );
        thread::sleep(Duration::from_millis(50));
    }
    stop(&stop_flag, daemon);
    assert!(
        Vault::open(&vault_dir)
            .unwrap()
            .pending_restores()
            .unwrap()
            .is_empty()
    );
    assert!(!folder.join(format!("{op}.json")).exists());
}

/// A narrower rule leaves a file from the old copy outside the current scan. The
/// preview and the completed job must agree, and the excluded file must survive.
#[test]
fn a_partial_restore_is_reported_even_when_the_job_succeeds() {
    let s = setup("partial-restore", true);
    let dir = s.steam.join("steamapps/common/Fake Ten/saves");
    let other = dir.join("slot2.sav");
    std::fs::write(&other, "old").unwrap();
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves/*.sav"]);
    let (flag, daemon) = start(&s, FakeGame::default().world());
    let (client, events) = connect(&s.config.channel);
    let ten = GameId("steam-10".into());
    let made = client
        .call::<SavesSnapshot>(&SnapshotParams {
            game: ten.clone(),
            label: None,
        })
        .unwrap();
    let end = job_end(&mut Heard::default(), &events, &made.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    let copy = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots[0]
        .clone();
    assert_eq!(copy.files, 2);
    client.close();
    stop(&flag, daemon);

    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves/slot1.sav"]);
    std::fs::write(dir.join("slot1.sav"), "level 2").unwrap();
    std::fs::write(&other, "new").unwrap();
    let (flag, daemon) = start(&s, FakeGame::default().world());
    let (client, events) = connect(&s.config.channel);
    let target = RestoreTarget {
        game: ten,
        snapshot: copy.id,
    };
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.replace, 1);
    assert!(
        plan.warnings
            .iter()
            .any(|w| w.kind == "saves.not_restored" && w.params["files"] == 1)
    );
    let job = client
        .call::<SavesRestore>(&RestoreParams {
            game: target.game,
            snapshot: target.snapshot,
            plan: plan.plan,
        })
        .unwrap();
    let end = job_end(&mut Heard::default(), &events, &job.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(end.result.unwrap()["partial"], true);
    assert_eq!(
        std::fs::read_to_string(dir.join("slot1.sav")).unwrap(),
        "level 1"
    );
    assert_eq!(std::fs::read_to_string(other).unwrap(), "new");
    client.close();
    stop(&flag, daemon);
}

/// The game's folder moves between the plan and the restore (the store's files now name
/// another folder, as Epic's manifest does after a move): the plan "add this file" reads
/// the same in both folders, but the user said yes to the first. The token is refused and
/// nothing is written to the new folder.
#[test]
fn a_restore_whose_game_folder_moved_since_the_plan_is_refused() {
    let s = setup("moved", true);
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves/*.sav"]);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ten = GameId("steam-10".into());

    let made = client
        .call::<SavesSnapshot>(&SnapshotParams {
            game: ten.clone(),
            label: None,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &made.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    let copy = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots[0]
        .id
        .clone();
    let old_save = s.steam.join("steamapps/common/Fake Ten/saves/slot1.sav");
    std::fs::remove_file(&old_save).unwrap();
    let target = RestoreTarget {
        game: ten.clone(),
        snapshot: copy.clone(),
    };
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.add, 1, "{plan:?}");

    // The game moves: Steam's manifest names another folder, which has no save either.
    let moved = s.steam.join("steamapps/common/Fake Ten Moved");
    std::fs::create_dir_all(&moved).unwrap();
    write(
        &s.steam.join("steamapps/appmanifest_10.acf"),
        "\"AppState\"\n{\n\t\"appid\"\t\t\"10\"\n\t\"name\"\t\t\"Fake Ten\"\n\
         \t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"Fake Ten Moved\"\n\t\"SizeOnDisk\"\t\t\"1000\"\n}\n",
    );
    let again = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(
        (again.totals.add, &again.changes),
        (1, &plan.changes),
        "the same plan in the new folder"
    );
    assert_ne!(again.plan, plan.plan, "but another token");

    let stale = client
        .call::<SavesRestore>(&RestoreParams {
            game: ten.clone(),
            snapshot: copy,
            plan: plan.plan.clone(),
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &stale.job);
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(end.error.unwrap().kind, "saves.plan_changed");
    assert!(!moved.join("saves/slot1.sav").exists());
    assert!(!old_save.exists());
    client.close();
    stop(&stop_flag, daemon);
}

/// A game no longer in the library (uninstalled, never played here) still has its copies
/// in the vault: the Saves page lists them, and they can be put back when the game's
/// rules are known.
#[test]
fn copies_of_a_game_no_longer_in_the_library_can_be_put_back() {
    let s = setup("gone", true);
    // Saves in Steam's own folder (`<root>`), which the daemon still finds after the
    // game left Steam. Saves in the game's folder (`<base>`) cannot be put back then:
    // the daemon takes `<base>` only from Steam's own files (`trust.rs`), and those no
    // longer name the game.
    let save = s.steam.join("userdata/1001/10/remote/slot1.sav");
    write(&save, "level 1");
    add_rules(
        &s,
        "steam-10",
        "Fake Ten",
        &["<root>/userdata/1001/10/remote/*.sav"],
    );
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    play_once(&client, &events, &mut heard, &fake, &save);
    client.close();
    stop(&stop_flag, daemon);

    // Steam no longer has it: no manifest, no library entry, no play time here.
    std::fs::remove_file(s.steam.join("steamapps/appmanifest_10.acf")).unwrap();
    let escaped = s.steam.to_str().unwrap().replace('\\', "\\\\");
    write(
        &s.steam.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{escaped}\"\n\
             \t\t\"apps\"\n\t\t{{\n\t\t}}\n\t}}\n}}\n"
        ),
    );
    write(
        &s.steam.join("userdata/1001/config/localconfig.vdf"),
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"70\"\n{\n\"LastPlayed\"\t\"1700000300\"\n\"Playtime\"\t\"0\"\n}\n}\n}\n}\n}\n}\n",
    );

    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let listed = client
        .call::<LibraryList>(&LibraryListParams {
            cursor: None,
            limit: None,
            include_hidden: None,
        })
        .unwrap();
    assert!(
        listed.games.iter().all(|g| g.id.0 != "steam-10"),
        "the library still shows it"
    );
    let overview = client.call::<SavesOverview>(&NoParams {}).unwrap();
    assert!(overview.games.iter().any(|g| g.game.0 == "steam-10"));
    let copies = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots;
    assert_eq!(copies.len(), 2);
    let target = RestoreTarget {
        game: GameId("steam-10".into()),
        snapshot: copies[1].id.clone(),
    };
    let plan = client.call::<SavesRestorePlan>(&target).unwrap();
    assert_eq!(plan.totals.replace, 1, "{plan:?}");
    let done = client
        .call::<SavesRestore>(&RestoreParams {
            game: target.game.clone(),
            snapshot: target.snapshot.clone(),
            plan: plan.plan,
        })
        .unwrap();
    let end = job_end(&mut heard, &events, &done.job);
    assert_eq!(end.state, JobState::Done, "{:?}", end.error);
    assert_eq!(std::fs::read_to_string(&save).unwrap(), "level 1");
    // A game that was never anywhere stays unknown.
    assert_eq!(
        error_kind(client.call::<SavesList>(&game("steam-99"))),
        "library.unknown_game"
    );
    client.close();
    stop(&stop_flag, daemon);
}

#[test]
fn unknown_save_paths_ask_first_and_cancelling_never_ends_the_game() {
    let s = setup("unknown", true);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();

    // No Steam game has save rules yet: the window must ask.
    assert_eq!(
        error_kind(client.call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))),
        "launch.unknown_save_paths"
    );
    assert!(fake.steps().is_empty(), "nothing started");
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    client
        .call::<JobsCancel>(&JobRef {
            job: ticket.job.clone(),
        })
        .unwrap();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    assert_eq!(
        heard.end_of(&ticket.job).unwrap().state,
        JobState::Cancelled
    );
    assert_eq!(heard.last_state(), Some(PlayState::Idle));
    assert!(fake.running.load(Ordering::SeqCst), "the game still runs");
    assert_eq!(
        error_kind(client.call::<JobsCancel>(&JobRef { job: ticket.job })),
        "jobs.unknown_job"
    );
    assert_eq!(listed(&client, "steam-10").state, PlayState::Idle);
    // Without a copy the states say so: the window must not claim one is made.
    let launch_states: Vec<_> = heard
        .states
        .iter()
        .filter(|s| s.state != PlayState::Idle)
        .collect();
    assert!(!launch_states.is_empty());
    assert!(
        launch_states.iter().all(|s| s.copy == Some(false)),
        "{launch_states:?}"
    );
    client.close();
    stop(&stop_flag, daemon);
    // No copy at all: the user said so.
    assert!(!s.data.join("vault").join("VAULT").exists());
}

/// A game played only with others (Steam's categories: multiplayer, no single-player)
/// with no save rules starts at once, without the question and without a copy; its card
/// says it is an online game (the author, 27.11.2026).
#[test]
fn an_online_only_game_starts_without_asking_about_a_copy() {
    let s = setup("online-only", true);
    write(
        &s.steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[
                with_categories(app(10, "Fake Ten", "Game"), &[1, 49]),
                app(70, "Fake Seventy", "Game"),
            ],
        ),
    );
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();

    assert_eq!(listed(&client, "steam-10").protection, Protection::Online);
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Required))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    let launch_states: Vec<_> = heard
        .states
        .iter()
        .filter(|s| s.state != PlayState::Idle)
        .collect();
    assert!(
        launch_states.iter().all(|s| s.copy == Some(false)),
        "{launch_states:?}"
    );
    client
        .call::<JobsCancel>(&JobRef {
            job: ticket.job.clone(),
        })
        .unwrap();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    client.close();
    stop(&stop_flag, daemon);
    assert!(!s.data.join("vault").join("VAULT").exists());
}

/// The author's first failed Steam launch: the game was installed, but the account
/// signed in to Steam did not own it. Steam said so in its console log within the
/// second; the launch now ends then, with the reason, instead of waiting five minutes
/// and saying that the game never showed up.
#[test]
fn a_game_steam_refuses_fails_at_once_with_the_reason() {
    let s = setup("refused-by-steam", true);
    let log = s.steam.join("logs/console_log.txt");
    write(
        &log,
        "[2026-11-27 01:07:23] GameAction [AppID 10, ActionID 1] : LaunchApp changed task to Completed with \"\"\n",
    );
    let fake = FakeGame {
        refused_in: Some(log),
        ..FakeGame::default()
    };
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(end.game, Some(GameId("steam-10".into())));
    let error = end.error.clone().unwrap();
    assert_eq!(error.kind, "launch.store_refused");
    assert_eq!(error.params["reason"], "not_owned");
    assert_eq!(heard.last_state(), Some(PlayState::Idle));
    assert!(!heard.path().contains(&PlayState::Running));
    assert_eq!(listed(&client, "steam-10").state, PlayState::Idle);
    client.close();
    stop(&stop_flag, daemon);
}

#[test]
fn what_cannot_launch_is_refused_at_once() {
    let s = setup("refused", true);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, _events) = connect(&s.config.channel);
    let skip = |id: &str| client.call::<GameLaunch>(&launch(id, PreSnapshotPolicy::Skip));
    assert_eq!(error_kind(skip("steam-99")), "library.unknown_game");
    assert_eq!(
        error_kind(skip("steam-70")),
        "launch.not_launchable",
        "not installed"
    );
    assert_eq!(
        error_kind(client.call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Unknown))),
        "rpc.invalid_params",
        "a demand the daemon does not know is never read as a weaker one"
    );
    // Another program (a restore, `asobia launch`) holds the game.
    let key = GameKey::new("steam-10").unwrap();
    let held = asobia_launch_host::take_game_lock(&s.data, &key).unwrap();
    let busy = skip("steam-10");
    assert_eq!(error_kind(busy), "launch.busy");
    drop(held);
    assert!(fake.steps().is_empty(), "nothing started");
    client.close();
    stop(&stop_flag, daemon);
}

#[test]
fn a_launch_without_steams_program_fails_in_words() {
    let s = setup("nosteam", false);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let end = heard.end_of(&ticket.job).unwrap();
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(
        end.error.as_ref().map(|e| e.kind.as_str()),
        Some("launch.store_not_found")
    );
    assert_eq!(heard.last_state(), Some(PlayState::Idle));
    assert!(fake.steps().is_empty(), "nothing started");
    client.close();
    stop(&stop_flag, daemon);
}

/// Processes that panic when asked to start anything: a bug inside a launch.
struct Broken;

impl Processes for Broken {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(false)
    }

    fn start(&mut self, _step: &LaunchStep, _watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        panic!("a bug in the processes port (this test's own)");
    }
}

/// Red team: a launch thread that panicked kept the game's slot, so the game stayed
/// "already running" and the daemon busy until it was killed.
#[test]
fn a_launch_that_breaks_off_frees_its_game() {
    let s = setup("broken", true);
    let fake = FakeGame::default();
    let mut world = fake.world();
    let first = Arc::new(AtomicBool::new(true));
    let game = fake.clone();
    world.processes = Arc::new(move || -> Box<dyn Processes + Send> {
        if first.swap(false, Ordering::SeqCst) {
            Box::new(Broken)
        } else {
            Box::new(game.clone())
        }
    });
    let (stop_flag, daemon) = start(&s, world);
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let broken = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.end_of(&broken.job).is_some());
    let end = heard.end_of(&broken.job).unwrap();
    assert_eq!(end.state, JobState::Failed);
    assert_eq!(heard.last_state(), Some(PlayState::Idle));
    assert_eq!(listed(&client, "steam-10").state, PlayState::Idle);
    // The game launches again, and the lock the broken launch held is free.
    let again = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    fake.exit();
    heard.until(&events, |h| h.end_of(&again.job).is_some());
    assert_eq!(heard.end_of(&again.job).unwrap().state, JobState::Done);
    client.close();
    stop(&stop_flag, daemon);
}

#[test]
fn the_daemon_stays_while_it_follows_a_game_and_stops_after() {
    let mut s = setup("stays", true);
    s.config.linger = Duration::from_millis(200);
    let fake = FakeGame::default();
    let (_stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    // The window goes (it unloads while the game runs): the daemon stays.
    client.close();
    drop(events);
    thread::sleep(Duration::from_millis(800));
    assert!(
        !daemon.is_finished(),
        "the daemon stopped while it followed a game"
    );
    let (client, events) = connect(&s.config.channel);
    assert_eq!(
        client.call::<GameGet>(&game("steam-10")).unwrap().state,
        PlayState::Running
    );
    fake.exit();
    let mut heard = Heard::default();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    assert_eq!(heard.end_of(&ticket.job).unwrap().state, JobState::Done);
    client.close();
    // Now nothing keeps it: it stops on its own.
    let deadline = Instant::now() + Duration::from_secs(10);
    while !daemon.is_finished() {
        assert!(Instant::now() < deadline, "the daemon did not stop");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn steam_paths_stay_out_of_the_events() {
    // The copy's folders are local data: no event, answer or error of a launch names them.
    let s = setup("paths", true);
    let fake = FakeGame::default();
    let (stop_flag, daemon) = start(&s, fake.world());
    let (client, events) = connect(&s.config.channel);
    let mut heard = Heard::default();
    let ticket = client
        .call::<GameLaunch>(&launch("steam-10", PreSnapshotPolicy::Skip))
        .unwrap();
    heard.until(&events, |h| h.last_state() == Some(PlayState::Running));
    fake.exit();
    heard.until(&events, |h| h.end_of(&ticket.job).is_some());
    let root = s.steam.parent().unwrap().to_str().unwrap().to_owned();
    let text = format!(
        "{} {}",
        serde_json::to_string(&heard.states).unwrap(),
        serde_json::to_string(&heard.jobs).unwrap()
    );
    let escaped = root.replace('\\', "\\\\");
    assert!(!text.contains(&escaped) && !text.contains(&root), "{text}");
    client.close();
    stop(&stop_flag, daemon);
}
