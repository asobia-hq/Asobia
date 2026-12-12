//! legendary, run as a program of its own behind Asobia's install engine for Epic games
//! (`docs/spec/legendary.md`).
//!
//! legendary (`GPL-3.0-or-later`) is never linked, copied or changed: Asobia downloads its
//! official release when the user first adds an Epic account, checks it against the
//! pinned size and SHA-256 before every run, and talks to it only through its command
//! line and what it prints. This crate knows no OS and no protocol: the daemon hands it a
//! way to start programs ([`Spawner`]) and a network switch, and turns its accounts into
//! the window's words.
//!
//! ```text
//! the daemon: Legendary::new(data, Tool::new(data, pin::for_this_computer()), spawner, log)
//!   sign-in:  Tool::install (the download, behind the network switch)
//!             Legendary::sign_in -> the code (the daemon's way: Asobia's sign-in window,
//!             asobia-signin, or the player's paste) -> auth --code -> status -> list
//!   sign-out: Legendary::sign_out -> auth --delete, the token file deleted
//!   engine:   LegendaryEngine (asobia_install::InstallEngine) -> install / update / repair /
//!             uninstall, progress from what it prints (output::read, output::Tally)
//! every run:  Command (the closed table) -> Call (checked program, environment, limits)
//!             -> runner::run (lines scrubbed, stop, time-outs) -> the log: name, code, time
//! ```
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | [`pin`] | the one legendary: version, licence, source, size, SHA-256 |
//! | [`ids`] | the checked values arguments are made of: app name, folder for games, account key |
//! | [`command`] | the closed table of commands and the limits of each |
//! | [`runner`] | one run: start, lines, stop, time-outs ([`Spawner`] is the OS's) |
//! | [`scrub`] | the token scrubber every line passes |
//! | [`output`] | what legendary prints, read strictly; its JSON answers |
//! | [`accounts`] | one legendary folder per Epic account |
//! | [`tool`] | the program on disk: checked, downloaded, its TEMP |
//! | [`session`] | [`Legendary`]: every run goes through it; sign-in and sign-out |
//! | [`engine`] | [`LegendaryEngine`]: the install engine for Epic games |
//! | [`fake`] | a fake legendary for tests, as a program and inside a test |

#![forbid(unsafe_code)]

pub mod accounts;
pub mod command;
pub mod engine;
pub mod fake;
pub mod ids;
pub mod output;
pub mod pin;
pub mod runner;
pub mod scrub;
pub mod session;
pub mod tool;

pub use asobia_signin::Code;
pub use engine::{ENGINE_ID, LegendaryEngine, PROVIDER};
pub use ids::{AccountKey, AppName, BasePath};
pub use runner::{Call, Child, Spawned, Spawner};
pub use session::{CodeError, GetCode, Legendary, SignInError, SignInStep, SignOutError, SignedIn};
pub use tool::{Tool, ToolError, ToolState};

#[cfg(test)]
mod tests;
