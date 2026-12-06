//! The Epic plugin as the daemon runs it: this crate's real program, started
//! the way the daemon starts it (`plugins::epic_plugin`: its manifest, a
//! Job Object on Windows), reading made-up Epic folders on disk through the
//! daemon's real host and the permission check.
//!
//! The known folders (`ProgramData`, `Program Files`) are moved into a temp
//! folder by a thin host around `LocalHost`, so the plugin finds the fake
//! Epic exactly where it would find the real one, and the manifest's narrow
//! grant (`ProgramData\Epic` to read, `stat` anywhere) is the one checked.
//! A real Epic folder is never read, and nothing is ever started but the
//! plugin itself.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use asobia_api::{
    DirEntry, FsStat, HostApi, HostError, HostOs, HostPath, InstallState, KnownDir,
    LibraryProvider, ProviderError, RegistryKey, RegistryValue, ScanRequest,
};
use asobia_daemon::library::{Library, sync_store};
use asobia_daemon::log::Log;
use asobia_daemon::plugins::{EPIC_PLUGIN_PROGRAM, EpicConfig, epic_manifest, epic_plugin};
use asobia_platform::LocalHost;
use asobia_store::Store;

/// The plugin's program as cargo built it for these tests.
fn program() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_asobia-plugin-epic"))
}

fn write(path: &Path, content: impl AsRef<[u8]>) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, content).unwrap();
}

fn text(path: &Path) -> HostPath {
    HostPath::new(path.to_str().unwrap())
}

/// The daemon's real host, with the known folders moved under `root`.
#[derive(Clone)]
struct MovedHost {
    inner: LocalHost,
    root: PathBuf,
}

impl MovedHost {
    fn known(&self, which: KnownDir) -> PathBuf {
        self.root.join(match which {
            KnownDir::Home => "Home",
            KnownDir::ProgramData => "ProgramData",
            KnownDir::ProgramFiles => "Program Files",
            KnownDir::ProgramFilesX86 => "Program Files (x86)",
        })
    }
}

impl HostApi for MovedHost {
    fn os(&self) -> HostOs {
        self.inner.os()
    }
    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        Ok(text(&self.known(which)))
    }
    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        self.inner.stat(path)
    }
    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        self.inner.list_dir(dir, max_entries)
    }
    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        self.inner.read_file(path, max_bytes)
    }
    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        self.inner.read_registry(key)
    }
    fn stat_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        self.inner.stat_within(root, rel)
    }
    fn list_dir_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_entries: u32,
    ) -> Result<Vec<DirEntry>, HostError> {
        self.inner.list_dir_within(root, rel, max_entries)
    }
    fn read_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.inner.read_file_within(root, rel, max_bytes)
    }
}

struct FakeEpic {
    _dir: tempfile::TempDir,
    host: MovedHost,
    data: PathBuf,
    launcher_dir: PathBuf,
    game: PathBuf,
    secret: PathBuf,
}

fn item(
    app: &str,
    title: &str,
    location: &Path,
    categories: &[&str],
    main: Option<&str>,
) -> String {
    let mut value = serde_json::json!({
        "AppName": app,
        "DisplayName": title,
        "InstallLocation": location.to_str().unwrap(),
        "AppCategories": categories,
        "CatalogNamespace": "0123456789abcdef0123456789abcdef",
        "CatalogItemId": "fedcba9876543210fedcba9876543210",
        "AppVersionString": "1.0",
        "InstallSize": 1000,
        "bIsIncompleteInstall": false,
        "bNeedsValidation": false,
    });
    if let Some(main) = main {
        value["MainGameAppName"] = main.into();
    }
    value.to_string()
}

/// A made-up Epic: one game, its DLC, a game whose drive is not plugged in,
/// a broken manifest, the launcher, and a file next to the Epic data folder
/// that the plugin must not be able to read.
fn fake_epic() -> FakeEpic {
    let dir = tempfile::tempdir().unwrap();
    let host = MovedHost {
        inner: LocalHost::new(),
        root: dir.path().to_path_buf(),
    };
    let data = host.known(KnownDir::ProgramData).join("Epic");
    let manifests = data.join("EpicGamesLauncher/Data/Manifests");
    let game = dir.path().join("Games").join("Thing");
    std::fs::create_dir_all(&game).unwrap();
    let gone = dir.path().join("Unplugged").join("Other");
    write(
        &manifests.join("A1.item"),
        item(
            "ThingApp",
            "Thing: The Game",
            &game,
            &["public", "games", "applications"],
            None,
        ),
    );
    write(
        &manifests.join("B2.item"),
        item(
            "ThingDlc",
            "Thing: More",
            &game,
            &["public", "games", "addons"],
            Some("ThingApp"),
        ),
    );
    write(
        &manifests.join("C3.item"),
        item("otherapp", "Other Game", &gone, &["games"], None),
    );
    write(&manifests.join("D4.item"), b"{ not json");
    write(
        &data.join("UnrealEngineLauncher/LauncherInstalled.dat"),
        r#"{"InstallationList":[{"AppName":"ThingApp"},{"AppName":"otherapp"}]}"#,
    );
    let launcher_dir = host
        .known(KnownDir::ProgramFiles)
        .join("Epic Games")
        .join("Launcher");
    write(
        &launcher_dir.join("Portal/Binaries/Win64/EpicGamesLauncher.exe"),
        b"not the launcher",
    );
    // Next to Epic's data folder, in the same known folder: out of the grant.
    let secret = host
        .known(KnownDir::ProgramData)
        .join("Other")
        .join("secret.txt");
    write(&secret, b"not Epic's");
    FakeEpic {
        _dir: dir,
        host,
        data,
        launcher_dir,
        game,
        secret,
    }
}

fn plugin(log_dir: &Path) -> (Arc<dyn LibraryProvider>, Arc<Log>) {
    let log = Arc::new(Log::open(log_dir, false));
    let parts = epic_plugin(program(), &log);
    assert!(parts.plugin.is_some());
    (parts.provider, log)
}

fn log_text(log_dir: &Path) -> String {
    std::fs::read_to_string(log_dir.join("logs").join("daemon.log")).unwrap_or_default()
}

#[test]
fn the_program_is_named_as_the_daemon_expects() {
    assert_eq!(asobia_plugin_epic::PROGRAM, EPIC_PLUGIN_PROGRAM);
    let manifest = epic_manifest(&asobia_provider_epic::EpicProvider::default());
    assert_eq!(manifest.id, "epic");
    assert_eq!(
        manifest.permissions,
        asobia_provider_epic::permissions(),
        "the manifest grants what the provider declares, nothing more"
    );
}

#[test]
fn the_plugin_answers_as_the_provider_inside_the_daemon() {
    let epic = fake_epic();
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    let inside = asobia_provider_epic::EpicProvider::default();
    let host = &epic.host;

    assert_eq!(plugin.descriptor(), inside.descriptor());
    assert_eq!(plugin.health(host), inside.health(host));
    assert_eq!(plugin.accounts(host), inside.accounts(host));
    let request = ScanRequest {
        include_not_installed: true,
    };
    let report = plugin.scan(host, &request).unwrap();
    assert_eq!(Ok(report.clone()), inside.scan(host, &request));
    for copy in &report.copies {
        assert_eq!(
            plugin.launch_plan(host, copy),
            inside.launch_plan(host, copy),
            "{}",
            copy.external_id.0
        );
    }
    assert_eq!(plugin.change_stamp(host), inside.change_stamp(host));
    assert!(plugin.change_stamp(host).is_ok());
    assert_eq!(plugin.playtime(host), Err(ProviderError::Unsupported));

    // What the scan found: the game installed, its DLC, the game on a drive
    // that is not there; the broken manifest is an issue.
    let ids: Vec<&str> = report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect();
    assert_eq!(ids, ["ThingApp", "ThingDlc", "otherapp"]);
    assert!(matches!(
        report.copies[0].install,
        InstallState::Installed(_)
    ));
    assert_eq!(report.copies[2].install, InstallState::Unavailable);
    assert!(!report.health.issues.is_empty());
    // Nothing the plugin asked was refused: the grant is enough for Epic.
    assert!(
        !log_text(logs.path()).contains("refused"),
        "{}",
        log_text(logs.path())
    );
}

#[test]
fn the_plugin_cannot_read_beyond_epics_data_folder() {
    // The plugin's own code never asks for such a file; the check is the
    // guard's, so ask through the same grant the daemon resolves for it.
    let epic = fake_epic();
    let manifest = epic_manifest(&asobia_provider_epic::EpicProvider::default());
    let grants = asobia_plugin::Grants::resolve(&manifest.permissions, &epic.host);
    let guarded = asobia_plugin::GuardedHost::new(&epic.host, &grants);
    assert_eq!(
        guarded.read_file(&text(&epic.secret), 100),
        Err(HostError::NotAllowed)
    );
    assert_eq!(
        guarded.list_dir(&text(epic.secret.parent().unwrap()), 10),
        Err(HostError::NotAllowed)
    );
    assert_eq!(
        guarded.read_file(
            &text(
                &epic
                    .launcher_dir
                    .join("Portal/Binaries/Win64/EpicGamesLauncher.exe")
            ),
            100
        ),
        Err(HostError::NotAllowed),
        "the launcher's program: stat only"
    );
    assert!(guarded.stat(&text(&epic.secret)).is_ok(), "stat anywhere");
    assert!(
        guarded
            .read_file(
                &text(&epic.data.join("UnrealEngineLauncher/LauncherInstalled.dat")),
                1000
            )
            .is_ok()
    );
    assert!(
        guarded
            .read_registry(&RegistryKey {
                hive: asobia_api::RegistryHive::CurrentUser,
                path: r"Software\Epic Games".into(),
                value: "x".into(),
            })
            .is_err()
    );
}

#[test]
fn the_daemon_builds_one_game_per_epic_game_and_names_its_store() {
    let epic = fake_epic();
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    let store = Store::open(&logs.path().join("asobia.db")).unwrap();
    let summary = sync_store(&store, plugin.as_ref(), &epic.host).unwrap();
    // The game and the one on the unplugged drive; the DLC is not a game.
    assert_eq!(summary.games, 2);
    let library = Library::new(store.clone(), Arc::new(epic.host.clone()));
    library.refresh().unwrap();
    let view = library.view();
    let games: Vec<(&str, &str, bool)> = view
        .games
        .iter()
        .map(|g| (g.title.as_str(), g.provider.as_str(), g.installed))
        .collect();
    assert_eq!(games.len(), 2, "{games:?}");
    let thing = view
        .games
        .iter()
        .find(|g| g.title == "Thing: The Game")
        .unwrap();
    assert_eq!(thing.provider, "epic");
    assert_eq!(thing.provider_name.as_deref(), Some("Epic Games"));
    assert!(thing.installed);
    assert!(thing.id.0.starts_with("epic-thingapp-"), "{}", thing.id.0);
    // The same scan again changes nothing.
    let again = sync_store(&store, plugin.as_ref(), &epic.host).unwrap();
    assert_eq!((again.games, again.removed), (2, 0));
}

#[test]
fn the_daemons_gate_admits_the_plugins_plan_as_it_builds_it_and_nothing_else() {
    use asobia_api::{LaunchStep, ProviderId};
    use asobia_core::launch::PlanGate;
    if asobia_platform::host_os() != HostOs::Windows {
        // Epic's launcher is Windows only: there is no plan to admit elsewhere.
        return;
    }
    let epic = fake_epic();
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    let host = &epic.host;
    let report = plugin.scan(host, &ScanRequest::default()).unwrap();
    let copy = report
        .copies
        .iter()
        .find(|c| c.external_id.0 == "ThingApp")
        .unwrap();
    let gates = asobia_daemon::plugins::plan_gates(
        None,
        Some(EpicConfig {
            data_dir: Some(text(&epic.data)),
            launcher_dir: Some(text(&epic.launcher_dir)),
        }),
        LocalHost::new(),
    );
    let epic_id = ProviderId("epic".into());
    let gate = gates(&epic_id, copy);
    let plan = plugin.launch_plan(host, copy).unwrap();
    let step = plan.single_step().cloned().unwrap();
    let LaunchStep::ClientCommand { client, args } = &step else {
        panic!("not a client command: {step:?}");
    };
    assert_eq!(args.len(), 1);
    assert!(args[0].starts_with("com.epicgames.launcher://apps/"));
    assert!(args[0].ends_with("%3AThingApp?action=launch&silent=true"));
    assert_eq!(gate.admit(&step, copy), Ok(step.clone()));

    // Another program, another URL, one more argument: refused.
    let cmd = text(&epic.secret);
    for (client, args) in [
        (cmd, args.clone()),
        (
            client.clone(),
            vec![args[0].replace("silent=true", "silent=false")],
        ),
        (client.clone(), vec![args[0].clone(), "-console".into()]),
        (client.clone(), Vec::new()),
    ] {
        let changed = LaunchStep::ClientCommand { client, args };
        assert_eq!(gate.admit(&changed, copy), Err("client"), "{changed:?}");
    }
    // The URL of this game is not admitted for another game.
    let mut other = copy.clone();
    other.external_id.0 = "otherapp".into();
    assert_eq!(gates(&epic_id, &other).admit(&step, &other), Err("client"));
    // An Epic plan never spawns anything, even the game's own program.
    let spawn = LaunchStep::Spawn {
        exe: text(&epic.game.join("Thing.exe")),
        args: Vec::new(),
        cwd: None,
    };
    assert_eq!(gate.admit(&spawn, copy), Err("exe"));

    // One reading gives the step, the folder to follow and the base.
    assert_eq!(gate.tracking_dirs(copy), Some(vec![text(&epic.game)]));
    let bound = gate.bound.as_ref().unwrap();
    assert_eq!(bound.roots.base, Some(text(&epic.game)));
    assert_eq!(gate.still_holds(copy), Ok(()));
    // The folder replaced by another of the same name: refused.
    let aside = epic.game.parent().unwrap().join("Thing Aside");
    std::fs::rename(&epic.game, &aside).unwrap();
    std::fs::create_dir_all(&epic.game).unwrap();
    assert_eq!(gate.still_holds(copy), Err("command"));
    std::fs::remove_dir(&epic.game).unwrap();
    std::fs::rename(&aside, &epic.game).unwrap();
    assert_eq!(gate.still_holds(copy), Ok(()));
    // The game moves before the start (Epic rewrites its manifest): refused.
    let moved = epic.game.parent().unwrap().join("Thing Moved");
    std::fs::create_dir_all(&moved).unwrap();
    write(
        &epic.data.join("EpicGamesLauncher/Data/Manifests/A1.item"),
        item(
            "ThingApp",
            "Thing: The Game",
            &moved,
            &["public", "games", "applications"],
            None,
        ),
    );
    assert_eq!(gate.still_holds(copy), Err("command"));
}
