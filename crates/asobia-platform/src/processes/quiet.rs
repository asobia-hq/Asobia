//! A "quiet" state for the helper processes of a store client (Steam's
//! `steamwebhelper.exe`) while a game runs: Windows' efficiency mode
//! (EcoQoS), a priority class below normal and a low memory priority.
//! The contract is in `docs/spec/launch.md` ("Keeping Steam quiet").
//!
//! The pieces: [`QuietOs`] is what the daemon's bookkeeping needs from the
//! system (find, quiet, restore), so its tests can hand in a fake;
//! [`SystemQuiet`] is the real one: Windows' efficiency mode, or on Linux
//! the idle I/O class (and the idle CPU policy where the system lets it be
//! undone). On other systems every call answers [`QuietError::NotSupported`].
//!
//! What it never does: trim working sets, suspend, kill, or touch a process
//! of another user or an elevated one. A process is named by its pid and
//! its start time, because a pid is reused.

use std::io;
use std::time::SystemTime;

#[cfg(target_os = "linux")]
use super::quiet_linux as sys;
#[cfg(not(any(windows, target_os = "linux")))]
use super::quiet_other as sys;
#[cfg(windows)]
use super::quiet_windows as sys;

/// One process that can be made quiet. The start time is what tells it from
/// a later process that got the same pid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct QuietTarget {
    pub pid: u32,
    pub started: SystemTime,
}

/// What a process had before it was made quiet; only the parts that were
/// changed are `Some`. The first three are the numbers Windows uses: the
/// priority class flag, the memory priority, and the power throttling
/// control and state masks. Linux keeps its values per thread.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct QuietBackup {
    pub priority_class: Option<u32>,
    pub memory_priority: Option<u32>,
    /// `(control mask, state mask)` of the execution speed throttling.
    pub throttling: Option<(u32, u32)>,
    /// Linux: every thread seen when the process was made quiet.
    pub threads: Vec<ThreadBackup>,
}

/// Linux: what one thread had. A thread that is listed with both `None`
/// was seen and left as it was (already idle, or not allowed to change).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ThreadBackup {
    pub tid: u32,
    /// The raw `ioprio_get` value (class and level).
    pub io_priority: Option<u32>,
    /// The scheduling policy to go back to (`SCHED_OTHER`).
    pub sched_policy: Option<u32>,
}

/// What went wrong. The messages never hold names or paths.
#[derive(Debug, thiserror::Error)]
pub enum QuietError {
    #[error("making processes quiet is not supported on this system")]
    NotSupported,

    #[error("could not list the running processes")]
    List(#[source] io::Error),

    /// The process ended, or its pid belongs to another process now.
    #[error("the process is gone")]
    Gone,

    #[error("could not open the process")]
    Open(#[source] io::Error),

    #[error("could not change the process")]
    Change(#[source] io::Error),
}

/// What the bookkeeping needs from the system.
pub trait QuietOs: Send + Sync {
    /// The processes of this user and session, not elevated, whose program
    /// is called `exe_name` (case does not matter). A process that cannot
    /// be opened is left out.
    fn find(&self, exe_name: &str) -> Result<Vec<QuietTarget>, QuietError>;

    /// Makes the process quiet and answers what to put back.
    fn quiet(&self, target: &QuietTarget) -> Result<QuietBackup, QuietError>;

    /// Puts back what `quiet` changed; [`QuietError::Gone`] when the
    /// process is not the one that was found.
    fn restore(&self, target: &QuietTarget, backup: &QuietBackup) -> Result<(), QuietError>;

    /// Is the process still running with this start time? `find` leaves out a
    /// process it cannot open, so this tells "cannot open now" from "gone": it is
    /// `false` only when the pid is free or belongs to another process.
    fn is_same(&self, target: &QuietTarget) -> bool;
}

/// The real system.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemQuiet;

impl QuietOs for SystemQuiet {
    fn find(&self, exe_name: &str) -> Result<Vec<QuietTarget>, QuietError> {
        sys::find(exe_name)
    }

    fn quiet(&self, target: &QuietTarget) -> Result<QuietBackup, QuietError> {
        sys::quiet(target)
    }

    fn restore(&self, target: &QuietTarget, backup: &QuietBackup) -> Result<(), QuietError> {
        sys::restore(target, backup)
    }

    fn is_same(&self, target: &QuietTarget) -> bool {
        sys::is_same(target)
    }
}
