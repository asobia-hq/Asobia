//! Which processes run on this computer, and when a game has exited.
//!
//! The launcher needs this to snapshot saves before a game starts and after
//! it exits, to count play time, and for the guard that notices games
//! started outside Asobia (a Steam shortcut). The contract is in
//! `docs/spec/processes.md`.
//!
//! The pieces, from the bottom up:
//!
//! - [`ProcessPoller`] lists running processes: pid, parent, exe name,
//!   image path (when the OS lets us read it) and start time. It is cheap
//!   to call every few seconds: details are read only for processes it has
//!   not seen before.
//! - [`InstallDirMatcher`] picks the processes whose image lies inside a
//!   game's install folder. This is how a game started by a store client
//!   (Steam) is found.
//! - [`TrackedTree`] starts a process and follows it and everything it
//!   starts (on Windows a Job Object). This is how a game we start
//!   ourselves is followed, including launcher stubs that start the real
//!   game and exit.
//! - [`ExitDetector`] turns "is something running now" answers into
//!   "running", "exiting" and "exited", with a grace period so that a game
//!   restarting itself does not end the session.
//!
//! Image paths are user paths: [`ProcessInfo`] never shows them in `Debug`,
//! and errors never contain them.
//!
//! Some of these types may move to `asobia-api` once the core uses them.

mod exit;
mod install_dir;
mod tree;

#[cfg(not(windows))]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use linux as os;
#[cfg(windows)]
use windows as os;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

pub use exit::{ExitDetector, Presence};
pub use install_dir::{InstallDirMatcher, MatchedBy, MatchedProcess};
pub use tree::TrackedTree;

/// One running process.
#[derive(Clone, PartialEq, Eq)]
pub struct ProcessInfo {
    pub pid: u32,
    /// The process that started this one, as the OS remembers it. On
    /// Windows the parent may have exited long ago and its pid may now
    /// belong to someone else; on Linux an orphan gets a new parent (often
    /// pid 1). Good for hints, not for proof.
    pub parent_pid: u32,
    /// The file name of the program, like `game.exe`. Always known, also
    /// when `image` is not. On Linux, when `image` is unknown, this is the
    /// kernel's short name, cut to 15 bytes.
    pub exe_name: OsString,
    /// The full path of the program file, or `None` when the OS does not
    /// let us read it: processes of other users, of the system, and on
    /// some systems elevated ones. Never followed through links by us; it
    /// is whatever the OS reports.
    pub image: Option<PathBuf>,
    /// When the process started, or `None` when the OS would not tell.
    /// Together with `pid` it names one process: a pid can be reused, a
    /// pid with a start time cannot.
    pub started: Option<SystemTime>,
}

// Not derived: the image path holds the user's name and must not reach
// logs. Shows whether the path is known, not what it is.
impl std::fmt::Debug for ProcessInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessInfo")
            .field("pid", &self.pid)
            .field("parent_pid", &self.parent_pid)
            .field("exe_name", &self.exe_name)
            .field("image", &if self.image.is_some() { "known" } else { "-" })
            .field("started", &self.started.is_some())
            .finish()
    }
}

/// What went wrong while asking the OS about processes. The messages never
/// hold paths or names.
#[derive(Debug, thiserror::Error)]
pub enum ProcessError {
    #[error("could not list the running processes")]
    List(#[source] io::Error),

    #[error("could not start the process")]
    Spawn(#[source] io::Error),

    #[error("could not attach the started process to a job object")]
    Job(#[source] io::Error),

    #[error("could not let the started process run")]
    Resume(#[source] io::Error),

    #[error("could not ask whether the started processes still run")]
    Query(#[source] io::Error),
}

/// Lists the running processes, reading the details of every one. For
/// polling, keep a [`ProcessPoller`] instead: it reads details only for
/// new processes.
pub fn snapshot() -> Result<Vec<ProcessInfo>, ProcessError> {
    Ok(ProcessPoller::new().poll()?.to_vec())
}

/// Lists running processes again and again, cheaply.
///
/// Three costs, from cheap to dear: the bare pid list (about 0.1 ms on
/// Windows), the full list with parents and exe names (Toolhelp, about
/// 10 ms on the measured PC: it walks every thread of the system), and
/// opening a process to read its image path and start time. The poller
/// pays only what it must:
///
/// - If the pids are the same as last time, it answers from memory, but
///   takes the full list at least every [`FULL_LIST_AT_LEAST_EVERY`].
/// - Otherwise it takes the full list and opens only the processes it has
///   not seen before.
///
/// A process counts as "the same as last time" when its pid, parent pid
/// and exe name match (on Linux also its start time). If the OS reuses a
/// pid between two polls and the pid list happens to look the same, the
/// poller notices at the next full list, at most
/// [`FULL_LIST_AT_LEAST_EVERY`] later. If the new process even has the
/// same parent and exe name, it keeps the old start time. Both are rare
/// with polls seconds apart and harmless for finding games: at worst an
/// exit is seen a few seconds late.
#[derive(Default)]
pub struct ProcessPoller {
    /// What the last full list said, by pid.
    known: HashMap<u32, Known>,
    /// The answer of the last poll.
    list: Vec<ProcessInfo>,
    /// The sorted bare pid list of the last poll.
    pids: Vec<u32>,
    /// When the last full list was taken.
    last_full_list: Option<Instant>,
    full_lists: u64,
}

/// The longest the poller answers from memory while the pid list does not
/// change.
pub const FULL_LIST_AT_LEAST_EVERY: Duration = Duration::from_secs(15);

/// What the poller remembers about one process.
struct Known {
    raw: os::RawProcess,
    info: ProcessInfo,
}

impl ProcessPoller {
    pub fn new() -> Self {
        Self::default()
    }

    /// The processes running now.
    pub fn poll(&mut self) -> Result<&[ProcessInfo], ProcessError> {
        let mut pids = os::pids().map_err(ProcessError::List)?;
        pids.sort_unstable();
        let recent = self
            .last_full_list
            .is_some_and(|at| at.elapsed() < FULL_LIST_AT_LEAST_EVERY);
        if !(recent && pids == self.pids) {
            self.take_full_list()?;
            self.pids = pids;
        }
        Ok(&self.list)
    }

    /// How many times the poller took the full list. For measuring.
    pub fn full_lists(&self) -> u64 {
        self.full_lists
    }

    fn take_full_list(&mut self) -> Result<(), ProcessError> {
        let listed = os::list().map_err(ProcessError::List)?;
        let mut previous = std::mem::take(&mut self.known);
        self.list.clear();
        for raw in listed {
            let info = match previous.remove(&raw.pid) {
                Some(known) if known.raw == raw => known.info,
                _ => os::details(&raw),
            };
            self.list.push(info.clone());
            self.known.insert(raw.pid, Known { raw, info });
        }
        self.last_full_list = Some(Instant::now());
        self.full_lists += 1;
        Ok(())
    }
}

// Not derived: the remembered infos hold image paths.
impl std::fmt::Debug for ProcessPoller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessPoller")
            .field("known", &self.known.len())
            .finish()
    }
}
