//! The library follows Steam while the daemon runs (`live.rs`): fake Steam folders in
//! temp directories, the real provider, store and view, and a clock the test moves by
//! hand (no sleeps). The tests never look at a real Steam folder or the user's data.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use asobia_api::{HostPath, LibraryProvider};
use asobia_daemon::library::{Library, sync_steam};
use asobia_daemon::live::{LiveTiming, LiveWorld, SteamWorld, Watch};
use asobia_daemon::log::Log;
use asobia_daemon::save_sources::SaveSources;
use asobia_platform::LocalHost;
use asobia_provider_steam::test_support::{app, file};
use asobia_provider_steam::{SteamConfig, SteamProvider};
use asobia_store::Store;

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn manifest(appid: u32, name: &str, dir: &str) -> String {
    format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\
         \t\"StateFlags\"\t\t\"4\"\n\t\"installdir\"\t\t\"{dir}\"\n}}\n"
    )
}

fn libraryfolders(steam: &Path, others: &[&Path]) -> String {
    let quote = |p: &Path| p.to_str().unwrap().replace('\\', "\\\\");
    let mut text = format!(
        "\"libraryfolders\"\n{{\n\t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n",
        quote(steam)
    );
    for (i, other) in others.iter().enumerate() {
        text.push_str(&format!(
            "\t\"{}\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t}}\n",
            i + 1,
            quote(other)
        ));
    }
    text.push_str("}\n");
    text
}

fn install(library: &Path, appid: u32, name: &str) {
    write(
        &library.join(format!("steamapps/appmanifest_{appid}.acf")),
        manifest(appid, name, name),
    );
    std::fs::create_dir_all(library.join("steamapps/common").join(name)).unwrap();
}

/// A Steam folder with game 10 installed; the appinfo knows games 10, 30 and 40.
fn fake_steam(root: &Path) -> PathBuf {
    let steam = root.join("Steam");
    write(
        &steam.join("steamapps/libraryfolders.vdf"),
        libraryfolders(&steam, &[]),
    );
    install(&steam, 10, "Ten");
    write(
        &steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[
                app(10, "Ten", "Game"),
                app(30, "Thirty", "Game"),
                app(40, "Forty", "Game"),
            ],
        ),
    );
    write(
        &steam.join("config/loginusers.vdf"),
        "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
         \t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1700000500\"\n\t}\n}\n",
    );
    steam
}

/// The daemon's side with a Steam folder: counts what the watch asks of it.
struct Fixture {
    _root: tempfile::TempDir,
    steam_dir: PathBuf,
    world: SteamWorld,
    library: Arc<Library>,
    playing: Arc<AtomicBool>,
    announced: Arc<AtomicUsize>,
    rescans: AtomicUsize,
    looks: AtomicUsize,
    /// The stamp taken before the first scan.
    known: u64,
}

impl Fixture {
    fn new() -> Self {
        let root = tempfile::tempdir().unwrap();
        let steam_dir = fake_steam(root.path());
        let data = root.path().join("data");
        std::fs::create_dir_all(&data).unwrap();
        let store = Store::open(&data.join("asobia.db")).unwrap();
        let host = LocalHost::new();
        let steam = SteamProvider::new(SteamConfig {
            steam_dir: Some(HostPath::new(steam_dir.to_str().unwrap())),
        });
        let library = Arc::new(Library::new(store.clone(), Arc::new(host)));
        let known = steam.change_stamp(&host).unwrap();
        sync_steam(&store, &steam, &host).unwrap();
        library.refresh().unwrap();
        library.mark_ready();
        let playing = Arc::new(AtomicBool::new(false));
        let announced = Arc::new(AtomicUsize::new(0));
        let world = SteamWorld {
            steam: Arc::new(steam),
            others: Vec::new(),
            host,
            store,
            library: Arc::clone(&library),
            sources: Arc::new(SaveSources::new(asobia_platform::host_os())),
            log: Arc::new(Log::open(&data, false)),
            data_dir: data,
            playing: {
                let playing = Arc::clone(&playing);
                Box::new(move || playing.load(Ordering::Relaxed))
            },
            announce: {
                let announced = Arc::clone(&announced);
                Box::new(move || {
                    announced.fetch_add(1, Ordering::Relaxed);
                })
            },
        };
        Self {
            _root: root,
            steam_dir,
            world,
            library,
            playing,
            announced,
            rescans: AtomicUsize::new(0),
            looks: AtomicUsize::new(0),
            known,
        }
    }

    fn watch(&self) -> Watch {
        Watch::new(LiveTiming::default(), Some(self.known))
    }

    fn titles(&self) -> Vec<String> {
        self.library
            .view()
            .games
            .iter()
            .map(|g| g.title.clone())
            .collect()
    }

    fn announced(&self) -> usize {
        self.announced.load(Ordering::Relaxed)
    }

    fn rescans(&self) -> usize {
        self.rescans.load(Ordering::Relaxed)
    }
}

/// The fixture's world, counting what the watch does.
impl LiveWorld for Fixture {
    fn ready(&self) -> bool {
        self.world.ready()
    }
    fn playing(&self) -> bool {
        self.world.playing()
    }
    fn stamp(&self) -> Option<u64> {
        self.looks.fetch_add(1, Ordering::Relaxed);
        self.world.stamp()
    }
    fn rescan(&self) -> bool {
        self.rescans.fetch_add(1, Ordering::Relaxed);
        self.world.rescan()
    }
}

/// Polls every 5 s of the test's clock, from `*clock`, for `seconds`.
fn poll(watch: &mut Watch, fixture: &Fixture, start: Instant, clock: &mut u64, seconds: u64) {
    let end = *clock + seconds;
    while *clock <= end {
        watch.tick(start + Duration::from_secs(*clock), fixture);
        *clock += 5;
    }
}

#[test]
fn a_manifest_that_appears_is_one_event_and_the_game_is_listed() {
    let f = Fixture::new();
    assert_eq!(f.titles(), ["Ten"]);
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    poll(&mut watch, &f, start, &mut clock, 60);
    assert_eq!((f.rescans(), f.announced()), (0, 0));
    let version = f.library.view().version;

    install(&f.steam_dir, 30, "Thirty");
    poll(&mut watch, &f, start, &mut clock, 120);

    assert_eq!((f.rescans(), f.announced()), (1, 1));
    assert_eq!(f.titles(), ["Ten", "Thirty"]);
    assert_ne!(f.library.view().version, version, "open cursors expire");
}

#[test]
fn a_game_that_is_removed_goes_and_a_new_account_is_seen() {
    let f = Fixture::new();
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    std::fs::remove_file(f.steam_dir.join("steamapps/appmanifest_10.acf")).unwrap();
    poll(&mut watch, &f, start, &mut clock, 60);
    assert_eq!(f.announced(), 1);
    assert!(f.titles().is_empty(), "{:?}", f.titles());

    // A second account logs in: loginusers.vdf grows. The scan runs, though what the
    // window lists may not change (no game of it), so no event.
    let users = f.steam_dir.join("config/loginusers.vdf");
    let mut text = std::fs::read_to_string(&users).unwrap();
    text = text.replace(
        "\n}\n",
        "\n\t\"76561197960266730\"\n\t{\n\t\t\"PersonaName\"\t\t\"Second\"\n\
         \t\t\"Timestamp\"\t\t\"1700000400\"\n\t}\n}\n",
    );
    std::fs::write(&users, text).unwrap();
    poll(&mut watch, &f, start, &mut clock, 120);
    assert_eq!(f.rescans(), 2, "the new account made a rescan");
    assert_eq!(f.announced(), 1, "and nothing the window shows changed");
}

#[test]
fn twenty_rewrites_of_a_manifest_in_a_burst_are_a_couple_of_scans_at_most() {
    let f = Fixture::new();
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    // A download: the manifest is written again every 2 s, each a different length.
    for i in 0..20 {
        write(
            &f.steam_dir.join("steamapps/appmanifest_30.acf"),
            manifest(30, "Thirty", &"x".repeat(i + 1)),
        );
        std::fs::create_dir_all(f.steam_dir.join("steamapps/common").join("x".repeat(i + 1)))
            .unwrap();
        watch.tick(start + Duration::from_secs(clock), &f);
        clock += 2;
    }
    assert_eq!(f.rescans(), 0, "nothing while it keeps moving");
    poll(&mut watch, &f, start, &mut clock, 60);
    assert!(f.rescans() <= 2, "{} scans", f.rescans());
    assert_eq!(f.rescans(), 1);
    assert_eq!(f.announced(), 1);
}

#[test]
fn nothing_changed_is_no_event() {
    let f = Fixture::new();
    // A scan that finds the same library says nothing.
    f.world.rescan();
    f.world.rescan();
    assert_eq!(f.announced(), 0);
    // And files rewritten with the same content are no change of the library: a scan
    // made for a changed stamp ends without an event.
    let path = f.steam_dir.join("steamapps/appmanifest_10.acf");
    let text = std::fs::read_to_string(&path).unwrap();
    std::fs::write(&path, format!("{text}\n\n")).unwrap();
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    poll(&mut watch, &f, start, &mut clock, 60);
    assert_eq!(f.rescans(), 1);
    assert_eq!(f.announced(), 0);
}

#[test]
fn while_a_launch_is_live_nothing_is_looked_at_and_one_scan_follows_it() {
    let f = Fixture::new();
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    f.playing.store(true, Ordering::Relaxed);
    install(&f.steam_dir, 30, "Thirty");
    poll(&mut watch, &f, start, &mut clock, 600);
    assert_eq!(f.looks.load(Ordering::Relaxed), 0);
    assert_eq!((f.rescans(), f.announced()), (0, 0));
    assert_eq!(f.titles(), ["Ten"]);

    f.playing.store(false, Ordering::Relaxed);
    poll(&mut watch, &f, start, &mut clock, 60);
    assert_eq!((f.rescans(), f.announced()), (1, 1));
    assert_eq!(f.titles(), ["Ten", "Thirty"]);
}

#[test]
fn a_link_where_a_library_folder_should_be_is_followed_exactly_as_far_as_the_scan_follows_it() {
    let f = Fixture::new();
    let outside = f._root.path().join("Elsewhere");
    install(&outside, 40, "Forty");
    // Steam lists a library folder that is a link to the folder with the game. On Windows the
    // host refuses a link on the way; on Linux it follows it.
    let link = f._root.path().join("Linked");
    asobia_platform::links::make_dir_link(&outside, &link).unwrap();
    write(
        &f.steam_dir.join("steamapps/libraryfolders.vdf"),
        libraryfolders(&f.steam_dir, &[&link]),
    );
    let (mut watch, start, mut clock) = (f.watch(), Instant::now(), 0);
    poll(&mut watch, &f, start, &mut clock, 60);
    assert_eq!(f.rescans(), 1, "the list of libraries changed");
    if asobia_platform::host_os() != asobia_api::HostOs::Windows {
        // Linux's host follows links as the scan does (`~/.steam/steam` is one): the watch
        // sees exactly what the scan sees.
        assert_eq!(f.titles(), ["Ten", "Forty"]);
        install(&outside, 30, "Thirty");
        poll(&mut watch, &f, start, &mut clock, 120);
        assert_eq!(f.titles(), ["Ten", "Thirty", "Forty"], "by game id");
        return;
    }
    assert_eq!(
        f.titles(),
        ["Ten"],
        "the game behind the link is not listed"
    );

    // A game written behind the link moves nothing: the stamp does not look there.
    install(&outside, 30, "Thirty");
    poll(&mut watch, &f, start, &mut clock, 120);
    assert_eq!(f.rescans(), 1);
    assert_eq!(f.titles(), ["Ten"]);
}
