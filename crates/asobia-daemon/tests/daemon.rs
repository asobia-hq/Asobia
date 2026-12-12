//! The daemon against a fake Steam folder on disk, over the real channel.
//!
//! Every test uses a channel name of its own (never the user's), a data
//! folder in a temporary folder and a Steam folder it builds there, so no
//! test ever meets the real daemon or the real Steam. Steam is never
//! started: the provider only reads files.
//!
//! The fake Steam (`fake_steam`):
//!
//! | App | What |
//! |---|---|
//! | 10 "Fake Ten" | installed, with a cover, 97 minutes on account 1001 and 5 on 1002 |
//! | 20 "The Fake Twenty" | installed, no pictures |
//! | 70 "Fake Seventy" | not installed, played on 1001 (a last play time), with a cover |
//! | 75 "Fake Seventy-Five" | not installed, never played, with a cover: not in the library |
//! | 80 "Fake SDK" | an installed tool: never a game |
//!
//! Accounts: 1001 "Player" (most recent, with an avatar in the cache) and
//! 1002, whose name carries a bidi override, a tab and spaces around it;
//! both with a `localconfig.vdf`.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helpers
// of an integration test.
#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::HostPath;
use asobia_daemon::library::{Library, sync_steam};
use asobia_daemon::{Config, EpicRuns, NoQuiet, Outcome, Outside, SteamRuns, run_with};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::LocalHost;
use asobia_platform::background::{Background, spawn_background};
use asobia_platform::channel::{ChannelName, Stream, read_redirect};
use asobia_platform::opener::{Opener, StoreLink};
use asobia_provider_steam::test_support::{app, file};
use asobia_provider_steam::{SteamConfig, SteamProvider};
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::library::{
    GameGet, GameInstall, GameTrailer, GameTrailerParams, LibraryList, LibraryListParams,
    TrailerQuality,
};
use asobia_rpc::methods::media::{TrailerCacheClear, TrailerCacheGet};
use asobia_rpc::methods::settings::{
    SettingsGet, SettingsGetParams, SettingsSet, SettingsSetParams,
};
use asobia_rpc::methods::tabs::{
    GameAbout, GameAboutParams, GameMedia, GameMediaParams, GameSessions, GameSessionsParams,
    MediaSize,
};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{CallError, Client, Limits, StreamTransport};
use asobia_store::Store;

/// Records the links it is asked to open and opens none: no test ever
/// starts Steam.
#[derive(Default)]
struct FakeOpener {
    opened: Mutex<Vec<String>>,
}

impl Opener for FakeOpener {
    fn open(&self, link: &StoreLink) -> std::io::Result<()> {
        self.opened.lock().unwrap().push(link.as_str().to_owned());
        Ok(())
    }
}

/// A Steam store that never touches the network: app 70 has one movie.
#[derive(Default)]
struct FakeStore {
    /// Requests to the store's API.
    asked: AtomicUsize,
    /// Requests to the video host.
    downloads: AtomicUsize,
    /// Requests to the picture host.
    pictures: AtomicUsize,
}

const SHOT: &str = "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/70/ss_a";
/// Small but whole pictures: the daemon checks how a picture starts and ends.
const JPEG: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0, 0xFF,
    0xDA, 0, 4, 0, 0, 7, 7, 0xFF, 0xD9,
];
const PNG: &[u8] = &[
    0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 0, 0, 0, 0, b'I', b'E', b'N', b'D',
    0xAE, 0x42, 0x60, 0x82,
];

const VIDEO: &str = "https://video.akamai.steamstatic.com/store_trailers/70/1/abc/1";

impl Fetch for FakeStore {
    fn get(&self, url: &HttpsUrl, _max_bytes: u64) -> Result<Vec<u8>, NetError> {
        let url = url.as_str();
        // The daemon also asks for the ludusavi manifest at start: not the store.
        if url.contains("ludusavi-manifest") {
            return Err(NetError::Unreachable);
        }
        if let Some(rest) = url.strip_prefix(SHOT) {
            self.pictures.fetch_add(1, Ordering::AcqRel);
            return match rest {
                ".600x338.jpg?t=1" | ".1920x1080.jpg?t=1" | ".700x400.jpg?t=1" => Ok(JPEG.to_vec()),
                ".293x165.jpg?t=1" => Ok(PNG.to_vec()),
                ".fake.jpg?t=1" => Ok(b"<html>not a picture</html>".to_vec()),
                _ => Err(NetError::Status(404)),
            };
        }
        if let Some(path) = url.strip_prefix(VIDEO) {
            self.downloads.fetch_add(1, Ordering::AcqRel);
            return match path {
                "/hls_264_master.m3u8?t=1" => Ok(b"#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=5800000,RESOLUTION=1920x1080\nv.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360\nv.m3u8\n".to_vec()),
                "/v.m3u8" => Ok(b"#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"i.m4s\"\n#EXTINF:3\nc1.m4s\n#EXT-X-ENDLIST\n".to_vec()),
                // An init piece of one H.264 track and a media piece of 64 bytes.
                "/i.m4s" => Ok(h264_init()),
                "/c1.m4s" => Ok([&[0, 0, 0, 64][..], b"styp", &[0; 56]].concat()),
                _ => Err(NetError::Status(404)),
            };
        }
        self.asked.fetch_add(1, Ordering::AcqRel);
        // The store's text of app 70 (made up), in the language asked.
        if let Some(language) =
            url.strip_prefix("https://store.steampowered.com/api/appdetails?appids=70&l=")
        {
            return Ok(format!(
                r#"{{"70":{{"success":true,"data":{{"short_description":"Made up <b>text</b> ({language})","developers":["Dev"],"genres":[{{"description":"Indie"}}],
                "screenshots":[{{"id":0,"path_thumbnail":"{SHOT}.600x338.jpg?t=1","path_full":"{SHOT}.1920x1080.jpg?t=1"}},
                               {{"id":1,"path_full":"https://evil.test/x.jpg"}},
                               {{"id":2,"path_thumbnail":"{SHOT}.fake.jpg?t=1"}},
                               {{"id":3,"path_thumbnail":"{SHOT}.700x400.jpg?t=1"}}],
                "movies":[{{"id":9,"name":"Trailer","thumbnail":"{SHOT}.293x165.jpg?t=1","hls_h264":"{VIDEO}/hls_264_master.m3u8?t=1"}}]}}}}}}"#
            )
            .into_bytes());
        }
        if url.contains("appids=70&") {
            return Ok(format!(
                r#"{{"70":{{"success":true,"data":{{"movies":[{{"hls_h264":"{VIDEO}/hls_264_master.m3u8?t=1","highlight":true}}]}}}}}}"#
            )
            .into_bytes());
        }
        Err(NetError::Unreachable)
    }
}

/// An ISO BMFF box of `kind` around `body`.
fn mp4_box(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
    [&((body.len() + 8) as u32).to_be_bytes()[..], kind, body].concat()
}

/// `ftyp` and a `moov` with one track whose sample description is `avc1`.
fn h264_init() -> Vec<u8> {
    let stsd = mp4_box(
        b"stsd",
        &[&[0, 0, 0, 0, 0, 0, 0, 1][..], &mp4_box(b"avc1", &[0; 16])].concat(),
    );
    let stbl = mp4_box(b"stbl", &stsd);
    let mdia = mp4_box(b"mdia", &mp4_box(b"minf", &stbl));
    let moov = mp4_box(b"moov", &mp4_box(b"trak", &mdia));
    [mp4_box(b"ftyp", b"iso5\0\0\0\0"), moov].concat()
}

/// The outside world of a test daemon: both fakes.
fn fakes() -> (Arc<FakeOpener>, Arc<FakeStore>, Outside) {
    let opener = Arc::new(FakeOpener::default());
    let store = Arc::new(FakeStore::default());
    let outside = Outside {
        opener: opener.clone(),
        fetch: store.clone(),
        quiet: Arc::new(NoQuiet),
    };
    (opener, store, outside)
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn manifest(appid: u32, name: &str, dir: &str) -> String {
    format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\
         \t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"{dir}\"\n\t\"SizeOnDisk\"\t\t\"1000\"\n}}\n"
    )
}

/// Builds the fake Steam folder under `root`; returns it.
fn fake_steam(root: &Path) -> PathBuf {
    let steam = root.join("Steam");
    let escaped = steam.to_str().unwrap().replace('\\', "\\\\");
    write(
        &steam.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{escaped}\"\n\
             \t\t\"apps\"\n\t\t{{\n\t\t\t\"10\"\t\t\"1\"\n\t\t\t\"20\"\t\t\"1\"\n\
             \t\t\t\"80\"\t\t\"1\"\n\t\t}}\n\t}}\n}}\n"
        ),
    );
    for (appid, name, dir) in [
        (10, "Fake Ten", "Fake Ten"),
        (20, "The Fake Twenty", "Twenty"),
        (80, "Fake SDK", "SDK"),
    ] {
        write(
            &steam.join(format!("steamapps/appmanifest_{appid}.acf")),
            manifest(appid, name, dir),
        );
        std::fs::create_dir_all(steam.join("steamapps/common").join(dir)).unwrap();
    }
    write(
        &steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[
                app(10, "Fake Ten", "Game"),
                app(20, "The Fake Twenty", "Game"),
                app(70, "Fake Seventy", "Game"),
                app(75, "Fake Seventy-Five", "Game"),
                app(80, "Fake SDK", "Tool"),
            ],
        ),
    );
    for appid in [10, 70, 75] {
        write(
            &steam.join(format!("appcache/librarycache/{appid}/library_600x900.jpg")),
            b"not really a jpeg",
        );
    }
    write(&steam.join("appcache/librarycache/80/header.jpg"), b"x");
    write(&steam.join("appcache/librarycache/20/header.jpg"), b"x");
    // The page's pictures of Fake Ten (game.get); Fake Seventy has a cover only.
    write(
        &steam.join("appcache/librarycache/10/library_hero.jpg"),
        b"not really a jpeg",
    );
    write(
        &steam.join("appcache/librarycache/10/logo.png"),
        b"not really a png",
    );
    write(
        &steam.join("config/loginusers.vdf"),
        "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
         \t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1700000500\"\n\t}\n\
         \t\"76561197960266730\"\n\t{\n\t\t\"PersonaName\"\t\t\" Second\u{202E}\tOne \"\n\
         \t\t\"Timestamp\"\t\t\"1700000400\"\n\t}\n}\n",
    );
    // Player's avatar, as Steam keeps the avatars of accounts that signed
    // in here (the second account has none).
    write(
        &steam.join("config/avatarcache/76561197960266729.png"),
        b"not really a png",
    );
    write(
        &steam.join("userdata/1002/config/localconfig.vdf"),
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"10\"\n{\n\"Playtime\"\t\"5\"\n}\n}\n}\n}\n}\n}\n",
    );
    write(
        &steam.join("userdata/1001/config/localconfig.vdf"),
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"10\"\n{\n\"LastPlayed\"\t\"1700000000\"\n\"Playtime\"\t\"97\"\n}\n\
         \"70\"\n{\n\"LastPlayed\"\t\"1700000300\"\n\"Playtime\"\t\"0\"\n}\n\
         \"75\"\n{\n\"LastPlayed\"\t\"0\"\n\"Playtime\"\t\"0\"\n}\n}\n}\n}\n}\n}\n",
    );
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
        "asobia-test-d-{tag}-{}-{n}-{nanos}",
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
        _root: root,
        data,
        steam,
        config,
    }
}

fn steam_provider(steam: &Path) -> SteamProvider {
    SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(steam.to_str().unwrap())),
    })
}

/// The program of a daemon run in this test process: the test itself.
fn this_program() -> PathBuf {
    std::env::current_exe().unwrap()
}

/// The daemon's own program, for the tests that start it.
fn daemon_program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_asobia-daemon"))
}

/// Connects to the daemon in this process (retrying while it starts) and
/// greets.
fn client(channel: &ChannelName, wait: Duration) -> Client {
    client_of(channel, wait, &this_program())
}

/// Connects to a daemon running `program` and greets.
fn client_of(channel: &ChannelName, wait: Duration, program: &Path) -> Client {
    let deadline = Instant::now() + wait;
    let stream = loop {
        match Stream::connect(channel, Duration::from_secs(2), program) {
            Ok(stream) => break stream,
            Err(e) if Instant::now() < deadline => {
                let _ = e;
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("no daemon on the channel: {}", e.kind()),
        }
    };
    let (reader, writer, _closer) = stream.into_parts();
    let (client, _events) =
        Client::new(StreamTransport::new(reader, writer, Limits::default())).unwrap();
    client.hello("asobia-test", "0").unwrap();
    client
}

fn list(client: &Client) -> Vec<asobia_rpc::methods::library::GameSummary> {
    client
        .call::<LibraryList>(&LibraryListParams::default())
        .unwrap()
        .games
}

/// Runs the daemon in this process until the returned flag is set.
/// Its outside world is fakes: it opens no link and sends no request.
fn start_in_process(config: &Config) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    start_with(config, fakes().2)
}

fn start_with(config: &Config, outside: Outside) -> (Arc<AtomicBool>, thread::JoinHandle<Outcome>) {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    let config = config.clone();
    let handle = thread::spawn(move || run_with(&config, false, &flag, outside));
    (stop, handle)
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

fn error_kind<T: std::fmt::Debug>(result: Result<T, CallError>) -> String {
    match result {
        Err(CallError::Rpc(e)) => e.kind,
        other => panic!("not an rpc error: {other:?}"),
    }
}

#[test]
fn download_opens_steams_install_link_for_a_game_that_is_not_installed_only() {
    let s = setup("install");
    let (opener, _store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    client.call::<GameInstall>(&game("steam-70")).unwrap();
    assert_eq!(
        *opener.opened.lock().unwrap(),
        ["steam://install/70"],
        "the fake took the link; nothing was started"
    );
    assert_eq!(
        error_kind(client.call::<GameInstall>(&game("steam-10"))),
        "library.not_installable",
        "installed already"
    );
    assert_eq!(
        error_kind(client.call::<GameInstall>(&game("steam-80"))),
        "library.unknown_game",
        "a tool is not in the library"
    );
    assert_eq!(
        error_kind(client.call::<GameInstall>(&game("steam-75"))),
        "library.unknown_game",
        "never played: not in the library"
    );
    assert_eq!(opener.opened.lock().unwrap().len(), 1);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(
        log.contains("install: the store's download was opened"),
        "{log}"
    );
    assert!(!log.contains("steam://"), "{log}");
}

#[test]
fn the_game_page_gets_the_hero_and_the_logo_steam_keeps() {
    let s = setup("details");
    let (_opener, _store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"details"));
    let ten = client.call::<GameGet>(&game("steam-10")).unwrap();
    let cache = s.steam.join("appcache/librarycache/10");
    // Compared as paths, not strings: the separators differ between Windows and Linux.
    let path = |name: &str| cache.join(name);
    assert_eq!(ten.game.id.0, "steam-10");
    assert_eq!(
        ten.hero.as_deref().map(std::path::Path::new),
        Some(path("library_hero.jpg").as_path())
    );
    assert_eq!(
        ten.logo.as_deref().map(std::path::Path::new),
        Some(path("logo.png").as_path())
    );
    assert_eq!((ten.snapshot_count, ten.last_snapshot), (0, None));
    let seventy = client.call::<GameGet>(&game("steam-70")).unwrap();
    assert!(seventy.game.cover.is_some());
    assert_eq!((seventy.hero, seventy.logo), (None, None));
    assert_eq!(
        error_kind(client.call::<GameGet>(&game("steam-80"))),
        "library.unknown_game",
        "a tool is not in the library"
    );
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

/// `game.trailer` of a movie by id (1.9): the id from `game.about`, the file a local one,
/// and anything that is not one of the game's movies refused.
#[test]
fn a_store_movie_comes_by_id_as_a_local_file() {
    let s = setup("movie");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"movies"));
    let movie = |game: &str, id: &str| {
        client.call::<GameTrailer>(&GameTrailerParams {
            game: GameId(game.into()),
            playing: false,
            movie: Some(id.into()),
            lang: Some("en".into()),
            quality: None,
            from_ms: None,
            release: false,
        })
    };
    let deadline = Instant::now() + Duration::from_secs(10);
    let ready = loop {
        let answer = movie("steam-70", "m9").unwrap();
        if answer.is_complete() || Instant::now() > deadline {
            break answer;
        }
        thread::sleep(Duration::from_millis(20));
    };
    let path = PathBuf::from(ready.trailer.as_deref().expect("a movie"));
    assert!(path.starts_with(s.data.join("media/trailers")) && path.ends_with("master.m3u8"));
    let downloads = store.downloads.load(Ordering::Acquire);
    for bad in [
        "m1",
        "m09",
        "s0",
        "t9",
        "",
        "../m9",
        "m9/..",
        "https://evil.test/a.m3u8",
    ] {
        assert_eq!(
            error_kind(movie("steam-70", bad)),
            "rpc.invalid_params",
            "{bad:?}"
        );
    }
    assert_eq!(error_kind(movie("steam-404", "m9")), "library.unknown_game");
    assert_eq!(store.downloads.load(Ordering::Acquire), downloads);
    // The window's own trailer of the game is the same movie: the same file, no download.
    let own = client.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
    assert_eq!(own.trailer, ready.trailer);
    assert_eq!(store.downloads.load(Ordering::Acquire), downloads);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

/// `game.trailer` with any params at all, to send what a typed client cannot.
struct RawTrailer;
impl asobia_rpc::method::Method for RawTrailer {
    const NAME: &'static str = "game.trailer";
    type Params = serde_json::Value;
    type Result = serde_json::Value;
}

/// The trailer's quality (1.10): the setting is what a call without its own quality gets, the
/// call's `quality` wins over it, each quality is its own file, the answer says which it is,
/// and a quality that is not one of the three is refused before anything goes out.
#[test]
fn the_trailer_quality_comes_from_the_setting_or_the_call() {
    let s = setup("quality");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"trailer_quality"));
    let set = |value: serde_json::Value| {
        client
            .call::<SettingsSet>(&SettingsSetParams {
                key: "trailers.quality".into(),
                value,
            })
            .map(|r| r.value)
    };
    let ask = |quality: Option<TrailerQuality>| {
        let params = GameTrailerParams {
            quality,
            ..trailer_of("steam-70")
        };
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let answer = client.call::<GameTrailer>(&params).unwrap();
            if answer.is_complete() || Instant::now() > deadline {
                return answer;
            }
            thread::sleep(Duration::from_millis(20));
        }
    };
    let setting = || {
        client
            .call::<SettingsGet>(&SettingsGetParams {
                keys: vec!["trailers.quality".into()],
            })
            .unwrap()
            .values["trailers.quality"]
            .clone()
    };
    assert_eq!(setting(), serde_json::json!("720"));
    // The default, 720: the 1080p variant is too tall, the 360p one is the tallest left.
    let by_default = ask(None);
    assert_eq!(by_default.quality.as_deref(), Some("360"), "{by_default:?}");
    // The call's own quality wins over the setting, and is another file.
    let high = ask(Some(TrailerQuality::P1080));
    assert_eq!(high.quality.as_deref(), Some("1080"), "{high:?}");
    assert_ne!(high.trailer, by_default.trailer);
    // The setting: checked, stored, and what a call without a quality gets from then on.
    assert_eq!(
        set(serde_json::json!("1080")).unwrap(),
        serde_json::json!("1080")
    );
    assert_eq!(setting(), serde_json::json!("1080"));
    for bad in [
        serde_json::json!("2160"),
        serde_json::json!(1080),
        serde_json::json!(null),
    ] {
        assert_eq!(error_kind(set(bad)), "settings.invalid_value");
    }
    assert_eq!(setting(), serde_json::json!("1080"));
    let downloads = store.downloads.load(Ordering::Acquire);
    let now_high = ask(None);
    assert_eq!(
        now_high.trailer, high.trailer,
        "the same file: no second download"
    );
    // Asking for 720 explicitly is the first file, still there beside the other.
    let low = ask(Some(TrailerQuality::P720));
    assert_eq!(low.trailer, by_default.trailer);
    assert_eq!(store.downloads.load(Ordering::Acquire), downloads);
    // Not one of the three: refused, nothing goes out.
    let raw = |quality: serde_json::Value| {
        client.call::<RawTrailer>(&serde_json::json!({"game": "steam-70", "quality": quality}))
    };
    for bad in [
        serde_json::json!("4k"),
        serde_json::json!("1440"),
        serde_json::json!(720),
        serde_json::json!(""),
        serde_json::json!({}),
    ] {
        assert_eq!(error_kind(raw(bad.clone())), "rpc.invalid_params", "{bad}");
    }
    assert_eq!(store.downloads.load(Ordering::Acquire), downloads);
    // One of the three is taken. Last: it starts a download of its own in the background.
    assert!(raw(serde_json::json!("480")).is_ok());
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn the_trailer_comes_from_the_store_once_and_then_from_the_cache() {
    let s = setup("trailer");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    // Pending while the daemon downloads, then a local file in its media cache.
    let first = client.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
    assert!(first.pending && first.trailer.is_none(), "{first:?}");
    let deadline = Instant::now() + Duration::from_secs(10);
    let ready = loop {
        let answer = client.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
        if answer.is_complete() || Instant::now() > deadline {
            break answer;
        }
        thread::sleep(Duration::from_millis(20));
    };
    assert_eq!(ready.complete, Some(true), "{ready:?}");
    let path = PathBuf::from(ready.trailer.as_deref().unwrap());
    let folder = path.parent().unwrap();
    assert!(
        folder.starts_with(s.data.join("media/trailers"))
            && folder
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("70-v2-"),
        "a local file"
    );
    assert!(path.is_file() && path.ends_with("master.m3u8"));
    assert_eq!(store.downloads.load(Ordering::Acquire), 4);
    let again = client.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
    assert_eq!(again, ready);
    assert_eq!(store.asked.load(Ordering::Acquire), 1, "cached");
    assert_eq!(store.downloads.load(Ordering::Acquire), 4, "cached");
    // The store does not answer for 10: unavailable, and remembered.
    assert_eq!(
        error_kind(client.call::<GameTrailer>(&trailer_of("steam-10"))),
        "net.unavailable"
    );
    assert_eq!(
        error_kind(client.call::<GameTrailer>(&trailer_of("steam-10"))),
        "net.unavailable"
    );
    assert_eq!(store.asked.load(Ordering::Acquire), 2);
    assert_eq!(
        error_kind(client.call::<GameTrailer>(&trailer_of("steam-404"))),
        "library.unknown_game"
    );
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    assert!(s.data.join("cache/steam-store/70.json").is_file());
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    for secret in ["steamstatic", "steampowered", "m3u8", "appids"] {
        assert!(!log.contains(secret), "{log}");
    }
}

#[test]
fn the_about_text_comes_from_the_store_once_per_language_then_from_the_cache() {
    let s = setup("about");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"about"));
    let about = |id: &str, lang: Option<&str>| {
        client.call::<GameAbout>(&GameAboutParams {
            game: GameId(id.into()),
            lang: lang.map(str::to_owned),
        })
    };
    let ru = about("steam-70", Some("ru")).unwrap();
    let text = ru.about.unwrap();
    assert_eq!(text.description.as_deref(), Some("Made up text (russian)"));
    assert_eq!(
        (text.developers, text.genres),
        (vec!["Dev".into()], vec!["Indie".into()])
    );
    assert!(!ru.pending);
    about("steam-70", Some("ru")).unwrap();
    assert_eq!(store.asked.load(Ordering::Acquire), 1, "cached");
    let en = about("steam-70", None).unwrap().about.unwrap();
    assert_eq!(en.description.as_deref(), Some("Made up text (english)"));
    assert_eq!(store.asked.load(Ordering::Acquire), 2);
    // The store does not answer for app 10: unavailable. A game that is not in the library: unknown.
    assert_eq!(error_kind(about("steam-10", None)), "net.unavailable");
    assert_eq!(error_kind(about("steam-404", None)), "library.unknown_game");
    // With the network off, a text in the cache is still given; any other is none, nothing asked.
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "trailers.download".into(),
            value: serde_json::json!(false),
        })
        .unwrap();
    let asked = store.asked.load(Ordering::Acquire);
    assert!(about("steam-70", Some("ru")).unwrap().about.is_some());
    assert!(about("steam-70", Some("de")).unwrap().about.is_none());
    assert_eq!(store.asked.load(Ordering::Acquire), asked);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    assert!(s.data.join("cache/steam-about/70-russian.json").is_file());
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    for secret in ["steampowered", "appids", "Made up"] {
        assert!(!log.contains(secret), "{log}");
    }
}

#[test]
fn a_store_picture_comes_by_id_as_a_local_file_and_never_by_url() {
    let s = setup("media");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"media"));
    let about = client
        .call::<GameAbout>(&GameAboutParams {
            game: GameId("steam-70".into()),
            lang: None,
        })
        .unwrap();
    // The list has ids and sizes: no URL, the picture on a foreign host is not listed.
    let ids: Vec<_> = about.screenshots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s0", "s2", "s3"]);
    assert_eq!(
        (about.screenshots[0].w, about.screenshots[0].h),
        (Some(1920), Some(1080))
    );
    assert_eq!(about.movies.len(), 1);
    assert_eq!(about.movies[0].id, "m9");
    assert_eq!(about.movies[0].thumb_id.as_deref(), Some("t9"));
    let wire = serde_json::to_string(&about).unwrap();
    assert!(
        !wire.contains("steamstatic") && !wire.contains("http"),
        "{wire}"
    );
    let asked = store.asked.load(Ordering::Acquire);

    let media = |id: &str, size: MediaSize| {
        client.call::<GameMedia>(&GameMediaParams {
            game: GameId("steam-70".into()),
            id: id.into(),
            size,
            lang: None,
            retry: false,
        })
    };
    let thumb = media("s0", MediaSize::Thumb).unwrap();
    assert_eq!(std::fs::read(&thumb.path).unwrap(), JPEG);
    // The file is named by the app and a hash of the URL, not by the id or the size.
    let name = std::path::Path::new(&thumb.path)
        .file_name()
        .unwrap()
        .to_str()
        .unwrap();
    assert!(
        name.starts_with("70-") && name.ends_with(".jpg") && !name.contains("s0"),
        "{name}"
    );
    assert_eq!(
        std::path::Path::new(&thumb.path).parent().unwrap(),
        s.data.join("cache/steam-media")
    );
    assert_eq!(media("s0", MediaSize::Thumb).unwrap(), thumb);
    assert_eq!(
        store.pictures.load(Ordering::Acquire),
        1,
        "the second ask is the cache's"
    );
    // The full picture is another URL, so another file.
    assert_ne!(media("s0", MediaSize::Full).unwrap(), thumb);
    // A screenshot with one URL only: both sizes are that file.
    let lone = media("s3", MediaSize::Full).unwrap();
    assert_eq!(media("s3", MediaSize::Thumb).unwrap(), lone);
    let still = media("t9", MediaSize::Thumb).unwrap();
    assert_eq!(std::fs::read(&still.path).unwrap(), PNG);
    assert!(still.path.ends_with(".png"));
    // A movie's still has one URL: the other size is the same file.
    assert_eq!(media("t9", MediaSize::Full).unwrap(), still);
    // The store's answer was cached by `game.about`: no new request for it.
    assert_eq!(store.asked.load(Ordering::Acquire), asked);

    // An id the game does not have, ids that are not ids, a URL, a path: nothing is asked.
    let pictures = store.pictures.load(Ordering::Acquire);
    for bad in [
        "s5",
        "s1",
        "m9",
        "x",
        "",
        "../s0",
        "s0/../s0",
        "s-1",
        "s01",
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/70/ss_a.600x338.jpg",
        "https://evil.test/a.jpg",
        "C:\\x.jpg",
    ] {
        assert_eq!(
            error_kind(media(bad, MediaSize::Thumb)),
            "rpc.invalid_params",
            "{bad:?}"
        );
    }
    // The fake type: HTML where a picture was promised.
    assert_eq!(error_kind(media("s2", MediaSize::Thumb)), "net.unavailable");
    assert_eq!(store.pictures.load(Ordering::Acquire), pictures + 1);
    // Asked again by itself: the failure is remembered, the store is not asked.
    assert_eq!(error_kind(media("s2", MediaSize::Thumb)), "net.unavailable");
    assert_eq!(store.pictures.load(Ordering::Acquire), pictures + 1);
    // The user's "try again" (1.9): asked at once.
    let retried = client.call::<GameMedia>(&GameMediaParams {
        game: GameId("steam-70".into()),
        id: "s2".into(),
        size: MediaSize::Thumb,
        lang: None,
        retry: true,
    });
    assert_eq!(error_kind(retried), "net.unavailable");
    assert_eq!(store.pictures.load(Ordering::Acquire), pictures + 2);
    let kept = std::fs::read_dir(s.data.join("cache/steam-media"))
        .unwrap()
        .count();
    assert_eq!(kept, 4, "the HTML left nothing, not even a draft");
    let other = client.call::<GameMedia>(&GameMediaParams {
        game: GameId("steam-404".into()),
        id: "s0".into(),
        size: MediaSize::Thumb,
        lang: None,
        retry: false,
    });
    assert_eq!(error_kind(other), "library.unknown_game");

    // The network off: what is in the cache is given, anything else is unavailable.
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "trailers.download".into(),
            value: serde_json::json!(false),
        })
        .unwrap();
    let requests = store.pictures.load(Ordering::Acquire);
    assert_eq!(media("s0", MediaSize::Thumb).unwrap(), thumb);
    assert_eq!(media("t9", MediaSize::Full).unwrap(), still);
    // Not in the cache: unavailable, nothing asked (s2 failed above).
    assert_eq!(error_kind(media("s2", MediaSize::Thumb)), "net.unavailable");
    assert_eq!(store.pictures.load(Ordering::Acquire), requests);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    for secret in ["steamstatic", "steampowered", "ss_a", "evil"] {
        assert!(!log.contains(secret), "{log}");
    }
}

#[test]
fn the_history_is_read_from_the_database_newest_first_with_totals_over_all() {
    let s = setup("history");
    std::fs::create_dir_all(&s.data).unwrap();
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    let key = asobia_saves::GameKey::new("steam-10").unwrap();
    let first: jiff::Timestamp = "2026-10-01T10:00:00Z".parse().unwrap();
    for (i, played) in [600u64, 7200, 60].into_iter().enumerate() {
        let id = uuid::Uuid::now_v7();
        let start = first + jiff::SignedDuration::from_hours(24 * i as i64);
        let end = start + jiff::SignedDuration::from_secs(played as i64);
        let key = key.clone();
        store
            .write(move |w| {
                w.start_session(id, &key, None, asobia_store::SessionOrigin::Asobia, start)?;
                w.end_session(id, end, played, asobia_store::EndReason::Exited)
            })
            .unwrap();
    }
    store.close().unwrap();
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let client = client(&s.config.channel, Duration::from_secs(10));
    assert!(asobia_daemon::methods::FEATURES.contains(&"history"));
    let sessions = |id: &str, limit: Option<u32>| {
        client.call::<GameSessions>(&GameSessionsParams {
            game: GameId(id.into()),
            limit,
        })
    };
    let all = sessions("steam-10", None).unwrap();
    let played: Vec<u64> = all.sessions.iter().map(|x| x.played_s).collect();
    assert_eq!(played, [60, 7200, 600], "newest first");
    assert!(all.sessions.iter().all(|x| x.ended_at.is_some()));
    assert_eq!((all.count, all.total_s, all.longest_s), (3, 7860, 7200));
    // A short page still counts everything.
    let page = sessions("steam-10", Some(1)).unwrap();
    assert_eq!(page.sessions.len(), 1);
    assert_eq!((page.count, page.total_s), (3, 7860));
    // A game never played through Asobia: nothing, and no store was asked.
    let none = sessions("steam-70", None).unwrap();
    assert!(none.sessions.is_empty() && none.count == 0 && none.total_s == 0);
    assert_eq!(
        error_kind(sessions("steam-404", None)),
        "library.unknown_game"
    );
    assert_eq!(store.asked.load(Ordering::Acquire), 0);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

/// Settings over the channel: checked, stored, still there after a restart; the network
/// switch stops trailer lookups; the trailer cache is sized and cleared.
#[test]
fn settings_survive_a_restart_and_the_network_switch_stops_trailers() {
    let s = setup("settings");
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let first = client(&s.config.channel, Duration::from_secs(10));
    let set = |key: &str, value: serde_json::Value| {
        first.call::<SettingsSet>(&SettingsSetParams {
            key: key.into(),
            value,
        })
    };
    let all = first
        .call::<SettingsGet>(&SettingsGetParams::default())
        .unwrap();
    assert_eq!(all.values["trailers.download"], serde_json::json!(true));
    assert_eq!(
        set("ui.theme", serde_json::json!("light")).unwrap().value,
        serde_json::json!("light")
    );
    assert_eq!(
        error_kind(set("ui.theme", serde_json::json!(3))),
        "settings.invalid_value"
    );
    assert_eq!(
        error_kind(set("no.such", serde_json::json!(true))),
        "settings.unknown_key"
    );
    // A trailer into the cache, then downloads off: nothing more goes out.
    let deadline = Instant::now() + Duration::from_secs(10);
    let whole = loop {
        let answer = first.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
        if answer.is_complete() {
            break PathBuf::from(answer.trailer.unwrap());
        }
        assert!(Instant::now() < deadline, "no trailer");
        thread::sleep(Duration::from_millis(20));
    };
    let cache = first.call::<TrailerCacheGet>(&NoParams {}).unwrap();
    assert_eq!(cache.trailers, 1);
    assert!(cache.bytes > 0 && cache.limit_bytes >= cache.bytes);
    set("trailers.download", serde_json::json!(false)).unwrap();
    let asked = store.asked.load(Ordering::Acquire);
    let downloads = store.downloads.load(Ordering::Acquire);
    // Off is about the network: the trailer in the cache still plays.
    let answer = first.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
    assert!(answer.is_complete(), "{answer:?}");
    // One the cache does not have is no trailer, and nothing goes out.
    let answer = first.call::<GameTrailer>(&trailer_of("steam-10")).unwrap();
    assert!(answer.trailer.is_none() && !answer.pending, "{answer:?}");
    assert_eq!(
        (
            store.asked.load(Ordering::Acquire),
            store.downloads.load(Ordering::Acquire)
        ),
        (asked, downloads),
        "nothing asked while off"
    );
    // Handed out just now, so it may be playing: clearing leaves it.
    let kept = first.call::<TrailerCacheClear>(&NoParams {}).unwrap();
    assert_eq!((kept.freed_bytes, kept.left_bytes), (0, cache.bytes));
    // Not played for a while (its `played` mark): it goes.
    let entry = whole.parent().unwrap().to_path_buf();
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::File::options()
        .write(true)
        .open(entry.join("played"))
        .unwrap()
        .set_modified(old)
        .unwrap();
    let cleared = first.call::<TrailerCacheClear>(&NoParams {}).unwrap();
    assert_eq!((cleared.freed_bytes, cleared.left_bytes), (cache.bytes, 0));
    assert!(!entry.exists());
    first.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);

    // A new start: the values are back, and the network stays off.
    let (_opener, store, outside) = fakes();
    let (stop, daemon) = start_with(&s.config, outside);
    let again = client(&s.config.channel, Duration::from_secs(10));
    let values = again
        .call::<SettingsGet>(&SettingsGetParams {
            keys: vec!["ui.theme".into(), "trailers.download".into()],
        })
        .unwrap()
        .values;
    assert_eq!(values.len(), 2);
    assert_eq!(values["ui.theme"], serde_json::json!("light"));
    assert_eq!(values["trailers.download"], serde_json::json!(false));
    let answer = again.call::<GameTrailer>(&trailer_of("steam-70")).unwrap();
    assert!(answer.trailer.is_none() && !answer.pending);
    assert_eq!(store.asked.load(Ordering::Acquire), 0);
    assert_eq!(store.downloads.load(Ordering::Acquire), 0);
    again.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn a_scan_fills_the_store_and_the_library_shows_only_games() {
    let s = setup("scan");
    std::fs::create_dir_all(&s.data).unwrap();
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let host = LocalHost::new();
    let library = Library::new(store.clone(), Arc::new(host));
    let summary = sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    assert_eq!(summary.games, 3, "{summary:?}");
    assert_eq!(summary.accounts, 2);
    // 10 twice and 70; 75 has no copy (never played, so not in the library).
    assert_eq!(summary.playtimes, 3);
    assert_eq!(library.refresh().unwrap(), 3);
    let view = library.view();
    let ids: Vec<&str> = view.games.iter().map(|g| g.id.0.as_str()).collect();
    assert_eq!(
        ids,
        ["steam-10", "steam-20", "steam-70"],
        "the tool is no game, pictures alone are none either"
    );
    let ten = &view.games[0];
    assert_eq!(ten.title, "Fake Ten");
    assert_eq!(ten.provider, "steam");
    assert_eq!(ten.provider_name.as_deref(), Some("Steam"));
    assert!(ten.installed);
    // Steam's counts of both accounts (Asobia's own sessions would win if larger).
    assert_eq!(ten.playtime_s, (97 + 5) * 60);
    assert_eq!(ten.last_played.map(|t| t.as_second()), Some(1_700_000_000));
    // Both accounts, the one played longest first, keys of the daemon's own,
    // the second name cleaned (no bidi override, one space, trimmed).
    let accounts: Vec<(Option<&str>, bool, u64)> = ten
        .accounts
        .iter()
        .map(|a| (a.name.as_deref(), a.played, a.playtime_s))
        .collect();
    assert_eq!(
        accounts,
        [
            (Some("Player"), true, 97 * 60),
            (Some("Second One"), true, 5 * 60),
        ]
    );
    // The first account's avatar is Steam's own picture of it, by its
    // local path (the cover's rules); the second account has none.
    let avatar = ten.accounts[0].avatar.as_deref().unwrap();
    assert!(
        Path::new(avatar).starts_with(&s.steam)
            && avatar.contains("avatarcache")
            && avatar.ends_with("76561197960266729.png"),
        "the avatar is Steam's cached picture, by its local path: {avatar}"
    );
    assert_eq!(ten.accounts[1].avatar, None);
    // Keys: `steam-` and 10 hex digits, not the Steam ids, the same account
    // the same key on every card.
    let keys: Vec<&str> = ten.accounts.iter().map(|a| a.key.as_str()).collect();
    for key in &keys {
        let hex = key.strip_prefix("steam-").unwrap();
        assert!(
            hex.len() == 10 && hex.bytes().all(|b| b.is_ascii_hexdigit()),
            "{key}"
        );
        assert!(!key.contains("1001") && !key.contains("1002"));
    }
    assert_ne!(keys[0], keys[1]);
    let keys: Vec<String> = keys.into_iter().map(str::to_owned).collect();
    let seventy = &view.games[2];
    assert_eq!(seventy.accounts.len(), 1);
    assert!(seventy.accounts[0].played && seventy.accounts[0].playtime_s == 0);
    assert_eq!(
        seventy.accounts[0].key, keys[0],
        "Player's key on both cards"
    );
    assert!(view.games[1].accounts.is_empty(), "nobody played 20");

    let cover = ten.cover.as_deref().unwrap();
    assert!(
        Path::new(cover).starts_with(&s.steam) && cover.ends_with("library_600x900.jpg"),
        "the cover is Steam's own picture, by its local path"
    );
    assert_eq!(view.games[1].sort_title, "fake twenty");
    assert_eq!(
        view.games[1].cover, None,
        "no portrait: the window draws one"
    );
    let wide = view.games[1].header.as_deref().unwrap();
    assert!(
        Path::new(wide).starts_with(&s.steam) && wide.ends_with("header.jpg"),
        "around Steam's wide picture"
    );
    assert_eq!(ten.header, None);
    assert!(!view.games[2].installed, "played, not installed");
    let first_version = view.version;

    // The same scan again changes nothing, so cursors stay valid.
    sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    library.refresh().unwrap();
    assert_eq!(library.view().version, first_version);

    // Game 20 is uninstalled and Steam forgot it: it leaves the library.
    std::fs::remove_file(s.steam.join("steamapps/appmanifest_20.acf")).unwrap();
    let summary = sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    assert_eq!(summary.removed, 1);
    library.refresh().unwrap();
    let view = library.view();
    assert_eq!(view.games.len(), 2);
    assert!(
        view.version > first_version,
        "a changed library has a new version"
    );
    // Red team L5: a new account changes no other key, and the keys outlive
    // the daemon run (the key's secret is in the database).
    write(
        &s.steam.join("config/loginusers.vdf"),
        "\"users\"\n{\n\t\"76561197960265729\"\n{\n\"PersonaName\"\t\"First\"\n}\n\
         \t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
         \t\t\"MostRecent\"\t\t\"1\"\n\t}\n\t\"76561197960266730\"\n\t{\n\t\t\"PersonaName\"\t\t\"Second\"\n\t}\n}\n",
    );
    sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    let again = Library::new(store.clone(), Arc::new(LocalHost::new()));
    again.refresh().unwrap();
    let view_again = again.view();
    let keys_again: Vec<String> = view_again.games[0]
        .accounts
        .iter()
        .map(|a| a.key.clone())
        .collect();
    assert_eq!(keys_again, keys);
    store.close().unwrap();
}

/// An account the user signed out of keeps its data folder but loses its name
/// (`loginusers.vdf` drops it): it is not shown, nor a game only it has that is not
/// installed. An installed game stays, with its named accounts.
#[test]
fn accounts_without_a_name_and_their_games_are_not_shown() {
    let s = setup("unnamed");
    write(
        &s.steam.join("userdata/1003/config/localconfig.vdf"),
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"10\"\n{\n\"LastPlayed\"\t\"1700000100\"\n\"Playtime\"\t\"500\"\n}\n\
         \"75\"\n{\n\"LastPlayed\"\t\"1700000100\"\n\"Playtime\"\t\"3\"\n}\n}\n}\n}\n}\n}\n",
    );
    std::fs::create_dir_all(&s.data).unwrap();
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let library = Library::new(store.clone(), Arc::new(LocalHost::new()));
    let summary = sync_steam(&store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    assert_eq!(summary.accounts, 3, "the store keeps it (its saves count)");
    library.refresh().unwrap();
    let view = library.view();
    let ids: Vec<&str> = view.games.iter().map(|g| g.id.0.as_str()).collect();
    assert_eq!(
        ids,
        ["steam-10", "steam-20", "steam-70"],
        "75 is only the unnamed one's"
    );
    let names: Vec<Option<&str>> = view.games[0]
        .accounts
        .iter()
        .map(|a| a.name.as_deref())
        .collect();
    assert_eq!(names, [Some("Player"), Some("Second One")]);
    store.close().unwrap();
}

/// One more account folder (`userdata/<id>`) with 500 minutes on app 10.
fn add_account_folder(steam: &Path, id: u32) {
    write(
        &steam.join(format!("userdata/{id}/config/localconfig.vdf")),
        "\"UserLocalConfigStore\"\n{\n\"Software\"\n{\n\"Valve\"\n{\n\"Steam\"\n{\n\"Apps\"\n{\n\
         \"10\"\n{\n\"LastPlayed\"\t\"1700000100\"\n\"Playtime\"\t\"500\"\n}\n}\n}\n}\n}\n}\n",
    );
}

/// The login list of the fake Steam with a third entry, for account 1003.
fn login_list_with_third() -> &'static str {
    "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
     \t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1700000500\"\n\t}\n\
     \t\"76561197960266730\"\n\t{\n\t\t\"PersonaName\"\t\t\"Second\"\n\t}\n\
     \t\"76561197960266731\"\n\t{\n\t\t\"PersonaName\"\t\t\"Third\"\n\t}\n}\n"
}

/// Opens a store in the setup and scans into it.
fn scanned(s: &Setup) -> (Store, Library) {
    std::fs::create_dir_all(&s.data).unwrap();
    let store = Store::open(&s.data.join("asobia.db")).unwrap();
    let library = Library::new(store.clone(), Arc::new(LocalHost::new()));
    rescan(s, &store, &library);
    (store, library)
}

fn rescan(s: &Setup, store: &Store, library: &Library) {
    sync_steam(store, &steam_provider(&s.steam), &LocalHost::new()).unwrap();
    library.refresh().unwrap();
}

fn ten_of(library: &Library) -> asobia_rpc::methods::library::GameSummary {
    library
        .view()
        .games
        .iter()
        .find(|g| g.id.0 == "steam-10")
        .cloned()
        .unwrap()
}

fn names_of(game: &asobia_rpc::methods::library::GameSummary) -> Vec<Option<&str>> {
    game.accounts.iter().map(|a| a.name.as_deref()).collect()
}

/// An account that is not in `loginusers.vdf` is gone (the user deleted it from this
/// computer) although its `userdata` folder is left: its hours are not in the game's
/// total and it is not in the ledger. Its data stays in the store, and it counts again
/// when the login list names it again.
#[test]
fn an_account_missing_from_the_login_list_does_not_count_in_the_total() {
    let s = setup("ghost");
    add_account_folder(&s.steam, 1003);
    let (store, library) = scanned(&s);
    let ten = ten_of(&library);
    assert_eq!(
        ten.playtime_s,
        (97 + 5) * 60,
        "1003's 500 minutes are not counted"
    );
    assert_eq!(names_of(&ten), [Some("Player"), Some("Second One")]);
    // Kept: the store still has all three counts.
    let counts = store
        .read(|r| r.imported_playtimes_of_game(&asobia_saves::GameKey::new("steam-10").unwrap()))
        .unwrap();
    assert_eq!(counts.len(), 3);
    // The account signs in again: the list names it, its hours are back.
    write(
        &s.steam.join("config/loginusers.vdf"),
        login_list_with_third(),
    );
    rescan(&s, &store, &library);
    let ten = ten_of(&library);
    assert_eq!(ten.playtime_s, (97 + 5 + 500) * 60);
    assert_eq!(
        names_of(&ten),
        [Some("Third"), Some("Player"), Some("Second")]
    );
    store.close().unwrap();
}

/// A login list that cannot be read says nothing about who is gone: nobody is marked, the
/// total counts every account as before. A mark made earlier stays.
#[test]
fn an_unreadable_login_list_marks_nobody_gone() {
    let s = setup("nolist");
    add_account_folder(&s.steam, 1003);
    let list = s.steam.join("config/loginusers.vdf");
    let good = std::fs::read(&list).unwrap();
    std::fs::remove_file(&list).unwrap();
    let (store, library) = scanned(&s);
    let all = (97 + 5 + 500) * 60;
    assert_eq!(ten_of(&library).playtime_s, all);
    // A file that is not a login list at all is the same.
    write(&list, "not a vdf {{{");
    rescan(&s, &store, &library);
    assert_eq!(ten_of(&library).playtime_s, all);
    // A list with no account in it is not believed either.
    write(&list, "\"users\"\n{\n}\n");
    rescan(&s, &store, &library);
    assert_eq!(ten_of(&library).playtime_s, all);
    // The list is read: 1003 is gone. Then the file breaks: it stays gone.
    write(&list, good);
    rescan(&s, &store, &library);
    assert_eq!(ten_of(&library).playtime_s, (97 + 5) * 60);
    std::fs::remove_file(&list).unwrap();
    rescan(&s, &store, &library);
    assert_eq!(ten_of(&library).playtime_s, (97 + 5) * 60);
    store.close().unwrap();
}

/// Accounts the user hid (`library.hidden_accounts`) are not in the total, and not in the
/// game page's ledger either.
#[test]
fn hidden_accounts_do_not_count_in_the_total() {
    let s = setup("hidden-total");
    let (store, library) = scanned(&s);
    let ten = ten_of(&library);
    assert_eq!(ten.playtime_s, (97 + 5) * 60);
    let second = ten.accounts[1].key.clone();
    store
        .write(move |w| {
            w.set_setting(
                "library.hidden_accounts",
                &serde_json::json!([second]),
                jiff::Timestamp::now(),
            )
        })
        .unwrap();
    library.refresh().unwrap();
    let ten = ten_of(&library);
    assert_eq!(ten.playtime_s, 97 * 60);
    assert_eq!(names_of(&ten), [Some("Player")]);
    store.close().unwrap();
}

/// Setting the hidden accounts over the protocol builds the listing again, so the next
/// `library.list` has the new total.
#[test]
fn hiding_an_account_over_the_protocol_changes_the_next_listing() {
    let s = setup("hidden-call");
    let (stop, daemon) = start_in_process(&s.config);
    let client = client(&s.config.channel, Duration::from_secs(10));
    let games = list(&client);
    let ten = games.iter().find(|g| g.id.0 == "steam-10").unwrap();
    assert_eq!(ten.playtime_s, (97 + 5) * 60);
    let key = ten.accounts[1].key.clone();
    client
        .call::<SettingsSet>(&SettingsSetParams {
            key: "library.hidden_accounts".into(),
            value: serde_json::json!([key]),
        })
        .unwrap();
    let games = list(&client);
    let ten = games.iter().find(|g| g.id.0 == "steam-10").unwrap();
    assert_eq!(ten.playtime_s, 97 * 60);
    assert_eq!(ten.accounts.len(), 1, "and it is not in the ledger");
    drop(client);
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn the_daemon_serves_the_library_over_the_channel_and_stops_cleanly() {
    let s = setup("serve");
    let (stop, daemon) = start_in_process(&s.config);
    let client = client(&s.config.channel, Duration::from_secs(10));
    let games = list(&client);
    assert_eq!(games.len(), 3);
    client.close();
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    // The log says what happened, without a path or a title.
    let log = std::fs::read_to_string(s.data.join("logs/daemon.log")).unwrap();
    assert!(log.contains("steam scan: 3 games"), "{log}");
    assert!(log.contains("stopped"));
    let root = s.data.parent().unwrap().to_str().unwrap();
    assert!(!log.contains(root) && !log.contains("Fake"), "{log}");
}

#[test]
fn a_second_daemon_on_the_same_channel_gives_up_at_once() {
    let s = setup("second");
    let (stop, daemon) = start_in_process(&s.config);
    let client = client(&s.config.channel, Duration::from_secs(10));
    let started = Instant::now();
    let other_data = s.data.with_file_name("other-data");
    let second = Config {
        data_dir: other_data.clone(),
        ..s.config.clone()
    };
    assert_eq!(
        run_with(&second, false, &AtomicBool::new(false), fakes().2),
        Outcome::AlreadyRunning
    );
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(!other_data.exists(), "the second one touched nothing");
    // The first one still serves.
    assert_eq!(list(&client).len(), 3);
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn a_connection_that_never_greets_is_closed() {
    let mut s = setup("silent");
    s.config.hello_within = Duration::from_millis(300);
    let (stop, daemon) = start_in_process(&s.config);
    // A greeting client first, so the daemon is surely up.
    let greeted = client(&s.config.channel, Duration::from_secs(10));
    let (mut reader, _writer, _closer) =
        Stream::connect(&s.config.channel, Duration::from_secs(2), &this_program())
            .unwrap()
            .into_parts();
    let started = Instant::now();
    let mut buf = [0u8; 16];
    let n = std::io::Read::read(&mut reader, &mut buf).unwrap();
    assert_eq!(n, 0, "closed without a word");
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    // The greeted one is not touched.
    assert_eq!(list(&greeted).len(), 3);
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn connections_over_the_limit_are_closed() {
    let mut s = setup("limit");
    s.config.max_connections = 2;
    let (stop, daemon) = start_in_process(&s.config);
    let a = client(&s.config.channel, Duration::from_secs(10));
    let b = client(&s.config.channel, Duration::from_secs(2));
    // The third is closed at once: either before the client's own checks of
    // the server are done (the connect itself sees the closed pipe; likely
    // on a busy machine) or right after (its first read ends).
    match Stream::connect(&s.config.channel, Duration::from_secs(2), &this_program()) {
        Ok(stream) => {
            let (mut reader, _w, _c) = stream.into_parts();
            let mut buf = [0u8; 16];
            assert_eq!(std::io::Read::read(&mut reader, &mut buf).unwrap(), 0);
        }
        Err(asobia_platform::channel::ChannelError::Io(_)) => {}
        Err(e) => panic!("not closed but {}", e.kind()),
    }
    assert_eq!(list(&a).len(), 3);
    assert_eq!(list(&b).len(), 3);
    stop.store(true, Ordering::Release);
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
}

#[test]
fn the_daemon_stays_while_a_client_is_there_and_stops_after_the_last() {
    let mut s = setup("linger");
    s.config.linger = Duration::from_millis(300);
    let (_stop, daemon) = start_in_process(&s.config);
    let client = client(&s.config.channel, Duration::from_secs(10));
    thread::sleep(Duration::from_millis(900));
    assert!(!daemon.is_finished(), "a connected client keeps it");
    assert_eq!(list(&client).len(), 3);
    client.close();
    let closed = Instant::now();
    assert_eq!(daemon.join().unwrap(), Outcome::Stopped);
    assert!(closed.elapsed() < Duration::from_secs(5));
}

/// Kills the child if the test fails before it ended (only our own child).
struct Child(Background);

impl Drop for Child {
    fn drop(&mut self) {
        if let Ok(None) = self.0.wait_timeout(Duration::ZERO) {
            let _ = self.0.kill();
        }
    }
}

fn start_program(s: &Setup, linger_ms: u32) -> Child {
    let args: Vec<std::ffi::OsString> = vec![
        "--channel".into(),
        s.config.channel.as_str().into(),
        "--data-dir".into(),
        s.data.clone().into(),
        "--steam-dir".into(),
        s.steam.clone().into(),
        // Never the computer's own Epic.
        "--epic-provider".into(),
        "off".into(),
        "--linger-ms".into(),
        linger_ms.to_string().into(),
    ];
    let exe = daemon_program();
    Child(spawn_background(&exe, &args, exe.parent()).unwrap())
}

#[test]
fn the_program_serves_in_the_background_and_ends_on_its_own() {
    let s = setup("program");
    let mut first = start_program(&s, 500);
    let client = client_of(
        &s.config.channel,
        Duration::from_secs(15),
        &daemon_program(),
    );
    assert_eq!(list(&client).len(), 3);
    // A second program on the same channel ends at once with code 3.
    let mut second = start_program(&s, 500);
    assert_eq!(
        second.0.wait_timeout(Duration::from_secs(15)).unwrap(),
        Some(asobia_daemon::exit::ALREADY_RUNNING)
    );
    client.close();
    assert_eq!(
        first.0.wait_timeout(Duration::from_secs(15)).unwrap(),
        Some(asobia_daemon::exit::STOPPED),
        "no client for 0.5 s: a clean stop"
    );
}

/// Red team M2: someone else holds the channel's name (here: a listener of
/// this test program, which is not the daemon's). The daemon does not give
/// up: it listens on an alternative name and records it in the data folder,
/// where clients look when the usual name is not the daemon's.
#[test]
fn a_squatted_channel_moves_the_daemon_to_an_alternative() {
    let s = setup("squat");
    let _squatter = asobia_platform::channel::Listener::bind(&s.config.channel, 2).unwrap();
    let mut daemon = start_program(&s, 500);
    let deadline = Instant::now() + Duration::from_secs(15);
    let alternative = loop {
        if let Some(name) = read_redirect(&s.data, &s.config.channel) {
            break name;
        }
        assert!(Instant::now() < deadline, "no alternative was recorded");
        assert_eq!(
            daemon.0.wait_timeout(Duration::from_millis(50)).unwrap(),
            None
        );
    };
    assert_ne!(alternative, s.config.channel);
    assert!(matches!(
        Stream::connect(&s.config.channel, Duration::from_secs(1), &daemon_program()),
        Err(asobia_platform::channel::ChannelError::NotOurs)
    ));
    let client = client_of(&alternative, Duration::from_secs(15), &daemon_program());
    assert_eq!(list(&client).len(), 3);
    client.close();
    assert_eq!(
        daemon.0.wait_timeout(Duration::from_secs(15)).unwrap(),
        Some(asobia_daemon::exit::STOPPED)
    );
}
