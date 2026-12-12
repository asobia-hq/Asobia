//! One run of legendary: started through a [`Spawner`] (the daemon's is the platform's
//! tool process, in a Windows job with the command's limits; tests have an in-process
//! fake), its error output read line by line and scrubbed ([`crate::scrub`]) before
//! anything sees it, its standard output kept up to a cap, and the run ended when it
//! takes too long, stays silent too long, or the caller asks it to stop.
//!
//! What it returns is the exit code, the standard output, the last lines of the error
//! output and the time it took. It logs nothing itself: the caller logs the command's
//! name, the exit code and the time, and nothing else (`docs/spec/legendary.md`).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read};
use std::path::PathBuf;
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
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    pub code: i32,
    /// Standard output (scrubbed unless the command's output is a secret it needs).
    pub stdout: String,
    /// The last [`TAIL_LINES`] lines of the error output, scrubbed.
    pub tail: Vec<String>,
    pub elapsed: Duration,
}

/// A run that did not end by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunError {
    /// It could not start.
    Spawn,
    /// It took longer than its profile allows.
    TimedOut,
    /// It printed nothing for longer than its profile allows.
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

/// Runs `call` under `profile`. Every line of the error output, scrubbed, goes to
/// `on_line` on the caller's thread as it comes; `stop` is asked about every 50 ms.
pub fn run(
    spawner: &dyn Spawner,
    call: &Call,
    profile: &Profile,
    secret_stdout: bool,
    on_line: &mut dyn FnMut(&str),
    stop: &dyn Fn() -> bool,
) -> Result<Ran, RunError> {
    let started = Instant::now();
    let Spawned {
        mut child,
        stdout,
        stderr,
    } = spawner.spawn(call).map_err(|_| RunError::Spawn)?;
    let cap = profile.stdout_cap;
    let (out_tx, out_rx) = mpsc::channel();
    let out_thread = thread::Builder::new()
        .name("legendary stdout".into())
        .spawn(move || {
            let _ = out_tx.send(read_capped(stdout, cap));
        });
    let (line_tx, line_rx) = mpsc::sync_channel::<String>(1024);
    let err_thread = thread::Builder::new()
        .name("legendary stderr".into())
        .spawn(move || read_lines(stderr, &line_tx));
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
        if profile.stall.is_some_and(|s| last_line.elapsed() > s) {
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
    let stdout = if secret_stdout {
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

/// Reads all of `r`, keeping at most `cap` bytes; true when there was more (read to the
/// end anyway, so the program is never blocked on a full pipe).
fn read_capped(mut r: Box<dyn Read + Send>, cap: usize) -> (Vec<u8>, bool) {
    let mut kept = Vec::new();
    let mut over = false;
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        match r.read(&mut buffer) {
            Ok(0) | Err(_) => return (kept, over),
            Ok(n) => {
                let room = cap.saturating_sub(kept.len());
                if n > room {
                    over = true;
                }
                kept.extend_from_slice(buffer.get(..n.min(room)).unwrap_or_default());
            }
        }
    }
}

/// Sends each line of `r` (without its line end, at most [`MAX_LINE_BYTES`], decoded
/// leniently) until it ends or nobody takes lines any more.
fn read_lines(r: Box<dyn Read + Send>, lines: &mpsc::SyncSender<String>) {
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
                Ok(piece) => piece,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => return,
            };
            let (part, end) = match piece.iter().position(|b| *b == b'\n') {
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
            stdout_cap: 10,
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

    #[test]
    fn debug_of_a_call_shows_no_path() {
        assert!(!format!("{:?}", call()).contains("legendary.exe"));
    }
}
