//! Games added by hand (protocol 1.5, `library.inspect` and `library.add`),
//! against a daemon over the real channel.
//!
//! Every test uses a channel of its own (never the user's), a data folder
//! in a temporary folder, and a small fake Steam folder there: app 10
//! "Fake Ten", installed, with a program in its folder. The programs,
//! shortcuts and links the tests hand over are built by the tests
//! (`asobia_platform::game_file::test_support`); nothing is ever started.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use asobia_api::LaunchStep;
use asobia_core::launch::{
    Clock, PortError, Processes, Sample, Timings, Tracker, TreeSample, Watch,
};
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with, run_with_launch,
};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::game_file::test_support::{LinkSpec, NO_LINK, link_bytes, red_game};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_manual::games_file::GamesFile;
use asobia_provider_steam::test_support::{app, file};
use asobia_rpc::methods::add::{AddParams, FileKind, InspectParams, LibraryAdd, LibraryInspect};
use asobia_rpc::methods::library::{GameSummary, LibraryList, LibraryListParams};
use asobia_rpc::{CallError, Client, Limits, StreamTransport};

/// Opens nothing: a test never starts a store.
struct NoOpener;

impl Opener for NoOpener {
    fn open(&self, _link: &StoreLink) -> std::io::Result<()> {
        Err(std::io::Error::other("tests open nothing"))
    }
}

/// Sends nothing: a test never reaches the network.
struct NoNetwork;

impl Fetch for NoNetwork {
    fn get(&self, _url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        Err(NetError::Unreachable)
    }
}

fn write(path: &Path, content: impl AsRef<[u8]>) -> String {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
    path.to_str().unwrap().to_owned()
}

/// A Steam folder with app 10 installed in `steamapps/common/Fake Ten`.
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
        &steam.join("appcache/appinfo.vdf"),
        file(29, &[app(10, "Fake Ten", "Game")]),
    );
    steam
}

fn unique_channel(tag: &str) -> ChannelName {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    ChannelName::new(&format!(
        "asobia-test-add-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

struct Setup {
    root: tempfile::TempDir,
    data: PathBuf,
    steam: PathBuf,
    config: Config,
}

fn setup(tag: &str) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let data = root.path().join("data");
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
        root,
        data,
        steam,
        config,
    }
}

/// Runs the daemon in this process until the returned flag is set.
fn start(config: &Config) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = config.clone();
    let outside = Outside {
        opener: Arc::new(NoOpener),
        fetch: Arc::new(NoNetwork),
        quiet: Arc::new(NoQuiet),
    };
    let handle = thread::spawn(move || run_with(&config, false, &flag, outside));
    (stop, handle)
}

/// [`start`] with the launch's world given: fake processes and a fast clock.
fn start_launching(
    config: &Config,
    world: LaunchWorld,
) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = config.clone();
    let outside = Outside {
        opener: Arc::new(NoOpener),
        fetch: Arc::new(NoNetwork),
        quiet: Arc::new(NoQuiet),
    };
    let handle = thread::spawn(move || run_with_launch(&config, false, &flag, outside, world));
    (stop, handle)
}

fn stop(daemon: (Arc<AtomicBool>, thread::JoinHandle<Outcome>)) {
    daemon.0.store(true, Ordering::Release);
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
}

fn client(channel: &ChannelName) -> Client {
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
    let (client, _events) =
        Client::new(StreamTransport::new(reader, writer, Limits::default())).unwrap();
    let hello = client.hello("asobia-test", "0").unwrap();
    assert!(hello.features.iter().any(|f| f == "add_games"));
    assert!(hello.protocol.minor >= 5);
    client
}

fn list(client: &Client) -> Vec<GameSummary> {
    client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .games
}

fn inspect(
    client: &Client,
    path: &str,
) -> Result<asobia_rpc::methods::add::InspectResult, CallError> {
    client.call::<LibraryInspect>(&InspectParams {
        path: path.to_owned(),
    })
}

fn add(client: &Client, path: &str, title: &str) -> Result<GameSummary, CallError> {
    client
        .call::<LibraryAdd>(&AddParams {
            path: path.to_owned(),
            title: title.to_owned(),
            args: None,
            guess: None,
        })
        .map(|r| r.game)
}

fn kind_of<T: std::fmt::Debug>(
    result: Result<T, CallError>,
) -> (String, serde_json::Map<String, serde_json::Value>) {
    match result {
        Err(CallError::Rpc(e)) => (e.kind, e.params),
        other => panic!("not an rpc error: {other:?}"),
    }
}

fn games_file(data: &Path) -> GamesFile {
    GamesFile::from_json(&std::fs::read(data.join("games.json")).unwrap()).unwrap()
}

#[test]
fn a_program_is_inspected_added_and_listed_with_its_icon_and_colour() {
    let s = setup("program");
    let exe = write(
        &s.root.path().join("Games/Ember Saga/ember.exe"),
        red_game(Some("Ember Saga"), None),
    );
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let found = inspect(&c, &exe).unwrap();
    assert_eq!(found.kind, FileKind::Program);
    assert_eq!(found.title.as_deref(), Some("Ember Saga"));
    assert_eq!(found.file_name.as_deref(), Some("ember.exe"));
    assert!(!found.from_shortcut);
    assert_eq!(found.in_library, None);
    let icon = PathBuf::from(found.icon.clone().unwrap());
    assert!(icon.starts_with(s.data.join("icons")) && icon.is_file());
    assert_eq!(found.seed_color.as_deref(), Some("#c81e28"));
    // Nothing in the answer names the program's folder.
    let answer = serde_json::to_string(&found).unwrap();
    assert!(!answer.contains("Games"), "{answer}");

    let game = add(&c, &exe, "  My Ember  ").unwrap();
    assert_eq!(game.title, "My Ember");
    assert_eq!(game.provider, "manual");
    assert!(game.installed);
    assert_eq!(game.icon.as_deref(), found.icon.as_deref());
    assert_eq!(game.seed_color.as_deref(), Some("#c81e28"));
    assert!(list(&c).iter().any(|g| g.id == game.id));
    // The games file holds it in the command line's format.
    let file = games_file(&s.data);
    let entry = file.games.get(&game.id.0).unwrap();
    assert_eq!(entry.launch.as_ref().unwrap().exe, exe);
    assert!(
        entry
            .icon
            .as_deref()
            .is_some_and(|i| i.ends_with(".png") && !i.contains(['/', '\\']))
    );
    // The same program again: it is in the library already.
    assert_eq!(inspect(&c, &exe).unwrap().in_library, Some(game.id.clone()));
    let (kind, params) = kind_of(add(&c, &exe, "Again"));
    assert_eq!(kind, "add.already_added");
    assert_eq!(
        params.get("game").and_then(|v| v.as_str()),
        Some(game.id.0.as_str())
    );
    // Red team: another spelling of its path added it twice (on Windows; elsewhere
    // the path has no `\` and is the same one).
    let (kind, _) = kind_of(add(&c, &exe.replace('\\', "/"), "Again"));
    assert_eq!(kind, "add.already_added");
    // Red team: arguments no program can get were taken, and failed only the launch.
    let with_args = |args: Vec<String>| {
        c.call::<LibraryAdd>(&AddParams {
            path: exe.clone(),
            title: "Odd".to_owned(),
            args: Some(args),
            guess: None,
        })
    };
    assert_eq!(
        kind_of(with_args(vec!["a\0b".into()])).0,
        "rpc.invalid_params"
    );
    assert_eq!(
        kind_of(with_args(vec!["-x".into(); 257])).0,
        "rpc.invalid_params"
    );
    assert_eq!(games_file(&s.data).games.len(), 1);
    stop(daemon);

    // A new start lists it again from the games file.
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let again = list(&c).into_iter().find(|g| g.id == game.id).unwrap();
    assert_eq!(
        (again.title.as_str(), again.icon.is_some()),
        ("My Ember", true)
    );
    stop(daemon);
}

#[test]
fn a_shortcut_brings_its_arguments_and_steam_links_are_steams() {
    let s = setup("shortcut");
    let exe = write(
        &s.root.path().join("Games/Moss/moss.exe"),
        red_game(None, None),
    );
    let lnk = write(
        &s.root.path().join("Desktop/Moss.lnk"),
        link_bytes(&LinkSpec {
            local_path: Some(&exe),
            arguments: Some("-windowed -w 1280"),
            ..NO_LINK
        }),
    );
    let url = write(
        &s.root.path().join("Desktop/Fake Ten.url"),
        "[InternetShortcut]\r\nURL=steam://rungameid/10\r\n",
    );
    let other = write(
        &s.root.path().join("Desktop/Other.url"),
        "[InternetShortcut]\r\nURL=steam://rungameid/999\r\n",
    );
    let in_steam = write(
        &s.steam.join("steamapps/common/Fake Ten/bin/ten.exe"),
        red_game(None, None),
    );
    let daemon = start(&s.config);
    let c = client(&s.config.channel);

    let found = inspect(&c, &lnk).unwrap();
    assert!(found.from_shortcut);
    assert_eq!(found.title.as_deref(), Some("Moss"));
    let game = add(&c, &lnk, "Moss").unwrap();
    let file = games_file(&s.data);
    let launch = file.games[&game.id.0].launch.clone().unwrap();
    assert_eq!(
        (launch.exe.as_str(), launch.args.as_slice()),
        (
            exe.as_str(),
            &["-windowed".to_owned(), "-w".to_owned(), "1280".to_owned()][..]
        )
    );

    let steam = inspect(&c, &url).unwrap();
    assert_eq!(steam.kind, FileKind::Steam);
    assert_eq!(steam.steam_app.as_deref(), Some("10"));
    assert_eq!(steam.in_library.map(|g| g.0).as_deref(), Some("steam-10"));
    assert_eq!(inspect(&c, &other).unwrap().in_library, None);
    assert_eq!(kind_of(add(&c, &url, "Ten")).0, "add.steam_game");
    // A program from a Steam game's folder is that game.
    let held = inspect(&c, &in_steam).unwrap();
    assert_eq!(held.in_library.map(|g| g.0).as_deref(), Some("steam-10"));
    stop(daemon);
}

#[test]
fn what_is_not_a_game_is_refused_in_words_ready_codes() {
    let s = setup("refused");
    let zip = write(&s.root.path().join("game.zip"), b"PK");
    let fake = write(&s.root.path().join("fake.exe"), b"not a program");
    let web = write(
        &s.root.path().join("Site.url"),
        "[InternetShortcut]\nURL=https://example.com\n",
    );
    let broken = write(&s.root.path().join("broken.lnk"), b"not a shortcut");
    let gone = s.root.path().join("gone.exe");
    let exe = write(
        &s.root.path().join("Games/G/g.exe"),
        red_game(Some("G"), None),
    );
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let (kind, params) = kind_of(inspect(&c, &zip));
    assert_eq!(
        (kind.as_str(), params.get("ext").and_then(|v| v.as_str())),
        ("add.unsupported_file", Some("zip"))
    );
    assert_eq!(kind_of(inspect(&c, &fake)).0, "add.not_a_program");
    assert_eq!(kind_of(inspect(&c, &web)).0, "add.other_link");
    assert_eq!(kind_of(inspect(&c, &broken)).0, "add.broken_shortcut");
    assert_eq!(
        kind_of(inspect(&c, gone.to_str().unwrap())).0,
        "add.not_found"
    );
    assert_eq!(kind_of(inspect(&c, "relative\\g.exe")).0, "add.not_local");
    for title in ["", "   ", "a\u{7}b", &"x".repeat(201)] {
        assert_eq!(
            kind_of(add(&c, &exe, title)).0,
            "rpc.invalid_params",
            "{title:?}"
        );
    }
    assert!(!s.data.join("games.json").exists(), "nothing was written");
    stop(daemon);
}

#[test]
fn games_the_command_line_added_show_and_old_icons_go() {
    let s = setup("cli");
    let exe = write(
        &s.root.path().join("Games/Cli/cli.exe"),
        red_game(None, None),
    );
    std::fs::create_dir_all(&s.data).unwrap();
    let mut file = GamesFile::default();
    let mut entry = asobia_provider_manual::games_file::GameEntry::titled("From the CLI");
    entry.rules = vec!["<winAppData>/Cli".into()];
    entry.launch = Some(asobia_provider_manual::games_file::LaunchEntry {
        exe: exe.clone(),
        args: Vec::new(),
        cwd: None,
        install_dir: None,
    });
    file.games.insert("local-cli".into(), entry);
    // Rules only: not a game of the manual provider.
    file.games.insert(
        "local-rules".into(),
        asobia_provider_manual::games_file::GameEntry::titled("Rules only"),
    );
    std::fs::write(s.data.join("games.json"), file.to_json()).unwrap();
    let orphan = write(
        &s.data.join("icons/0123456789abcdef0123456789abcdef.png"),
        b"png",
    );
    let fresh = write(
        &s.data.join("icons/fedcba9876543210fedcba9876543210.png"),
        b"png",
    );
    let old = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(&orphan)
        .unwrap()
        .set_modified(old)
        .unwrap();
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let games = list(&c);
    let cli = games.iter().find(|g| g.id.0 == "local-cli").unwrap();
    assert_eq!(
        (cli.title.as_str(), cli.provider.as_str(), cli.installed),
        ("From the CLI", "manual", true)
    );
    assert!(
        !Path::new(&orphan).exists(),
        "an old icon no game names is removed"
    );
    assert!(Path::new(&fresh).exists(), "a new one stays for a day");
    // The rules survive the daemon's next write.
    let other = write(
        &s.root.path().join("Games/Other/other.exe"),
        red_game(None, None),
    );
    add(&c, &other, "Other").unwrap();
    let file = games_file(&s.data);
    assert_eq!(file.games["local-cli"].rules, ["<winAppData>/Cli"]);
    assert!(file.games.contains_key("local-rules"));
    stop(daemon);
}

/// Red team: an old icon a window was shown again was pruned at the next start (its
/// time was that of its first inspection), so the game added from that sheet had none.
#[test]
fn an_icon_shown_again_is_not_pruned_as_old() {
    let s = setup("icon-again");
    let exe = write(
        &s.root.path().join("Games/Again/again.exe"),
        red_game(Some("Again"), None),
    );
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let icon = inspect(&c, &exe).unwrap().icon.unwrap();
    // The first scan, and its pruning, are done once the library answers.
    list(&c);
    let old = SystemTime::now() - Duration::from_secs(2 * 24 * 60 * 60);
    std::fs::File::options()
        .write(true)
        .open(&icon)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(
        inspect(&c, &exe).unwrap().icon.as_deref(),
        Some(icon.as_str())
    );
    stop(daemon);
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    list(&c);
    assert!(
        Path::new(&icon).is_file(),
        "the icon shown a moment ago stays"
    );
    stop(daemon);
}

// ---------------------------------------------------------------- launching a game added by hand

use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, PreSnapshotPolicy};
use asobia_rpc::methods::library::{GameGet, PlayState};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_saves::{GameKey, SnapshotKind, Vault};

/// Runs as fast as the pipeline sleeps: every sleep moves both clocks on at once.
struct FastClock {
    start: jiff::Timestamp,
    nanos: AtomicU64,
}

impl Clock for FastClock {
    fn monotonic(&self) -> Duration {
        Duration::from_nanos(self.nanos.load(Ordering::SeqCst))
    }

    fn wall(&self) -> jiff::Timestamp {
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

/// A program "started" by the pipeline: only its step is recorded, nothing runs. It counts
/// as the one live process of the tree it started until the test lets it go.
#[derive(Clone, Default)]
struct FakeProgram {
    running: Arc<AtomicBool>,
    steps: Arc<Mutex<Vec<LaunchStep>>>,
}

impl FakeProgram {
    fn world(&self) -> LaunchWorld {
        let program = self.clone();
        LaunchWorld {
            clock: Arc::new(FastClock {
                start: jiff::Timestamp::now(),
                nanos: AtomicU64::new(0),
            }),
            processes: Arc::new(move || Box::new(program.clone())),
            steam_running: Arc::new(|_| Ok(false)),
            timings: Timings::default(),
        }
    }
}

impl Processes for FakeProgram {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(false)
    }

    fn start(&mut self, step: &LaunchStep, _watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        self.steps.lock().unwrap().push(step.clone());
        self.running.store(true, Ordering::SeqCst);
        Ok(Box::new(FakeTree {
            running: Arc::clone(&self.running),
        }))
    }
}

struct FakeTree {
    running: Arc<AtomicBool>,
}

impl Tracker for FakeTree {
    fn sample(&mut self) -> Result<Sample, PortError> {
        let live = usize::from(self.running.load(Ordering::SeqCst));
        Ok(Sample {
            tree: Some(TreeSample {
                live,
                all_live: live,
                root_exited: live == 0,
            }),
            in_dirs: 0,
        })
    }
}

fn state_of(client: &Client, id: &GameId) -> PlayState {
    client
        .call::<GameGet>(&GameRef { game: id.clone() })
        .unwrap()
        .state
}

fn wait_for(client: &Client, id: &GameId, want: PlayState) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while state_of(client, id) != want {
        assert!(Instant::now() < deadline, "never {want:?}");
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn a_game_added_by_hand_launches_through_the_pipeline_with_copies_of_its_saves() {
    let s = setup("launch");
    // A harmless program built by the test, never run: the processes are fakes.
    let game_dir = s.root.path().join("Games/Ember");
    let exe = write(&game_dir.join("ember.exe"), red_game(Some("Ember"), None));
    write(&game_dir.join("saves/slot1.sav"), b"level 3");
    let fake = FakeProgram::default();
    let daemon = start_launching(&s.config, fake.world());
    let c = client(&s.config.channel);
    let game = add(&c, &exe, "Ember").unwrap();
    assert!(game.installed, "a program that is there: Play");
    let launch = |pre_snapshot| GameLaunchParams {
        game: game.id.clone(),
        pre_snapshot,
    };
    // Without save rules nobody knows where the saves are.
    match c.call::<GameLaunch>(&launch(PreSnapshotPolicy::Required)) {
        Err(CallError::Rpc(e)) => assert_eq!(e.kind, "launch.unknown_save_paths"),
        other => panic!("{other:?}"),
    }
    // The command line's `saves add` writes the rules into the same games file.
    let mut file = games_file(&s.data);
    file.games.get_mut(&game.id.0).unwrap().rules = vec!["<base>/saves".into()];
    std::fs::write(s.data.join("games.json"), file.to_json()).unwrap();

    c.call::<GameLaunch>(&launch(PreSnapshotPolicy::Required))
        .unwrap();
    wait_for(&c, &game.id, PlayState::Running);
    match fake.steps.lock().unwrap().as_slice() {
        [LaunchStep::Spawn { exe: started, .. }] => assert_eq!(started.as_str(), exe),
        other => panic!("not the program's own start: {other:?}"),
    }
    thread::sleep(Duration::from_millis(100));
    fake.running.store(false, Ordering::SeqCst);
    wait_for(&c, &game.id, PlayState::Idle);
    stop(daemon);

    // A copy before and after, in the vault of the data folder.
    let vault = Vault::open(&s.data.join("vault")).unwrap();
    let key = GameKey::new(game.id.0.clone()).unwrap();
    let kinds: Vec<SnapshotKind> = vault
        .list_game_manifests(&key)
        .unwrap()
        .iter()
        .map(|m| vault.read_manifest(m).unwrap().kind)
        .collect();
    assert_eq!(kinds, [SnapshotKind::PreLaunch, SnapshotKind::PostExit]);
}

/// Red team: `asobia launch add steam-10 --exe ...` made Steam's game a game added by
/// hand in the window, titled `steam-10` and started without Steam.
#[test]
fn a_steam_game_the_command_line_starts_stays_steams() {
    let s = setup("steam-key");
    let exe = write(&s.root.path().join("Games/X/x.exe"), red_game(None, None));
    std::fs::create_dir_all(&s.data).unwrap();
    let mut file = GamesFile::default();
    let mut entry = asobia_provider_manual::games_file::GameEntry::titled("steam-10");
    entry.launch = Some(asobia_provider_manual::games_file::LaunchEntry {
        exe: exe.clone(),
        args: Vec::new(),
        cwd: None,
        install_dir: None,
    });
    file.games.insert("steam-10".into(), entry);
    std::fs::write(s.data.join("games.json"), file.to_json()).unwrap();
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let games = list(&c);
    let ten = games.iter().find(|g| g.id.0 == "steam-10").unwrap();
    assert_eq!(
        (ten.title.as_str(), ten.provider.as_str()),
        ("Fake Ten", "steam")
    );
    stop(daemon);
}

/// "Is it X?" said yes to: the game added by hand keeps what the user said it is (the Steam
/// app, the manifest's name), takes the pictures Steam's library keeps for that app, and
/// its save rules come from the manifest. A guess that is not plain is refused.
#[test]
fn a_guess_said_yes_to_brings_steams_pictures_and_the_manifests_rules() {
    use asobia_rpc::methods::add::IdentifyCandidate;
    use asobia_rpc::methods::saves::{ManifestState, SavesLocations};
    let s = setup("guess");
    let cover = write(
        &s.steam.join("appcache/librarycache/10/library_600x900.jpg"),
        b"not really a picture",
    );
    // The ludusavi manifest the daemon keeps (no network in tests: this copy is read).
    write(
        &s.data.join("cache/ludusavi/manifest.yaml"),
        "Fake Ten:\n  files:\n    <base>/saves: {}\n  steam:\n    id: 10\n",
    );
    let exe = write(
        &s.root.path().join("Games/Fake Ten DRM-free/fake.exe"),
        red_game(Some("Fake Ten DRM-free"), None),
    );
    let daemon = start(&s.config);
    let c = client(&s.config.channel);
    let guess = |title: &str, app: Option<&str>, source: &str| IdentifyCandidate {
        title: title.to_owned(),
        steam_app: app.map(str::to_owned),
        source: source.to_owned(),
        save_rules: 1,
    };
    let add_with = |guess: IdentifyCandidate| {
        c.call::<LibraryAdd>(&AddParams {
            path: exe.clone(),
            title: "Fake Ten".to_owned(),
            args: None,
            guess: Some(guess),
        })
        .map(|r| r.game)
    };
    for bad in [
        guess("Fake Ten", Some("1O"), "ludusavi_folder"),
        guess("  ", Some("10"), "ludusavi_folder"),
        guess("Fake Ten", None, "steam_store"),
        guess("Fake Ten", Some("10"), "a_rumour"),
    ] {
        assert_eq!(kind_of(add_with(bad)).0, "rpc.invalid_params");
    }
    let game = add_with(guess("Fake Ten", Some("10"), "ludusavi_folder")).unwrap();
    assert_eq!(game.title, "Fake Ten");
    assert_eq!(
        game.cover.as_deref().map(Path::new),
        Some(Path::new(&cover)),
        "Steam's cover of app 10"
    );
    let entry = games_file(&s.data).games.remove(&game.id.0).unwrap();
    assert_eq!(
        (entry.steam_app.as_deref(), entry.known_as.as_deref()),
        (Some("10"), Some("Fake Ten"))
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    let places = loop {
        let places = c
            .call::<SavesLocations>(&asobia_rpc::methods::GameRef {
                game: game.id.clone(),
            })
            .unwrap();
        if places.manifest == ManifestState::Ready || Instant::now() > deadline {
            break places;
        }
        thread::sleep(Duration::from_millis(50));
    };
    let rules: Vec<&str> = places.rules.iter().map(|r| r.rule.as_str()).collect();
    assert_eq!(rules, ["<base>/saves"], "{places:?}");
    drop(c);
    stop(daemon);
}
