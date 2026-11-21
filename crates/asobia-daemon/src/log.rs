//! The daemon's log: `logs/daemon.log` in the data folder, one line per
//! event, UTC time first.
//!
//! A log line is fixed text with numbers and machine keys
//! (`store.sqlite`, `channel.io`). It never holds a path, a game title, an
//! account or anything a client sent: the log is what a user attaches to a
//! bug report. Callers keep to that; nothing here can check it.
//!
//! The file is started anew (the old one kept as `daemon.log.old`) when it
//! is over [`MAX_LOG_BYTES`] at start. Writing never fails the daemon: a
//! log that cannot be written is skipped.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::Path;
use std::sync::{Arc, Mutex};

use asobia_rpc::LogFn;

const LOG_FOLDER: &str = "logs";
const LOG_FILE: &str = "daemon.log";
const OLD_LOG_FILE: &str = "daemon.log.old";

/// A log over this size at start is moved aside.
pub const MAX_LOG_BYTES: u64 = 1024 * 1024;

pub struct Log {
    file: Mutex<Option<File>>,
    /// Also to stderr (tests and a daemon started by hand in a terminal).
    to_stderr: bool,
}

impl Log {
    /// The log in `data_dir/logs`, made if needed.
    pub fn open(data_dir: &Path, to_stderr: bool) -> Log {
        let folder = data_dir.join(LOG_FOLDER);
        let file = fs::create_dir_all(&folder).ok().and_then(|()| {
            let path = folder.join(LOG_FILE);
            if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_LOG_BYTES) {
                let _ = fs::rename(&path, folder.join(OLD_LOG_FILE));
            }
            OpenOptions::new().create(true).append(true).open(path).ok()
        });
        Log {
            file: Mutex::new(file),
            to_stderr,
        }
    }

    /// A log that writes nowhere but stderr, if asked.
    pub fn none(to_stderr: bool) -> Log {
        Log {
            file: Mutex::new(None),
            to_stderr,
        }
    }

    pub fn line(&self, message: &str) {
        let now = jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%SZ");
        let line = format!("{now} {message}\n");
        if self.to_stderr {
            eprint!("asobia-daemon: {line}");
        }
        if let Ok(mut file) = self.file.lock()
            && let Some(file) = file.as_mut()
        {
            let _ = file.write_all(line.as_bytes());
        }
    }

    /// The log as the protocol layer wants it.
    pub fn for_rpc(self: &Arc<Self>) -> LogFn {
        let log = Arc::clone(self);
        Arc::new(move |line| log.line(&format!("rpc: {line}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_go_to_the_file_and_a_big_log_is_moved_aside() {
        let dir = tempfile::tempdir().unwrap();
        let log = Log::open(dir.path(), false);
        log.line("first");
        drop(log);
        let path = dir.path().join(LOG_FOLDER).join(LOG_FILE);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.ends_with(" first\n"), "{text}");
        assert!(text.starts_with("20"), "UTC time first: {text}");
        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).unwrap();
        Log::open(dir.path(), false).line("second");
        assert!(fs::read_to_string(&path).unwrap().ends_with(" second\n"));
        assert!(dir.path().join(LOG_FOLDER).join(OLD_LOG_FILE).exists());
    }
}
