//! The launch pipeline: start a game, follow it, keep its saves safe and
//! count its play time (architecture plan, section 8; the full rules are
//! in `docs/spec/launch.md`).
//!
//! ```text
//! Preflight   lock the game; ask the provider for its LaunchPlan; is it running already?;
//!             close sessions a dead launch left open
//! SavesPre    compare with the last snapshot; take `external_change` or `pre_launch`
//!             (no snapshot, no launch, unless the user asked for that)
//! Spawn       open the session row; run the plan's one step
//! Track       wait for the game, follow it (tree, install folder, stub hand-off),
//!             count play time without sleep, heartbeat every 60 s, exit after the grace
//! SavesPost   wait until the save files stop changing (bounded); take `post_exit`
//! Notify      the final state, the play time totals
//! ```
//!
//! States: `preparing -> starting -> waiting_process -> running -> exiting
//! -> finalizing -> finished` (or `failed`, `cancelled`); every change is
//! an event ([`EventKind::State`]) and a journal entry.
//!
//! The pipeline sees the world only through [`ports`]: a clock, processes,
//! saves, sessions, events, and the provider with its host. It depends on
//! no store, platform or provider crate; the adapters live in
//! `asobia-launch-host`, shared by the command line and the daemon.
//!
//! # Map of the module
//!
//! | File | What it holds |
//! |---|---|
//! | `pipeline.rs` | [`launch`]: the stages, in order |
//! | `plan_check.rs` | checking a provider's plan before anything runs |
//! | `ports.rs` | the traits the pipeline works through |
//! | `presence.rs` | is the game running: grace, start timeout, the launcher stub rule |
//! | `playtime.rs` | counting play time without counting sleep |
//! | `journal.rs` | the shared journal of a launch |
//! | `events.rs` | the events a launch emits |
//! | `types.rs` | games, states, stages, options, the report |
//! | `error.rs` | [`LaunchError`]: codes 3001 and up |
//! | `tests/` | the pipeline with fake ports and a fake clock |

mod error;
mod events;
mod journal;
mod pipeline;
mod plan_check;
mod playtime;
pub mod ports;
mod presence;
mod types;

#[cfg(test)]
mod tests;

pub use error::LaunchError;
pub use events::{EventKind, LaunchEvent};
pub use journal::{Comparison, Journal, JournalEntry, Note, Tracking};
pub use pipeline::{LaunchRequest, Ports, launch};
pub use plan_check::usable_dir;
pub use playtime::{Gap, PlayCounter};
pub use ports::{
    Clock, Events, LastState, PlanGate, Playtime, PortError, PortErrorKind, Processes, Sample,
    Saves, Sessions, SnapshotRequest, Taken, Tracker, TreeSample, Watch,
};
pub use types::{
    CancelFlag, GameId, LaunchOptions, LaunchReport, PreSnapshot, SessionState, SnapshotKind,
    SnapshotRef, Stage, Timings,
};

/// Exe names that never count as the game, whatever the plan says: store
/// clients a game may start (`SteamAPI_RestartAppIfNecessary` starts
/// `steam.exe`), crash reporters that linger after a crash, and
/// redistributable installers. Matched without letter case on Windows.
///
/// This is our own list, not one from a source; add to it when a program
/// is seen keeping sessions alive.
pub const NEVER_THE_GAME: &[&str] = &[
    "steam.exe",
    "steamwebhelper.exe",
    "steamservice.exe",
    "steamerrorreporter.exe",
    "steamerrorreporter64.exe",
    "UnityCrashHandler32.exe",
    "UnityCrashHandler64.exe",
    "CrashReportClient.exe",
    "crashpad_handler.exe",
    "vc_redist.x64.exe",
    "vc_redist.x86.exe",
    "vcredist_x64.exe",
    "vcredist_x86.exe",
    "DXSETUP.exe",
    "dxwebsetup.exe",
    "UEPrereqSetup_x64.exe",
    "UE4PrereqSetup_x64.exe",
];
