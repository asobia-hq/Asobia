//! One run of legendary: started through a [`Spawner`] (the daemon's is the platform's
//! tool process, in a Windows job with the command's limits; tests have an in-process
//! fake), its error output read line by line and scrubbed ([`crate::scrub`]) before
//! anything sees it, and the run ended when it takes too long, stays silent too long, or
//! the caller asks it to stop.
//!
//! Its standard output is one of two kinds ([`Profile::stdout_cap`]):
//!
//! - **kept** (a JSON answer: `status`, `list`, `launch`): up to a cap, more is
//!   [`RunError::TooMuchOutput`];
//! - **lines** (a download, a sign-in, a sign-out, an uninstall): read like the error
//!   output, a line ending at `\n` or `\r` (legendary's check of the files writes one line
//!   over itself with `\r`, once per file), scrubbed, passed on and never kept, so any
//!   amount of it is fine. Its lines are signs of life like the error output's: a check of
//!   a large game's files prints nothing else for a long time.
//!
//! What it returns is the exit code, the kept standard output, the last lines it read
//! and the time it took. It logs nothing itself: the caller logs the command's
//! name, the exit code and the time, and nothing else (`docs/spec/legendary.md`).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::command::Profile;
use crate::scrub::scrub;

/// How many lines of the error output are kept (the last ones).
pub const TAIL_LINES: usize = 400;

/// The longest line kept; the rest of a longer one is dropped.
pub const MAX_LINE_BYTES: usize = 64 * 1024;

/// How often the run looks at the clock, the caller's stop and the process.
const TICK: Duration = Duration::from_millis(50);

/// How long the outputs may stay open after the program ended and its job was closed.
const DRAIN: Duration = Duration::from_secs(3);

/// What to start: plain data, built by [`crate::Legendary`] only.
#[derive(Clone, PartialEq, Eq)]
pub struct Call {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Changes to the daemon's environment: a value sets, `None` removes.
    pub env: Vec<(OsString, Option<OsString>)>,
    pub current_dir: Option<PathBuf>,
    pub processes: u32,
    pub memory: usize,
}

// Not derived: paths and the environment may hold the user's name.
impl std::fmt::Debug for Call {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Call")
            .field("args", &self.args.len())
            .field("env", &self.env.len())
            .field("processes", &self.processes)
            .finish()
    }
}

/// A started program and its two outputs.
pub struct Spawned {
    pub child: Box<dyn Child>,
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
}

/// Starts programs: the daemon's starts real processes, a test's may run the fake inside.
pub trait Spawner: Send + Sync {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned>;
}

/// A started program.
pub trait Child: Send {
    /// Waits up to `within`; its exit code once it ended.
    fn wait_timeout(&mut self, within: Duration) -> Option<i32>;
    /// Ends it and everything it started. Never waits.
    fn kill(&mut self);
}

/// A run that ended by itself.
#[derive(Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    /// Standard output (scrubbed unless the command's output is a secret it needs); empty
    /// when it was read as lines.
    pub stdout: String,
    /// The last [`TAIL_LINES`] lines read (of the error output, and of the standard output
    /// when it is read as lines), scrubbed.
    pub tail: Vec<String>,
    pub elapsed: Duration,
}

// Not derived: the kept output may hold a one-time code (a launch plan) or the account's
// games, the tail anything legendary printed.
impl std::fmt::Debug for Ran {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ran")
            .field("code", &self.code)
            .field("stdout", &self.stdout.len())
            .field("tail", &self.tail.len())
            .field("elapsed", &self.elapsed)
            .finish()
    }
}

/// A run that did not end by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    /// It could not start.
    Spawn,
    /// It took longer than its profile allows.
    TimedOut,
    /// It printed nothing (on either output) for longer than its profile allows.
    Stalled,
    /// The caller asked it to stop.
    Stopped,
    /// Its standard output was larger than its profile allows.
    TooMuchOutput,
}

impl RunError {
    pub fn key(self) -> &'static str {
        match self {
            Self::Spawn => "spawn",
            Self::TimedOut => "timed_out",
            Self::Stalled => "stalled",
            Self::Stopped => "stopped",
            Self::TooMuchOutput => "too_much_output",
        }
    }
}

/// Runs `call` under `profile`. Every line of the error output (and of the standard output
/// when it is read as lines), scrubbed, goes to `on_line` on the caller's thread as it
/// comes; `stop` is asked about every 50 ms. `parsed_only`: the kept standard output is
/// not scrubbed (it goes to its parser only). Any bytes on either output, a whole line or
/// not, are a sign of life against the profile's stall.
pub fn run(
    spawner: &dyn Spawner,
    call: &Call,
    profile: &Profile,
    parsed_only: bool,
    on_line: &mut dyn FnMut(&str),
    stop: &dyn Fn() -> bool,
) -> Result<Ran, RunError> {
    let started = Instant::now();
    let Spawned {
        mut child,
        stdout,
        stderr,
    } = spawner.spawn(call).map_err(|_| RunError::Spawn)?;
    let (line_tx, line_rx) = mpsc::sync_channel::<String>(1024);
    let (out_tx, out_rx) = mpsc::channel();
    let out_lines = line_tx.clone();
    let cap = profile.stdout_cap;
    // When bytes last came on either output, in milliseconds since the start.
    let life = Life(Arc::new(AtomicU64::new(0)), started);
    let (out_life, err_life) = (life.clone(), life.clone());
    let out_thread = thread::Builder::new()
        .name("legendary stdout".into())
        .spawn(move || {
            let kept = match cap {
                Some(cap) => read_capped(stdout, cap, &out_life),
                None => {
                    read_lines(stdout, &out_lines, Ends::NewLineOrReturn, &out_life);
                    (Vec::new(), false)
                }
            };
            drop(out_lines);
            let _ = out_tx.send(kept);
        });
    let err_thread = thread::Builder::new()
        .name("legendary stderr".into())
        .spawn(move || read_lines(stderr, &line_tx, Ends::NewLine, &err_life));
    if out_thread.is_err() || err_thread.is_err() {
        child.kill();
        return Err(RunError::Spawn);
    }

    let mut tail: VecDeque<String> = VecDeque::with_capacity(TAIL_LINES);
    let mut last_line = Instant::now();
    let mut take = |line: String, tail: &mut VecDeque<String>| {
        let clean = scrub(&line);
        on_line(&clean);
        if tail.len() == TAIL_LINES {
            tail.pop_front();
        }
        tail.push_back(clean);
    };
    let code = loop {
        match line_rx.recv_timeout(TICK) {
            Ok(line) => {
                last_line = Instant::now();
                take(line, &mut tail);
            }
            Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {}
        }
        if stop() {
            child.kill();
            return Err(RunError::Stopped);
        }
        if profile.timeout.is_some_and(|t| started.elapsed() > t) {
            child.kill();
            return Err(RunError::TimedOut);
        }
        if profile
            .stall
            .is_some_and(|s| last_line.elapsed().min(life.since()) > s)
        {
            child.kill();
            return Err(RunError::Stalled);
        }
        if let Some(code) = child.wait_timeout(Duration::ZERO) {
            break code;
        }
    };
    // It ended: whatever it left in its job goes, so its outputs close.
    child.kill();
    let until = Instant::now() + DRAIN;
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        match line_rx.recv_timeout(left) {
            Ok(line) => take(line, &mut tail),
            Err(_) => break,
        }
    }
    let (bytes, too_large) = out_rx
        .recv_timeout(until.saturating_duration_since(Instant::now()) + TICK)
        .unwrap_or_default();
    if too_large {
        return Err(RunError::TooMuchOutput);
    }
    let text = String::from_utf8_lossy(&bytes);
    let stdout = if parsed_only {
        text.into_owned()
    } else {
        text.lines().map(scrub).collect::<Vec<_>>().join("\n")
    };
    Ok(Ran {
        code,
        stdout,
        tail: tail.into_iter().collect(),
        elapsed: started.elapsed(),
    })
}

/// When bytes last came on an output of the run (any bytes, a whole line or not).
#[derive(Clone)]
struct Life(Arc<AtomicU64>, Instant);

impl Life {
    fn touch(&self) {
        let ms = u64::try_from(self.1.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.0.store(ms, Ordering::Release);
    }

    /// How long since bytes last came.
    fn since(&self) -> Duration {
        let at = Duration::from_millis(self.0.load(Ordering::Acquire));
        self.1.elapsed().saturating_sub(at)
    }
}

/// Reads all of `r`, keeping at most `cap` bytes; true when there was more (read to the
/// end anyway, so the program is never blocked on a full pipe).
fn read_capped(mut r: Box<dyn Read + Send>, cap: usize, life: &Life) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut over = false;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match r.read(&mut buffer) {
            Ok(0) | Err(_) => return (kept, over),
            Ok(n) => {
                life.touch();
                let room = cap.saturating_sub(kept.len());
                if n > room {
                    over = true;
                }
                kept.extend_from_slice(buffer.get(..n.min(room)).unwrap_or_default());
            }
        }
    }
}

/// Where a line of an output ends.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ends {
    /// At `\n` (a `\r` before it goes): the error output's log lines.
    NewLine,
    /// At `\n` or `\r`, empty lines dropped: the standard output read as lines, where a
    /// progress line is written again and again over itself with `\r`.
    NewLineOrReturn,
}

/// Sends each line of `r` (without its line end, at most [`MAX_LINE_BYTES`], decoded
/// leniently) until it ends or nobody takes lines any more.
fn read_lines(r: Box<dyn Read + Send>, lines: &mpsc::SyncSender<String>, ends: Ends, life: &Life) {
    let mut reader = BufReader::new(r);
    let mut buffer = Vec::new();
    loop {
        buffer.clear();
        let mut long = false;
        // One line, read in pieces, never more than the cap kept.
        loop {
            let piece = match reader.fill_buf() {
                Ok([]) => {
                    if buffer.is_empty() && !long {
                        return;
                    }
                    break;
                }
                Ok(piece) => {
                    life.touch();
                    piece
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let at_end = |b: &u8| *b == b'\n' || (ends == Ends::NewLineOrReturn && *b == b'\r');
            let (part, end) = match piece.iter().position(at_end) {
                Some(i) => (&piece[..i], Some(i + 1)),
                None => (piece, None),
            };
            let room = MAX_LINE_BYTES.saturating_sub(buffer.len());
            if part.len() > room {
                long = true;
            }
            buffer.extend_from_slice(&part[..part.len().min(room)]);
            let used = end.unwrap_or(piece.len());
            reader.consume(used);
            if end.is_some() {
                break;
            }
        }
        while buffer.last() == Some(&b'\r') {
            buffer.pop();
        }
        if ends == Ends::NewLineOrReturn && buffer.is_empty() && !long {
            continue;
        }
        if lines
            .send(String::from_utf8_lossy(&buffer).into_owned())
            .is_err()
        {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    use super::*;

    /// A program that prints what it was given and ends with `code` after `wait`.
    struct Script {
        stdout: Vec<u8>,
        stderr: Vec<u8>,
        code: i32,
        wait: Duration,
        killed: Arc<AtomicBool>,
        spawned: Mutex<Vec<Call>>,
    }

    struct ScriptChild {
        code: i32,
        until: Instant,
        killed: Arc<AtomicBool>,
    }

    impl Child for ScriptChild {
        fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
            if self.killed.load(Ordering::Acquire) {
                return Some(137);
            }
            let left = self.until.saturating_duration_since(Instant::now());
            if left <= within {
                thread::sleep(left);
                Some(self.code)
            } else {
                thread::sleep(within);
                None
            }
        }
        fn kill(&mut self) {
            self.killed.store(true, Ordering::Release);
        }
    }

    impl Spawner for Script {
        fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
            self.spawned
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(call.clone());
            Ok(Spawned {
                child: Box::new(ScriptChild {
                    code: self.code,
                    until: Instant::now() + self.wait,
                    killed: Arc::clone(&self.killed),
                }),
                stdout: Box::new(Cursor::new(self.stdout.clone())),
                stderr: Box::new(Cursor::new(self.stderr.clone())),
            })
        }
    }

    fn script(stdout: &str, stderr: &str, code: i32, wait: Duration) -> Script {
        Script {
            stdout: stdout.as_bytes().to_vec(),
            stderr: stderr.as_bytes().to_vec(),
            code,
            wait,
            killed: Arc::new(AtomicBool::new(false)),
            spawned: Mutex::new(Vec::new()),
        }
    }

    fn call() -> Call {
        Call {
            program: std::env::temp_dir().join("legendary.exe"),
            args: vec!["-V".into()],
            env: Vec::new(),
            current_dir: None,
            processes: 4,
            memory: 1 << 30,
        }
    }

    fn profile() -> Profile {
        crate::command::Command::Status.profile()
    }

    #[test]
    fn a_run_gives_its_code_output_and_scrubbed_lines() {
        let spawner = script(
            "{\"access_token\": \"secret-a\"}\n",
            "[cli] INFO: one\r\n[cli] INFO: token eg1~secret-b\nlast without end",
            3,
            Duration::from_millis(20),
        );
        let mut seen = Vec::new();
        let ran = run(
            &spawner,
            &call(),
            &profile(),
            false,
            &mut |l| seen.push(l.to_owned()),
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ran.code, 3);
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0], "[cli] INFO: one");
        assert!(!seen.concat().contains("secret-b"));
        assert_eq!(ran.tail, seen);
        assert!(!ran.stdout.contains("secret-a"));
    }

    #[test]
    fn a_secret_output_is_kept_for_its_parser() {
        let spawner = script("-AUTH_PASSWORD=code", "", 0, Duration::ZERO);
        let ran = run(&spawner, &call(), &profile(), true, &mut |_| {}, &|| false)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ran.stdout, "-AUTH_PASSWORD=code");
    }

    #[test]
    fn stop_timeout_and_silence_end_a_run() {
        let long = Duration::from_secs(30);
        let spawner = script("", "", 0, long);
        assert_eq!(
            run(&spawner, &call(), &profile(), false, &mut |_| {}, &|| true),
            Err(RunError::Stopped)
        );
        assert!(spawner.killed.load(Ordering::Acquire));

        let spawner = script("", "", 0, long);
        let quick = Profile {
            timeout: Some(Duration::from_millis(100)),
            ..profile()
        };
        assert_eq!(
            run(&spawner, &call(), &quick, false, &mut |_| {}, &|| false),
            Err(RunError::TimedOut)
        );

        let spawner = script("", "", 0, long);
        let silent = Profile {
            timeout: None,
            stall: Some(Duration::from_millis(100)),
            ..profile()
        };
        assert_eq!(
            run(&spawner, &call(), &silent, false, &mut |_| {}, &|| false),
            Err(RunError::Stalled)
        );
    }

    #[test]
    fn too_much_output_is_refused_and_long_lines_are_cut() {
        let big = "x".repeat(100);
        let spawner = script(&big, &"y".repeat(MAX_LINE_BYTES * 2), 0, Duration::ZERO);
        let small = Profile {
            stdout_cap: Some(10),
            ..profile()
        };
        assert_eq!(
            run(&spawner, &call(), &small, false, &mut |_| {}, &|| false),
            Err(RunError::TooMuchOutput)
        );
        let mut longest = 0;
        let _ = run(
            &spawner,
            &call(),
            &profile(),
            false,
            &mut |l| longest = longest.max(l.len()),
            &|| false,
        );
        assert_eq!(longest, MAX_LINE_BYTES);
    }

    /// An output that gives `chunk` every `every`, `count` times, then ends.
    struct Drip {
        chunk: Vec<u8>,
        every: Duration,
        count: usize,
        /// What is left of the chunk being given.
        left: Vec<u8>,
    }

    impl Read for Drip {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.left.is_empty() {
                if self.count == 0 {
                    return Ok(0);
                }
                thread::sleep(self.every);
                self.count -= 1;
                self.left = self.chunk.clone();
            }
            let n = self.left.len().min(buf.len());
            buf[..n].copy_from_slice(&self.left[..n]);
            self.left.drain(..n);
            Ok(n)
        }
    }

    /// A program silent on its error output whose standard output drips `chunk`.
    struct DripSpawner {
        chunk: Vec<u8>,
        every: Duration,
        count: usize,
    }

    impl Spawner for DripSpawner {
        fn spawn(&self, _call: &Call) -> std::io::Result<Spawned> {
            let lasts = self.every * u32::try_from(self.count).unwrap_or(u32::MAX);
            Ok(Spawned {
                child: Box::new(ScriptChild {
                    code: 0,
                    until: Instant::now() + lasts,
                    killed: Arc::new(AtomicBool::new(false)),
                }),
                stdout: Box::new(Drip {
                    chunk: self.chunk.clone(),
                    every: self.every,
                    count: self.count,
                    left: Vec::new(),
                }),
                stderr: Box::new(Cursor::new(Vec::new())),
            })
        }
    }

    /// legendary 0.21.1 checks a game's files (a repair) printing only on its standard
    /// output, one `\r`-ended line per file: that is a sign of life, and any amount of it
    /// is fine, since nothing keeps it.
    #[test]
    fn a_download_s_standard_output_is_lines_that_keep_it_alive() {
        let line = "Verification progress: 1/2 (50.0%) [1.0 MiB/s]\t\r";
        let spawner = DripSpawner {
            // Far more than any cap, in pieces that come more often than the stall.
            chunk: line.repeat(2000).into_bytes(),
            every: Duration::from_millis(20),
            count: 30,
        };
        let download = Profile {
            stall: Some(Duration::from_millis(200)),
            ..crate::command::DOWNLOAD
        };
        let mut seen = 0usize;
        let ran = run(
            &spawner,
            &call(),
            &download,
            false,
            &mut |l| {
                assert!(l.starts_with("Verification progress: "), "{l:?}");
                seen += 1;
            },
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ran.code, 0);
        assert_eq!(seen, 2000 * 30);
        assert!(ran.stdout.is_empty());
    }

    /// Bytes that come with no line end for longer than the stall (a progress bar drawn
    /// in place, a program whose output is not flushed by lines) still keep the run alive.
    /// Before, only a whole line did.
    #[test]
    fn bytes_without_a_line_end_keep_it_alive() {
        let spawner = DripSpawner {
            chunk: b"#".to_vec(),
            every: Duration::from_millis(20),
            count: 30,
        };
        let download = Profile {
            stall: Some(Duration::from_millis(200)),
            ..crate::command::DOWNLOAD
        };
        let ran = run(&spawner, &call(), &download, false, &mut |_| {}, &|| false)
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(ran.code, 0);
    }

    #[test]
    fn a_ran_shows_no_output_in_debug() {
        let ran = Ran {
            code: 0,
            stdout: "-AUTH_PASSWORD=code".into(),
            tail: vec!["a line".into()],
            elapsed: Duration::ZERO,
        };
        let shown = format!("{ran:?}");
        assert!(
            !shown.contains("code\"") && !shown.contains("AUTH") && !shown.contains("a line"),
            "{shown}"
        );
    }

    #[test]
    fn debug_of_a_call_shows_no_path() {
        assert!(!format!("{:?}", call()).contains("legendary.exe"));
    }
}
