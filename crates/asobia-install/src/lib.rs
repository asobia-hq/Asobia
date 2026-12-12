//! Asobia's own downloads of games: the queue of jobs (install, update, repair,
//! uninstall), the contract of an install engine, who installed what, and a fake
//! engine for tests and the window's fake daemon.
//!
//! The crate knows no OS, no protocol and no store. The daemon wires it: it picks
//! the engine of a game, turns jobs into the window's events, copies the saves
//! before an uninstall and keeps the queue in a file. The rules are in
//! `docs/spec/install.md`.
//!
//! ```text
//! Scheduler::submit(Request) -> Queue::add: one job per game, owners checked
//!   pump: Queue::take_starts (not while a game runs, one job per disk) -> a thread per job
//!     thread: Hooks::before (the saves, for an uninstall) -> InstallEngine::run(Work, Control)
//!       Control::progress -> Sink::changed (at most every `progress_every`), Sink::save
//!       Control::stop     <- pause, hold (a game started), cancel, shutdown
//!     Queue::finished -> Done (owner recorded or forgotten) | Paused | Held | Queued | Failed | Cancelled
//! ```
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | [`queue`] | the jobs and the owners as plain data, and every rule of the queue (no threads) |
//! | [`engine`] | [`InstallEngine`]: what an engine (later legendary, then Asobia's own) must do |
//! | [`scheduler`] | [`Scheduler`]: the queue run on threads, with progress, pauses and the saves hook |
//! | [`fake`] | [`FakeEngine`]: an engine that downloads nothing, in steps a test can hold |

#![forbid(unsafe_code)]

pub mod engine;
pub mod fake;
pub mod queue;
pub mod scheduler;

pub use engine::{Control, InstallEngine, RunEnd, Work};
pub use fake::{FakeCall, FakeEngine, FakeGame};
pub use queue::{
    Added, End, Failure, Installation, Job, JobId, LaunchRefused, NotStoppable, Phase, Queue,
    Refused, Request, Saved, SavesCopy, Stage, Stop, Target, Verb,
};
pub use scheduler::{Guard, Hooks, NoHooks, Scheduler, Sink, Timing};

/// The machine keys of an engine's failures. The protocol has an error of the same key for
/// each (`docs/spec/ipc.md`, the 16xx rows); the daemon's tests compare them.
pub mod kinds {
    /// Not enough free space on the disk.
    pub const NO_SPACE: &str = "install.no_space";
    /// The folder cannot be written to.
    pub const CANNOT_WRITE: &str = "install.cannot_write";
    /// The store's servers do not answer (retryable).
    pub const UNREACHABLE: &str = "install.unreachable";
    /// Anything else the engine could not do (retryable).
    pub const FAILED: &str = "install.failed";
    /// The store account the engine needs is signed out, or its sign-in no longer works.
    pub const SIGNED_OUT: &str = "install.signed_out";
    /// No signed-in account owns the game.
    pub const NOT_OWNED: &str = "install.not_owned";
    /// The network switch is off (retryable: once it is on again).
    pub const NETWORK_OFF: &str = "install.network_off";
    /// An uninstall could not delete all of the game's files; what stays is to be deleted
    /// by hand (the engine forgot the game all the same: the failure is
    /// [`crate::Failure::gone`]).
    pub const FILES_LEFT: &str = "install.files_left";
    /// An update or a repair of a game the engine no longer has (its record of the game
    /// went, outside Asobia or after files were left): there is nothing to update.
    pub const NOT_INSTALLED: &str = "install.not_installed";
}
