//! Repository automation for Asobia. Run as `cargo xtask <command>`.
//!
//! Commands:
//! - `check-deps`: dependency rules between workspace crates (see `deps.rs`);
//! - `hygiene`: anonymity and text checks on tracked files and commit metadata;
//! - `hygiene --history`: the same, plus every patch in the whole history
//!   (run before the first push);
//! - `hygiene --times`: also report commits whose time is not normalized
//!   (opt-in, the existing history is not normalized yet);
//! - `normalize-times [--all] [--dry-run]`: rewrite commit times to hide the
//!   author's time zone and rhythm (see `times.rs`; never on a published
//!   history without `--all`).

#![forbid(unsafe_code)]

mod deps;
mod hygiene;
mod times;

use std::process::ExitCode;

/// One problem found by a check, printed as `where: what`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub place: String,
    pub message: String,
}

impl Violation {
    pub fn new(place: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            place: place.into(),
            message: message.into(),
        }
    }
}

const USAGE: &str = "usage: cargo xtask <check-deps | hygiene [--history] [--times] | normalize-times [--all] [--dry-run]>";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();

    let result = match args.as_slice() {
        ["check-deps"] => deps::run(),
        ["hygiene", flags @ ..] if flags.iter().all(|f| matches!(*f, "--history" | "--times")) => {
            hygiene::run(flags.contains(&"--history"), flags.contains(&"--times"))
        }
        ["normalize-times", rest @ ..] => times::run(rest).map(|()| Vec::new()),
        _ => {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    };

    match result {
        Ok(violations) if violations.is_empty() => {
            println!("ok");
            ExitCode::SUCCESS
        }
        Ok(violations) => {
            for v in &violations {
                eprintln!("{}: {}", v.place, v.message);
            }
            eprintln!("{} problem(s) found", violations.len());
            ExitCode::FAILURE
        }
        Err(err) => {
            eprintln!("xtask failed to run: {err}");
            ExitCode::from(2)
        }
    }
}
