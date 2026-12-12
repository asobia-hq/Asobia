//! Asobia's sign-in window, as the daemon runs it: `asobia-signin.exe` (crate
//! `asobia-signin`, `docs/spec/sign-in-window.md`), found next to the daemon's own program,
//! started for one sign-in and read for its one line.
//!
//! ```text
//! a folder of its own: <data>/tools/signin/run-<random>   (WebView2's profile goes there)
//! start: asobia-signin --recipe epic --data <that folder>, through the same Spawner as
//!        legendary (a Windows job, its outputs piped, no input)
//! wait:  its line {"code":"..."} -> the code (the window is ended at once)
//!        exit 2 -> cancelled, exit 3 -> unavailable, any other end -> failed
//!        epic.sign_in_cancel, the network switch, the daemon stopping, ten minutes -> the
//!        job is ended (the window and every WebView2 process with it)
//! after: the folder deleted (tried for a few seconds: WebView2 lets go of it late)
//! ```
//!
//! The job's start flags hide a console only: a program with windows of its own (this one)
//! shows them as usual.
//!
//! The log gets that the window opened, that it caught a code or the number it ended with;
//! never its line.

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use asobia_legendary::{AccountKey, Call, Code, CodeError, Spawned, Spawner};
use asobia_signin::program::{self, Args, LINE_MAX_BYTES, exit};
use asobia_signin::recipe::EPIC;

use crate::log::Log;

use super::spawn::PlatformSpawner;

/// The program's name, without the system's ending (`.exe` on Windows).
pub const PROGRAM: &str = "asobia-signin";

/// The longest a sign-in waits for its code, either way (the window, or a paste).
pub const CODE_WAIT: Duration = Duration::from_secs(600);

/// Processes at once in the window's job: the program and WebView2's own (the browser
/// process, the GPU process, a renderer per site, helpers).
const PROCESSES: u32 = 32;

/// Memory of the whole job, in bytes.
const MEMORY: usize = 3 * 1024 * 1024 * 1024;

/// How often the wait looks at the clock, the stop and the program.
const TICK: Duration = Duration::from_millis(50);

/// How long a line may still come after the program ended.
const LATE_LINE: Duration = Duration::from_secs(2);

/// WebView2's own variables: someone else's settings for it (another browser folder, a
/// debugger, extra switches) never reach the sign-in's window.
const WEBVIEW2_VARIABLES: &[&str] = &[
    "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
    "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
    "WEBVIEW2_USER_DATA_FOLDER",
    "WEBVIEW2_RELEASE_CHANNEL_PREFERENCE",
    "WEBVIEW2_PIPE_FOR_SCRIPT_DEBUGGER",
    "WEBVIEW2_WAIT_FOR_SCRIPT_DEBUGGER",
];

/// The sign-in window of this run; see the module docs.
pub struct SignInWindow {
    /// The program, or `None`: not there (the window way answers `epic.window_unavailable`).
    program: Option<PathBuf>,
    spawner: Arc<dyn Spawner>,
    /// `<data>/tools/signin`: the sign-ins' own folders.
    runs: PathBuf,
}

impl SignInWindow {
    /// The program next to the daemon's own, started as a process.
    pub fn next_to_daemon(data_dir: &Path) -> Self {
        let program = std::env::current_exe().ok().and_then(|me| {
            let name = format!("{PROGRAM}{}", std::env::consts::EXE_SUFFIX);
            Some(me.parent()?.join(name))
        });
        Self::given(data_dir, program, Arc::new(PlatformSpawner))
    }

    /// A given program and a given way to start it (tests: the fake window).
    pub fn given(data_dir: &Path, program: Option<PathBuf>, spawner: Arc<dyn Spawner>) -> Self {
        Self {
            program,
            spawner,
            runs: runs_dir(data_dir),
        }
    }

    /// Whether the program is there.
    pub fn available(&self) -> bool {
        self.program.as_deref().is_some_and(Path::is_file)
    }

    /// Opens the window and waits for its code; see the module docs. `stop` ends it.
    pub fn code(&self, log: &Log, stop: &dyn Fn() -> bool) -> Result<Code, CodeError> {
        let Some(program) = self.program.as_ref().filter(|p| p.is_file()) else {
            log.line("epic: the sign-in window's program is not there");
            return Err(CodeError::Unavailable);
        };
        let folder = self
            .runs
            .join(format!("run-{}", AccountKey::random().as_str()));
        if std::fs::create_dir_all(&folder).is_err() {
            log.line("epic: no folder for the sign-in window");
            return Err(CodeError::Failed);
        }
        // Declared before the program: the program is ended first, then its folder goes.
        let _gone = Gone(&folder);
        let call = Call {
            program: program.clone(),
            args: Args {
                recipe: &EPIC,
                data: folder.clone(),
            }
            .to_args(),
            env: environment(),
            current_dir: Some(folder.clone()),
            processes: PROCESSES,
            memory: MEMORY,
        };
        let Ok(Spawned {
            mut child,
            stdout,
            stderr,
        }) = self.spawner.spawn(&call)
        else {
            log.line("epic: the sign-in window could not start");
            return Err(CodeError::Unavailable);
        };
        log.line("epic: the sign-in window opened");
        let lines = read_first_line(stdout);
        drain(stderr);
        let started = Instant::now();
        let outcome = loop {
            if let Ok(line) = lines.recv_timeout(TICK)
                && let Some(code) = program::read_code_line(&EPIC, &line)
            {
                log.line("epic: the sign-in window caught a code");
                break Ok(code);
            }
            if stop() {
                log.line("epic: the sign-in window was closed by Asobia");
                break Err(CodeError::Cancelled);
            }
            if started.elapsed() > CODE_WAIT {
                log.line("epic: the sign-in window was closed after ten minutes");
                break Err(CodeError::TimedOut);
            }
            if let Some(ended) = child.wait_timeout(Duration::ZERO) {
                log.line(&format!("epic: the sign-in window ended with {ended}"));
                break match ended {
                    exit::CAUGHT => lines
                        .recv_timeout(LATE_LINE)
                        .ok()
                        .and_then(|line| program::read_code_line(&EPIC, &line))
                        .ok_or(CodeError::Failed),
                    exit::CLOSED => Err(CodeError::Cancelled),
                    exit::UNAVAILABLE => Err(CodeError::Unavailable),
                    _ => Err(CodeError::Failed),
                };
            }
        };
        // Whatever it left in its job (WebView2's processes) goes now.
        child.kill();
        outcome
    }
}

/// `<data>/tools/signin`.
fn runs_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("tools").join("signin")
}

/// Deletes what earlier sign-ins left (a folder that could not go when its window ended).
/// Only while no sign-in is on its way: the daemon calls it as it starts.
pub fn clean(data_dir: &Path) {
    let Ok(entries) = std::fs::read_dir(runs_dir(data_dir)) else {
        return;
    };
    for entry in entries.flatten() {
        let ours = entry.file_name().to_string_lossy().starts_with("run-");
        if ours && entry.file_type().is_ok_and(|t| t.is_dir()) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
}

/// The program's environment changes: WebView2's own variables removed.
fn environment() -> Vec<(OsString, Option<OsString>)> {
    WEBVIEW2_VARIABLES
        .iter()
        .map(|name| (OsString::from(name), None))
        .collect()
}

/// The program's first line, at most [`LINE_MAX_BYTES`] (and its end), on a thread of its
/// own; nothing more is read. No line (it ended without one): nothing comes.
fn read_first_line(stdout: Box<dyn Read + Send>) -> mpsc::Receiver<String> {
    let (tx, rx) = mpsc::channel();
    let limit = u64::try_from(LINE_MAX_BYTES + 2).unwrap_or(u64::MAX);
    let _ = std::thread::Builder::new()
        .name("sign-in window stdout".into())
        .spawn(move || {
            let mut line = String::new();
            let mut reader = BufReader::new(stdout.take(limit));
            if reader.read_line(&mut line).is_ok_and(|n| n > 0) {
                let _ = tx.send(line);
            }
        });
    rx
}

/// Reads the program's error output away (it writes none; a full pipe would stall it).
fn drain(stderr: Box<dyn Read + Send>) {
    let _ = std::thread::Builder::new()
        .name("sign-in window stderr".into())
        .spawn(move || {
            let _ = std::io::copy(&mut { stderr }, &mut std::io::sink());
        });
}

/// The sign-in's folder; deleted when the window ended. WebView2's processes were just
/// ended and may hold files there a moment longer: tried for up to five seconds (what
/// stays goes when the daemon starts again, [`clean`]).
struct Gone<'a>(&'a Path);

impl Drop for Gone<'_> {
    fn drop(&mut self) {
        for _ in 0..50 {
            match std::fs::remove_dir_all(self.0) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                _ => return,
            }
        }
    }
}
