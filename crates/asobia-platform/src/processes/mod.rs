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
//!   image path (when the OS lets us read it), start time and session. It
//!   is cheap to call every few seconds.
//! - [`InstallDirMatcher`] picks the processes whose image lies inside a
//!   game's install folder. This is how a game started by a store client
//!   (Steam) is found.
//! - [`TrackedTree`] starts a process and follows it and everything it
//!   starts (on Windows a Job Object). This is how a game we start
//!   ourselves is followed, including launcher stubs that start the real
//!   game and exit.
//! - [`PluginProcess`] starts one of Asobia's own plugin programs on a short
//!   leash: pipes for its input and output, and on Windows a Job Object
//!   that ends it with the daemon and lets it start nothing else.
//! - [`ToolProcess`] starts an outside tool (legendary) as a program of its
//!   own, with its environment changed and its two outputs read back, in a
//!   Job Object with limits fit for it.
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
mod launch;
mod plugin;
mod poller;
mod quiet;
mod tool;
mod tree;

#[cfg(not(windows))]
mod linux;
#[cfg(target_os = "linux")]
mod quiet_linux;
#[cfg(not(any(windows, target_os = "linux")))]
mod quiet_other;
#[cfg(windows)]
mod quiet_windows;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use linux as os;
#[cfg(windows)]
use windows as os;

#[cfg(test)]
mod tests;

use std::ffi::OsString;
use std::io;
use std::path::PathBuf;
use std::time::SystemTime;

pub use exit::{ExitDetector, Presence};
pub use install_dir::{InstallDirMatcher, MatchedBy, MatchedProcess};
pub use launch::{LaunchArgs, LaunchEnv, LaunchSpec};
pub use plugin::{PLUGIN_MEMORY_LIMIT, PluginPipes, PluginProcess};
pub use poller::{FULL_LIST_AT_LEAST_EVERY, ProcessPoller, SESSIONS_RETRY_AFTER};
pub use quiet::{QuietBackup, QuietError, QuietOs, QuietTarget, SystemQuiet, ThreadBackup};
pub use tool::{ToolLimits, ToolOutputs, ToolProcess, ToolSpec};
pub use tree::TrackedTree;

/// Whether the OS compares the names of environment variables without case.
const NAMES_IGNORE_CASE: bool = cfg!(windows);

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
    /// let us read it: processes of other users, of the system, and
    /// elevated ones. Never followed through links by us; it is whatever
    /// the OS reports.
    pub image: Option<PathBuf>,
    /// When the process started, or `None` when the OS would not tell.
    /// Together with `pid` it names one process: a pid can be reused, a
    /// pid with a start time cannot.
    pub started: Option<SystemTime>,
    /// Whose process this is: on Windows the login session
    /// (`ProcessIdToSessionId`), on Linux the user id. `None` when the OS
    /// would not tell. Only meant to be compared with [`current_session`].
    pub session: Option<u32>,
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
            .field("session", &self.session)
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

    /// The program asks for administrator rights (Windows error 740), and
    /// a tracked start cannot give them. The core may offer a plain,
    /// elevated start instead, followed by the install folder.
    #[error("the program asks for administrator rights")]
    NeedsElevation,

    /// [`LaunchArgs::RawCommandLine`] was used outside Windows.
    #[error("a raw command line can only be used on Windows")]
    RawCommandLineIsWindowsOnly,

    #[error("could not attach the started process to a job object")]
    Job(#[source] io::Error),

    #[error("could not let the started process run")]
    Resume(#[source] io::Error),

    #[error("could not ask whether the started processes still run")]
    Query(#[source] io::Error),
}

/// Held by every start of a process that inherits handles (Windows), from the
/// moment a handle is made inheritable until the start is over and the
/// parent's copy is closed. A plugin's pipe ends are inheritable for that
/// moment only; a game started at the same time (`std::process::Command`
/// lets every inheritable handle of the daemon through) would otherwise
/// take them along and keep the plugin's pipes open. Every start that
/// inherits handles in Asobia goes through this crate and takes it; the
/// background starts (`background.rs`) inherit nothing.
pub(crate) fn inherit_lock() -> std::sync::MutexGuard<'static, ()> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    LOCK.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether a game started now would be ended by Windows when Asobia
/// exits: Asobia runs in a job that kills its processes on close (some
/// terminals, IDEs and app containers do this) and that job does not let
/// children leave. The core can ask before any launch and warn the user.
/// Asobia does not try to escape such a job. Always `false` on Linux.
///
/// Only the nearest job can be asked; a job further up is not visible.
/// [`TrackedTree::outer_job_kills_game`] tells what happened to one game.
pub fn outer_job_kills_games() -> bool {
    os::outer_job_kills_games()
}

/// Waits up to `most` for one of `watched` (pid and start time, as a poll
/// listed them) to end, and says whether one did. Only a hint for when to
/// look again: the next poll tells what runs. A pid reused since the poll
/// (another start time) is not waited for; processes that cannot be opened
/// are not either. On Windows a wait on process handles; on Linux it only
/// sleeps for now.
pub fn wait_for_exit(watched: &[(u32, Option<SystemTime>)], most: std::time::Duration) -> bool {
    os::wait_for_exit(watched, most)
}

/// The session of this process, in the sense of [`ProcessInfo::session`].
pub fn current_session() -> Option<u32> {
    os::current_session()
}

/// Lists the running processes, reading the details of every one. For
/// polling, keep a [`ProcessPoller`] instead: it reads details only for
/// new processes.
pub fn snapshot() -> Result<Vec<ProcessInfo>, ProcessError> {
    Ok(ProcessPoller::new().poll()?.to_vec())
}

/// One entry of the full process list, before details are read.
///
/// Also what the poller compares to tell that a pid still names the same
/// process as last time: if any field changed, the pid was reused, or (on
/// Linux) the process ran another program with `exec`.
#[derive(Clone, PartialEq, Eq)]
struct ListedProcess {
    pid: u32,
    parent_pid: u32,
    /// Windows: the exe name from Toolhelp. Linux: the kernel's short name.
    name: OsString,
    /// Linux only, where the list reads them anyway: the program file and
    /// the start time. `exec` changes the program file. Windows: `None`.
    image: Option<PathBuf>,
    started: Option<SystemTime>,
}
