//! The Epic plugin as the daemon runs it: this crate's real program, started
//! the way the daemon starts it (`plugins::epic_plugin`: its manifest, a
//! Job Object on Windows), reading made-up Epic folders on disk through the
//! daemon's real host and the permission check.
//!
//! The known folders (`ProgramData`, `Program Files`, the local application
//! data) are moved into a temp folder by a thin host around `LocalHost`, so
//! the plugin finds the fake Epic exactly where it would find the real one,
//! old launcher or new, and the manifest's narrow grant (`ProgramData\Epic`
//! to read; of the new launcher's folder only its list, catalog, old
//! manifests and pictures; `stat` anywhere) is the one checked.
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
            KnownDir::LocalAppData => "Local",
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
    fn stat_single_file_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        self.inner.stat_single_file_within(root, rel)
    }
    fn read_single_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.inner.read_single_file_within(root, rel, max_bytes)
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
            v2_dir: None,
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

/// The new launcher (v2) under the moved local application data: one game,
/// its catalog entry and cover, the launcher, and beside the install list
/// what the plugin must never read (a login folder, a device file, a twin
/// of the list).
struct FakeEpicV2 {
    _dir: tempfile::TempDir,
    host: MovedHost,
    data: PathBuf,
    launcher: PathBuf,
}

const V2_NS: &str = "0123456789abcdef0123456789abcdef";
const V2_ITEM: &str = "fedcba9876543210fedcba9876543210";
const V2_COVER_MD5: &str = "00112233445566778899aabbccddeeff";

fn fake_epic_v2() -> FakeEpicV2 {
    let dir = tempfile::tempdir().unwrap();
    let host = MovedHost {
        inner: LocalHost::new(),
        root: dir.path().to_path_buf(),
    };
    let local = host.known(KnownDir::LocalAppData);
    let data = local.join("com.epicgames.eglv2");
    let game = dir.path().join("Games").join("Thing");
    std::fs::create_dir_all(&game).unwrap();
    let header = serde_json::json!({"version": 1, "entries": 1});
    let line = serde_json::json!({
        "installationId": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA1",
        "complete": true,
        "dir": game.to_str().unwrap(),
        "platform": if asobia_platform::host_os() == HostOs::Windows { "Windows" } else { "Linux" },
        "namespace": V2_NS,
        "itemId": V2_ITEM,
        "artifactId": "ThingApp",
        "version": "1.0",
        "launchExecutable": "Thing.exe",
    });
    write(
        &data.join("installations.jsonl"),
        format!("{header}\n{line}\n"),
    );
    let catalog = serde_json::json!({"schemaVersion": 1, "locale": "en-US", "items": {
        V2_ITEM: {"cachedAt": 1, "expiresAt": 2, "item": {
            "id": V2_ITEM, "namespace": V2_NS, "title": "Thing: The Game",
            "categories": [{"path": "games"}], "mainGameItem": null,
            "keyImages": [{"type": "DieselGameBoxTall",
                           "url": "https://cdn1.epicgames.com/thing/tall.jpg",
                           "md5": V2_COVER_MD5}]}}}});
    write(
        &data.join("cache/prod/catalog-cache.json"),
        catalog.to_string(),
    );
    write(
        &data.join("images").join(format!("{V2_COVER_MD5}.jpg")),
        b"\xFF\xD8\xFF not really a picture",
    );
    write(&data.join("auth/token.json"), b"secret");
    write(&data.join("device.json"), b"secret");
    write(&data.join("installations.jsonl.evil"), b"twin");
    let launcher = local
        .join("Epic Games")
        .join("Launcher")
        .join("EpicGamesLauncher.exe");
    write(&launcher, b"not the launcher");
    FakeEpicV2 {
        _dir: dir,
        host,
        data,
        launcher,
    }
}

#[test]
fn the_plugin_reads_the_new_launcher_through_its_exact_grant() {
    let epic = fake_epic_v2();
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    let inside = asobia_provider_epic::EpicProvider::default();
    let host = &epic.host;
    assert_eq!(plugin.health(host), inside.health(host));
    let report = plugin.scan(host, &ScanRequest::default()).unwrap();
    assert_eq!(
        Ok(report.clone()),
        inside.scan(host, &ScanRequest::default())
    );
    let ids: Vec<&str> = report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect();
    assert_eq!(ids, ["ThingApp"]);
    let game = &report.copies[0];
    assert_eq!(game.title.as_deref(), Some("Thing: The Game"));
    assert!(matches!(game.install, InstallState::Installed(_)));
    assert_eq!(game.local_assets.len(), 1, "the launcher's own cover");
    assert_eq!(game.remote_assets.len(), 1);
    assert_eq!(plugin.change_stamp(host), inside.change_stamp(host));
    if asobia_platform::host_os() == HostOs::Windows {
        let plan = plugin.launch_plan(host, game).unwrap();
        assert_eq!(Ok(plan.clone()), inside.launch_plan(host, game));
        assert!(format!("{plan:?}").contains("com.epicgames.launcher://apps/"));
    }
    assert!(
        !log_text(logs.path()).contains("refused"),
        "{}",
        log_text(logs.path())
    );
}

#[test]
fn the_plugin_cannot_reach_the_new_launchers_login_or_list_its_folder() {
    let epic = fake_epic_v2();
    let manifest = epic_manifest(&asobia_provider_epic::EpicProvider::default());
    let grants = asobia_plugin::Grants::resolve(&manifest.permissions, &epic.host);
    let guarded = asobia_plugin::GuardedHost::new(&epic.host, &grants);
    let list = epic.data.join("installations.jsonl");
    assert!(guarded.read_file(&text(&list), 10_000).is_ok());
    assert!(guarded.stat(&text(&list)).is_ok());
    assert_eq!(
        guarded.list_dir(&text(&list), 10),
        Err(HostError::NotAllowed)
    );
    for never in [
        epic.data.join("auth/token.json"),
        epic.data.join("device.json"),
        epic.data.join("installations.jsonl.evil"),
    ] {
        assert_eq!(
            guarded.read_file(&text(&never), 100),
            Err(HostError::NotAllowed),
            "{}",
            never.display()
        );
    }
    for folder in [
        epic.data.clone(),
        epic.data.join("auth"),
        epic.data.join("cache"),
    ] {
        assert_eq!(
            guarded.list_dir(&text(&folder), 100),
            Err(HostError::NotAllowed),
            "{}",
            folder.display()
        );
    }
    assert_eq!(
        guarded.read_file(&text(&epic.launcher), 100),
        Err(HostError::NotAllowed),
        "the launcher's program: stat only"
    );
}

#[test]
fn a_link_in_place_of_the_new_launchers_list_leads_nowhere() {
    // A junction needs no rights on Windows: the list's folder swapped for one
    // that points at a folder with a list of its own.
    if asobia_platform::host_os() != HostOs::Windows {
        return;
    }
    let epic = fake_epic_v2();
    let elsewhere = epic.data.parent().unwrap().join("elsewhere");
    write(&elsewhere.join("installations.jsonl"), b"{}\n");
    let aside = epic.data.parent().unwrap().join("aside");
    std::fs::rename(&epic.data, &aside).unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&epic.data)
        .arg(&elsewhere)
        .output()
        .unwrap();
    assert!(made.status.success());
    let manifest = epic_manifest(&asobia_provider_epic::EpicProvider::default());
    let grants = asobia_plugin::Grants::resolve(&manifest.permissions, &epic.host);
    let guarded = asobia_plugin::GuardedHost::new(&epic.host, &grants);
    assert_eq!(
        guarded.read_file(&text(&epic.data.join("installations.jsonl")), 100),
        Err(HostError::InvalidPath)
    );
    std::fs::remove_dir(&epic.data).unwrap();
}

#[test]
fn a_game_keeps_its_key_when_the_launcher_moves_to_the_new_data() {
    // The same game as the old launcher's fake (`ThingApp`): one library from
    // each launcher's data, the same key in both.
    let key_of = |host: &MovedHost, logs: &Path| {
        let (plugin, _log) = plugin(logs);
        let store = Store::open(&logs.join("asobia.db")).unwrap();
        sync_store(&store, plugin.as_ref(), host).unwrap();
        let library = Library::new(store, Arc::new(host.clone()));
        library.refresh().unwrap();
        let view = library.view();
        view.games
            .iter()
            .find(|g| g.title == "Thing: The Game")
            .map(|g| g.id.0.clone())
            .unwrap()
    };
    let old = fake_epic();
    let new = fake_epic_v2();
    let logs_old = tempfile::tempdir().unwrap();
    let logs_new = tempfile::tempdir().unwrap();
    let old_key = key_of(&old.host, logs_old.path());
    let new_key = key_of(&new.host, logs_new.path());
    assert!(old_key.starts_with("epic-thingapp-"), "{old_key}");
    assert_eq!(old_key, new_key);
}

#[test]
fn a_hard_link_in_place_of_the_new_launchers_list_leads_nowhere() {
    // One file under two plain names: the list's name could then read the
    // launcher's device file. The grant of the exact file refuses it.
    let epic = fake_epic_v2();
    let list = epic.data.join("installations.jsonl");
    std::fs::remove_file(&list).unwrap();
    std::fs::hard_link(epic.data.join("device.json"), &list).unwrap();
    let manifest = epic_manifest(&asobia_provider_epic::EpicProvider::default());
    let grants = asobia_plugin::Grants::resolve(&manifest.permissions, &epic.host);
    let guarded = asobia_plugin::GuardedHost::new(&epic.host, &grants);
    assert_eq!(
        guarded.read_file(&text(&list), 100),
        Err(HostError::InvalidPath)
    );
    assert_eq!(guarded.stat(&text(&list)), Err(HostError::InvalidPath));
    // The plugin's scan fails; it never reads what the second name holds.
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    assert!(plugin.scan(&epic.host, &ScanRequest::default()).is_err());
    // The list before the last rewrite is not granted at all.
    let prev = epic.data.join("installations.jsonl.prev");
    write(&prev, b"{}\n");
    assert_eq!(
        guarded.read_file(&text(&prev), 100),
        Err(HostError::NotAllowed)
    );
}

/// A made-up account folder of the new launcher (its name stands in for a
/// personal id) with the owned list: the installed game and one more that is
/// not installed, which runs here, with its catalog entry. Beside them what
/// the plugin must never read.
const V2_ACCOUNT: &str = "abcdef0123456789abcdef0123456789";
const V2_OWNED_ITEM: &str = "44444444444444444444444444444444";

fn with_owned_list(epic: &FakeEpicV2) -> PathBuf {
    let account = epic.data.join("cache/prod/account").join(V2_ACCOUNT);
    let owned = |app: &str, item: &str| {
        serde_json::json!({"appId": {"namespaceId": V2_NS, "itemId": item, "appName": app},
                           "recordType": "APPLICATION", "title": app, "owned": true,
                           "acquisitionDate": "2026-01-01T00:00:00.000Z", "tags": []})
    };
    let list = serde_json::json!({"schemaVersion": 3, "cachedAt": 1, "expiresAt": 2,
        "items": [owned("ThingApp", V2_ITEM), owned("OwnedGame", V2_OWNED_ITEM)]});
    write(&account.join("library-cache.json"), list.to_string());
    let platform = if asobia_platform::host_os() == HostOs::Windows {
        "Windows"
    } else {
        "Linux"
    };
    write(
        &account.join("platform-availability-cache.json"),
        serde_json::json!({"platform": platform, "statuses": {}}).to_string(),
    );
    write(&account.join("playtime-cache.json"), b"not read yet");
    write(&account.join("collections-cache.json"), b"never read");
    write(&account.join("auth").join("token.json"), b"secret");
    let catalog = serde_json::json!({"schemaVersion": 1, "items": {
        V2_ITEM: {"item": {"id": V2_ITEM, "namespace": V2_NS, "title": "Thing: The Game",
                           "categories": [{"path": "games"}], "mainGameItem": null,
                           "keyImages": [{"type": "DieselGameBoxTall",
                                          "url": "https://cdn1.epicgames.com/thing/tall.jpg",
                                          "md5": V2_COVER_MD5}]}},
        V2_OWNED_ITEM: {"item": {"id": V2_OWNED_ITEM, "namespace": V2_NS, "title": "Owned Game",
                                 "categories": [{"path": "games"}], "mainGameItem": null,
                                 "keyImages": [{"type": "DieselGameBoxTall",
                                                "url": "https://cdn1.epicgames.com/owned/tall.jpg"}]}}}});
    write(
        &epic.data.join("cache/prod/catalog-cache.json"),
        catalog.to_string(),
    );
    account
}

#[test]
fn the_plugin_reads_the_owned_list_through_the_account_grant() {
    let epic = fake_epic_v2();
    let account = with_owned_list(&epic);
    let logs = tempfile::tempdir().unwrap();
    let (plugin, _log) = plugin(logs.path());
    let inside = asobia_provider_epic::EpicProvider::default();
    let host = &epic.host;
    let request = ScanRequest {
        include_not_installed: true,
    };
    let report = plugin.scan(host, &request).unwrap();
    assert_eq!(Ok(report.clone()), inside.scan(host, &request));
    let ids: Vec<(&str, bool)> = report
        .copies
        .iter()
        .map(|c| {
            (
                c.external_id.0.as_str(),
                matches!(c.install, InstallState::Installed(_)),
            )
        })
        .collect();
    assert_eq!(ids, [("OwnedGame", false), ("ThingApp", true)]);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
    assert_eq!(plugin.change_stamp(host), inside.change_stamp(host));
    let log = log_text(logs.path());
    assert!(!log.contains("refused"), "{log}");
    assert!(!log.contains(V2_ACCOUNT), "{log}");
    assert!(!serde_json::to_string(&report).unwrap().contains(V2_ACCOUNT));

    // Through the grant: the folder is listed under another name, its other
    // files and its login are out of reach.
    let manifest = epic_manifest(&inside);
    let grants = asobia_plugin::Grants::resolve(&manifest.permissions, host);
    let guarded = asobia_plugin::GuardedHost::new(host, &grants);
    let listed = guarded
        .list_dir(&text(account.parent().unwrap()), 100)
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert_ne!(listed[0].name, V2_ACCOUNT);
    let opaque = account.parent().unwrap().join(&listed[0].name);
    assert!(
        guarded
            .read_file(&text(&opaque.join("library-cache.json")), 100_000)
            .is_ok()
    );
    for never in [
        opaque.join("collections-cache.json"),
        opaque.join("auth").join("token.json"),
        account.join("collections-cache.json"),
    ] {
        assert_eq!(
            guarded.read_file(&text(&never), 100),
            Err(HostError::NotAllowed),
            "{}",
            never.display()
        );
    }
    assert_eq!(
        guarded.list_dir(&text(&opaque), 100),
        Err(HostError::NotAllowed)
    );

    // In the daemon: the game that is not installed is a card that is not
    // installed, under its own key; the installed one is one card.
    let store = Store::open(&logs.path().join("asobia.db")).unwrap();
    let summary = sync_store(&store, plugin.as_ref(), host).unwrap();
    assert_eq!(summary.games, 2);
    let library = Library::new(store, Arc::new(host.clone()));
    library.refresh().unwrap();
    let view = library.view();
    let mut games: Vec<(&str, bool)> = view
        .games
        .iter()
        .map(|g| (g.title.as_str(), g.installed))
        .collect();
    games.sort();
    assert_eq!(games, [("Owned Game", false), ("Thing: The Game", true)]);
}
