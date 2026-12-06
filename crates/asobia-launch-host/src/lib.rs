//! The real world behind the launch pipeline's ports (`asobia_core::launch::ports`),
//! shared by the command line (`asobia launch`) and the daemon (`game.launch`), so
//! both start, follow and back up a game with the same code.
//!
//! | Port | Adapter | File |
//! |---|---|---|
//! | clock | `Instant`, the system clock, `thread::sleep` | here ([`SystemClock`]) |
//! | processes | `asobia-platform::processes` | `processes.rs` |
//! | saves | `asobia-saves`, the vault; the caller says where the saves are | `saves.rs` |
//! | sessions | a lock file in the data folder and `asobia.db` (`asobia-store`) | `sessions.rs` |
//! | plan gate | the file system: is the program inside the game's folder, is the client the one found | `plans.rs` |
//!
//! What stays with each caller: where a game's saves are and which restores ran
//! ([`SaveHome`]: the command line reads its games file and `restores.json`, the daemon
//! its database), where events go, and the provider with its host.
//!
//! `places.rs` turns the computer's known folders into the save engine's placeholders,
//! for both callers alike.
//!
//! Like every adapter of the pipeline, these keep paths out of their messages: messages
//! end up in the journal, events and logs (`docs/spec/launch.md`).

#![forbid(unsafe_code)]

pub mod places;
pub mod plans;
pub mod processes;
pub mod saves;
pub mod sessions;

use std::error::Error;
use std::thread;
use std::time::{Duration, Instant};

use asobia_core::launch::Clock;
use jiff::Timestamp;

pub use plans::{ArgRule, OsPlanGate, ProgramMatch, SpawnRule, TrustedClient};
pub use processes::OsProcesses;
pub use saves::{GameSaves, Gap, LastRestore, SaveHome, VaultSaves};
pub use sessions::{LockRefused, StoreSessions, take_game_lock};

/// The real clocks.
pub struct SystemClock {
    start: Instant,
}

impl SystemClock {
    pub fn new() -> Self {
        Self {
            start: Instant::now(),
        }
    }
}

impl Default for SystemClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SystemClock {
    fn monotonic(&self) -> Duration {
        self.start.elapsed()
    }

    fn wall(&self) -> Timestamp {
        Timestamp::now()
    }

    fn sleep(&self, duration: Duration) {
        thread::sleep(duration);
    }
}

/// An error with all its causes: `writing failed: Access is denied`. The save engine,
/// the store and the process layer keep paths out of their errors, and errors of the
/// OS carry none.
pub(crate) fn describe(err: &dyn Error) -> String {
    let mut text = err.to_string();
    let mut source = err.source();
    while let Some(cause) = source {
        // Many errors already say their cause in their own text; say it once.
        let cause_text = cause.to_string();
        if !text.contains(&cause_text) {
            text.push_str(": ");
            text.push_str(&cause_text);
        }
        source = cause.source();
    }
    text
}
