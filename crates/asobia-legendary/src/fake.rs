//! A fake legendary for tests: it takes the arguments Asobia's command table makes,
//! prints what legendary 0.21.1 prints for them (as far as its source tells; the real
//! program was never run for this) and writes what it writes into its configuration
//! folder. It never goes online. The program `fake-legendary` runs it; the daemon's tests
//! run it inside the test ([`FakeSpawner`]).
//!
//! **How a test steers it:** a file `fake-scenario` in the configuration folder
//! (`LEGENDARY_CONFIG_PATH`), one `<command>=<what>` per line:
//!
//! | Line | Effect |
//! |---|---|
//! | `auth=fail` / `auth=hang` / `auth=offline` | `auth --code` fails / never ends / finds no network |
//! | `name=<text>` | the display name the sign-in gives (default `Fake Player`) |
//! | `games=<n>` | how many games `list` names (default 3) |
//! | `owns=<app>,<app>` | app names `list` names besides those (the same account renamed still owns its games) |
//! | `install=no_space` / `not_owned` / `offline` / `signed_out` / `expired` / `hang` / `crash` / `silent` | how an install, update or repair goes (`expired`: the sign-in is refused, and legendary deletes it, as 0.21.1 does) |
//! | `files=<n>` | how many files a repair checks first, each a progress line on the standard output (default 3) |
//! | `resume=yes` | the download goes on from an earlier run (`Skipping ... resume data`) |
//! | `fail_late=signed_out` / `not_owned` / `not_installed` / `crash` | an install, update or repair prints that failure after its work began (the sizes and one progress line), and ends with 1 |
//! | `uninstall=files_left` | an uninstall cannot delete the game's files, forgets the game and ends well, as 0.21.1 does |
//! | `tokens=yes` | also prints lines that hold tokens (the scrubber's test) |
//! | `tick=<ms>` | the pause between two progress lines (default 10) |
//!
//! `auth --code <code>` takes only the fake window's code (`asobia_signin::fake::FAKE_CODE`);
//! any other is refused as Epic refuses a stale code. It prints the code it got on its
//! error output (the real program does not, but a test sees the scrubber hide it).
//!
//! It also checks its environment as Asobia must set it: no `XDG_CONFIG_HOME`,
//! `PYTHONIOENCODING=utf-8`, a configuration folder; anything else ends it with code 90.
//! That is a check of Asobia's own environment only: whether the real program (a frozen
//! PyInstaller build) reads `PYTHONIOENCODING` at all is not verified, and nothing of
//! Asobia depends on it (any bytes on either output are a sign of life, lines are read
//! leniently).
//!
//! An install keeps the game's folder in `installed.json` as legendary does
//! (`install_path`: the folder for games, then the app name).

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use crate::runner::{Call, Child, Spawned, Spawner};

/// The exit code when Asobia set the environment wrong.
pub const BAD_ENVIRONMENT: i32 = 90;

/// A scenario for folders without their own file (`;` between lines): what the
/// in-process fake gives every run ([`FakeSpawner::steer_all`]).
pub const SCENARIO_VAR: &str = "ASOBIA_FAKE_LEGENDARY_SCENARIO";

/// The display name the sign-in gives by default.
pub const DEFAULT_NAME: &str = "Fake Player";

/// What the fake reaches outside: its environment, its outputs, and a sleep that says
/// whether it should go on (false: it was killed).
pub struct World<'a> {
    pub env: &'a dyn Fn(&str) -> Option<String>,
    pub out: &'a mut dyn Write,
    pub err: &'a mut dyn Write,
    pub sleep: &'a dyn Fn(Duration) -> bool,
}

/// Runs the fake with `args` (after the program); returns its exit code.
pub fn main_with(args: &[String], world: &mut World<'_>) -> i32 {
    if (world.env)("XDG_CONFIG_HOME").is_some()
        || (world.env)("PYTHONIOENCODING").as_deref() != Some("utf-8")
    {
        let _ = writeln!(
            world.err,
            "[fake] ERROR: the environment is not as Asobia sets it"
        );
        return BAD_ENVIRONMENT;
    }
    let Some(folder) = (world.env)("LEGENDARY_CONFIG_PATH").map(PathBuf::from) else {
        let _ = writeln!(world.err, "[fake] ERROR: no configuration folder");
        return BAD_ENVIRONMENT;
    };
    let scenario = scenario(&folder, (world.env)(SCENARIO_VAR));
    let say = |world: &mut World<'_>, line: &str| {
        let _ = writeln!(world.err, "{line}");
    };
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    match words.as_slice() {
        ["-V"] => {
            let _ = writeln!(world.out, "legendary version \"0.21.1\", codename \"fake\"");
            0
        }
        ["auth", "--code", code] => sign_in(&folder, code, &scenario, world),
        ["auth", "--delete"] => {
            let _ = std::fs::remove_file(folder.join("user.json"));
            say(world, "[cli] INFO: User data deleted.");
            0
        }
        ["status", "--offline", "--json"] => {
            let account = signed_in_name(&folder).unwrap_or_else(|| "<not logged in>".into());
            let installed = installed(&folder).len();
            let json = serde_json::json!({
                "account": account,
                "games_available": 0,
                "games_installed": installed,
                "egl_sync_enabled": false,
                "config_directory": folder.display().to_string(),
            });
            let _ = writeln!(world.out, "{json}");
            0
        }
        ["list", "--json"] => {
            if signed_in_name(&folder).is_none() {
                say(world, "[cli] ERROR: Login failed, cannot continue!");
                return 1;
            }
            let n: usize = scenario
                .get("games")
                .and_then(|n| n.parse().ok())
                .unwrap_or(3);
            let mut games: Vec<_> = (0..n)
                .map(|i| serde_json::json!({"app_name": format!("FakeGame{i}"), "app_title": format!("Fake game {i}")}))
                .collect();
            for app in scenario
                .get("owns")
                .map(|o| {
                    o.split(',')
                        .map(str::trim)
                        .filter(|a| !a.is_empty())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
            {
                games.push(serde_json::json!({"app_name": app, "app_title": app}));
            }
            let _ = writeln!(world.out, "{}", serde_json::Value::Array(games));
            0
        }
        ["-y", "install", app, rest @ ..] => install(&folder, app, rest, &scenario, world),
        ["-y", "uninstall", app, "--skip-uninstaller"] => {
            let mut games = installed(&folder);
            if games.remove(*app).is_none() {
                // legendary 0.21.1's words, and its exit code.
                say(
                    world,
                    &format!("[cli] ERROR: Game {app} not installed, cannot uninstall!"),
                );
                return 0;
            }
            say(
                world,
                &format!("[cli] INFO: Removing \"{app}\" from \"somewhere\"..."),
            );
            if scenario.get("uninstall").map(String::as_str) == Some("files_left") {
                say(
                    world,
                    "[Core] ERROR: Deleting failed with PermissionError(13, 'Access is denied'), please remove somewhere manually.",
                );
            }
            write_installed(&folder, &games);
            say(world, "[cli] INFO: Game has been uninstalled.");
            0
        }
        ["launch", app, "--json", ..] => {
            let json = serde_json::json!({
                "game_executable": format!("{app}.exe"),
                "game_directory": format!("games/{app}"),
                "working_directory": format!("games/{app}"),
                "game_parameters": [],
                "egl_parameters": ["-AUTH_LOGIN=unused", "-AUTH_PASSWORD=fake-exchange-code", "-AUTH_TYPE=exchangecode"],
                "user_parameters": [],
                "environment": {},
                "pre_launch_command": "",
            });
            let _ = writeln!(world.out, "{json}");
            0
        }
        _ => {
            say(world, "[cli] ERROR: the fake does not know these arguments");
            2
        }
    }
}

fn scenario(folder: &Path, fallback: Option<String>) -> BTreeMap<String, String> {
    let text = std::fs::read_to_string(folder.join("fake-scenario"))
        .ok()
        .or_else(|| {
            fallback.map(|f| {
                f.replace(
                    ';', "
",
                )
            })
        })
        .unwrap_or_default();
    text.lines()
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim().to_owned(), v.trim().to_owned()))
        .collect()
}

fn signed_in_name(folder: &Path) -> Option<String> {
    let text = std::fs::read_to_string(folder.join("user.json")).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("displayName")?.as_str().map(str::to_owned)
}

fn installed(folder: &Path) -> BTreeMap<String, serde_json::Value> {
    std::fs::read_to_string(folder.join("installed.json"))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

fn write_installed(folder: &Path, games: &BTreeMap<String, serde_json::Value>) {
    let _ = std::fs::write(
        folder.join("installed.json"),
        serde_json::to_vec(games).unwrap_or_default(),
    );
}

fn sign_in(
    folder: &Path,
    code: &str,
    scenario: &BTreeMap<String, String>,
    world: &mut World<'_>,
) -> i32 {
    let say = |world: &mut World<'_>, line: &str| {
        let _ = writeln!(world.err, "{line}");
    };
    say(
        world,
        "[cli] INFO: Testing existing login data if present...",
    );
    match scenario.get("auth").map(String::as_str) {
        Some("fail") => {
            say(
                world,
                "[cli] ERROR: Login attempt failed, please see log for details.",
            );
            return 1;
        }
        Some("offline") => {
            say(
                world,
                "requests.exceptions.ConnectionError: HTTPSConnectionPool: Max retries exceeded",
            );
            return 1;
        }
        Some("hang") => {
            while (world.sleep)(Duration::from_millis(50)) {}
            return 137;
        }
        _ => {}
    }
    say(
        world,
        &format!("[Core] INFO: Logging in with authorization code {code}"),
    );
    if code != asobia_signin::fake::FAKE_CODE {
        // legendary 0.21.1's words for a code Epic refused (`auth_code`, then `auth`), and
        // its exit code: 0 all the same.
        say(
            world,
            "[Core] ERROR: Logging in failed with HTTPError('400 Client Error: Bad Request'), please try again.",
        );
        say(
            world,
            "[cli] ERROR: Login attempt failed, please see log for details.",
        );
        return 0;
    }
    let name = scenario
        .get("name")
        .cloned()
        .unwrap_or_else(|| DEFAULT_NAME.to_owned());
    let user = serde_json::json!({
        "displayName": name,
        "account_id": "0123456789abcdef0123456789abcdef",
        "access_token": "eg1~fake-access-token",
        "refresh_token": "eg1~fake-refresh-token",
    });
    let _ = std::fs::write(folder.join("user.json"), user.to_string());
    say(
        world,
        &format!("[cli] INFO: Successfully logged in as \"{name}\""),
    );
    0
}

fn install(
    folder: &Path,
    app: &str,
    rest: &[&str],
    scenario: &BTreeMap<String, String>,
    world: &mut World<'_>,
) -> i32 {
    let say = |world: &mut World<'_>, line: &str| {
        let _ = writeln!(world.err, "{line}");
    };
    if !rest.contains(&"--skip-dlcs") || !rest.contains(&"--disable-sdl") {
        say(
            world,
            "[fake] ERROR: an install must skip DLC and selective downloads",
        );
        return 2;
    }
    let tick: u64 = scenario
        .get("tick")
        .and_then(|t| t.parse().ok())
        .unwrap_or(10);
    if scenario.get("install").map(String::as_str) == Some("expired") {
        say(
            world,
            "[Core] ERROR: Stored credentials are no longer valid! Please login again.",
        );
        let _ = std::fs::remove_file(folder.join("user.json"));
    }
    if signed_in_name(folder).is_none()
        || scenario.get("install").map(String::as_str) == Some("signed_out")
    {
        say(
            world,
            "[cli] ERROR: Login failed! Cannot continue with download process.",
        );
        return 1;
    }
    if scenario.get("tokens").map(String::as_str) == Some("yes") {
        say(
            world,
            "[Core] INFO: Using token eg1~leaked-token-value for -AUTH_PASSWORD=leaked-code",
        );
        say(
            world,
            "[Core] INFO: {\"access_token\": \"leaked-access\", \"refresh_token\": \"leaked-refresh\"}",
        );
    }
    match scenario.get("install").map(String::as_str) {
        Some("not_owned") => {
            say(
                world,
                &format!(
                    "[cli] ERROR: Could not find \"{app}\" in list of available games, did you type the name correctly?"
                ),
            );
            return 1;
        }
        Some("offline") => {
            say(
                world,
                "requests.exceptions.ConnectionError: HTTPSConnectionPool(host='x', port=443): Max retries exceeded",
            );
            return 1;
        }
        Some("crash") => {
            say(world, "Traceback (most recent call last):");
            say(world, "KeyError: 'something'");
            return 1;
        }
        _ => {}
    }
    if rest.contains(&"--repair") {
        // legendary 0.21.1 checks every file first, on its standard output only, one line
        // written over itself with `\r` per file (`verify_game`).
        let files: usize = scenario
            .get("files")
            .and_then(|n| n.parse().ok())
            .unwrap_or(3);
        say(
            world,
            &format!("[cli] INFO: Verifying \"Fake {app}\" version \"1\""),
        );
        for i in 1..=files {
            let end = if i == files { '\n' } else { '\r' };
            let _ = write!(
                world.out,
                "Verification progress: {i}/{files} ({:.1}%) [1.0 MiB/s]\t{end}",
                i as f64 * 100.0 / files as f64
            );
        }
        say(world, "[cli] INFO: Verification finished successfully.");
    }
    say(
        world,
        &format!("[cli] INFO: Preparing download for \"Fake {app}\" ({app})..."),
    );
    // Before the sizes, as in legendary (its analysis reads the resume file first).
    if scenario.get("resume").map(String::as_str) == Some("yes") {
        say(
            world,
            "[DLManager] INFO: Skipping 5 files based on resume data.",
        );
    }
    say(world, "[cli] INFO: Install size: 80.00 MiB");
    say(
        world,
        "[cli] INFO: Download size: 64.00 MiB (Compression savings: 20.0%)",
    );
    if scenario.get("install").map(String::as_str) == Some("no_space") {
        say(
            world,
            "[cli] ERROR: Installation requirements check returned the following results:",
        );
        say(
            world,
            "[cli] CRITICAL:  ! Failure: Not enough available disk space! 0.01 GiB < 0.08 GiB",
        );
        say(
            world,
            "[cli] CRITICAL: Installation cannot proceed, exiting.",
        );
        return 1;
    }
    match scenario.get("install").map(String::as_str) {
        Some("hang") => {
            while (world.sleep)(Duration::from_millis(50)) {
                say(
                    world,
                    "[DLManager] INFO: = Progress: 10.00% (10/100), Running for 00:00:01, ETA: 00:00:09",
                );
            }
            return 137;
        }
        Some("silent") => {
            while (world.sleep)(Duration::from_millis(50)) {}
            return 137;
        }
        _ => {}
    }
    for step in 1..=10u32 {
        if !(world.sleep)(Duration::from_millis(tick)) {
            return 137;
        }
        say(
            world,
            &format!(
                "[DLManager] INFO: = Progress: {}.00% ({}/100), Running for 00:00:0{}, ETA: 00:00:0{}",
                step * 10,
                step * 10,
                step % 10,
                (10 - step) % 10
            ),
        );
        say(
            world,
            &format!(
                "[DLManager] INFO:  - Downloaded: {}.40 MiB, Written: {}.00 MiB",
                step * 6,
                step * 8
            ),
        );
        if let Some(late) = scenario.get("fail_late") {
            say(world, late_failure(late));
            return 1;
        }
        say(
            world,
            "[DLManager] INFO:  - Cache usage: 1.00 MiB, active tasks: 4",
        );
        say(
            world,
            "[DLManager] INFO:  + Download\t- 6.40 MiB/s (raw) / 8.00 MiB/s (decompressed)",
        );
    }
    // legendary 0.21.1 prints these with `print()`, on its standard output
    // (`_handle_postinstall`), with a log line of the other output between them here.
    let _ = writeln!(world.out);
    let _ = writeln!(
        world.out,
        "This game lists the following prerequisites to be installed:"
    );
    say(world, "[cli] INFO: (a log line on the other output)");
    let _ = writeln!(
        world.out,
        "- Fake Runtime 2026: Redist/fake_runtime.exe /quiet"
    );
    let _ = writeln!(world.out);
    let mut games = installed(folder);
    // An install names its folder (`--base-path=`); an update or a repair keeps the one the
    // game has.
    let base = rest.iter().find_map(|a| a.strip_prefix("--base-path="));
    let path = match (base, games.get(app).and_then(|g| g.get("install_path"))) {
        (Some(base), _) => {
            serde_json::Value::String(std::path::Path::new(base).join(app).display().to_string())
        }
        (None, Some(kept)) => kept.clone(),
        (None, None) => serde_json::Value::Null,
    };
    games.insert(
        app.to_owned(),
        serde_json::json!({"app_name": app, "title": format!("Fake {app}"), "install_path": path}),
    );
    write_installed(folder, &games);
    say(
        world,
        "[cli] INFO: Finished installation process in 0.10 seconds.",
    );
    0
}

// ----- in-process -------------------------------------------------------------------

/// Runs the fake inside the test, on a thread, as if it were a program: its outputs are
/// pipes, its environment is the daemon's own with the call's changes, and a kill ends
/// its next sleep. Every call is kept for the test.
#[derive(Default)]
pub struct FakeSpawner {
    calls: std::sync::Mutex<Vec<Call>>,
    scenario: std::sync::Mutex<Vec<String>>,
}

impl FakeSpawner {
    pub fn new() -> Self {
        Self::default()
    }

    /// A scenario for every folder without its own `fake-scenario` (a new account's,
    /// whose folder a test cannot know beforehand).
    pub fn steer_all(&self, lines: &[&str]) {
        *self.scenario.lock().unwrap_or_else(|p| p.into_inner()) =
            lines.iter().map(|l| (*l).to_owned()).collect();
    }

    /// Every call, in order.
    pub fn calls(&self) -> Vec<Call> {
        self.calls.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }
}

struct FakeChild {
    killed: Arc<AtomicBool>,
    exit: std::sync::mpsc::Receiver<i32>,
    code: Option<i32>,
}

impl Child for FakeChild {
    fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
        if self.code.is_none() {
            self.code = self.exit.recv_timeout(within).ok();
        }
        self.code
    }

    fn kill(&mut self) {
        self.killed.store(true, Ordering::Release);
    }
}

impl Spawner for FakeSpawner {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
        self.calls
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(call.clone());
        let args: Vec<String> = call
            .args
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let mut env: BTreeMap<String, String> = std::env::vars_os()
            .map(|(k, v)| {
                (
                    k.to_string_lossy().into_owned(),
                    v.to_string_lossy().into_owned(),
                )
            })
            .collect();
        for (key, value) in &call.env {
            let key = key.to_string_lossy().into_owned();
            match value {
                Some(v) => {
                    env.insert(key, v.to_string_lossy().into_owned());
                }
                None => {
                    env.remove(&key);
                }
            }
        }
        let scenario = self
            .scenario
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .join(";");
        if !scenario.is_empty() {
            env.insert(SCENARIO_VAR.to_owned(), scenario);
        }
        let (out_read, mut out_write) = std::io::pipe()?;
        let (err_read, mut err_write) = std::io::pipe()?;
        let killed = Arc::new(AtomicBool::new(false));
        let (exit_tx, exit) = std::sync::mpsc::channel();
        let flag = Arc::clone(&killed);
        std::thread::Builder::new()
            .name("fake legendary".into())
            .spawn(move || {
                let sleep = |d: Duration| {
                    if flag.load(Ordering::Acquire) {
                        return false;
                    }
                    std::thread::sleep(d);
                    !flag.load(Ordering::Acquire)
                };
                let lookup = |k: &str| env.get(k).cloned();
                let mut world = World {
                    env: &lookup,
                    out: &mut out_write,
                    err: &mut err_write,
                    sleep: &sleep,
                };
                let code = main_with(&args, &mut world);
                drop(out_write);
                drop(err_write);
                let _ = exit_tx.send(if flag.load(Ordering::Acquire) {
                    137
                } else {
                    code
                });
            })?;
        Ok(Spawned {
            child: Box::new(FakeChild {
                killed,
                exit,
                code: None,
            }),
            stdout: Box::new(out_read) as Box<dyn Read + Send>,
            stderr: Box::new(err_read),
        })
    }
}

/// The line `fail_late=<what>` prints (legendary 0.21.1's words for each).
fn late_failure(what: &str) -> &'static str {
    match what {
        "signed_out" => "[cli] ERROR: Login failed! Cannot continue with download process.",
        "not_owned" => {
            "[cli] ERROR: Could not find \"Sugar\" in list of available games, did you type the name correctly?"
        }
        "not_installed" => "[cli] ERROR: Game is not installed!",
        _ => "Traceback (most recent call last):",
    }
}

/// A scenario line for the fake in an account's folder (tests).
pub fn steer(folder: &Path, lines: &[&str]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join("fake-scenario"), lines.join("\n"))
}
