//! Epic accounts (protocol 1.17, feature `epic_accounts`; 1.18, `epic_sign_in_ways`)
//! against a daemon over the real channel, with the fake legendary and the fake sign-in
//! window run inside the test (`asobia_legendary::fake`, `asobia_signin::fake`): they never
//! go online, open no window and start no program. The downloads of the queue go through
//! the legendary engine and the same fake.
//!
//! Every test uses a channel of its own and a data folder in a temporary folder, a tiny
//! fake Steam folder (no game), and "Fake Epic" (`Sugar`) in the database, owned and not
//! installed. Epic's own launcher is off (never the computer's own).

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::{AppKind, CopyRecord, ExternalId, InstallState, ProviderId};
use asobia_daemon::epic::{SignInWindow, Tooling};
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with_parts,
};
use asobia_legendary::fake::FakeSpawner;
use asobia_legendary::pin::Pin;
use asobia_legendary::tool::sha256_of;
use asobia_legendary::{Call, Child, Spawned, Spawner, Tool};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_rpc::methods::epic::{
    EpicAccountRef, EpicAccounts, EpicSignIn, EpicSignInCancel, EpicSignInCode,
    EpicSignInCodeParams, EpicSignInParams, EpicSignInPhase, EpicSignInWay, EpicSignOut, EpicState,
    EpicToolState,
};
use asobia_rpc::methods::installs::{InstallJob, InstallPhase, InstallsList};
use asobia_rpc::methods::library::{
    GameInstall, GameSummary, InstallBlock, LibraryList, LibraryListParams,
};
use asobia_rpc::methods::settings::{
    SettingsGet, SettingsGetParams, SettingsSet, SettingsSetParams,
};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, NoParams, StreamTransport};
use asobia_signin::fake::{DATA_FILE, FAKE_CODE};
use asobia_store::{Game, Store};
use jiff::Timestamp;

const APP: &str = "Sugar";
const BODY: &[u8] = b"pretend this is the pinned legendary";
const DOWNLOAD: &str = "https://github.com/legendary-gl/legendary/releases/download/9.9.9/fake.exe";

struct NoLinks;

impl Opener for NoLinks {
    fn open(&self, _link: &StoreLink) -> std::io::Result<()> {
        Ok(())
    }
}

/// The network: the pinned program at its address, nothing else. Counts what it is asked.
/// While `held`, a download waits (up to ten seconds): legendary stays `downloading`.
#[derive(Default)]
struct Net {
    asked: AtomicU32,
    body: Mutex<Vec<u8>>,
    held: AtomicBool,
}

impl Fetch for Net {
    fn get(&self, url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if url.as_str() == DOWNLOAD {
            self.asked.fetch_add(1, Ordering::AcqRel);
            let deadline = Instant::now() + Duration::from_secs(10);
            while self.held.load(Ordering::Acquire) && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            return Ok(self.body.lock().unwrap().clone());
        }
        Err(NetError::Unreachable)
    }
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn unique_channel(tag: &str) -> ChannelName {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    ChannelName::new(&format!(
        "asobia-test-epic-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

/// The fake sign-in window, run inside the test as if it were a program
/// (`asobia_signin::fake::main_with`): its standard output is a pipe, a kill ends its next
/// sleep. The word says what it does (`code`, `closed`, `unavailable`, `hang`, ...).
struct FakeWindow {
    word: Mutex<String>,
    calls: Mutex<Vec<Call>>,
    kills: AtomicU32,
}

impl FakeWindow {
    fn new() -> Self {
        Self {
            word: Mutex::new("code".into()),
            calls: Mutex::new(Vec::new()),
            kills: AtomicU32::new(0),
        }
    }

    fn steer(&self, word: &str) {
        *self.word.lock().unwrap() = word.to_owned();
    }
}

struct FakeWindowChild {
    killed: Arc<AtomicBool>,
    exit: std::sync::mpsc::Receiver<i32>,
    code: Option<i32>,
    owner: Arc<FakeWindow>,
}

impl Child for FakeWindowChild {
    fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
        if self.code.is_none() {
            self.code = self.exit.recv_timeout(within).ok();
        }
        self.code
    }

    fn kill(&mut self) {
        if self.code.is_none() {
            self.owner.kills.fetch_add(1, Ordering::AcqRel);
        }
        self.killed.store(true, Ordering::Release);
    }
}

/// Starts [`FakeWindow`]s: the spawner the daemon gets for its sign-in window.
struct FakeWindowSpawner(Arc<FakeWindow>);

impl Spawner for FakeWindowSpawner {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
        let window = Arc::clone(&self.0);
        window.calls.lock().unwrap().push(call.clone());
        let word = window.word.lock().unwrap().clone();
        let args = call.args.clone();
        let (out_read, mut out_write) = std::io::pipe()?;
        let (err_read, err_write) = std::io::pipe()?;
        let killed = Arc::new(AtomicBool::new(false));
        let (exit_tx, exit) = std::sync::mpsc::channel();
        let flag = Arc::clone(&killed);
        thread::Builder::new()
            .name("fake sign-in window".into())
            .spawn(move || {
                let sleep = |d: Duration| {
                    thread::sleep(d);
                    !flag.load(Ordering::Acquire)
                };
                let code =
                    asobia_signin::fake::main_with(args, Some(&word), &mut out_write, &sleep);
                drop(out_write);
                drop(err_write);
                let _ = exit_tx.send(code);
            })?;
        Ok(Spawned {
            child: Box::new(FakeWindowChild {
                killed,
                exit,
                code: None,
                owner: window,
            }),
            stdout: Box::new(out_read),
            stderr: Box::new(err_read),
        })
    }
}

struct Setup {
    _root: tempfile::TempDir,
    data: PathBuf,
    config: Config,
    game: String,
    net: Arc<Net>,
    spawner: Arc<FakeSpawner>,
    window: Arc<FakeWindow>,
    /// The sign-in window's program is there (a file; the fake runs inside the test).
    window_there: bool,
    /// How long a sign-in waits for its code (the daemon's ten minutes when `None`).
    code_wait: Option<Duration>,
}

fn setup(tag: &str) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = root.path().join("Steam");
    write(
        &steam.join("steamapps/libraryfolders.vdf"),
        "\"libraryfolders\"\n{\n}\n",
    );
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
        epic_runs: EpicRuns::Off,
        epic_games_dir: Some(root.path().join("Games")),
    };
    let game = seed_epic_game(&data);
    Setup {
        _root: root,
        data,
        config,
        game,
        net: Arc::new(Net::default()),
        spawner: Arc::new(FakeSpawner::new()),
        window: Arc::new(FakeWindow::new()),
        window_there: true,
        code_wait: None,
    }
}

/// "Fake Epic" in the database, owned and not installed.
fn seed_epic_game(data: &Path) -> String {
    let store = Store::open(&data.join("asobia.db")).unwrap();
    let key = asobia_daemon::library::store_game_key("epic", APP).unwrap();
    let record = CopyRecord {
        external_id: ExternalId(APP.into()),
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
            game.ext.insert("epic".into(), APP.into());
            w.put_game(&game)?;
            w.put_copy(&key, &ProviderId("epic".into()), &record, now)?;
            Ok(())
        })
        .unwrap();
    store.close().unwrap();
    id
}

fn pin_of(body: &[u8]) -> Pin {
    let (sha256, size) = sha256_of(body).unwrap();
    Pin {
        version: "9.9.9".into(),
        url: DOWNLOAD.into(),
        size,
        sha256,
    }
}

/// legendary already there: a file pinned as it is.
fn tool_there(s: &Setup) -> Tool {
    let program = s.data.join("fake-legendary.exe");
    write(&program, BODY);
    Tool::at(&s.data, program, pin_of(BODY))
}

/// legendary not downloaded yet: the network has `body` at its address.
fn tool_to_download(s: &Setup, body: &[u8]) -> Tool {
    *s.net.body.lock().unwrap() = body.to_vec();
    Tool::new(&s.data, Some(pin_of(BODY)))
}

type Daemon = (Arc<AtomicBool>, thread::JoinHandle<Outcome>);

fn start(s: &Setup, tool: Tool) -> Daemon {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let outside = Outside {
        opener: Arc::new(NoLinks),
        fetch: Arc::clone(&s.net) as Arc<dyn Fetch>,
        quiet: Arc::new(NoQuiet),
    };
    let program = s.data.join("fake-signin.exe");
    if s.window_there {
        write(&program, b"pretend this is the sign-in window");
    }
    let mut window = SignInWindow::given(
        &s.data,
        Some(program),
        Arc::new(FakeWindowSpawner(Arc::clone(&s.window))),
    );
    if let Some(wait) = s.code_wait {
        window = window.with_wait(wait);
    }
    let tooling = Tooling::Given {
        tool,
        spawner: Arc::clone(&s.spawner) as Arc<dyn asobia_legendary::Spawner>,
        window,
    };
    let handle = thread::spawn(move || {
        run_with_parts(
            &config,
            false,
            &flag,
            outside,
            LaunchWorld::system(),
            Vec::new(),
            tooling,
        )
    });
    (stop, handle)
}

fn stop(daemon: Daemon) {
    daemon.0.store(true, Ordering::Release);
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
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
    assert!(hello.features.iter().any(|f| f == "epic_accounts"));
    assert!(hello.features.iter().any(|f| f == "epic_sign_in_ways"));
    assert!(hello.protocol.minor >= 18);
    (client, events)
}

fn listed(client: &Client, id: &str) -> GameSummary {
    // The first scan may still run: the game comes with it.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let games = client
            .call::<LibraryList>(&LibraryListParams::default())
            .map(|l| l.games);
        if let Ok(games) = games
            && let Some(game) = games.into_iter().find(|g| g.id.0 == id)
        {
            return game;
        }
        assert!(Instant::now() < deadline, "{id} is not listed");
        thread::sleep(Duration::from_millis(50));
    }
}

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

fn accounts(client: &Client) -> EpicState {
    client.call::<EpicAccounts>(&NoParams {}).unwrap()
}

/// Waits for an `epic.changed` whose sign-in is over; the last one.
fn sign_in_end(events: &EventStream) -> EpicState {
    let deadline = Instant::now() + Duration::from_secs(20);
    let mut phases = Vec::new();
    loop {
        assert!(
            Instant::now() < deadline,
            "the sign-in never ended: {phases:?}"
        );
        let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        if event.method != "epic.changed" {
            continue;
        }
        let state: EpicState =
            serde_json::from_value(serde_json::Value::Object(event.params)).unwrap();
        let phase = state.sign_in.as_ref().map(|s| s.state);
        phases.push(phase);
        if phase.is_some_and(EpicSignInPhase::is_final) {
            return state;
        }
    }
}

fn job_end(events: &EventStream) -> InstallJob {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(Instant::now() < deadline, "the job never ended");
        let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        if event.method != "install.changed" {
            continue;
        }
        let job: InstallJob =
            serde_json::from_value(serde_json::Value::Object(event.params)).unwrap();
        if job.state.is_final() {
            return job;
        }
    }
}

/// Two owners of one game, a third profile that only has games outside this library.
/// A visibility change must survive a restart and leave sign-ins and ownership intact.
#[test]
fn library_profiles_follow_owned_app_names_across_restarts() {
    let s = setup("owners");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    assert!(listed(&client, &s.game).accounts.is_empty());
    let mut keys = Vec::new();
    for (name, owns) in [("First", "Sugar"), ("Second", "Sugar"), ("Third", "sugar")] {
        s.spawner
            .steer_all(&[&format!("name={name}"), &format!("owns={owns}")]);
        client
            .call::<EpicSignIn>(&EpicSignInParams::default())
            .unwrap();
        let state = sign_in_end(&events);
        assert_eq!(state.sign_in.unwrap().state, EpicSignInPhase::Done);
        assert_eq!(state.accounts.len(), keys.len() + 1);
        let profile = state.accounts.last().unwrap();
        assert_eq!(profile.name.as_deref(), Some(name));
        let key = profile.library_key.clone().unwrap();
        assert!(asobia_rpc::methods::settings::is_account_key(&key));
        assert!(key.starts_with("epic-"));
        assert!(!key.contains(&profile.account));
        assert!(!keys.contains(&key));
        keys.push(key);
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).accounts.len() != 2 {
        assert!(Instant::now() < deadline, "both exact owners should appear");
        thread::sleep(Duration::from_millis(20));
    }
    let hidden = serde_json::json!([keys[0]]);
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "library.hidden_accounts".into(),
            value: hidden.clone(),
        })
        .unwrap();
    client.close();
    stop(daemon);

    let daemon = start(&s, tool_there(&s));
    let (client, _) = connect(&s);
    let saved = client
        .call::<SettingsGet>(&SettingsGetParams::default())
        .unwrap();
    assert_eq!(saved.values["library.hidden_accounts"], hidden);
    let profiles = accounts(&client).accounts;
    assert_eq!(profiles.len(), 3);
    assert!(profiles.iter().all(|p| p.signed_in));
    assert_eq!(
        profiles
            .iter()
            .filter_map(|p| p.library_key.clone())
            .collect::<Vec<_>>(),
        keys
    );
    let game = listed(&client, &s.game);
    assert_eq!(
        game.accounts
            .iter()
            .map(|a| a.key.clone())
            .collect::<Vec<_>>(),
        keys[..2]
    );
    assert!(game.accounts.iter().all(|a| !a.played && a.playtime_s == 0));
    client
        .call::<EpicSignOut>(&EpicAccountRef {
            account: profiles[0].account.clone(),
        })
        .unwrap();
    let remaining = listed(&client, &s.game).accounts;
    assert_eq!(remaining.len(), 1);
    assert_eq!(remaining[0].key, keys[1]);
    client.close();
    stop(daemon);
}

#[test]
fn a_signed_in_account_gives_epic_games_their_download_through_legendary() {
    let s = setup("signin");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    let before = accounts(&client);
    assert_eq!(before.tool.state, EpicToolState::Ready);
    assert!(before.accounts.is_empty());
    assert_eq!(
        listed(&client, &s.game).install_block,
        Some(InstallBlock::SignIn)
    );

    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let after = sign_in_end(&events);
    let signed = after.sign_in.clone().unwrap();
    assert_eq!(signed.state, EpicSignInPhase::Done);
    assert_eq!(after.accounts.len(), 1);
    let account = &after.accounts[0];
    assert_eq!(account.account, signed.account.unwrap());
    assert_eq!(account.name.as_deref(), Some("Fake Player"));
    assert!(account.signed_in);
    assert_eq!((account.games, account.installed), (Some(3), 0));
    // Download now: a job of the queue through legendary.
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).install_block.is_some() {
        assert!(Instant::now() < deadline, "Download never came");
        thread::sleep(Duration::from_millis(50));
    }
    let job = client
        .call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })
        .unwrap()
        .job
        .unwrap();
    let ended = job_end(&events);
    assert_eq!((ended.job, ended.state), (job, InstallPhase::Done));
    assert_eq!(ended.done_bytes, 64 * 1024 * 1024);
    // Asobia cannot start it yet: the window is told so, not "have fun".
    assert!(ended.start_later);
    let game = listed(&client, &s.game);
    assert_eq!(game.installed_by.as_deref(), Some("legendary"));
    // legendary's own list says so, not Epic's launcher's: installed all the same, so
    // the window offers "Check files" and "Delete from disk", not a second Download, and
    // keeps Play off with the reason.
    assert!(game.installed);
    assert_eq!(game.install_block, Some(InstallBlock::StartLater));
    assert_eq!(accounts(&client).accounts[0].installed, 1);
    // The test listing has no Sugar. Its installation tells us the owner all the same.
    assert_eq!(game.accounts.len(), 1);
    assert_eq!(Some(&game.accounts[0].key), account.library_key.as_ref());
    assert_eq!(
        error_kind(client.call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })),
        "library.not_installable"
    );
    // A row that is signed in is not signed in "again".
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams {
            account: Some(account.account.clone()),
            ..EpicSignInParams::default()
        })),
        "epic.already_signed_in"
    );

    // Signing out keeps the account while legendary installed a game through it.
    let key = account.account.clone();
    client
        .call::<EpicSignOut>(&EpicAccountRef {
            account: key.clone(),
        })
        .unwrap();
    let out = accounts(&client);
    assert_eq!(out.accounts.len(), 1);
    assert!(!out.accounts[0].signed_in);
    assert_eq!(
        error_kind(client.call::<EpicSignOut>(&EpicAccountRef {
            account: "0000000000000000".into()
        })),
        "epic.unknown_account"
    );
    client.close();
    stop(daemon);
    // The log: names of commands and steps, never the account's name or its key.
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(log.contains("legendary: sign-in ended 0"), "{log}");
    assert!(log.contains("legendary: install ended 0"), "{log}");
    assert!(log.contains("epic: the sign-in window opened"), "{log}");
    for never in ["Fake Player", key.as_str(), "eg1~", FAKE_CODE] {
        assert!(!log.contains(never), "{never} in the log");
    }
}

#[test]
fn legendary_is_downloaded_only_after_a_yes_and_only_when_it_is_the_pinned_one() {
    // The network has another body of the same length: thrown away, nothing runs.
    let s = setup("download");
    let other: Vec<u8> = BODY.iter().map(|b| b ^ 1).collect();
    let daemon = start(&s, tool_to_download(&s, &other));
    let (client, events) = connect(&s);
    assert_eq!(accounts(&client).tool.state, EpicToolState::Missing);
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams::default())),
        "epic.tool_missing"
    );
    assert_eq!(
        s.net.asked.load(Ordering::Acquire),
        0,
        "nothing downloaded before a yes"
    );
    client
        .call::<EpicSignIn>(&EpicSignInParams {
            get_tool: true,
            account: None,
            way: None,
        })
        .unwrap();
    let end = sign_in_end(&events);
    let failed = end.sign_in.unwrap();
    assert_eq!(failed.state, EpicSignInPhase::Failed);
    assert_eq!(failed.error.unwrap().kind, "epic.tool_bad");
    assert!(
        s.spawner.calls().is_empty(),
        "a program that is not the pinned one never runs"
    );
    assert_eq!(accounts(&client).tool.state, EpicToolState::Missing);

    // The pinned body: downloaded, checked, then the sign-in.
    *s.net.body.lock().unwrap() = BODY.to_vec();
    client
        .call::<EpicSignIn>(&EpicSignInParams {
            get_tool: true,
            account: None,
            way: None,
        })
        .unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Done);
    assert_eq!(end.tool.state, EpicToolState::Ready);
    assert_eq!(s.net.asked.load(Ordering::Acquire), 2);
    client.close();
    stop(daemon);
}

#[test]
fn the_network_switch_and_a_sign_in_on_its_way_refuse_another() {
    let s = setup("refuse");
    s.spawner.steer_all(&["auth=hang"]);
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams::default())),
        "epic.busy"
    );
    client
        .call::<asobia_rpc::methods::epic::EpicSignInCancel>(&NoParams {})
        .unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Cancelled);
    assert!(end.accounts.is_empty());

    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "trailers.download".into(),
            value: serde_json::json!(false),
        })
        .unwrap();
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams::default())),
        "epic.network_off"
    );
    client.close();
    stop(daemon);
}

/// The network switch turned off while legendary signs in with the code: the sign-in ends
/// (`epic.network_off`), it does not wait for its time.
#[test]
fn the_network_switch_turned_off_ends_a_sign_in() {
    let s = setup("switch");
    s.spawner.steer_all(&["auth=hang"]);
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    thread::sleep(Duration::from_millis(200));
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "trailers.download".into(),
            value: serde_json::json!(false),
        })
        .unwrap();
    let end = sign_in_end(&events);
    let failed = end.sign_in.unwrap();
    assert_eq!(failed.state, EpicSignInPhase::Failed);
    assert_eq!(failed.error.unwrap().kind, "epic.network_off");
    assert!(end.accounts.is_empty());
    client.close();
    stop(daemon);
}

/// An install finds the account's sign-in expired (legendary deletes it, as 0.21.1 does):
/// the window hears the account is signed out, and Epic games say "sign in" again instead
/// of offering a Download that fails the same way.
#[test]
fn an_install_that_finds_the_sign_in_gone_tells_the_window() {
    let s = setup("expired");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let key = sign_in_end(&events).sign_in.unwrap().account.unwrap();
    write(
        &s.data.join("epic").join(&key).join("fake-scenario"),
        "install=expired",
    );
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).install_block.is_some() {
        assert!(Instant::now() < deadline, "Download never came");
        thread::sleep(Duration::from_millis(50));
    }
    client
        .call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })
        .unwrap();
    let ended = job_end(&events);
    assert_eq!(ended.state, InstallPhase::Failed);
    assert_eq!(ended.error.unwrap().kind, "install.signed_out");
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let signed_out = !accounts(&client).accounts[0].signed_in;
        let block = listed(&client, &s.game).install_block;
        if signed_out && block == Some(InstallBlock::SignIn) {
            break;
        }
        assert!(Instant::now() < deadline, "{signed_out} {block:?}");
        thread::sleep(Duration::from_millis(50));
    }
    client.close();
    stop(daemon);
}

#[test]
fn without_epic_the_state_says_unsupported() {
    let s = setup("off");
    let stop_flag = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop_flag);
    let config = s.config.clone();
    let outside = Outside {
        opener: Arc::new(NoLinks),
        fetch: Arc::clone(&s.net) as Arc<dyn Fetch>,
        quiet: Arc::new(NoQuiet),
    };
    let handle = thread::spawn(move || {
        run_with_parts(
            &config,
            false,
            &flag,
            outside,
            LaunchWorld::system(),
            Vec::new(),
            Tooling::Off,
        )
    });
    let (client, _events) = connect(&s);
    let state = accounts(&client);
    assert_eq!(state.tool.state, EpicToolState::Unsupported);
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams::default())),
        "epic.unsupported"
    );
    // No engine for Epic: its games keep `later`.
    assert_eq!(
        listed(&client, &s.game).install_block,
        Some(InstallBlock::Later)
    );
    client.close();
    stop((stop_flag, handle));
}

/// Every file named `name` under `dir`, at any depth.
fn rt2_find(dir: &Path, name: &str, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rt2_find(&path, name, found);
        } else if path.file_name().is_some_and(|n| n == name) {
            found.push(path);
        }
    }
}

/// An uninstall whose files began to go goes on after a restart (Q8). When legendary
/// already forgot the game meanwhile (its end was never heard), there is no folder to
/// look at and nothing of the engine's left on the disk: the engine still runs, says
/// "finished", and the owner goes.
#[test]
fn rt2_an_uninstall_going_on_after_legendary_forgot_the_game_forgets_the_owner() {
    let s = setup("rt2-gone");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    sign_in_end(&events);
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).install_block.is_some() {
        assert!(Instant::now() < deadline, "Download never came");
        thread::sleep(Duration::from_millis(50));
    }
    client
        .call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })
        .unwrap();
    assert_eq!(job_end(&events).state, InstallPhase::Done);
    client.close();
    stop(daemon);
    let mut lists = Vec::new();
    rt2_find(&s.data, "installed.json", &mut lists);
    assert_eq!(lists.len(), 1);
    write(&lists[0], "{}");
    let file = s.data.join("installs.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let target = saved["owners"][0]["target"].clone();
    saved["jobs"] = serde_json::json!([{
        "id": "rt2-job", "game": s.game, "target": target, "verb": "uninstall",
        "engine": "legendary", "disk": "?", "phase": "queued", "order": 99,
        "files_going": true
    }]);
    write(&file, serde_json::to_string(&saved).unwrap());
    let daemon = start(&s, tool_there(&s));
    let (client, _events) = connect(&s);
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut by = listed(&client, &s.game).installed_by;
    while by.is_some() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(100));
        by = listed(&client, &s.game).installed_by;
    }
    client.close();
    stop(daemon);
    assert_eq!(by, None);
}

/// Q8 again, but the folder legendary last named for the game is still on the disk
/// (legendary forgot the game, its files stayed): the job does not say "removed". It ends
/// `install.files_left` naming the folder, the owner goes, and nothing is deleted. Before,
/// it ended "finished" without a look at the folder: gigabytes and any saves stayed,
/// unnamed.
#[test]
fn rt3_an_uninstall_after_legendary_forgot_the_game_names_the_folder_left() {
    let s = setup("rt3-left");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    sign_in_end(&events);
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).install_block.is_some() {
        assert!(Instant::now() < deadline, "Download never came");
        thread::sleep(Duration::from_millis(50));
    }
    client
        .call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })
        .unwrap();
    assert_eq!(job_end(&events).state, InstallPhase::Done);
    client.close();
    stop(daemon);
    let file = s.data.join("installs.json");
    let mut saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    // The folder legendary named after the install is kept with the owner.
    let folder = PathBuf::from(saved["owners"][0]["folder"].as_str().unwrap());
    assert!(folder.ends_with(APP), "{}", folder.display());
    write(&folder.join("Saved/slot1.sav"), "forty hours");
    let mut lists = Vec::new();
    rt2_find(&s.data, "installed.json", &mut lists);
    assert_eq!(lists.len(), 1);
    write(&lists[0], "{}");
    let target = saved["owners"][0]["target"].clone();
    saved["jobs"] = serde_json::json!([{
        "id": "rt3-job", "game": s.game, "target": target, "verb": "uninstall",
        "engine": "legendary", "disk": "?", "phase": "queued", "order": 99,
        "files_going": true
    }]);
    write(&file, serde_json::to_string(&saved).unwrap());
    let daemon = start(&s, tool_there(&s));
    let (client, _events) = connect(&s);
    let deadline = Instant::now() + Duration::from_secs(8);
    let ended = loop {
        let queue = client.call::<InstallsList>(&NoParams {}).unwrap();
        if let Some(job) = queue
            .jobs
            .into_iter()
            .find(|j| j.job.0 == "rt3-job" && j.state.is_final())
        {
            break job;
        }
        assert!(Instant::now() < deadline, "the job never ended");
        thread::sleep(Duration::from_millis(100));
    };
    let by = listed(&client, &s.game).installed_by;
    client.close();
    stop(daemon);
    assert_eq!(ended.state, InstallPhase::Failed);
    let error = ended.error.unwrap();
    assert_eq!(error.kind, "install.files_left");
    assert_eq!(
        error.params.get("folder").and_then(|f| f.as_str()),
        folder.to_str()
    );
    assert_eq!(by, None, "the owner went");
    assert!(folder.join("Saved/slot1.sav").is_file(), "nothing deleted");
}

// ----- the two ways to the code (1.18) ---------------------------------------------------

/// Waits for an `epic.changed` whose sign-in is in `want`; that state. A sign-in that ends
/// in another phase fails the test.
fn sign_in_phase(events: &EventStream, want: EpicSignInPhase) -> EpicState {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        assert!(
            Instant::now() < deadline,
            "the sign-in never came to {want:?}"
        );
        let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
            continue;
        };
        if event.method != "epic.changed" {
            continue;
        }
        let state: EpicState =
            serde_json::from_value(serde_json::Value::Object(event.params)).unwrap();
        let phase = state.sign_in.as_ref().map(|s| s.state);
        if phase == Some(want) {
            return state;
        }
        assert!(
            !phase.is_some_and(EpicSignInPhase::is_final),
            "the sign-in ended in {phase:?} before {want:?}"
        );
    }
}

fn browser_way() -> EpicSignInParams {
    EpicSignInParams {
        way: Some(EpicSignInWay::Browser),
        ..EpicSignInParams::default()
    }
}

fn paste(client: &Client, text: &str) -> Result<asobia_rpc::method::NoResult, CallError> {
    client.call::<EpicSignInCode>(&EpicSignInCodeParams { text: text.into() })
}

/// legendary's `auth` runs, as their arguments.
fn auth_runs(s: &Setup) -> Vec<Vec<String>> {
    s.spawner
        .calls()
        .iter()
        .map(|c| {
            c.args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        })
        .filter(|args| args.first().is_some_and(|a| a == "auth"))
        .collect()
}

/// The sign-in windows' folders still on the disk.
fn window_folders_left(s: &Setup) -> usize {
    std::fs::read_dir(s.data.join("tools").join("signin"))
        .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0)
}

/// Epic's JSON page, as the player copies it from the browser.
fn json_page(code: &str) -> String {
    format!(
        "Pretty-print\n{{\"warning\":\"Do not share this code with any 3rd party service.\",\"redirectUrl\":\"https://localhost/launcher/authorized?code={code}\",\"authorizationCode\":\"{code}\",\"exchangeCode\":null,\"sid\":null}}"
    )
}

#[test]
fn the_window_way_signs_in_with_the_code_the_window_caught() {
    let s = setup("window");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Done);
    assert_eq!(end.accounts.len(), 1);
    // One window, for Epic's recipe, in a folder of its own under tools/signin, which went.
    let calls = s.window.calls.lock().unwrap().clone();
    assert_eq!(calls.len(), 1);
    let args = asobia_signin::Args::parse(calls[0].args.clone()).unwrap();
    assert_eq!(args.recipe.id, "epic");
    assert!(args.data.starts_with(s.data.join("tools").join("signin")));
    assert!(!args.data.join(DATA_FILE).exists());
    assert_eq!(window_folders_left(&s), 0);
    // Nothing of someone else's WebView2 settings reaches it.
    assert!(
        calls[0]
            .env
            .iter()
            .any(|(k, v)| k == "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS" && v.is_none())
    );
    // legendary got the code once, as its argument.
    assert_eq!(auth_runs(&s), [vec!["auth", "--code", FAKE_CODE]]);
    client.close();
    stop(daemon);
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(
        log.contains("epic: the sign-in window caught a code"),
        "{log}"
    );
    assert!(!log.contains(FAKE_CODE), "the code in the log");
}

#[test]
fn a_closed_window_cancels_an_unavailable_one_says_so_and_no_code_fails() {
    let s = setup("closed");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    for (word, phase, error) in [
        ("closed", EpicSignInPhase::Cancelled, None),
        (
            "unavailable",
            EpicSignInPhase::Failed,
            Some("epic.window_unavailable"),
        ),
        (
            "garbage",
            EpicSignInPhase::Failed,
            Some("epic.sign_in_failed"),
        ),
    ] {
        s.window.steer(word);
        client
            .call::<EpicSignIn>(&EpicSignInParams::default())
            .unwrap();
        let end = sign_in_end(&events);
        let state = end.sign_in.unwrap();
        assert_eq!(state.state, phase, "{word}");
        assert_eq!(state.error.map(|e| e.kind).as_deref(), error, "{word}");
        assert!(end.accounts.is_empty(), "{word}");
    }
    assert!(
        auth_runs(&s).is_empty(),
        "legendary never ran without a code"
    );
    assert_eq!(window_folders_left(&s), 0);
    client.close();
    stop(daemon);
}

#[test]
fn without_the_windows_program_the_window_way_is_refused_at_once() {
    let mut s = setup("noprogram");
    s.window_there = false;
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    assert_eq!(
        error_kind(client.call::<EpicSignIn>(&EpicSignInParams::default())),
        "epic.window_unavailable"
    );
    assert!(s.window.calls.lock().unwrap().is_empty());
    // The browser way still works.
    client.call::<EpicSignIn>(&browser_way()).unwrap();
    sign_in_phase(&events, EpicSignInPhase::WaitingCode);
    client.call::<EpicSignInCancel>(&NoParams {}).unwrap();
    assert_eq!(
        sign_in_end(&events).sign_in.unwrap().state,
        EpicSignInPhase::Cancelled
    );
    client.close();
    stop(daemon);
}

#[test]
fn a_cancel_while_the_window_is_open_ends_it() {
    let s = setup("cancelwindow");
    s.window.steer("hang");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.window.calls.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "the window never opened");
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        accounts(&client).sign_in.unwrap().state,
        EpicSignInPhase::Waiting
    );
    thread::sleep(Duration::from_millis(100));
    client.call::<EpicSignInCancel>(&NoParams {}).unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Cancelled);
    assert!(
        s.window.kills.load(Ordering::Acquire) >= 1,
        "the window was ended"
    );
    assert_eq!(window_folders_left(&s), 0);
    assert!(auth_runs(&s).is_empty());
    client.close();
    stop(daemon);
}

#[test]
fn the_browser_way_waits_for_a_paste_and_a_paste_without_a_code_is_refused() {
    let s = setup("browser");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client.call::<EpicSignIn>(&browser_way()).unwrap();
    let waiting = sign_in_phase(&events, EpicSignInPhase::WaitingCode);
    assert_eq!(
        waiting.sign_in.unwrap().browser_url.as_deref(),
        Some(asobia_signin::EPIC.browser_url)
    );
    // Words without a code, and a text too long: refused at once, still waiting.
    assert_eq!(
        error_kind(paste(&client, "my secret pasted words")),
        "epic.code_bad"
    );
    let too_long = format!("{}{}", json_page(FAKE_CODE), " ".repeat(5000));
    assert_eq!(error_kind(paste(&client, &too_long)), "epic.code_bad");
    let still = accounts(&client).sign_in.unwrap();
    assert_eq!(still.state, EpicSignInPhase::WaitingCode);
    // The whole page: its code goes to legendary.
    paste(&client, &json_page(FAKE_CODE)).unwrap();
    // Once: a second paste finds no sign-in waiting.
    assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Done);
    assert_eq!(end.accounts.len(), 1);
    assert!(
        s.window.calls.lock().unwrap().is_empty(),
        "no window opened"
    );
    assert_eq!(auth_runs(&s), [vec!["auth", "--code", FAKE_CODE]]);
    client.close();
    stop(daemon);
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(log.contains("epic: a pasted text held no code"), "{log}");
    for never in [FAKE_CODE, "secret pasted words", "Pretty-print"] {
        assert!(!log.contains(never), "{never} in the log");
    }
}

#[test]
fn a_code_with_no_sign_in_waiting_for_a_paste_is_refused() {
    let s = setup("notwaiting");
    s.window.steer("hang");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    // No sign-in at all.
    assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    // A sign-in that goes the window way does not take pastes.
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    sign_in_phase(&events, EpicSignInPhase::Waiting);
    assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    client.call::<EpicSignInCancel>(&NoParams {}).unwrap();
    assert_eq!(
        sign_in_end(&events).sign_in.unwrap().state,
        EpicSignInPhase::Cancelled
    );
    assert!(auth_runs(&s).is_empty());
    client.close();
    stop(daemon);
}

#[test]
fn the_network_switch_turned_off_ends_a_wait_for_a_paste() {
    let s = setup("browseroff");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client.call::<EpicSignIn>(&browser_way()).unwrap();
    sign_in_phase(&events, EpicSignInPhase::WaitingCode);
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "trailers.download".into(),
            value: serde_json::json!(false),
        })
        .unwrap();
    let end = sign_in_end(&events);
    let failed = end.sign_in.unwrap();
    assert_eq!(failed.state, EpicSignInPhase::Failed);
    assert_eq!(failed.error.unwrap().kind, "epic.network_off");
    assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    assert!(auth_runs(&s).is_empty());
    client.close();
    stop(daemon);
}

/// The account folders under `<data>/epic` (a sign-in's own while it runs, then the kept
/// ones).
fn account_folders(s: &Setup) -> usize {
    std::fs::read_dir(s.data.join("epic"))
        .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0)
}

/// Waits until the fake window was started `n` times.
fn window_started(s: &Setup, n: usize) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while s.window.calls.lock().unwrap().len() < n {
        assert!(Instant::now() < deadline, "the window never opened");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The window may print other lines before its code (a message of WebView2's, say): they
/// are skipped and the code still comes.
#[test]
fn lines_before_the_code_are_skipped() {
    let s = setup("noise");
    s.window.steer("noise");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Done);
    assert_eq!(auth_runs(&s), [vec!["auth", "--code", FAKE_CODE]]);
    client.close();
    stop(daemon);
}

/// The daemon stopping while a sign-in waits for its code, either way: the stop does not
/// wait for the code's time, the window is ended, and nothing of the sign-in stays.
#[test]
fn the_daemon_stopping_ends_a_sign_in_that_waits_for_its_code() {
    let s = setup("stopwaiting");
    s.window.steer("hang");
    for way in [EpicSignInWay::Window, EpicSignInWay::Browser] {
        let daemon = start(&s, tool_there(&s));
        let (client, events) = connect(&s);
        client
            .call::<EpicSignIn>(&EpicSignInParams {
                way: Some(way),
                ..EpicSignInParams::default()
            })
            .unwrap();
        let want = match way {
            EpicSignInWay::Window => EpicSignInPhase::Waiting,
            EpicSignInWay::Browser => EpicSignInPhase::WaitingCode,
        };
        sign_in_phase(&events, want);
        if way == EpicSignInWay::Window {
            window_started(&s, 1);
        }
        let asked = Instant::now();
        client.close();
        stop(daemon);
        assert!(
            asked.elapsed() < Duration::from_secs(15),
            "{way:?}: the stop waited {:?}",
            asked.elapsed()
        );
        assert_eq!(
            account_folders(&s),
            0,
            "{way:?}: the new account's folder went"
        );
        assert_eq!(window_folders_left(&s), 0, "{way:?}");
    }
    assert!(
        s.window.kills.load(Ordering::Acquire) >= 1,
        "the window was ended"
    );
    assert!(auth_runs(&s).is_empty());
}

/// No code in time, either way: `epic.sign_in_failed`, the window is ended, the new
/// account's folder goes, and a paste after that finds no sign-in waiting.
#[test]
fn a_sign_in_without_a_code_in_time_fails_and_leaves_nothing() {
    let mut s = setup("timeout");
    s.code_wait = Some(Duration::from_millis(300));
    s.window.steer("hang");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    for way in [EpicSignInWay::Window, EpicSignInWay::Browser] {
        client
            .call::<EpicSignIn>(&EpicSignInParams {
                way: Some(way),
                ..EpicSignInParams::default()
            })
            .unwrap();
        let end = sign_in_end(&events);
        let failed = end.sign_in.unwrap();
        assert_eq!(failed.state, EpicSignInPhase::Failed, "{way:?}");
        assert_eq!(
            failed.error.map(|e| e.kind).as_deref(),
            Some("epic.sign_in_failed"),
            "{way:?}"
        );
        assert!(end.accounts.is_empty(), "{way:?}");
        assert_eq!(
            account_folders(&s),
            0,
            "{way:?}: the new account's folder went"
        );
        assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    }
    assert!(s.window.kills.load(Ordering::Acquire) >= 1);
    assert_eq!(window_folders_left(&s), 0);
    assert!(auth_runs(&s).is_empty());
    client.close();
    stop(daemon);
}

/// A paste while legendary is still downloading finds no sign-in waiting for one; the
/// browser way takes pastes once the download is over.
#[test]
fn a_paste_while_legendary_downloads_is_refused() {
    let s = setup("pastedownloading");
    s.net.held.store(true, Ordering::Release);
    let daemon = start(&s, tool_to_download(&s, BODY));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams {
            get_tool: true,
            ..browser_way()
        })
        .unwrap();
    sign_in_phase(&events, EpicSignInPhase::Downloading);
    assert_eq!(error_kind(paste(&client, FAKE_CODE)), "epic.not_waiting");
    s.net.held.store(false, Ordering::Release);
    sign_in_phase(&events, EpicSignInPhase::WaitingCode);
    paste(&client, FAKE_CODE).unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Done);
    assert_eq!(auth_runs(&s), [vec!["auth", "--code", FAKE_CODE]]);
    client.close();
    stop(daemon);
}

/// A row signed out (kept for the game legendary installed through it) signed in again: a
/// window closed leaves the row as it was (folder, game, signed out), and a paste on the
/// browser way signs the same row in.
#[test]
fn a_signed_out_row_signs_in_again_either_way() {
    let s = setup("again");
    let daemon = start(&s, tool_there(&s));
    let (client, events) = connect(&s);
    client
        .call::<EpicSignIn>(&EpicSignInParams::default())
        .unwrap();
    let key = sign_in_end(&events).sign_in.unwrap().account.unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while listed(&client, &s.game).install_block.is_some() {
        assert!(Instant::now() < deadline, "Download never came");
        thread::sleep(Duration::from_millis(50));
    }
    client
        .call::<GameInstall>(&GameRef {
            game: GameId(s.game.clone()),
        })
        .unwrap();
    assert_eq!(job_end(&events).state, InstallPhase::Done);
    client
        .call::<EpicSignOut>(&EpicAccountRef {
            account: key.clone(),
        })
        .unwrap();
    let out = accounts(&client);
    assert_eq!(out.accounts.len(), 1);
    assert!(!out.accounts[0].signed_in);
    let again = || EpicSignInParams {
        account: Some(key.clone()),
        ..EpicSignInParams::default()
    };

    // The window way, closed: the row stays as it was. (The events so far still carry the
    // first sign-in's end: read away first.)
    while events.recv_timeout(Duration::from_millis(100)).is_ok() {}
    s.window.steer("closed");
    client.call::<EpicSignIn>(&again()).unwrap();
    let end = sign_in_end(&events);
    assert_eq!(end.sign_in.unwrap().state, EpicSignInPhase::Cancelled);
    assert_eq!(end.accounts.len(), 1);
    let row = &end.accounts[0];
    assert_eq!(
        (row.account.as_str(), row.signed_in, row.installed),
        (key.as_str(), false, 1)
    );
    assert!(
        s.data.join("epic").join(&key).is_dir(),
        "the row's folder stays"
    );
    assert_eq!(account_folders(&s), 1);

    // The browser way: the paste signs the same row in.
    client
        .call::<EpicSignIn>(&EpicSignInParams {
            way: Some(EpicSignInWay::Browser),
            ..again()
        })
        .unwrap();
    sign_in_phase(&events, EpicSignInPhase::WaitingCode);
    paste(&client, &json_page(FAKE_CODE)).unwrap();
    let end = sign_in_end(&events);
    let done = end.sign_in.unwrap();
    assert_eq!(done.state, EpicSignInPhase::Done);
    assert_eq!(done.account.as_deref(), Some(key.as_str()));
    assert_eq!(end.accounts.len(), 1);
    assert!(end.accounts[0].signed_in);
    assert_eq!(end.accounts[0].installed, 1);
    client.close();
    stop(daemon);
}
