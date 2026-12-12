//! Parity: the Steam provider inside the daemon and the same provider in
//! its own process (this crate's program, started the way the daemon
//! starts it) give the same answers, on fake Steam folders on disk.
//!
//! Both run through the daemon's real host (`LocalHost`) and the daemon's
//! own choice of provider (`plugins::steam_provider`), so what is compared
//! is what the daemon would see in each mode. The fake folders are made up
//! in a temp folder; a real Steam folder is never read, and Steam is never
//! started.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use asobia_api::{
    ClientCursor, HostApi, HostOs, InstallState, LibraryProvider, ProviderError, ScanRequest,
};
use asobia_daemon::SteamRuns;
use asobia_daemon::library::{Library, sync_steam};
use asobia_daemon::log::Log;
use asobia_daemon::plugins::{STEAM_PLUGIN_PROGRAM, steam_provider};
use asobia_platform::LocalHost;
use asobia_provider_steam::test_support::{
    Node, app, file, tree, with_common, with_parent, with_ufs_tree,
};
use asobia_store::Store;

/// The plugin's program as cargo built it for these tests.
fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_asobia-plugin-steam"))
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn quoted(path: &Path) -> String {
    path.to_str().unwrap().replace('\\', "\\\\")
}

fn manifest(appid: u32, name: &str, dir: &str, flags: u32) -> String {
    format!(
        "\"AppState\"\n{{\n\t\"appid\"\t\t\"{appid}\"\n\t\"name\"\t\t\"{name}\"\n\
         \t\"StateFlags\"\t\t\"{flags}\"\n\t\"installdir\"\t\t\"{dir}\"\n\t\"SizeOnDisk\"\t\t\"1000\"\n\
         \t\"buildid\"\t\t\"77\"\n}}\n"
    )
}

/// A made-up Steam with two libraries, one more that is not plugged in, a
/// game being updated, a broken manifest, a tool, a DLC, Steam Cloud
/// entries, two accounts with play time and an avatar, pictures and a
/// console log that says Steam refused a launch.
fn fake_steam(root: &Path) -> PathBuf {
    let steam = root.join("Steam");
    let second = root.join("Library Two");
    let gone = root.join("Unplugged");
    write(
        &steam.join("steamapps/libraryfolders.vdf"),
        format!(
            "\"libraryfolders\"\n{{\n\
             \t\"0\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\
             \t\t\t\"10\"\t\t\"1\"\n\t\t\t\"20\"\t\t\"1\"\n\t\t\t\"80\"\t\t\"1\"\n\t\t\t\"90\"\t\t\"1\"\n\t\t}}\n\t}}\n\
             \t\"1\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\
             \t\t\t\"30\"\t\t\"1\"\n\t\t\t\"40\"\t\t\"1\"\n\t\t}}\n\t}}\n\
             \t\"2\"\n\t{{\n\t\t\"path\"\t\t\"{}\"\n\t\t\"apps\"\n\t\t{{\n\
             \t\t\t\"50\"\t\t\"1\"\n\t\t}}\n\t}}\n}}\n",
            quoted(&steam),
            quoted(&second),
            quoted(&gone)
        ),
    );
    for (library, appid, name, dir, flags) in [
        (&steam, 10, "Fake Ten", "Fake Ten", 4),
        (&steam, 20, "The Fake Twenty", "Twenty", 4),
        (&steam, 80, "Fake SDK", "SDK", 4),
        (&second, 30, "Fake Thirty (updating)", "Thirty", 1026),
        (&second, 40, "Fake Forty", "Forty", 4),
    ] {
        write(
            &library.join(format!("steamapps/appmanifest_{appid}.acf")),
            manifest(appid, name, dir, flags),
        );
        std::fs::create_dir_all(library.join("steamapps/common").join(dir)).unwrap();
    }
    // A manifest that is not one.
    write(
        &steam.join("steamapps/appmanifest_90.acf"),
        "\"AppState\"\n{\n",
    );
    let cloud = tree(vec![
        ("root", Node::Str("gameinstall".into())),
        ("path", Node::Str("saves".into())),
        ("pattern", Node::Str("*.sav".into())),
    ]);
    let ufs = vec![
        ("quota", Node::I32(1_000_000)),
        ("maxnumfiles", Node::I32(10)),
        ("savefiles", tree(vec![("0", cloud)])),
    ];
    // The store's art: a logo with its place (the pin as text, a percent as a number).
    let art = vec![(
        "library_assets_full",
        tree(vec![(
            "library_logo",
            tree(vec![
                (
                    "image",
                    tree(vec![("english", Node::Str("logo.png".into()))]),
                ),
                (
                    "logo_position",
                    tree(vec![
                        ("pinned_position", Node::Str("UpperCenter".into())),
                        ("width_pct", Node::I32(50)),
                    ]),
                ),
            ]),
        )]),
    )];
    write(
        &steam.join("appcache/appinfo.vdf"),
        file(
            41,
            &[
                with_common(with_ufs_tree(app(10, "Fake Ten", "Game"), ufs), art),
                app(20, "The Fake Twenty", "Game"),
                app(30, "Fake Thirty", "Game"),
                app(40, "Fake Forty", "Demo"),
                with_parent(app(45, "Fake Forty DLC", "DLC"), Node::I32(40)),
                app(70, "Fake Seventy", "Game"),
                app(80, "Fake SDK", "Tool"),
            ],
        ),
    );
    for appid in [10, 70] {
        write(
            &steam.join(format!("appcache/librarycache/{appid}/library_600x900.jpg")),
            b"not really a jpeg",
        );
    }
    write(&steam.join("appcache/librarycache/10/logo.png"), b"png?");
    write(
        &steam.join("config/loginusers.vdf"),
        "\"users\"\n{\n\t\"76561197960266729\"\n\t{\n\t\t\"PersonaName\"\t\t\"Player\"\n\
         \t\t\"MostRecent\"\t\t\"1\"\n\t\t\"Timestamp\"\t\t\"1700000500\"\n\t}\n\
         \t\"76561197960266730\"\n\t{\n\t\t\"PersonaName\"\t\t\"Second\"\n\
         \t\t\"Timestamp\"\t\t\"1700000400\"\n\t}\n}\n",
    );
    write(
        &steam.join("config/avatarcache/76561197960266729.png"),
        b"not really a png",
    );
    for (account, app, minutes) in [(1001, 10, 125), (1002, 70, 9)] {
        write(
            &steam.join(format!("userdata/{account}/config/localconfig.vdf")),
            format!(
                "\"UserLocalConfigStore\"\n{{\n\"Software\"\n{{\n\"Valve\"\n{{\n\"Steam\"\n{{\n\
                 \"apps\"\n{{\n\"{app}\"\n{{\n\"Playtime\"\t\"{minutes}\"\n\"LastPlayed\"\t\"1700000000\"\n\
                 }}\n}}\n}}\n}}\n}}\n}}\n"
            ),
        );
    }
    write(
        &steam.join("logs/console_log.txt"),
        "[2026-11-27 01:08:25] GameAction [AppID 20, ActionID 2] : LaunchApp failed with AppError_5 with \"\"\n",
    );
    write(&steam.join("steam.exe"), b"not Steam");
    write(&steam.join("steam.sh"), b"not Steam");
    steam
}

struct Both {
    _logs: tempfile::TempDir,
    log_dir: PathBuf,
    inside: Arc<dyn LibraryProvider>,
    plugin: Arc<dyn LibraryProvider>,
}

/// The provider both ways, as the daemon makes it.
fn both(steam_dir: Option<&Path>) -> Both {
    let logs = tempfile::tempdir().unwrap();
    let log = Arc::new(Log::open(logs.path(), false));
    let inside = steam_provider(&SteamRuns::InProcess, steam_dir, &log);
    let plugin = steam_provider(
        &SteamRuns::Plugin {
            dir: Some(program().parent().unwrap().to_path_buf()),
        },
        steam_dir,
        &log,
    );
    Both {
        log_dir: logs.path().to_path_buf(),
        _logs: logs,
        inside,
        plugin,
    }
}

impl Both {
    fn log(&self) -> String {
        std::fs::read_to_string(self.log_dir.join("logs").join("daemon.log")).unwrap_or_default()
    }
}

/// Every call of the contract, both ways, must be equal.
fn assert_same_answers(both: &Both, host: &dyn HostApi) {
    let (a, b) = (both.inside.as_ref(), both.plugin.as_ref());
    assert_eq!(a.descriptor(), b.descriptor());
    assert_eq!(a.health(host), b.health(host));
    assert_eq!(a.accounts(host), b.accounts(host));
    for include_not_installed in [false, true] {
        let request = ScanRequest {
            include_not_installed,
        };
        assert_eq!(a.scan(host, &request), b.scan(host, &request));
    }
    assert_eq!(a.playtime(host), b.playtime(host));
    assert_eq!(a.change_stamp(host), b.change_stamp(host));
    if let Ok(report) = a.scan(host, &ScanRequest::default()) {
        for copy in &report.copies {
            assert_eq!(a.launch_plan(host, copy), b.launch_plan(host, copy));
            for since in [None, Some(ClientCursor(0))] {
                assert_eq!(
                    a.launch_news(host, copy, since),
                    b.launch_news(host, copy, since)
                );
            }
        }
    }
}

#[test]
fn the_program_names_itself_as_the_daemon_expects() {
    assert_eq!(asobia_plugin_steam::PROGRAM, STEAM_PLUGIN_PROGRAM);
    let file = program();
    let name = file.file_stem().unwrap().to_str().unwrap();
    assert_eq!(name, STEAM_PLUGIN_PROGRAM);
}

#[test]
fn a_fake_steam_gives_the_same_answers_in_its_own_process() {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let host = LocalHost::new();
    let both = both(Some(&steam));
    assert_same_answers(&both, &host);

    // The comparison saw something real, not two empty answers.
    let report = both
        .plugin
        .scan(
            &host,
            &ScanRequest {
                include_not_installed: true,
            },
        )
        .unwrap();
    let ids: Vec<&str> = report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect();
    for id in ["10", "20", "30", "40", "50", "70", "80"] {
        assert!(ids.contains(&id), "{id} missing from {ids:?}");
    }
    assert!(
        report
            .copies
            .iter()
            .any(|c| matches!(c.install, InstallState::Unavailable))
    );
    assert!(
        !report.health.issues.is_empty(),
        "the broken manifest is an issue"
    );
    assert_eq!(report.accounts.len(), 2);
    let ten = report
        .copies
        .iter()
        .find(|c| c.external_id.0 == "10")
        .unwrap();
    assert!(!ten.cloud.save_files.is_empty(), "Steam Cloud came through");
    assert!(!ten.local_assets.is_empty(), "pictures came through");
    assert!(
        ten.store_art
            .as_ref()
            .is_some_and(|art| art.logo.is_some() && art.logo_position.is_some()),
        "the store's art and the logo's place came through"
    );
    let twenty = report
        .copies
        .iter()
        .find(|c| c.external_id.0 == "20")
        .unwrap();
    let news = both
        .plugin
        .launch_news(&host, twenty, Some(ClientCursor(0)))
        .unwrap();
    assert!(news.said.is_some(), "Steam's refusal came through");

    // And it really ran in its own process.
    let log = both.log();
    assert!(
        log.contains("steam: the provider runs in its own process"),
        "{log}"
    );
    assert!(log.contains("plugin steam: started"), "{log}");
    assert!(!log.contains("refused"), "{log}");
}

#[test]
fn no_steam_at_all_is_the_same_error_both_ways() {
    let root = tempfile::tempdir().unwrap();
    let empty = root.path().join("NoSteam");
    std::fs::create_dir_all(&empty).unwrap();
    let host = LocalHost::new();
    let both = both(Some(&empty));
    assert_same_answers(&both, &host);
    assert_eq!(
        both.plugin.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
}

#[test]
fn broken_steam_files_give_the_same_answers_both_ways() {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    write(&steam.join("appcache/appinfo.vdf"), b"garbage");
    write(&steam.join("config/loginusers.vdf"), b"}");
    let host = LocalHost::new();
    let both = both(Some(&steam));
    assert_same_answers(&both, &host);
    // A libraryfolders.vdf that is not one.
    write(&steam.join("steamapps/libraryfolders.vdf"), b"{{{");
    assert_same_answers(&both, &host);
}

#[test]
fn the_daemon_builds_the_same_library_both_ways() {
    let root = tempfile::tempdir().unwrap();
    let steam = fake_steam(root.path());
    let host = Arc::new(LocalHost::new());
    let both = both(Some(&steam));
    let mut views = Vec::new();
    for (name, provider) in [("inside", &both.inside), ("plugin", &both.plugin)] {
        let data = root.path().join(name);
        std::fs::create_dir_all(&data).unwrap();
        let store = Store::open(&data.join("asobia.db")).unwrap();
        let summary = sync_steam(&store, provider.as_ref(), host.as_ref()).unwrap();
        let library = Library::new(store.clone(), host.clone());
        library.refresh().unwrap();
        views.push((
            summary.games,
            summary.accounts,
            summary.playtimes,
            library.view(),
        ));
    }
    let (inside, plugin) = (&views[0], &views[1]);
    assert_eq!(
        (inside.0, inside.1, inside.2),
        (plugin.0, plugin.1, plugin.2)
    );
    assert!(inside.0 >= 5, "games: {}", inside.0);
    // An account's key is a hash with each database's own secret: the two
    // stores give the same account different keys on purpose.
    let without_keys = |games: &[asobia_rpc::methods::library::GameSummary]| {
        let mut games = games.to_vec();
        for game in &mut games {
            for account in &mut game.accounts {
                account.key.clear();
            }
        }
        games
    };
    assert_eq!(without_keys(&inside.3.games), without_keys(&plugin.3.games));
    assert!(
        inside.3.games.iter().any(|g| !g.accounts.is_empty()),
        "accounts were compared"
    );
}

#[test]
fn a_steam_folder_that_is_not_text_is_refused_by_the_plugin_not_guessed() {
    // The settings the plugin takes: text or nothing.
    let params = |value: serde_json::Value| asobia_plugin::protocol::InitializeParams {
        protocol: asobia_plugin::protocol::PROTOCOL,
        host: asobia_plugin::protocol::HostInfo {
            name: "t".into(),
            version: "0".into(),
            os: HostOs::Windows,
        },
        plugin_id: "steam".into(),
        granted: Vec::new(),
        settings: [("steam_dir".to_owned(), value)].into_iter().collect(),
    };
    assert!(asobia_plugin_steam::provider(&params(serde_json::Value::from(5))).is_err());
    assert!(asobia_plugin_steam::provider(&params(serde_json::Value::Null)).is_ok());
    assert!(asobia_plugin_steam::provider(&params(serde_json::Value::from(r"D:\Steam"))).is_ok());
}
