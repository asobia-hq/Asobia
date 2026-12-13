//! Asobia's sign-in window, as the daemon runs it: `asobia-signin.exe` (crate
//! `asobia-signin`, `docs/spec/sign-in-window.md`), found next to the daemon's own program,
//! started for one sign-in and read for its one line.
//!
//! ```text
//! a folder of its own: <data>/tools/signin/run-<random>   (WebView2's profile goes there)
//! start: asobia-signin --recipe epic --data <that folder>, through the same Spawner as
//!        legendary (a Windows job, its outputs piped, no input)
//! wait:  its line {"code":"..."} -> the code (the window is ended at once); lines that are
//!        no code (a message of WebView2's, say) are skipped, up to a limit
//!        exit 2 -> cancelled, exit 3 -> unavailable, any other end -> failed
//!        epic.sign_in_cancel, the network switch, the daemon stopping, ten minutes
//!        (`CODE_WAIT`; a test gives less) -> the job is ended (the window and every
//!        WebView2 process with it)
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

/// The most lines read from the program for its code; what comes after is read away unread.
const LINES_MAX: usize = 64;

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
    /// The longest a sign-in waits for its code, either way: [`CODE_WAIT`] (a test gives
    /// less, [`SignInWindow::with_wait`]).
    wait: Duration,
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
            wait: CODE_WAIT,
        }
    }

    /// The same, waiting at most `wait` for a code instead of [`CODE_WAIT`] (tests).
    #[must_use]
    pub fn with_wait(mut self, wait: Duration) -> Self {
        self.wait = wait;
        self
    }

    /// The longest a sign-in waits for its code, either way (the browser way's paste too).
    pub fn wait(&self) -> Duration {
        self.wait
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
        let codes = read_code(stdout);
        drain(stderr);
        let started = Instant::now();
        let outcome = loop {
            match codes.recv_timeout(TICK) {
                Ok(code) => {
                    log.line("epic: the sign-in window caught a code");
                    break Ok(code);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                // Its output ended without a code: the program is still looked at, at the
                // same pace.
                Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(TICK),
            }
            if stop() {
                log.line("epic: the sign-in window was closed by Asobia");
                break Err(CodeError::Cancelled);
            }
            if started.elapsed() > self.wait {
                log.line("epic: the sign-in window was closed: no code in time");
                break Err(CodeError::TimedOut);
            }
            if let Some(ended) = child.wait_timeout(Duration::ZERO) {
                log.line(&format!("epic: the sign-in window ended with {ended}"));
                break match ended {
                    exit::CAUGHT => codes.recv_timeout(LATE_LINE).map_err(|_| CodeError::Failed),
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

/// The program's code, read from its output on a thread of its own: lines of at most
/// [`LINE_MAX_BYTES`] (and their end), up to [`LINES_MAX`] of them, until one is the code
/// line; a line that is no code is skipped. The code is sent once and the channel closes;
/// no code by the end of the output (or of the limit): it closes with nothing. The rest
/// of the output is read away unread, so a full pipe never stalls the program.
fn read_code(stdout: Box<dyn Read + Send>) -> mpsc::Receiver<Code> {
    let (tx, rx) = mpsc::channel();
    let limit = u64::try_from(LINE_MAX_BYTES + 2).unwrap_or(u64::MAX);
    let _ = std::thread::Builder::new()
        .name("sign-in window stdout".into())
        .spawn(move || {
            let mut reader = BufReader::new(stdout);
            for _ in 0..LINES_MAX {
                let mut line = String::new();
                let read = (&mut reader).take(limit).read_line(&mut line);
                let Ok(n) = read else { break };
                if n == 0 {
                    break;
                }
                if let Some(code) = program::read_code_line(&EPIC, &line) {
                    let _ = tx.send(code);
                    break;
                }
                // A line longer than the limit: its rest is skipped, never held.
                if !line.ends_with('\n') && reader.skip_until(b'\n').is_err() {
                    break;
                }
            }
            drop(tx);
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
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
