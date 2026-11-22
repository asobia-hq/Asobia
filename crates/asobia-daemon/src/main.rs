//! `asobia-daemon`: see the crate docs (`lib.rs`).
//!
//! A Windows GUI program on purpose: started in the background by the
//! window, it never opens a console window. It shows no window at all.

#![windows_subsystem = "windows"]
#![forbid(unsafe_code)]

use asobia_daemon::{Config, Outcome, exit};

fn main() {
    // A panic message can quote data (and its location names a source
    // file): stderr gets a fixed line instead.
    std::panic::set_hook(Box::new(|_| eprintln!("asobia-daemon: a thread panicked")));
    let config = match Config::from_args(std::env::args_os().skip(1), |name| std::env::var_os(name))
    {
        Ok(config) => config,
        Err(e) => {
            eprintln!("asobia-daemon: {e}");
            std::process::exit(exit::USAGE);
        }
    };
    let code = match asobia_daemon::run(&config, true) {
        Outcome::Stopped => exit::STOPPED,
        Outcome::AlreadyRunning => exit::ALREADY_RUNNING,
        Outcome::Failed(key) => {
            eprintln!("asobia-daemon: cannot start: {key}");
            exit::FAILED
        }
    };
    std::process::exit(code);
}
