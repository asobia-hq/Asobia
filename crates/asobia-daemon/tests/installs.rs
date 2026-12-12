//! Asobia's own downloads (protocol 1.16, feature `installs`) against a daemon over the
//! real channel, with the fake engine (`asobia_install::FakeEngine`): it downloads
//! nothing and touches no file of a store.
//!
//! Every test uses a channel of its own, a data folder in a temporary folder and a small
//! fake Steam folder there: app 10 "Fake Ten" installed (its folder holds
//! `saves/slot1.sav`), app 70 "Fake Seventy" not installed but played. The Epic game
//! "Fake Epic" (`FakeEpicApp`) is put in the database before the daemon starts, not
//! installed; Epic itself is off (never the computer's own). Nothing is ever started: the
//! processes port records the launch step and plays a game until the test lets it exit.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::{AppKind, CopyRecord, ExternalId, InstallState, LaunchStep, ProviderId};
use asobia_core::launch::{Clock, PortError, Processes, Sample, Timings, Tracker, Watch};
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with_installs,
};
use asobia_install::{Failure, FakeEngine, FakeGame, InstallEngine, Verb};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_steam::test_support::{app, file};
use asobia_rpc::methods::installs::{
    GameRepair, GameUninstall, GameUpdate, InstallJob, InstallPhase, InstallStage, InstallsCancel,
    InstallsList, InstallsPause, InstallsResume, UninstallParams,
};
use asobia_rpc::methods::jobs::{JobId, JobRef};
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, PreSnapshotPolicy};
use asobia_rpc::methods::library::{
    GameInstall, GameSummary, LibraryList, LibraryListParams, PlayState,
};
use asobia_rpc::methods::saves::{SavesList, SavesListResult};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, NoParams, StreamTransport};
use asobia_saves::{GameKey, SaveRule};
use asobia_store::{Game, SaveConfig, Store};
use jiff::Timestamp;

const EPIC_APP: &str = "FakeEpicApp";

/// Records the links it is asked to open; opens nothing.
#[derive(Default)]
struct Links {
    opened: Mutex<Vec<String>>,
}

impl Opener for Links {
    fn open(&self, link: &StoreLink) -> std::io::Result<()> {
        self.opened.lock().unwrap().push(link.as_str().to_owned());
        Ok(())
    }
}

struct NoNet;

impl Fetch for NoNet {
    fn get(&self, _url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        Err(NetError::Unreachable)
    }
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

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
        "asobia-test-inst-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

struct Setup {
    _root: tempfile::TempDir,
    data: PathBuf,
    config: Config,
    links: Arc<Links>,
    game: FakePlay,
    epic: String,
}

fn setup(tag: &str) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let config = Config {
        channel: unique_channel(tag),
        data_dir: data.clone(),
        steam_dir: Some(steam),
        vault_dir: None,
        linger: Duration::from_secs(60),
        hello_within: Duration::from_secs(5),
        max_connections: 16,
        steam_runs: SteamRuns::InProcess,
        // Never the computer's own Epic.
        epic_runs: EpicRuns::Off,
        epic_games_dir: None,
    };
    let epic = seed_epic_game(&data);
    Setup {
        _root: root,
        data,
        config,
        links: Arc::new(Links::default()),
        game: FakePlay::default(),
        epic,
    }
}

/// "Fake Epic" in the database, owned and not installed (as the owned list puts it).
fn seed_epic_game(data: &Path) -> String {
    let store = Store::open(&data.join("asobia.db")).unwrap();
    let key = asobia_daemon::library::store_game_key("epic", EPIC_APP).unwrap();
    let record = CopyRecord {
        external_id: ExternalId(EPIC_APP.into()),
        account: None,
        title: Some("Fake Epic".into()),
        kind: AppKind::Game,
        install: InstallState::NotInstalled,
        save_roots: Default::default(),
        local_assets: Vec::new(),
        remote_assets: Vec::new(),
        store_page: None,
        store_art: None,
        cloud: Default::default(),
        flags: Default::default(),
    };
    let id = key.as_str().to_owned();
    store
        .write(move |w| {
            let now = Timestamp::now();
            let mut game = Game::new(key.clone(), "Fake Epic", now);
            game.ext.insert("epic".into(), EPIC_APP.into());
            w.put_game(&game)?;
            w.put_copy(&key, &ProviderId("epic".into()), &record, now)?;
            Ok(())
        })
        .unwrap();
    store.close().unwrap();
    id
}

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

/// Runs as fast as the pipeline sleeps.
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

/// A game that runs from its "start" until `exit`; records the step, starts nothing.
/// `outside`: a program runs from the folder of every game (one the player started).
#[derive(Clone, Default)]
struct FakePlay {
    running: Arc<AtomicBool>,
    steps: Arc<Mutex<Vec<LaunchStep>>>,
    outside: Arc<AtomicBool>,
}

impl FakePlay {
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

impl Processes for FakePlay {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(self.outside.load(Ordering::SeqCst))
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
        Ok(Sample {
            tree: None,
            in_dirs: usize::from(self.running.load(Ordering::SeqCst)),
        })
    }
}

type Daemon = (Arc<AtomicBool>, thread::JoinHandle<Outcome>);

fn start(s: &Setup, engine: &Arc<FakeEngine>) -> Daemon {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let outside = Outside {
        opener: Arc::clone(&s.links) as Arc<dyn Opener>,
        fetch: Arc::new(NoNet),
        quiet: Arc::new(NoQuiet),
    };
    let world = s.game.world();
    let engines = vec![Arc::clone(engine) as Arc<dyn InstallEngine>];
    let handle =
        thread::spawn(move || run_with_installs(&config, false, &flag, outside, world, engines));
    (stop, handle)
}

fn stop(daemon: Daemon) {
    daemon.0.store(true, Ordering::Release);
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
}

/// Where the fake engine says the games it installed are (`<root>/Games/<external id>`).
fn games_dir(s: &Setup) -> PathBuf {
    s.data.parent().unwrap().join("Games")
}

fn fake_engine(s: &Setup) -> Arc<FakeEngine> {
    Arc::new(
        FakeEngine::new("fake", &["epic"])
            .with_tick(Duration::from_millis(1))
            .with_games_dir(&games_dir(s)),
    )
}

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
    assert!(hello.features.iter().any(|f| f == "installs"));
    assert!(hello.protocol.minor >= 16);
    (client, events)
}

fn list(client: &Client) -> Vec<GameSummary> {
    client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .games
}

fn listed(client: &Client, id: &str) -> GameSummary {
    list(client)
        .into_iter()
        .find(|g| g.id.0 == id)
        .unwrap_or_else(|| panic!("{id} is not listed"))
}

fn game(id: &str) -> GameRef {
    GameRef {
        game: GameId(id.into()),
    }
}

fn job_ref(job: &JobId) -> JobRef {
    JobRef { job: job.clone() }
}

fn install(client: &Client, id: &str) -> Result<Option<JobId>, CallError> {
    client.call::<GameInstall>(&game(id)).map(|s| s.job)
}

fn uninstall(
    client: &Client,
    id: &str,
    pre_snapshot: PreSnapshotPolicy,
) -> Result<Option<JobId>, CallError> {
    client
        .call::<GameUninstall>(&UninstallParams {
            game: GameId(id.into()),
            pre_snapshot,
        })
        .map(|s| s.job)
}

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

/// The `install.changed` events, gathered as they come, and whether `library.changed` came.
#[derive(Default)]
struct Heard {
    jobs: Vec<InstallJob>,
    library_changed: usize,
}

impl Heard {
    fn until(&mut self, events: &EventStream, what: &str, done: impl Fn(&Heard) -> bool) {
        let deadline = Instant::now() + Duration::from_secs(20);
        while !done(self) {
            assert!(
                Instant::now() < deadline,
                "never heard {what}; so far: {:?}",
                self.jobs
                    .iter()
                    .map(|j| (j.job.0.as_str(), j.state, j.stage))
                    .collect::<Vec<_>>()
            );
            let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let params = serde_json::Value::Object(event.params);
            match event.method.as_str() {
                "install.changed" => self.jobs.push(serde_json::from_value(params).unwrap()),
                "library.changed" => self.library_changed += 1,
                _ => {}
            }
        }
    }

    fn state_of(&self, job: &JobId) -> Option<InstallPhase> {
        self.jobs
            .iter()
            .rev()
            .find(|j| &j.job == job)
            .map(|j| j.state)
    }

    /// The states of a job in the order heard, repeats folded.
    fn states(&self, job: &JobId) -> Vec<InstallPhase> {
        let mut out: Vec<InstallPhase> = Vec::new();
        for j in self.jobs.iter().filter(|j| &j.job == job) {
            if out.last() != Some(&j.state) {
                out.push(j.state);
            }
        }
        out
    }

    fn wait_state(&mut self, events: &EventStream, job: &JobId, state: InstallPhase) {
        self.until(events, &format!("{state:?}"), |h| {
            h.state_of(job) == Some(state)
        });
    }
}

#[test]
fn download_of_an_epic_game_is_a_job_of_the_queue_that_ends_with_its_owner() {
    let s = setup("download");
    let engine = fake_engine(&s);
    engine.hold(EPIC_APP, 3);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);

    // An engine serves Epic: Download, though Epic's launcher is not served this run.
    let before = listed(&client, &s.epic);
    assert!(!before.installed);
    assert_eq!(before.install_block, None, "{before:?}");
    assert_eq!(before.installed_by, None);

    let job = install(&client, &s.epic).unwrap().expect("a job");
    // Download pressed twice is one download.
    assert_eq!(install(&client, &s.epic).unwrap(), Some(job.clone()));
    let mut heard = Heard::default();
    heard.until(&events, "progress", |h| {
        h.jobs.iter().any(|j| j.job == job && j.done_bytes > 0)
    });
    let queue = client.call::<InstallsList>(&NoParams {}).unwrap();
    assert_eq!(queue.jobs.len(), 1);
    assert_eq!(queue.jobs[0].game.0, s.epic);
    assert_eq!(queue.jobs[0].state, InstallPhase::Running);
    assert_eq!(queue.jobs[0].stage, Some(InstallStage::Work));
    assert!(queue.jobs[0].total_bytes.is_some());
    engine.release(EPIC_APP);
    heard.wait_state(&events, &job, InstallPhase::Done);
    heard.until(&events, "library.changed", |h| h.library_changed > 0);
    assert_eq!(
        heard.states(&job),
        [
            InstallPhase::Queued,
            InstallPhase::Running,
            InstallPhase::Done
        ]
    );
    let bytes: Vec<u64> = heard.jobs.iter().map(|j| j.done_bytes).collect();
    assert!(bytes.windows(2).all(|w| w[0] <= w[1]), "{bytes:?}");

    let after = listed(&client, &s.epic);
    assert_eq!(after.installed_by.as_deref(), Some("fake"));
    let calls = engine.calls();
    assert_eq!(calls.len(), 1);
    assert_eq!(
        (calls[0].verb, calls[0].external_id.as_str()),
        (Verb::Install, EPIC_APP)
    );
    // The owner outlives the daemon: it is in the queue's file.
    let file = std::fs::read_to_string(s.data.join("installs.json")).unwrap();
    assert!(file.contains("\"engine\": \"fake\""), "{file}");
    assert!(s.links.opened.lock().unwrap().is_empty(), "no store opened");
    stop(daemon);
    // The log names what happened, never the game.
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(log.contains("install: a job done (install)"), "{log}");
    assert!(
        !log.contains("Fake Epic") && !log.contains(EPIC_APP),
        "{log}"
    );
}

#[test]
fn steam_games_still_open_steams_own_download() {
    let s = setup("steam");
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, _events) = connect(&s);
    assert_eq!(install(&client, "steam-70").unwrap(), None, "no job");
    assert_eq!(*s.links.opened.lock().unwrap(), ["steam://install/70"]);
    assert_eq!(
        error_kind(install(&client, "steam-10")),
        "library.not_installable"
    );
    assert_eq!(
        error_kind(client.call::<GameUpdate>(&game("steam-10"))),
        "install.not_ours"
    );
    assert!(engine.calls().is_empty());
    assert_eq!(
        error_kind(install(&client, "epic-nothing")),
        "library.unknown_game"
    );
    stop(daemon);
}

#[test]
fn only_what_an_engine_of_asobia_installed_is_updated_repaired_or_removed() {
    let s = setup("owner");
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    for result in [
        client.call::<GameUpdate>(&game(&s.epic)).map(|s| s.job),
        client.call::<GameRepair>(&game(&s.epic)).map(|s| s.job),
        uninstall(&client, &s.epic, PreSnapshotPolicy::Skip),
    ] {
        assert_eq!(error_kind(result), "install.not_ours");
    }
    let mut heard = Heard::default();
    let job = install(&client, &s.epic).unwrap().unwrap();
    heard.wait_state(&events, &job, InstallPhase::Done);

    let update = client
        .call::<GameUpdate>(&game(&s.epic))
        .unwrap()
        .job
        .unwrap();
    heard.wait_state(&events, &update, InstallPhase::Done);
    let repair = client
        .call::<GameRepair>(&game(&s.epic))
        .unwrap()
        .job
        .unwrap();
    heard.wait_state(&events, &repair, InstallPhase::Done);

    // Nobody knows where its saves are: an uninstall asks first.
    assert_eq!(
        error_kind(uninstall(&client, &s.epic, PreSnapshotPolicy::Required)),
        "saves.unknown_paths"
    );
    let remove = uninstall(&client, &s.epic, PreSnapshotPolicy::Skip)
        .unwrap()
        .unwrap();
    heard.wait_state(&events, &remove, InstallPhase::Done);
    let stages: Vec<Option<InstallStage>> = heard
        .jobs
        .iter()
        .filter(|j| j.job == remove && j.state == InstallPhase::Running)
        .map(|j| j.stage)
        .collect();
    assert!(
        stages.iter().all(|s| *s == Some(InstallStage::Work)),
        "no copy asked for: {stages:?}"
    );
    let verbs: Vec<Verb> = engine.calls().iter().map(|c| c.verb).collect();
    assert_eq!(
        verbs,
        [Verb::Install, Verb::Update, Verb::Repair, Verb::Uninstall]
    );
    assert_eq!(listed(&client, &s.epic).installed_by, None, "forgotten");
    // A second, finished jobs stay listed for the window.
    let queue = client.call::<InstallsList>(&NoParams {}).unwrap();
    assert_eq!(queue.jobs.len(), 4);
    assert!(queue.jobs.iter().all(|j| j.state == InstallPhase::Done));
    stop(daemon);
}

#[test]
fn an_uninstall_makes_a_copy_of_the_saves_before_the_files_go() {
    let s = setup("saves");
    // The fake Steam is the one store of these tests with a real install folder; the
    // owner record makes the fake engine its owner. A real Steam game is never Asobia's
    // to remove (Steam downloads its own).
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves"]);
    write(
        &s.data.join("installs.json"),
        r#"{"version":1,"jobs":[],"owners":[{"game":"steam-10",
            "target":{"provider":"steam","external_id":"10"},"engine":"fake"}]}"#,
    );
    let engine =
        Arc::new(FakeEngine::new("fake", &["epic", "steam"]).with_tick(Duration::from_millis(1)));
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    assert_eq!(
        listed(&client, "steam-10").installed_by.as_deref(),
        Some("fake")
    );
    let before = client
        .call::<SavesList>(&game("steam-10"))
        .unwrap()
        .snapshots
        .len();
    let mut heard = Heard::default();
    let job = uninstall(&client, "steam-10", PreSnapshotPolicy::Required)
        .unwrap()
        .unwrap();
    heard.wait_state(&events, &job, InstallPhase::Done);
    let stages: Vec<InstallStage> = heard
        .jobs
        .iter()
        .filter(|j| j.job == job && j.state == InstallPhase::Running)
        .filter_map(|j| j.stage)
        .fold(Vec::new(), |mut out, s| {
            if out.last() != Some(&s) {
                out.push(s);
            }
            out
        });
    assert_eq!(stages, [InstallStage::Saves, InstallStage::Work]);
    let after: SavesListResult = client.call::<SavesList>(&game("steam-10")).unwrap();
    assert_eq!(
        after.snapshots.len(),
        before + 1,
        "a copy before the files went"
    );
    assert!(after.snapshots[0].complete);
    assert_eq!(engine.calls()[0].verb, Verb::Uninstall);
    stop(daemon);
}

#[test]
fn a_running_game_holds_every_download_and_its_end_lets_them_go_on() {
    let s = setup("play");
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    client
        .call::<GameLaunch>(&GameLaunchParams {
            game: GameId("steam-10".into()),
            pre_snapshot: PreSnapshotPolicy::Skip,
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, "steam-10").state != PlayState::Running {
        assert!(Instant::now() < deadline, "the game never ran");
        thread::sleep(Duration::from_millis(20));
    }
    // The watch looks twice a second.
    thread::sleep(Duration::from_millis(700));
    let job = install(&client, &s.epic).unwrap().unwrap();
    heard.wait_state(&events, &job, InstallPhase::Held);
    thread::sleep(Duration::from_millis(100));
    assert!(
        engine.calls().is_empty(),
        "nothing downloads while a game runs"
    );
    s.game.exit();
    heard.wait_state(&events, &job, InstallPhase::Done);
    stop(daemon);
}

#[test]
fn pause_resume_and_cancel_and_a_restart_goes_on_from_the_bytes() {
    let s = setup("pause");
    let engine = fake_engine(&s);
    engine.hold(EPIC_APP, 4);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let job = install(&client, &s.epic).unwrap().unwrap();
    heard.until(&events, "four steps", |h| {
        h.jobs.iter().any(|j| j.job == job && j.done_bytes > 0)
    });
    client.call::<InstallsPause>(&job_ref(&job)).unwrap();
    heard.wait_state(&events, &job, InstallPhase::Paused);
    client.call::<InstallsResume>(&job_ref(&job)).unwrap();
    heard.wait_state(&events, &job, InstallPhase::Running);
    client.call::<InstallsCancel>(&job_ref(&job)).unwrap();
    heard.wait_state(&events, &job, InstallPhase::Cancelled);
    assert_eq!(
        error_kind(client.call::<InstallsCancel>(&job_ref(&job))),
        "jobs.unknown_job"
    );
    assert_eq!(listed(&client, &s.epic).installed_by, None);

    // A job that runs when the daemon stops goes on at the next start, from its bytes.
    let again = install(&client, &s.epic).unwrap().unwrap();
    assert_ne!(again, job);
    heard.until(&events, "steps again", |h| {
        h.jobs.iter().any(|j| j.job == again && j.done_bytes > 0)
    });
    drop(client);
    stop(daemon);
    let file = std::fs::read_to_string(s.data.join("installs.json")).unwrap();
    assert!(
        file.contains(&again.0) && file.contains("\"queued\""),
        "{file}"
    );

    let next = fake_engine(&s);
    let daemon = start(&s, &next);
    let (client, _events) = connect(&s);
    // It may end before the window connects: the queue says how it ended.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let queue = client.call::<InstallsList>(&NoParams {}).unwrap();
        if queue
            .jobs
            .iter()
            .any(|j| j.job == again && j.state == InstallPhase::Done)
        {
            break;
        }
        assert!(Instant::now() < deadline, "never done: {:?}", queue.jobs);
        thread::sleep(Duration::from_millis(20));
    }
    let calls = next.calls();
    assert_eq!(calls.len(), 1);
    assert!(calls[0].resume_from > 0, "{calls:?}");
    assert_eq!(
        listed(&client, &s.epic).installed_by.as_deref(),
        Some("fake")
    );
    stop(daemon);
}

/// "Fake Ten" (Steam app 10, with a real folder and saves) as if the fake engine had
/// installed it, so the tests can update, repair and remove a game with files.
fn own_steam_ten(s: &Setup) -> Arc<FakeEngine> {
    write(
        &s.data.join("installs.json"),
        r#"{"version":1,"jobs":[],"owners":[{"game":"steam-10",
            "target":{"provider":"steam","external_id":"10"},"engine":"fake"}]}"#,
    );
    Arc::new(FakeEngine::new("fake", &["epic", "steam"]).with_tick(Duration::from_millis(1)))
}

fn launch(client: &Client, id: &str) -> Result<JobId, CallError> {
    client
        .call::<GameLaunch>(&GameLaunchParams {
            game: GameId(id.into()),
            pre_snapshot: PreSnapshotPolicy::Skip,
        })
        .map(|t| t.job)
}

/// Q9: an update whose engine failed before it touched a file (here the network switch
/// off) leaves the game playable; one that failed on the way does not.
#[test]
fn rt2_an_update_that_fails_at_once_leaves_the_game_playable() {
    let s = setup("untouched");
    let fails = |failure: Failure| FakeGame {
        fail: Some((0, failure)),
        ..FakeGame::default()
    };
    let engine = Arc::new(
        FakeEngine::new("fake", &["epic", "steam"])
            .with_tick(Duration::from_millis(1))
            .with_game("10", fails(Failure::untouched("install.network_off", true))),
    );
    own_steam_ten(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let update = client
        .call::<GameUpdate>(&game("steam-10"))
        .unwrap()
        .job
        .unwrap();
    heard.wait_state(&events, &update, InstallPhase::Failed);
    launch(&client, "steam-10").unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, "steam-10").state != PlayState::Running {
        assert!(Instant::now() < deadline, "the game never ran");
        thread::sleep(Duration::from_millis(20));
    }
    s.game.exit();
    while listed(&client, "steam-10").state != PlayState::Idle {
        assert!(Instant::now() < deadline, "the game never ended");
        thread::sleep(Duration::from_millis(20));
    }
    client.close();
    stop(daemon);

    // A failure on the way may have changed files: no launch until a check of them.
    let s = setup("touched");
    let engine = Arc::new(
        FakeEngine::new("fake", &["epic", "steam"])
            .with_tick(Duration::from_millis(1))
            .with_game("10", fails(Failure::new("install.unreachable", true))),
    );
    own_steam_ten(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let update = client
        .call::<GameUpdate>(&game("steam-10"))
        .unwrap()
        .job
        .unwrap();
    heard.wait_state(&events, &update, InstallPhase::Failed);
    assert_eq!(
        error_kind(launch(&client, "steam-10")),
        "install.files_unfinished"
    );
    client.close();
    stop(daemon);
}

#[test]
fn a_game_is_not_launched_while_asobia_changes_its_files_and_others_hold_at_once() {
    let s = setup("busy");
    let engine = own_steam_ten(&s);
    engine.hold("10", 2);
    engine.hold(EPIC_APP, 2);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let repair = client
        .call::<GameRepair>(&game("steam-10"))
        .unwrap()
        .job
        .unwrap();
    // Its engine runs: the hook before it took the game's launch lock.
    let deadline = Instant::now() + Duration::from_secs(10);
    while engine.calls().iter().all(|c| c.verb != Verb::Repair) {
        assert!(Instant::now() < deadline, "the repair never ran");
        thread::sleep(Duration::from_millis(2));
    }
    // Checked by the launch itself, not by a watch half a second later.
    match launch(&client, "steam-10") {
        Err(CallError::Rpc(e)) => {
            assert_eq!(e.kind, "install.game_busy");
            assert_eq!(
                e.params.get("job").and_then(|j| j.as_str()),
                Some(repair.0.as_str())
            );
        }
        other => panic!("launched on files being repaired: {other:?}"),
    }
    assert!(s.game.steps.lock().unwrap().is_empty(), "nothing started");
    // The repair holds the game's launch lock: no other program starts it either.
    let key = GameKey::new("steam-10").unwrap();
    assert!(asobia_launch_host::take_game_lock(&s.data, &key).is_err());
    client.call::<InstallsCancel>(&job_ref(&repair)).unwrap();
    heard.wait_state(&events, &repair, InstallPhase::Cancelled);
    // Cancelled half way, its files are not to be trusted until a check of them finishes.
    assert_eq!(
        error_kind(launch(&client, "steam-10")),
        "install.files_unfinished"
    );
    engine.release("10");
    let again = client
        .call::<GameRepair>(&game("steam-10"))
        .unwrap()
        .job
        .unwrap();
    heard.wait_state(&events, &again, InstallPhase::Done);

    // A running download of another game is held the moment a launch starts.
    let download = install(&client, &s.epic).unwrap().unwrap();
    heard.until(&events, "the download runs", |h| {
        h.state_of(&download) == Some(InstallPhase::Running)
    });
    launch(&client, "steam-10").unwrap();
    heard.wait_state(&events, &download, InstallPhase::Held);
    engine.release(EPIC_APP);
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, "steam-10").state != PlayState::Running {
        assert!(Instant::now() < deadline, "the game never ran");
        thread::sleep(Duration::from_millis(20));
    }
    s.game.exit();
    heard.wait_state(&events, &download, InstallPhase::Done);
    stop(daemon);
}

#[test]
fn an_uninstall_whose_files_go_is_not_stopped_and_its_game_not_launched() {
    let s = setup("going");
    let engine = own_steam_ten(&s);
    engine.hold("10", 1);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let job = uninstall(&client, "steam-10", PreSnapshotPolicy::Skip)
        .unwrap()
        .unwrap();
    heard.until(&events, "the files go", |h| {
        h.jobs.iter().any(|j| j.job == job && j.files_going)
    });
    for result in [
        client.call::<InstallsPause>(&job_ref(&job)),
        client.call::<InstallsCancel>(&job_ref(&job)),
    ] {
        assert_eq!(error_kind(result), "install.files_going");
    }
    assert_eq!(error_kind(launch(&client, "steam-10")), "install.game_busy");
    engine.release("10");
    heard.wait_state(&events, &job, InstallPhase::Done);
    assert_eq!(listed(&client, "steam-10").installed_by, None);
    stop(daemon);
}

#[test]
fn a_copy_of_the_saves_that_cannot_be_made_leaves_the_files_and_the_engine_alone() {
    let s = setup("nocopy");
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves"]);
    let engine = own_steam_ten(&s);
    // A download on the same disk goes first, so the uninstall waits its turn.
    engine.hold(EPIC_APP, 2);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let download = install(&client, &s.epic).unwrap().unwrap();
    heard.until(&events, "the download runs", |h| {
        h.state_of(&download) == Some(InstallPhase::Running)
    });
    let job = uninstall(&client, "steam-10", PreSnapshotPolicy::Required)
        .unwrap()
        .unwrap();
    heard.wait_state(&events, &job, InstallPhase::Queued);
    // Another program holds the game when the uninstall's turn comes: no copy can be made.
    let key = GameKey::new("steam-10").unwrap();
    let held = asobia_launch_host::take_game_lock(&s.data, &key).unwrap();
    engine.release(EPIC_APP);
    heard.wait_state(&events, &job, InstallPhase::Failed);
    drop(held);
    let failed = heard.jobs.iter().rev().find(|j| j.job == job).unwrap();
    assert_eq!(
        failed.error.as_ref().map(|e| e.kind.as_str()),
        Some("saves.game_busy")
    );
    assert!(
        engine.calls().iter().all(|c| c.verb != Verb::Uninstall),
        "the engine never ran: {:?}",
        engine.calls()
    );
    assert_eq!(
        listed(&client, "steam-10").installed_by.as_deref(),
        Some("fake")
    );
    stop(daemon);
}

#[test]
fn a_queue_file_of_a_newer_asobia_is_kept_and_no_job_is_taken() {
    let s = setup("newer");
    let newer = r#"{"version":7,"owners":"not this version's shape"}"#;
    write(&s.data.join("installs.json"), newer);
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, _events) = connect(&s);
    assert_eq!(
        error_kind(install(&client, &s.epic)),
        "install.queue_unavailable"
    );
    stop(daemon);
    assert_eq!(
        std::fs::read_to_string(s.data.join("installs.json")).unwrap(),
        newer
    );
    assert!(engine.calls().is_empty());
}

// ----- after the red team of the Epic library (12.12.2026) ------------------------------

/// "Fake Epic" as if the fake engine had installed it (to `<root>/Games/FakeEpicApp`).
fn own_epic(s: &Setup) -> Arc<FakeEngine> {
    write(
        &s.data.join("installs.json"),
        format!(
            r#"{{"version":1,"jobs":[],"owners":[{{"game":"{}",
            "target":{{"provider":"epic","external_id":"{EPIC_APP}"}},"engine":"fake"}}]}}"#,
            s.epic
        ),
    );
    fake_engine(s)
}

fn wait_end(heard: &mut Heard, events: &EventStream, job: &JobId) -> InstallPhase {
    heard.until(events, "the end", |h| {
        matches!(
            h.state_of(job),
            Some(InstallPhase::Done | InstallPhase::Failed)
        )
    });
    heard.state_of(job).unwrap()
}

/// A `required` uninstall of a game an engine installed copies the saves in the folder
/// the engine installed it to (`<base>`). Before, Epic's `<base>` came only from Epic's
/// own launcher, a game legendary installed had none, the rule counted as "no saves", and
/// the files went with no copy.
#[test]
fn rt_a_required_uninstall_copies_the_saves_in_the_folder_the_engine_installed_to() {
    let s = setup("rtbase");
    let folder = games_dir(&s).join(EPIC_APP);
    write(&folder.join("Saved/SaveGames/slot1.sav"), "forty hours");
    add_rules(
        &s,
        &s.epic,
        "Fake Epic",
        &[
            "<base>/Saved/SaveGames",
            "<home>/asobia-rt-no-such-folder-7f3a91",
        ],
    );
    let engine = own_epic(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    assert_eq!(
        listed(&client, &s.epic).installed_by.as_deref(),
        Some("fake")
    );
    let mut heard = Heard::default();
    let job = uninstall(&client, &s.epic, PreSnapshotPolicy::Required)
        .unwrap()
        .unwrap();
    let end = wait_end(&mut heard, &events, &job);
    let copies = client
        .call::<SavesList>(&game(&s.epic))
        .unwrap()
        .snapshots
        .len();
    let removed = engine.calls().iter().any(|c| c.verb == Verb::Uninstall);
    assert!(
        copies == 1 || !removed,
        "required: a complete copy, or no uninstall; ended {end:?}, copies {copies}, the engine removed the files: {removed}"
    );
    assert_eq!((end, copies), (InstallPhase::Done, 1));
    stop(daemon);
}

/// An engine that does not say where a game it installed is: nobody can tell whether a
/// program runs from it, so what would change its files is refused, never done blind.
#[test]
fn a_game_whose_folder_nobody_knows_is_not_touched() {
    let s = setup("nofolder");
    write(
        &s.data.join("installs.json"),
        format!(
            r#"{{"version":1,"jobs":[],"owners":[{{"game":"{}",
            "target":{{"provider":"epic","external_id":"{EPIC_APP}"}},"engine":"fake"}}]}}"#,
            s.epic
        ),
    );
    let engine = Arc::new(FakeEngine::new("fake", &["epic"]).with_tick(Duration::from_millis(1)));
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    assert_eq!(
        error_kind(uninstall(&client, &s.epic, PreSnapshotPolicy::Skip)),
        "saves.game_busy"
    );
    // An update's job fails at its start: the game's folder is not known.
    let mut heard = Heard::default();
    let update = client
        .call::<GameUpdate>(&game(&s.epic))
        .unwrap()
        .job
        .unwrap();
    assert_eq!(wait_end(&mut heard, &events, &update), InstallPhase::Failed);
    assert!(engine.calls().is_empty(), "{:?}", engine.calls());
    stop(daemon);
}

/// An uninstall, an update or a repair is refused while a program runs from the game's
/// folder, also for a game an engine installed (its folder as the engine says it). Before,
/// an Epic game legendary installed had no folder, so nothing was checked.
#[test]
fn rt_an_uninstall_is_refused_while_a_program_runs_from_the_games_folder() {
    let s = setup("rtrun");
    add_rules(&s, "steam-10", "Fake Ten", &["<base>/saves"]);
    write(
        &s.data.join("installs.json"),
        format!(
            r#"{{"version":1,"jobs":[],"owners":[{{"game":"steam-10","target":{{"provider":"steam","external_id":"10"}},"engine":"fake"}},
        {{"game":"{}","target":{{"provider":"epic","external_id":"{EPIC_APP}"}},"engine":"fake"}}]}}"#,
            s.epic
        ),
    );
    let engine = Arc::new(
        FakeEngine::new("fake", &["epic", "steam"])
            .with_tick(Duration::from_millis(1))
            .with_games_dir(&games_dir(&s)),
    );
    s.game.outside.store(true, Ordering::SeqCst);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    assert_eq!(
        error_kind(uninstall(&client, "steam-10", PreSnapshotPolicy::Required)),
        "saves.game_running"
    );
    let result = uninstall(&client, &s.epic, PreSnapshotPolicy::Skip);
    if let Ok(Some(job)) = &result {
        let mut heard = Heard::default();
        let end = wait_end(&mut heard, &events, job);
        let removed = engine.calls().iter().any(|c| c.verb == Verb::Uninstall);
        panic!(
            "the uninstall was taken under a running game: ended {end:?}, engine removed the files: {removed}"
        );
    }
    assert_eq!(error_kind(result), "saves.game_running");
    // An update's job checks it too, before the engine starts.
    let mut heard = Heard::default();
    let update = client
        .call::<GameUpdate>(&game(&s.epic))
        .unwrap()
        .job
        .unwrap();
    assert_eq!(wait_end(&mut heard, &events, &update), InstallPhase::Failed);
    let failed = heard.jobs.iter().rev().find(|j| j.job == update).unwrap();
    assert_eq!(
        failed.error.as_ref().map(|e| e.kind.as_str()),
        Some("saves.game_running")
    );
    assert!(engine.calls().is_empty(), "{:?}", engine.calls());
    stop(daemon);
}

/// A game an engine of Asobia installed and still has is not downloaded again, by a
/// stale window, a second one or the CLI. Before, the call was taken and the installed
/// game's files rewritten with neither the launch lock nor the launch gate.
#[test]
fn rt_a_game_asobia_installed_is_not_downloaded_again() {
    let s = setup("rt-again");
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, events) = connect(&s);
    let mut heard = Heard::default();
    let job = install(&client, &s.epic).unwrap().unwrap();
    heard.wait_state(&events, &job, InstallPhase::Done);
    let shown = listed(&client, &s.epic);
    assert!(shown.installed, "the window shows it installed");
    assert_eq!(shown.installed_by.as_deref(), Some("fake"));
    engine.hold(EPIC_APP, 3);
    let again = install(&client, &s.epic);
    let calls = engine.calls().len();
    assert!(
        matches!(&again, Err(CallError::Rpc(e)) if e.kind == "library.not_installable"),
        "an installed game was queued for download again: {again:?}, engine runs: {calls}"
    );
    stop(daemon);
}

/// A download held for a game keeps the daemon after the game ended until it ran, with no
/// window and a short linger. Before, nothing counted as busy in the half second before
/// the watch let the job go on, and the daemon could stop with the job held in its file.
#[test]
fn rt_a_held_download_keeps_the_daemon_after_the_game_ends() {
    for round in 0..3 {
        let mut s = setup(&format!("rt-idle{round}"));
        s.config.linger = Duration::from_millis(100);
        let engine = fake_engine(&s);
        let daemon = start(&s, &engine);
        let (client, events) = connect(&s);
        let mut heard = Heard::default();
        launch(&client, "steam-10").unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        while listed(&client, "steam-10").state != PlayState::Running {
            assert!(Instant::now() < deadline, "the game never ran");
            thread::sleep(Duration::from_millis(20));
        }
        let job = install(&client, &s.epic).unwrap().unwrap();
        heard.wait_state(&events, &job, InstallPhase::Held);
        client.close();
        drop(events);
        thread::sleep(Duration::from_millis(300 + 70 * round));
        s.game.exit();
        let outcome = daemon.1.join().unwrap();
        assert_eq!(outcome, Outcome::Stopped);
        assert!(
            !engine.calls().is_empty(),
            "round {round}: the daemon stopped with the download still held"
        );
    }
}

/// Jobs of the last run whose engine is not there this run fail at the start: they
/// neither wait "in the queue" for ever nor keep the daemon from stopping.
#[test]
fn jobs_of_an_engine_that_is_not_there_fail_at_the_start() {
    let mut s = setup("orphan");
    s.config.linger = Duration::from_millis(200);
    write(
        &s.data.join("installs.json"),
        format!(
            r#"{{"version":1,"jobs":[{{"id":"j","game":"{}","target":{{"provider":"epic","external_id":"{EPIC_APP}"}},
            "verb":"install","engine":"gone","disk":"D","phase":"queued","order":0}}],"owners":[]}}"#,
            s.epic
        ),
    );
    let engine = fake_engine(&s);
    let daemon = start(&s, &engine);
    let (client, _events) = connect(&s);
    let queue = client.call::<InstallsList>(&NoParams {}).unwrap();
    assert_eq!(queue.jobs.len(), 1);
    assert_eq!(queue.jobs[0].state, InstallPhase::Failed);
    client.close();
    // Nothing goes on: the daemon stops by itself once the window went.
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
    let file = std::fs::read_to_string(s.data.join("installs.json")).unwrap();
    assert!(!file.contains("\"j\""), "{file}");
}
