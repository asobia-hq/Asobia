//! The providers that run in their own process (`docs/spec/plugins.md`):
//! the Steam provider, `asobia-plugin-steam`, and the Epic provider,
//! `asobia-plugin-epic`.
//!
//! The daemon decides here where each runs (`ASOBIA_STEAM_PROVIDER`,
//! `ASOBIA_EPIC_PROVIDER`, `config.rs`), what a plugin is allowed (its
//! manifest: the permissions its provider declares, nothing more) and how
//! its program starts (`asobia-platform`'s plugin process: pipes, no
//! window, a Job Object). Everything else in the daemon sees only
//! `Arc<dyn LibraryProvider>`.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use asobia_api::{CopyRecord, HostPath, LibraryProvider, ProviderId};
use asobia_launch_host::{ArgRule, OsPlanGate, ProgramMatch, SpawnRule, TrustedClient};
use asobia_platform::LocalHost;
use asobia_platform::processes::{PLUGIN_MEMORY_LIMIT, PluginProcess};
use asobia_plugin::{
    Limits, PluginChild, PluginManifest, PluginSetup, ProcessProvider, Provides, Runtime, Spawn,
    Spawned, Timing,
};
use asobia_provider_epic::{EPIC_PROVIDER_ID, EpicProvider};
// The Epic settings the gates and the trusted roots take (tests point them at made-up folders).
pub use asobia_provider_epic::EpicConfig;
use asobia_provider_manual::MANUAL_PROVIDER_ID;
use asobia_provider_steam::{STEAM_PROVIDER_ID, SteamConfig, SteamProvider};
use serde_json::{Map, Value};

use crate::config::{EpicRuns, SteamRuns};
use crate::launch::{Admission, Bound, PlanGates};
use crate::log::Log;
use crate::serve::SERVER_NAME;

/// The Steam plugin's program, without the system's ending. The plugin's
/// crate checks that it names itself the same.
pub const STEAM_PLUGIN_PROGRAM: &str = "asobia-plugin-steam";

/// The setting with the Steam folder the user chose (the plugin reads it in
/// `initialize`).
pub const STEAM_DIR_SETTING: &str = "steam_dir";

/// The Epic plugin's program, without the system's ending. The plugin's
/// crate checks that it names itself the same.
pub const EPIC_PLUGIN_PROGRAM: &str = "asobia-plugin-epic";

/// The Steam provider as the config says: in its own process, or inside the
/// daemon. One log line says which, and why when it is not the one asked for.
pub fn steam_provider(
    runs: &SteamRuns,
    steam_dir: Option<&Path>,
    log: &Arc<Log>,
) -> Arc<dyn LibraryProvider> {
    steam_parts(runs, steam_dir, log).provider
}

/// A store's provider, and its plugin when it runs as one: the daemon's
/// shutdown ends the plugin first ([`ProcessProvider::shutdown`]), so a
/// stuck plugin never holds the daemon up.
pub struct Parts {
    pub provider: Arc<dyn LibraryProvider>,
    pub plugin: Option<Arc<ProcessProvider>>,
    /// The hosts the daemon may download the provider's pictures from: its
    /// manifest's `media_hosts` (`store_media.rs`). Empty: no pictures by address.
    pub media_hosts: Vec<String>,
}

/// The Steam provider's parts.
pub type Steam = Parts;

/// [`steam_provider`] with the plugin's handle.
pub fn steam_parts(runs: &SteamRuns, steam_dir: Option<&Path>, log: &Arc<Log>) -> Steam {
    let inside = |provider: SteamProvider| Steam {
        provider: Arc::new(provider),
        plugin: None,
        media_hosts: Vec::new(),
    };
    let steam_dir = match steam_dir.map(|dir| dir.to_str()) {
        None => None,
        Some(Some(dir)) => Some(HostPath::new(dir)),
        Some(None) => {
            log.line("the Steam folder given is not usable text; Steam is searched instead");
            None
        }
    };
    let in_process = SteamProvider::new(SteamConfig {
        steam_dir: steam_dir.clone(),
    });
    let dir = match runs {
        SteamRuns::InProcess => {
            log.line("steam: the provider runs inside the daemon (ASOBIA_STEAM_PROVIDER)");
            return inside(in_process);
        }
        SteamRuns::Plugin { dir } => dir.clone().or_else(own_folder),
    };
    let Some(program) = dir.map(|dir| dir.join(program_file(STEAM_PLUGIN_PROGRAM))) else {
        log.line("steam: the daemon's own folder is unknown; the provider runs inside the daemon");
        return inside(in_process);
    };
    if !program.is_file() {
        log.line("steam: the plugin program is not there; the provider runs inside the daemon");
        return inside(in_process);
    }
    log.line("steam: the provider runs in its own process");
    let mut settings = Map::new();
    if let Some(dir) = steam_dir {
        settings.insert(STEAM_DIR_SETTING.into(), Value::String(dir.into_string()));
    }
    plugin_parts(steam_manifest(&in_process), settings, program, log)
}

/// The Epic provider as the config says, or `None` when Epic is off or
/// neither launcher's data is on this computer: the new launcher's install
/// list (`%LOCALAPPDATA%\com.epicgames.eglv2`) or the old one's manifest
/// folder (`ProgramData\Epic`). Looked for once, by the daemon itself,
/// through `host`: an Epic installed later shows at the next start. One log
/// line says which, and why.
pub fn epic_parts(runs: &EpicRuns, host: &LocalHost, log: &Arc<Log>) -> Option<Parts> {
    let in_process = EpicProvider::new(EpicConfig::default());
    let inside = |provider: EpicProvider| {
        let media_hosts = epic_manifest(&provider).media_hosts();
        Parts {
            provider: Arc::new(provider),
            plugin: None,
            media_hosts,
        }
    };
    let dir = match runs {
        EpicRuns::Off => {
            log.line("epic: off (ASOBIA_EPIC_PROVIDER)");
            return None;
        }
        _ if !in_process.is_present(host) => {
            log.line("epic: no Epic launcher data (old or new) on this computer; no Epic games");
            return None;
        }
        EpicRuns::InProcess => {
            log.line("epic: the provider runs inside the daemon (ASOBIA_EPIC_PROVIDER)");
            return Some(inside(in_process));
        }
        EpicRuns::Plugin { dir } => dir.clone().or_else(own_folder),
    };
    let program = dir
        .map(|dir| dir.join(program_file(EPIC_PLUGIN_PROGRAM)))
        .filter(|program| program.is_file());
    let Some(program) = program else {
        log.line("epic: the plugin program is not there; the provider runs inside the daemon");
        return Some(inside(in_process));
    };
    log.line("epic: the provider runs in its own process");
    Some(epic_plugin(program, log))
}

/// The hosts the Epic manifest lets its pictures come from. Also when Epic is not served
/// this run (uninstalled, or off): its copies stay in the library, and their covers and
/// heroes still come from the cache or from these hosts, as when it runs.
pub fn epic_media_hosts() -> Vec<String> {
    epic_manifest(&EpicProvider::new(EpicConfig::default())).media_hosts()
}

/// The Epic plugin, `program`, under the Epic manifest. It gets no settings:
/// it finds Epic's folders through the host's known folders, the only
/// places its manifest lets it look.
pub fn epic_plugin(program: PathBuf, log: &Arc<Log>) -> Parts {
    let manifest = epic_manifest(&EpicProvider::new(EpicConfig::default()));
    plugin_parts(manifest, Map::new(), program, log)
}

/// A provider in its own process: `program`, under `manifest`.
fn plugin_parts(
    manifest: PluginManifest,
    settings: Map<String, Value>,
    program: PathBuf,
    log: &Arc<Log>,
) -> Parts {
    // The manifest's word, read once: a plugin cannot add to it.
    let media_hosts = manifest.media_hosts();
    let line_log = Arc::clone(log);
    let plugin = Arc::new(ProcessProvider::new(PluginSetup {
        manifest,
        settings,
        host_name: SERVER_NAME.into(),
        host_version: env!("CARGO_PKG_VERSION").into(),
        spawn: Box::new(ProgramSpawn {
            program,
            args: Vec::new(),
        }),
        log: Arc::new(move |line: &str| line_log.line(line)),
        timing: Timing::default(),
        limits: Limits::default(),
    }));
    Parts {
        provider: Arc::clone(&plugin) as Arc<dyn LibraryProvider>,
        plugin: Some(plugin),
        media_hosts,
    }
}

/// What the plans of the daemon's providers may run (`asobia_launch_host::plans`):
///
/// - games added by hand (built in, the user picked the program): their own
///   program, wherever it is;
/// - Steam (a plugin, or the same provider inside the daemon): only the
///   Steam client the daemon finds itself, through its own host and the
///   provider inside it, with exactly `-silent steam://rungameid/<the copy's
///   id>`, as the daemon builds it; never a `Spawn`;
/// - Epic (a plugin, or the same provider inside the daemon): only the
///   Epic launcher the daemon finds itself, with exactly the launch URL the
///   daemon builds for this copy from the game's manifest, read again by
///   the provider inside the daemon through the daemon's own host
///   (`EpicProvider::launch_command`: the three ids checked as plain ids,
///   the game complete and its folder there); never a `Spawn`;
/// - any other provider: nothing yet (a plugin's `Spawn` is stage 2).
///
/// The clients are looked up at each launch (Steam may have moved, Epic
/// may have updated or moved the game).
/// `epic`: `None` when Epic is not served this run: its copies are admitted nothing, and
/// its files are never read.
pub fn plan_gates(
    steam_dir: Option<&Path>,
    epic: Option<EpicConfig>,
    host: LocalHost,
) -> PlanGates {
    let steam = SteamProvider::new(SteamConfig {
        steam_dir: steam_dir.and_then(Path::to_str).map(HostPath::new),
    });
    let epic = epic.map(|config| Arc::new(EpicProvider::new(config)));
    Arc::new(
        move |provider: &ProviderId, copy: &CopyRecord| match provider.0.as_str() {
            MANUAL_PROVIDER_ID => Admission::plain(OsPlanGate {
                spawn: SpawnRule::Anywhere,
                clients: Vec::new(),
            }),
            STEAM_PROVIDER_ID => Admission::plain(OsPlanGate {
                spawn: SpawnRule::Never,
                clients: steam
                    .client(&host)
                    .map(|client| TrustedClient {
                        program: PathBuf::from(client.into_string()),
                        args: vec![
                            ArgRule::Exact("-silent".into()),
                            ArgRule::ThenGameId("steam://rungameid/".into()),
                        ],
                        matched_by: ProgramMatch::SameFile,
                    })
                    .into_iter()
                    .collect(),
            }),
            EPIC_PROVIDER_ID => match &epic {
                Some(epic) => epic_admission(epic, host, &copy.external_id.0),
                None => Admission::plain(OsPlanGate::default()),
            },
            _ => Admission::plain(OsPlanGate::default()),
        },
    )
}

/// Epic's admission: one reading of the game's manifest gives the command the gate
/// lets through, the folder the game is followed by and its `<base>`; right before the
/// start the manifest is read again the same way, and a launch whose reading changed
/// (an update, a move) is refused (`launch.plan_changed`).
///
/// Not chased further: the launcher's program is compared by the file system when
/// admitted and run by path a moment later. A program swapped in between needs write
/// access to the launcher's folder, and whoever has that owns the user already.
fn epic_admission(epic: &Arc<EpicProvider>, host: LocalHost, app: &str) -> Admission {
    let Ok(command) = epic.launch_command(&host, app) else {
        // No command: the gate admits nothing, and the launch fails at its check.
        return Admission::plain(OsPlanGate::default());
    };
    // The command and the folder as text, and the folder's identity in the file system
    // (one handle opened): a folder replaced by another of the same name is a change.
    let read = |c: &asobia_provider_epic::LaunchCommand| {
        vec![
            c.launcher.as_str().to_owned(),
            c.url.clone(),
            c.install_folder.as_str().to_owned(),
            asobia_platform::same_place::identity(Path::new(c.install_folder.as_str()))
                .unwrap_or_default(),
        ]
    };
    let again = {
        let epic = Arc::clone(epic);
        let app = app.to_owned();
        Box::new(move || epic.launch_command(&host, &app).ok().map(|c| read(&c)))
    };
    Admission {
        gate: OsPlanGate {
            spawn: SpawnRule::Never,
            clients: vec![TrustedClient {
                program: PathBuf::from(command.launcher.as_str()),
                args: vec![ArgRule::Exact(command.url.clone())],
                // The plugin finds the launcher by the same steps through the same
                // known folders: the same path, compared without opening anything.
                matched_by: ProgramMatch::SamePath,
            }],
        },
        bound: Some(Bound {
            dirs: vec![command.install_folder.clone()],
            roots: asobia_api::SaveRoots {
                root: None,
                base: Some(command.install_folder.clone()),
                store_game_id: None,
            },
            read: read(&command),
            again,
        }),
    }
}

/// The Steam plugin's manifest: exactly what the built-in provider declares
/// (its descriptor), so the plugin gets no more than Steam had inside the
/// daemon. A manifest file and the user's consent come with milestone M5.
pub fn steam_manifest(steam: &SteamProvider) -> PluginManifest {
    let descriptor = steam.descriptor();
    PluginManifest {
        id: descriptor.id.0,
        name: "Steam".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        license: "MIT OR Apache-2.0".into(),
        runtime: Runtime::Process {
            program: STEAM_PLUGIN_PROGRAM.into(),
        },
        provides: vec![Provides::Library],
        capabilities: descriptor.capabilities,
        permissions: descriptor.permissions,
        media_hosts: Vec::new(),
    }
}

/// The Epic plugin's manifest: exactly what the provider declares (Epic's
/// data folder to read, `stat` anywhere, the known folders; no registry,
/// no network), as for Steam, and the one host its catalog pictures may be
/// downloaded from by the daemon (`asobia_provider_epic::MEDIA_HOSTS`).
pub fn epic_manifest(epic: &EpicProvider) -> PluginManifest {
    let descriptor = epic.descriptor();
    PluginManifest {
        id: descriptor.id.0,
        name: "Epic Games".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        license: "MIT OR Apache-2.0".into(),
        runtime: Runtime::Process {
            program: EPIC_PLUGIN_PROGRAM.into(),
        },
        provides: vec![Provides::Library],
        capabilities: descriptor.capabilities,
        permissions: descriptor.permissions,
        media_hosts: asobia_provider_epic::MEDIA_HOSTS
            .iter()
            .map(|h| (*h).to_owned())
            .collect(),
    }
}

/// `name` with the system's ending for programs (`.exe` on Windows).
fn program_file(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

fn own_folder() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

/// Starts a plugin's program with `asobia-platform`.
struct ProgramSpawn {
    program: PathBuf,
    args: Vec<OsString>,
}

impl Spawn for ProgramSpawn {
    fn spawn(&self) -> io::Result<Spawned> {
        let (process, pipes) = PluginProcess::spawn(&self.program, &self.args, PLUGIN_MEMORY_LIMIT)
            .map_err(io::Error::other)?;
        Ok(Spawned {
            input: pipes.input,
            output: pipes.output,
            child: Box::new(ProgramChild(process)),
        })
    }
}

struct ProgramChild(PluginProcess);

impl PluginChild for ProgramChild {
    fn kill(&mut self) {
        self.0.kill();
    }

    fn wait(&mut self, within: Duration) -> bool {
        self.0.wait_timeout(within)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn epics_picture_hosts_are_its_manifests_also_without_epic() {
        // The hosts a daemon that does not serve Epic this run still knows for its copies'
        // pictures are exactly the plugin's, nothing wider.
        let hosts = epic_media_hosts();
        assert_eq!(hosts, vec!["cdn1.epicgames.com".to_owned()]);
        let plugin = epic_manifest(&EpicProvider::new(EpicConfig::default()));
        assert_eq!(hosts, plugin.media_hosts());
    }

    #[test]
    fn the_manifest_grants_what_the_built_in_provider_declares() {
        let steam = SteamProvider::new(SteamConfig::default());
        let manifest = steam_manifest(&steam);
        assert_eq!(manifest.descriptor(), steam.descriptor());
        assert_eq!(manifest.check(&steam.descriptor()), Ok(()));
    }

    #[test]
    fn steams_own_plan_passes_the_gate_and_a_changed_one_does_not() {
        use asobia_api::{InstallState, Installation, LaunchStep, ScanRequest};
        use asobia_core::launch::PlanGate;
        let dir = tempfile::tempdir().unwrap();
        let steam = dir.path().join("Steam");
        let game = steam.join("steamapps").join("common").join("Ten");
        std::fs::create_dir_all(&game).unwrap();
        std::fs::write(steam.join("steam.exe"), b"not Steam").unwrap();
        std::fs::write(steam.join("steam.sh"), b"not Steam").unwrap();
        std::fs::write(dir.path().join("cmd.exe"), b"not cmd").unwrap();
        let host = LocalHost::new();
        let gates = plan_gates(Some(&steam), None, host);
        let provider = SteamProvider::new(SteamConfig {
            steam_dir: Some(HostPath::new(steam.to_str().unwrap())),
        });
        let _ = provider.scan(&host, &ScanRequest::default());
        let mut copy = asobia_api::CopyRecord {
            external_id: asobia_api::ExternalId("10".into()),
            account: None,
            title: None,
            kind: asobia_api::AppKind::Game,
            install: InstallState::Installed(Installation {
                library: HostPath::new(steam.to_str().unwrap()),
                dir: HostPath::new(game.to_str().unwrap()),
                size_bytes: None,
                build: None,
            }),
            save_roots: asobia_api::SaveRoots::default(),
            local_assets: Vec::new(),
            remote_assets: Vec::new(),
            store_page: None,
            store_art: None,
            cloud: asobia_api::CloudInfo::default(),
            flags: asobia_api::CopyFlags::default(),
        };
        let gate = gates(&ProviderId(STEAM_PROVIDER_ID.into()), &copy);
        let plan = provider.launch_plan(&host, &copy).unwrap();
        let Some(LaunchStep::ClientCommand { client, args }) = plan.single_step().cloned() else {
            panic!("not a client command");
        };
        let step = LaunchStep::ClientCommand {
            client: client.clone(),
            args: args.clone(),
        };
        assert_eq!(gate.admit(&step, &copy), Ok(step.clone()));
        let cmd = HostPath::new(dir.path().join("cmd.exe").to_str().unwrap());
        let other = LaunchStep::ClientCommand {
            client: cmd.clone(),
            args: args.clone(),
        };
        assert_eq!(gate.admit(&other, &copy), Err("client"));
        copy.external_id = asobia_api::ExternalId("20".into());
        assert_eq!(gate.admit(&step, &copy), Err("client"), "another game's id");
        // A Steam plan never spawns anything, even inside the game's folder.
        let spawn = LaunchStep::Spawn {
            exe: HostPath::new(game.join("game.exe").to_str().unwrap()),
            args: Vec::new(),
            cwd: None,
        };
        assert_eq!(gate.admit(&spawn, &copy), Err("exe"));
        // Games added by hand run the user's own program.
        let manual = gates(&ProviderId(MANUAL_PROVIDER_ID.into()), &copy);
        assert_eq!(manual.admit(&spawn, &copy), Ok(spawn.clone()));
    }

    #[test]
    fn a_missing_program_leaves_steam_inside_the_daemon() {
        let dir = tempfile::tempdir().unwrap();
        let log = Arc::new(Log::open(dir.path(), false));
        let runs = SteamRuns::Plugin {
            dir: Some(dir.path().to_path_buf()),
        };
        let steam = steam_provider(&runs, None, &log);
        assert_eq!(steam.descriptor().id.0, "steam");
        let text =
            std::fs::read_to_string(dir.path().join("logs").join("daemon.log")).unwrap_or_default();
        assert!(text.contains("the plugin program is not there"), "{text}");
    }

    // ----- real processes that misbehave ---------------------------------
    //
    // The thread fakes of `asobia-plugin`'s tests cover every way a plugin
    // can break the protocol. These use real programs of the system as
    // "plugins", so the platform's process code (pipes, the Job Object,
    // kill) is in the loop too. None of them is Steam or a game.

    use std::sync::Mutex;
    use std::time::Instant;

    use asobia_api::{HostOs, ProviderError};

    /// A program of the system and its arguments, per system.
    fn system_program(windows: (&str, &[&str]), unix: (&str, &[&str])) -> (PathBuf, Vec<OsString>) {
        let (program, args) = if asobia_platform::host_os() == HostOs::Windows {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
            (Path::new(&root).join("System32").join(windows.0), windows.1)
        } else {
            (PathBuf::from(unix.0), unix.1)
        };
        (program, args.iter().map(OsString::from).collect())
    }

    /// Records the pid of every process it starts.
    struct Recording {
        inner: ProgramSpawn,
        pids: Arc<Mutex<Vec<u32>>>,
    }

    impl Spawn for Recording {
        fn spawn(&self) -> io::Result<Spawned> {
            let (process, pipes) =
                PluginProcess::spawn(&self.inner.program, &self.inner.args, PLUGIN_MEMORY_LIMIT)
                    .map_err(io::Error::other)?;
            self.pids.lock().unwrap().push(process.id());
            Ok(Spawned {
                input: pipes.input,
                output: pipes.output,
                child: Box::new(ProgramChild(process)),
            })
        }
    }

    /// What a test looks at: the pids started, and the log's lines.
    type Seen = (Arc<Mutex<Vec<u32>>>, Arc<Mutex<Vec<String>>>);

    fn real(program: (PathBuf, Vec<OsString>)) -> (ProcessProvider, Seen) {
        let pids = Arc::new(Mutex::new(Vec::new()));
        let lines = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&lines);
        let timing = Timing {
            quiet: Duration::from_millis(500),
            start: Duration::from_secs(5),
            ..Timing::default()
        };
        let provider = ProcessProvider::new(PluginSetup {
            manifest: steam_manifest(&SteamProvider::new(SteamConfig::default())),
            settings: Map::new(),
            host_name: "test".into(),
            host_version: "0".into(),
            spawn: Box::new(Recording {
                inner: ProgramSpawn {
                    program: program.0,
                    args: program.1,
                },
                pids: Arc::clone(&pids),
            }),
            log: Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_owned())),
            timing,
            limits: Limits::default(),
        });
        (provider, (pids, lines))
    }

    fn assert_gone(pids: &Mutex<Vec<u32>>) {
        let pids = pids.lock().unwrap().clone();
        assert!(!pids.is_empty(), "nothing was started");
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let running = asobia_platform::processes::snapshot().unwrap();
            let alive: Vec<u32> = pids
                .iter()
                .copied()
                .filter(|pid| running.iter().any(|p| p.pid == *pid))
                .collect();
            if alive.is_empty() {
                return;
            }
            assert!(Instant::now() < until, "still running: {alive:?}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    fn logged(lines: &Mutex<Vec<String>>, text: &str) -> bool {
        lines.lock().unwrap().iter().any(|l| l.contains(text))
    }

    #[test]
    fn a_real_plugin_that_says_nothing_is_killed() {
        // Reads its input and never writes a line (it waits for one that
        // matches nothing).
        let (provider, (pids, lines)) = real(system_program(
            ("findstr.exe", &["/r", "^ZZZZ-never$"]),
            ("/usr/bin/tail", &["-f", "/dev/null"]),
        ));
        let host = asobia_platform::LocalHost::new();
        let started = Instant::now();
        assert_eq!(provider.change_stamp(&host), Err(ProviderError::Protocol));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(
            logged(&lines, "silent in the middle of a call"),
            "{lines:?}"
        );
        assert_gone(&pids);
    }

    #[test]
    fn a_real_plugin_that_writes_garbage_is_killed() {
        let (provider, (pids, lines)) = real(system_program(
            (
                "cmd.exe",
                &[
                    "/d",
                    "/c",
                    "echo not a protocol message& findstr /r ^ZZZZ-never$",
                ],
            ),
            (
                "/bin/sh",
                &["-c", "echo not a protocol message; tail -f /dev/null"],
            ),
        ));
        let host = asobia_platform::LocalHost::new();
        assert_eq!(provider.change_stamp(&host), Err(ProviderError::Protocol));
        assert!(
            logged(&lines, "a line that is not a protocol message"),
            "{lines:?}"
        );
        assert_gone(&pids);
    }

    #[test]
    fn a_real_plugin_that_dies_at_once_fails_the_call_quickly() {
        let (provider, (pids, lines)) = real(system_program(
            ("cmd.exe", &["/d", "/c", "exit 3"]),
            ("/bin/sh", &["-c", "exit 3"]),
        ));
        let host = asobia_platform::LocalHost::new();
        let started = Instant::now();
        assert_eq!(provider.change_stamp(&host), Err(ProviderError::Protocol));
        assert!(started.elapsed() < Duration::from_secs(4));
        assert!(
            logged(&lines, "it ended in the middle of a call")
                || logged(&lines, "its input broke (it ended)"),
            "{lines:?}"
        );
        assert_gone(&pids);
    }
}
