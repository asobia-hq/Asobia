//! The daemon's log: `logs/daemon.log` in the data folder, one line per
//! event, UTC time first.
//!
//! A log line is fixed text with numbers and machine keys
//! (`store.sqlite`, `channel.io`). It never holds a path, a game title, an
//! account or anything a client sent: the log is what a user attaches to a
//! bug report. Callers keep to that; nothing here can check it.
//!
//! The log stays small whatever happens: a line that repeats the line
//! before within [`REPEAT_WINDOW`] is counted instead of written (one line
//! says how often, before the next different line or after the window),
//! and when the file passes [`MAX_LOG_BYTES`] it is moved aside to
//! `daemon.log.old` (replacing the older one) and started anew, also while
//! the daemon runs. Writing never fails the daemon: a log that cannot be
//! written is skipped.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_rpc::LogFn;

const LOG_FOLDER: &str = "logs";
const LOG_FILE: &str = "daemon.log";
const OLD_LOG_FILE: &str = "daemon.log.old";

/// The log is moved aside past this size.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

/// A line equal to the one before within this time is only counted.
pub const REPEAT_WINDOW: Duration = Duration::from_secs(60);

pub struct Log {
    state: Mutex<State>,
    /// Also to stderr (tests and a daemon started by hand in a terminal).
    to_stderr: bool,
}

struct State {
    folder: Option<PathBuf>,
    file: Option<File>,
    written: u64,
    /// The last line written and when.
    last: Option<(String, Instant)>,
    /// How often it came again since, not written.
    repeats: u64,
}

impl Log {
    /// The log in `data_dir/logs`, made if needed.
    pub fn open(data_dir: &Path, to_stderr: bool) -> Log {
        let folder = data_dir.join(LOG_FOLDER);
        let ready = fs::create_dir_all(&folder).is_ok();
        let mut state = State {
            folder: ready.then_some(folder),
            file: None,
            written: 0,
            last: None,
            repeats: 0,
        };
        state.open_file();
        if state.written > MAX_LOG_BYTES {
            state.rotate();
        }
        Log {
            state: Mutex::new(state),
            to_stderr,
        }
    }

    /// A log that writes nowhere but stderr, if asked.
    pub fn none(to_stderr: bool) -> Log {
        Log {
            state: Mutex::new(State {
                folder: None,
                file: None,
                written: 0,
                last: None,
                repeats: 0,
            }),
            to_stderr,
        }
    }

    pub fn line(&self, message: &str) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let now = Instant::now();
        if let Some((last, since)) = &state.last
            && last == message
            && now.duration_since(*since) < REPEAT_WINDOW
        {
            state.repeats += 1;
            return;
        }
        if state.repeats > 0 {
            let repeats = state.repeats;
            state.repeats = 0;
            self.write(
                &mut state,
                &format!("(the line before came {repeats} more times)"),
            );
        }
        self.write(&mut state, message);
        state.last = Some((message.to_owned(), now));
    }

    fn write(&self, state: &mut State, message: &str) {
        let stamp = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ");
        let line = format!("{stamp} {message}\n");
        if self.to_stderr {
            eprint!("asobia-daemon: {line}");
        }
        if state.written + line.len() as u64 > MAX_LOG_BYTES {
            state.rotate();
        }
        if let Some(file) = state.file.as_mut()
            && file.write_all(line.as_bytes()).is_ok()
        {
            state.written += line.len() as u64;
        }
    }

    /// The log as the protocol layer wants it.
    pub fn for_rpc(self: &Arc<Self>) -> LogFn {
        let log = Arc::clone(self);
        Arc::new(move |line| log.line(&format!("rpc: {line}")))
    }
}

impl State {
    fn open_file(&mut self) {
        let Some(folder) = &self.folder else {
            return;
        };
        let path = folder.join(LOG_FILE);
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .ok();
        self.written = fs::metadata(&path).map_or(0, |m| m.len());
    }

    fn rotate(&mut self) {
        let Some(folder) = self.folder.clone() else {
            return;
        };
        self.file = None;
        let _ = fs::rename(folder.join(LOG_FILE), folder.join(OLD_LOG_FILE));
        self.open_file();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(dir: &Path, name: &str) -> String {
        fs::read_to_string(dir.join(LOG_FOLDER).join(name)).unwrap_or_default()
    }

    #[test]
    fn lines_go_to_the_file_and_a_big_log_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::open(dir.path(), false);
        log.line("first");
        drop(log);
        let text = read(dir.path(), LOG_FILE);
        assert!(text.ends_with(" first\n"), "{text}");
        assert!(text.starts_with("20"), "UTC time first: {text}");
        let path = dir.path().join(LOG_FOLDER).join(LOG_FILE);
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        Log::open(dir.path(), false).line("second");
        assert!(read(dir.path(), LOG_FILE).ends_with(" second\n"));
        assert!(dir.path().join(LOG_FOLDER).join(OLD_LOG_FILE).exists());
    }

    /// Red team: a flood of refused connections must not grow the log.
    #[test]
    fn repeated_lines_are_counted_and_the_size_is_capped_while_running() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::open(dir.path(), false);
        for _ in 0..100_000 {
            log.line("connection refused: too many open");
        }
        log.line("something else");
        let text = read(dir.path(), LOG_FILE);
        assert_eq!(text.lines().count(), 3, "{text}");
        assert!(text.contains("(the line before came 99999 more times)"));
        // Distinct lines past the cap: the file is moved aside mid-run.
        for i in 0..40_000 {
            log.line(&format!("line {i} with some words to make it long enough"));
        }
        let size = fs::metadata(dir.path().join(LOG_FOLDER).join(LOG_FILE))
            .unwrap()
            .len();
        assert!(size <= MAX_LOG_BYTES, "{size}");
        assert!(dir.path().join(LOG_FOLDER).join(OLD_LOG_FILE).exists());
    }
}
