//! Epic accounts (protocol 1.17, feature `epic_accounts`) against a daemon over the real
//! channel, with the fake legendary run inside the test (`asobia_legendary::fake`): it
//! never goes online and starts no program. The downloads of the queue go through the
//! legendary engine and the same fake.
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
use asobia_daemon::epic::Tooling;
use asobia_daemon::{
    Config, EpicRuns, LaunchWorld, NoQuiet, Outcome, Outside, SteamRuns, run_with_parts,
};
use asobia_legendary::Tool;
use asobia_legendary::fake::FakeSpawner;
use asobia_legendary::pin::Pin;
use asobia_legendary::tool::sha256_of;
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_rpc::methods::epic::{
    EpicAccountRef, EpicAccounts, EpicSignIn, EpicSignInParams, EpicSignInPhase, EpicSignOut,
    EpicState, EpicToolState,
};
use asobia_rpc::methods::installs::{InstallJob, InstallPhase, InstallsList};
use asobia_rpc::methods::library::{
    GameInstall, GameSummary, InstallBlock, LibraryList, LibraryListParams,
};
use asobia_rpc::methods::settings::{SettingsSet, SettingsSetParams};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, EventStream, Limits, NoParams, StreamTransport};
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
#[derive(Default)]
struct Net {
    asked: AtomicU32,
    body: Mutex<Vec<u8>>,
}

impl Fetch for Net {
    fn get(&self, url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if url.as_str() == DOWNLOAD {
            self.asked.fetch_add(1, Ordering::AcqRel);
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

struct Setup {
    _root: tempfile::TempDir,
    data: PathBuf,
    config: Config,
    game: String,
    net: Arc<Net>,
    spawner: Arc<FakeSpawner>,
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
    let tooling = Tooling::Given {
        tool,
        spawner: Arc::clone(&s.spawner) as Arc<dyn asobia_legendary::Spawner>,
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
    assert!(hello.protocol.minor >= 17);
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
    for never in ["Fake Player", key.as_str(), "eg1~"] {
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

/// The network switch turned off while legendary's sign-in window is open: the sign-in
/// ends (`epic.network_off`), it does not wait for its ten minutes.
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
