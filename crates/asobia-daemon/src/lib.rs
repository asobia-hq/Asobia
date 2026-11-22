//! The Asobia daemon: it owns the library database, reads the stores
//! through their providers and serves the window (and later the command
//! line and plugins) over the local channel with the protocol of
//! `docs/spec/ipc.md`.
//!
//! This step serves the library: at start it scans Steam (read-only,
//! never starting it) into `asobia.db` and answers `library.list` from
//! there. Covers are the pictures Steam already keeps on disk. No network.
//!
//! # Who starts it, and when it stops
//!
//! The window connects to the channel; when nobody answers, it starts
//! `asobia-daemon` from its own folder (in the background, without a
//! console or focus) and waits for the channel up to 2 s. The first daemon
//! owns the channel, a second one exits at once (exit code 3). The daemon
//! stops by itself once no client was connected for 30 s (`--linger-ms`),
//! closing every connection and the database first. Later the tray keeps
//! it alive.
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | `config` | options and variables: channel, data folder, Steam folder |
//! | `serve` | one run: the channel, the threads, the hello deadline, the idle stop |
//! | `library` | Steam scan into the store, and the store into the served list |
//! | `accounts` | the store accounts of each game, with their names cleaned |
//! | `methods` | the protocol methods: `library.list` with paging |
//! | `log` | `logs/daemon.log`, lines without paths, titles or account names |

#![forbid(unsafe_code)]

pub mod accounts;
pub mod config;
pub mod library;
pub mod log;
pub mod methods;
pub mod serve;

pub use config::Config;
pub use serve::{Outcome, run, run_until};

/// Exit codes of the program.
pub mod exit {
    pub const STOPPED: i32 = 0;
    pub const USAGE: i32 = 2;
    pub const ALREADY_RUNNING: i32 = 3;
    pub const FAILED: i32 = 4;
}
