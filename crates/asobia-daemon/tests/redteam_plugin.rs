//! Red team of the plugin host with the daemon's real pieces: the real
//! host (`LocalHost`) behind the permission guard, on a real disk, and real
//! plugin processes (`PluginProcess`: pipes, the Job Object).
//!
//! Tests marked `#[ignore = "red team: ..."]` show a problem that is still
//! open: they fail today and pass once it is fixed. The others record
//! attacks that held up. Nothing here starts Steam or a game; the
//! "plugins" are programs of the system doing harmless things in a temp
//! folder.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::path::Path;

use asobia_api::{
    DirEntry, FolderRoot, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, Permission,
    RegistryKey, RegistryValue,
};
use asobia_platform::LocalHost;
use asobia_plugin::{Grants, GuardedHost};

/// The real host of this computer, with "home" moved to a temp folder, so a
/// `read_folders` root can be staged on a real disk.
struct HomeIn {
    home: HostPath,
    real: LocalHost,
}

impl HostApi for HomeIn {
    fn os(&self) -> HostOs {
        self.real.os()
    }
    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        match which {
            KnownDir::Home => Ok(self.home.clone()),
            other => self.real.known_dir(other),
        }
    }
    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        self.real.stat(path)
    }
    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        self.real.list_dir(dir, max_entries)
    }
    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        self.real.read_file(path, max_bytes)
    }
    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        self.real.read_registry(key)
    }
    fn stat_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        self.real.stat_within(root, rel)
    }
    fn list_dir_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_entries: u32,
    ) -> Result<Vec<DirEntry>, HostError> {
        self.real.list_dir_within(root, rel, max_entries)
    }
    fn read_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.real.read_file_within(root, rel, max_bytes)
    }
    fn stat_single_file_within(&self, root: &HostPath, rel: &[&str]) -> Result<FsStat, HostError> {
        self.real.stat_single_file_within(root, rel)
    }
    fn read_single_file_within(
        &self,
        root: &HostPath,
        rel: &[&str],
        max_bytes: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.real.read_single_file_within(root, rel, max_bytes)
    }
}

fn text(path: &Path) -> String {
    path.to_str().unwrap().to_owned()
}

/// A temp "home" with the granted folder `kits` and, beside it, a folder
/// outside the grant holding `secret.txt`.
fn staged(outside_name: &str) -> (tempfile::TempDir, HomeIn, Grants) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("kits")).unwrap();
    std::fs::write(dir.path().join("kits").join("mine.txt"), b"mine").unwrap();
    std::fs::create_dir(dir.path().join(outside_name)).unwrap();
    std::fs::write(dir.path().join(outside_name).join("secret.txt"), b"outside").unwrap();
    let host = HomeIn {
        home: HostPath::new(text(dir.path())),
        real: LocalHost::new(),
    };
    let grants = Grants::resolve(
        &[Permission::ReadFolders {
            roots: vec![FolderRoot {
                known: KnownDir::Home,
                path: "kits".into(),
            }],
        }],
        &host,
    );
    (dir, host, grants)
}

/// NTFS compares names with its own upper-case table, where the Kelvin sign
/// (U+212A) is not the letter K. The guard compares Rust's Unicode lower
/// case, where it is `k`. So with the root `kits` granted, the folder
/// `\u{212A}its` beside it (another folder on the disk) looks inside.
/// The same for the Angstrom sign (U+212B, `å`) and the Ohm sign (U+2126,
/// `ω`). Needs such a folder to exist; the plugin cannot make one through
/// the host.
#[test]
fn rt7_a_kelvin_sign_twin_of_the_granted_root_is_read_as_inside() {
    if asobia_platform::host_os() != HostOs::Windows {
        return;
    }
    let (dir, host, grants) = staged("\u{212A}its");
    // The disk keeps them apart.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    let guarded = GuardedHost::new(&host, &grants);
    let inside = HostPath::new(text(&dir.path().join("kits").join("mine.txt")));
    assert_eq!(guarded.read_file(&inside, 100).unwrap(), b"mine");
    let twin = HostPath::new(text(&dir.path().join("\u{212A}its").join("secret.txt")));
    assert_eq!(
        guarded.read_file(&twin, 100),
        Err(HostError::NotAllowed),
        "a file outside the granted folder was read"
    );
}

/// What held: a junction inside the root that leads out, `..` parts, names
/// with trailing dots and spaces (`.. ` as the last part is the folder
/// itself to Windows, never its parent), verbatim and device prefixes,
/// drive-relative paths, short names, a stream of the root's parent.
#[test]
fn held_tricks_on_a_granted_root_stay_inside_it() {
    if asobia_platform::host_os() != HostOs::Windows {
        return;
    }
    let (dir, host, grants) = staged("outside");
    let guarded = GuardedHost::new(&host, &grants);
    let root = text(&dir.path().join("kits"));
    let home = text(dir.path());
    // A junction in the root that points out of it (no admin needed).
    let link = dir.path().join("kits").join("link");
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(&link)
        .arg(dir.path().join("outside"))
        .output()
        .unwrap();
    assert!(made.status.success());
    assert_eq!(
        guarded.read_file(&HostPath::new(format!(r"{root}\link\secret.txt")), 100),
        Err(HostError::InvalidPath)
    );
    for (path, expected) in [
        (
            format!(r"{root}\..\outside\secret.txt"),
            HostError::NotAllowed,
        ),
        (format!(r"{root}\.. \secret.txt"), HostError::NotFound),
        (
            format!(r"{root}\. .\..\outside\secret.txt"),
            HostError::NotAllowed,
        ),
        (
            format!(r"\\?\{root}\..\outside\secret.txt"),
            HostError::NotAllowed,
        ),
        (format!(r"\\.\{root}\mine.txt"), HostError::NotAllowed),
        (format!(r"{home}:secret"), HostError::NotAllowed),
        (format!(r"{home}\outside\secret.txt"), HostError::NotAllowed),
        (
            format!(r"{home}\OUTSID~1\secret.txt"),
            HostError::NotAllowed,
        ),
        (format!(r"{root}\CON"), HostError::InvalidPath),
        (format!(r"{root}\conin$"), HostError::InvalidPath),
        (r"C:secret.txt".to_owned(), HostError::NotAllowed),
    ] {
        assert_eq!(
            guarded.read_file(&HostPath::new(path.clone()), 100),
            Err(expected),
            "{path}"
        );
    }
    // `.. ` as the last part was the root itself to the Win32 path rules.
    // Beneath a root the walk is by handle, name by name, without those
    // rules: `.. ` is a name that is not there.
    let dots = HostPath::new(format!(r"{root}\.. "));
    assert_eq!(guarded.stat(&dots), Err(HostError::NotFound));
    assert_eq!(guarded.list_dir(&dots, 10), Err(HostError::NotFound));
}

// ----- real plugin processes --------------------------------------------------

/// Windows programs as plugins; the tests return at once elsewhere.
mod processes {
    use std::ffi::OsString;
    use std::io;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use asobia_api::{Capability, LibraryProvider, Permission, ProviderError};
    use asobia_platform::LocalHost;
    use asobia_platform::processes::{PLUGIN_MEMORY_LIMIT, PluginProcess};
    use asobia_plugin::protocol::{InitializeResult, PROTOCOL};
    use asobia_plugin::{
        Limits, PluginChild, PluginManifest, PluginSetup, ProcessProvider, Provides, Runtime,
        Spawn, Spawned, Timing,
    };
    use asobia_rpc::message::{Message, RequestId, Response};

    fn system32(program: &str) -> PathBuf {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        Path::new(&root).join("System32").join(program)
    }

    struct Program {
        program: PathBuf,
        args: Vec<OsString>,
    }

    struct Child(PluginProcess);

    impl PluginChild for Child {
        fn kill(&mut self) {
            self.0.kill();
        }
        fn wait(&mut self, within: Duration) -> bool {
            self.0.wait_timeout(within)
        }
    }

    impl Spawn for Program {
        fn spawn(&self) -> io::Result<Spawned> {
            let (process, pipes) =
                PluginProcess::spawn(&self.program, &self.args, PLUGIN_MEMORY_LIMIT)
                    .map_err(io::Error::other)?;
            Ok(Spawned {
                input: pipes.input,
                output: pipes.output,
                child: Box::new(Child(process)),
            })
        }
    }

    fn manifest() -> PluginManifest {
        PluginManifest {
            id: "fake".into(),
            name: "Fake".into(),
            version: "0.0.1".into(),
            license: "MIT OR Apache-2.0".into(),
            runtime: Runtime::Process {
                program: "fake".into(),
            },
            provides: vec![Provides::Library],
            capabilities: vec![Capability::ChangeStamp],
            permissions: vec![Permission::KnownDirs],
            media_hosts: Vec::new(),
        }
    }

    fn provider(program: Program, lines: &Arc<Mutex<Vec<String>>>) -> ProcessProvider {
        let sink = Arc::clone(lines);
        ProcessProvider::new(PluginSetup {
            manifest: manifest(),
            settings: serde_json::Map::new(),
            host_name: "test".into(),
            host_version: "0".into(),
            spawn: Box::new(program),
            log: Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_owned())),
            timing: Timing {
                quiet: Duration::from_millis(500),
                start: Duration::from_secs(5),
                short_call: Duration::from_secs(1),
                ..Timing::default()
            },
            limits: Limits::default(),
        })
    }

    /// RT-1 with a real process: `cmd` writes the handshake and 20 000
    /// `host.known_dir` calls from files, then loops without ever reading
    /// its input. The daemon's thread blocks writing the answers; the Job
    /// Object would end the plugin, but nobody gets to call `kill`.
    #[test]
    fn rt1_real_a_plugin_that_never_reads_its_input_hangs_the_daemon() {
        if asobia_platform::host_os() != asobia_api::HostOs::Windows {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let hello = Message::Response(Response {
            id: Some(RequestId::Number(1)),
            outcome: Ok(serde_json::to_value(InitializeResult {
                protocol: PROTOCOL,
                descriptor: manifest().descriptor(),
            })
            .unwrap()),
        });
        let hello_file = dir.path().join("hello.txt");
        std::fs::write(&hello_file, format!("{}\r\n", hello.to_line())).unwrap();
        let flood_file = dir.path().join("flood.txt");
        let mut flood = String::new();
        for n in 1..=20_000 {
            flood.push_str(&format!(
                r#"{{"jsonrpc":"2.0","id":{n},"method":"host.known_dir","params":{{"which":"home"}}}}"#
            ));
            flood.push_str("\r\n");
        }
        std::fs::write(&flood_file, flood).unwrap();
        let script = format!(
            "type {} & type {} & for /l %i in (0,0,1) do @rem",
            hello_file.display(),
            flood_file.display()
        );
        let lines = Arc::new(Mutex::new(Vec::new()));
        let provider = Arc::new(provider(
            Program {
                program: system32("cmd.exe"),
                args: vec!["/d".into(), "/c".into(), script.into()],
            },
            &lines,
        ));
        let (tx, rx) = mpsc::channel();
        let calling = Arc::clone(&provider);
        thread::spawn(move || {
            let _ = tx.send(calling.change_stamp(&LocalHost::new()));
        });
        let started = Instant::now();
        match rx.recv_timeout(Duration::from_secs(10)) {
            Ok(outcome) => {
                assert_eq!(outcome, Err(ProviderError::Protocol));
                assert!(started.elapsed() < Duration::from_secs(4));
            }
            Err(_) => {
                // Stuck in the call: leak it. The job ends `cmd` when this
                // test program exits (`KILL_ON_JOB_CLOSE`).
                std::mem::forget(provider);
                panic!(
                    "the call never ended (short_call 1 s); log: {:?}",
                    lines.lock().unwrap()
                );
            }
        }
    }

    /// "The plugin cannot start another program" holds for `CreateProcess`
    /// (the job allows one process), but not for asking Windows to start one:
    /// WMI's `Win32_Process.Create` runs it from the WMI service, outside
    /// the plugin's job, with the user's rights, and it outlives the plugin.
    /// (The same plugin can also read any file directly: there is no OS
    /// sandbox yet, `docs/spec/plugins.md` "Not done yet".) The program
    /// started here is a hidden `cmd` that writes one file in a temp folder.
    #[test]
    #[ignore = "stage 2 (OS sandbox, docs/spec/plugins.md): a plugin can still ask WMI for a program outside its job"]
    fn rt8_a_plugin_starts_a_program_outside_its_job_through_wmi() {
        if asobia_platform::host_os() != asobia_api::HostOs::Windows {
            return;
        }
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("escaped.txt");
        let script = format!(
            "$s = New-CimInstance -ClassName Win32_ProcessStartup -ClientOnly -Property @{{ShowWindow=[uint16]0}}; \
             Invoke-CimMethod -ClassName Win32_Process -MethodName Create -Arguments @{{CommandLine='cmd.exe /d /c echo escaped> {}'; ProcessStartupInformation=$s}} | Out-Null",
            marker.display()
        );
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
        let powershell = Path::new(&root)
            .join("System32")
            .join("WindowsPowerShell")
            .join("v1.0")
            .join("powershell.exe");
        let args: Vec<OsString> = vec![
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            script.into(),
        ];
        let (mut process, pipes) =
            PluginProcess::spawn(&powershell, &args, PLUGIN_MEMORY_LIMIT).unwrap();
        drop(pipes.input);
        let ended = process.wait_timeout(Duration::from_secs(60));
        process.kill();
        let until = Instant::now() + Duration::from_secs(20);
        while !marker.exists() && Instant::now() < until {
            thread::sleep(Duration::from_millis(100));
        }
        assert!(
            !marker.exists(),
            "a program the plugin asked WMI for ran outside its job (the plugin ended by itself: {ended})"
        );
    }
}

/// Codex, second pass: a link on the way **to** a granted folder. With the
/// root `kits/saves` granted and `kits` a junction to a folder outside, the
/// walk starts at the known folder itself, so the junction is met and
/// refused.
#[test]
fn a_link_on_the_way_to_the_granted_folder_is_never_followed() {
    if asobia_platform::host_os() != HostOs::Windows {
        return;
    }
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(dir.path().join("elsewhere").join("saves")).unwrap();
    std::fs::write(
        dir.path()
            .join("elsewhere")
            .join("saves")
            .join("secret.txt"),
        b"outside",
    )
    .unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(dir.path().join("kits"))
        .arg(dir.path().join("elsewhere"))
        .output()
        .unwrap();
    assert!(made.status.success());
    let host = HomeIn {
        home: HostPath::new(text(dir.path())),
        real: LocalHost::new(),
    };
    let grants = Grants::resolve(
        &[Permission::ReadFolders {
            roots: vec![FolderRoot {
                known: KnownDir::Home,
                path: "kits/saves".into(),
            }],
        }],
        &host,
    );
    let guarded = GuardedHost::new(&host, &grants);
    let through = HostPath::new(text(
        &dir.path().join("kits").join("saves").join("secret.txt"),
    ));
    assert_eq!(
        guarded.read_file(&through, 100),
        Err(HostError::InvalidPath)
    );
}

/// The account grant (`account_files`, plugin protocol 1.2) on a real disk: a
/// granted file that is a hard link to a secret elsewhere on the volume is
/// refused, a junction in place of an account folder is no account folder, and
/// the files beside the granted one stay out of reach.
#[test]
fn an_account_grant_holds_on_a_real_disk() {
    if asobia_platform::host_os() != HostOs::Windows {
        return;
    }
    const REAL: &str = "0123456789abcdef0123456789abcdef";
    const LINKED: &str = "fedcba9876543210fedcba9876543210";
    const JUNCTION: &str = "00000000000000000000000000000001";
    let dir = tempfile::tempdir().unwrap();
    let accounts = dir.path().join("launcher").join("account");
    std::fs::create_dir_all(accounts.join(REAL).join("auth")).unwrap();
    std::fs::write(accounts.join(REAL).join("library.json"), b"mine").unwrap();
    std::fs::write(
        accounts.join(REAL).join("auth").join("token.json"),
        b"secret",
    )
    .unwrap();
    std::fs::write(accounts.join(REAL).join("device.json"), b"secret").unwrap();
    std::fs::create_dir_all(dir.path().join("elsewhere")).unwrap();
    std::fs::write(dir.path().join("elsewhere").join("secret.txt"), b"outside").unwrap();
    std::fs::write(
        dir.path().join("elsewhere").join("library.json"),
        b"outside",
    )
    .unwrap();
    std::fs::create_dir_all(accounts.join(LINKED)).unwrap();
    std::fs::hard_link(
        dir.path().join("elsewhere").join("secret.txt"),
        accounts.join(LINKED).join("library.json"),
    )
    .unwrap();
    let made = std::process::Command::new("cmd")
        .args(["/d", "/c", "mklink", "/J"])
        .arg(accounts.join(JUNCTION))
        .arg(dir.path().join("elsewhere"))
        .output()
        .unwrap();
    assert!(made.status.success());
    let host = HomeIn {
        home: HostPath::new(text(dir.path())),
        real: LocalHost::new(),
    };
    let grants = Grants::resolve(
        &[Permission::AccountFiles {
            root: FolderRoot {
                known: KnownDir::Home,
                path: "launcher/account".into(),
            },
            files: vec!["library.json".into()],
        }],
        &host,
    );
    let guarded = GuardedHost::new(&host, &grants);
    let root = HostPath::new(text(&accounts));
    let listed = guarded.list_dir(&root, 100).unwrap();
    assert_eq!(
        listed.len(),
        2,
        "the junction is no account folder: {listed:?}"
    );
    let mut answers = Vec::new();
    for entry in &listed {
        assert!(entry.name != REAL && entry.name != LINKED);
        let file = HostPath::new(format!(r"{}\{}\library.json", root.as_str(), entry.name));
        answers.push(guarded.read_file(&file, 100));
        for beside in ["device.json", r"auth\token.json"] {
            let other = HostPath::new(format!(r"{}\{}\{beside}", root.as_str(), entry.name));
            assert_eq!(guarded.read_file(&other, 100), Err(HostError::NotAllowed));
        }
    }
    assert!(answers.contains(&Ok(b"mine".to_vec())), "{answers:?}");
    assert!(
        answers.contains(&Err(HostError::InvalidPath)),
        "a hard link is refused: {answers:?}"
    );
    let through_junction = HostPath::new(format!(r"{}\{JUNCTION}\library.json", root.as_str()));
    assert_eq!(
        guarded.read_file(&through_junction, 100),
        Err(HostError::NotFound)
    );
}
