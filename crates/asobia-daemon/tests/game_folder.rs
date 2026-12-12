//! `game.open_folder` against a fake Steam folder and a fake opener, over the real
//! channel. The opener only records the folders it is asked to show: no file manager
//! is ever started.
//!
//! The fake Steam: app 10 "Fake Ten" installed (folder `steamapps/common/Fake Ten`), app
//! 70 "Fake Seventy" not installed but played (so the library lists it).

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_daemon::{Config, EpicRuns, NoQuiet, Outcome, Outside, SteamRuns, run_with};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::channel::{ChannelName, Stream};
use asobia_platform::game_file::test_support::red_game;
use asobia_platform::links;
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_steam::test_support::{app, file};
use asobia_rpc::method::NoResult;
use asobia_rpc::methods::add::{AddParams, LibraryAdd};
use asobia_rpc::methods::library::GameOpenFolder;
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, Limits, StreamTransport};

/// Records what it is asked to show; opens nothing. `fail` makes it say no.
#[derive(Default)]
struct Recorder {
    folders: Mutex<Vec<PathBuf>>,
    links: Mutex<Vec<String>>,
    fail: AtomicBool,
}

impl Opener for Recorder {
    fn open(&self, link: &StoreLink) -> std::io::Result<()> {
        self.links.lock().unwrap().push(link.as_str().to_owned());
        Err(std::io::Error::other("tests open no links"))
    }

    fn open_folder(&self, folder: &Path) -> std::io::Result<()> {
        if self.fail.load(Ordering::SeqCst) {
            return Err(std::io::Error::other("no file manager"));
        }
        self.folders.lock().unwrap().push(folder.to_path_buf());
        Ok(())
    }
}

impl Recorder {
    fn folders(&self) -> Vec<PathBuf> {
        self.folders.lock().unwrap().clone()
    }
}

struct Nothing;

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
    root: PathBuf,
    steam: PathBuf,
    config: Config,
}

fn setup(tag: &str) -> Setup {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let data = root.path().join("data");
    std::fs::create_dir_all(&data).unwrap();
    let config = Config {
        channel: unique_channel(tag),
        data_dir: data,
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
        root: root.path().to_path_buf(),
        _root: root,
        steam,
        config,
    }
}

fn start(s: &Setup, opener: &Arc<Recorder>) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = s.config.clone();
    let opener = Arc::clone(opener);
    let handle = thread::spawn(move || {
        let outside = Outside {
            opener,
            fetch: Arc::new(Nothing),
            quiet: Arc::new(NoQuiet),
        };
        run_with(&config, false, &flag, outside)
    });
    (stop, handle)
}

fn stop(daemon: (Arc<AtomicBool>, thread::JoinHandle<Outcome>)) {
    daemon.0.store(true, Ordering::Release);
    assert_eq!(daemon.1.join().unwrap(), Outcome::Stopped);
}

/// Connects to the daemon in this process (retrying while it starts) and greets.
fn connect(s: &Setup) -> Client {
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
    let (client, _events) =
        Client::new(StreamTransport::new(reader, writer, Limits::default())).unwrap();
    let hello = client.hello("asobia-test", "0").unwrap();
    assert!(hello.features.iter().any(|f| f == "open_folder"));
    client
}

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

fn open_folder(client: &Client, id: &str) -> Result<NoResult, CallError> {
    client.call::<GameOpenFolder>(&GameRef {
        game: GameId(id.into()),
    })
}

fn add_by_hand(client: &Client, exe: &str, title: &str) -> String {
    client
        .call::<LibraryAdd>(&AddParams {
            path: exe.to_owned(),
            title: title.into(),
            args: None,
            guess: None,
        })
        .unwrap()
        .game
        .id
        .0
}

fn same_folder(a: &Path, b: &Path) -> bool {
    a.canonicalize().unwrap() == b.canonicalize().unwrap()
}

#[test]
fn a_steam_games_folder_is_shown_once_and_the_refusals_show_nothing() {
    let s = setup("steam");
    let opener = Arc::new(Recorder::default());
    let daemon = start(&s, &opener);
    let client = connect(&s);

    open_folder(&client, "steam-10").unwrap();
    let shown = opener.folders();
    assert_eq!(shown.len(), 1, "exactly one call");
    assert!(same_folder(
        &shown[0],
        &s.steam.join("steamapps/common/Fake Ten")
    ));

    // Not installed, unknown: nothing is shown, and the error says why.
    assert_eq!(
        error_kind(open_folder(&client, "steam-70")),
        "library.not_installed"
    );
    for odd in ["steam-999", "nope", ""] {
        assert_eq!(
            error_kind(open_folder(&client, odd)),
            "library.unknown_game",
            "{odd}"
        );
    }
    assert_eq!(opener.folders().len(), 1);
    assert!(
        opener.links.lock().unwrap().is_empty(),
        "no store link either"
    );
    stop(daemon);
}

#[test]
fn a_game_added_by_hand_shows_the_folder_of_its_program() {
    let s = setup("manual");
    let exe = write(
        &s.root.join("Games/Ember Saga/ember.exe"),
        red_game(Some("Ember Saga"), None),
    );
    let opener = Arc::new(Recorder::default());
    let daemon = start(&s, &opener);
    let client = connect(&s);

    let id = add_by_hand(&client, &exe, "Ember Saga");
    open_folder(&client, &id).unwrap();
    let shown = opener.folders();
    assert_eq!(shown.len(), 1);
    assert!(same_folder(&shown[0], &s.root.join("Games/Ember Saga")));
    stop(daemon);
}

#[test]
fn a_folder_that_is_gone_a_link_or_a_refusing_file_manager_is_told_in_a_key() {
    let s = setup("refused");
    let exe = write(
        &s.root.join("Games/Ember Saga/ember.exe"),
        red_game(Some("Ember Saga"), None),
    );
    let opener = Arc::new(Recorder::default());
    let daemon = start(&s, &opener);
    let client = connect(&s);
    let id = add_by_hand(&client, &exe, "Ember Saga");

    // The file manager says no: retryable, and told as such.
    opener.fail.store(true, Ordering::SeqCst);
    assert_eq!(
        error_kind(open_folder(&client, "steam-10")),
        "library.folder_not_opened"
    );
    opener.fail.store(false, Ordering::SeqCst);

    // The folder of the Steam game is a junction now: refused, never followed.
    let steam_dir = s.steam.join("steamapps/common/Fake Ten");
    let elsewhere = s.root.join("Elsewhere");
    std::fs::create_dir_all(&elsewhere).unwrap();
    std::fs::remove_dir_all(&steam_dir).unwrap();
    if links::make_dir_link(&elsewhere, &steam_dir).is_ok() {
        assert_eq!(
            error_kind(open_folder(&client, "steam-10")),
            "library.folder_refused"
        );
        // A junction goes with `remove_dir`, a Unix symbolic link with `remove_file`.
        std::fs::remove_dir(&steam_dir)
            .or_else(|_| std::fs::remove_file(&steam_dir))
            .unwrap();
    }
    // Gone altogether.
    assert_eq!(
        error_kind(open_folder(&client, "steam-10")),
        "library.folder_missing"
    );
    std::fs::remove_dir_all(s.root.join("Games/Ember Saga")).unwrap();
    assert_eq!(
        error_kind(open_folder(&client, &id)),
        "library.folder_missing"
    );

    assert!(opener.folders().is_empty(), "no refusal showed a folder");
    stop(daemon);
}
