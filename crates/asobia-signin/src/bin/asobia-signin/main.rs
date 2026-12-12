//! `asobia-signin`: Asobia's own sign-in window (`docs/spec/sign-in-window.md`). The daemon
//! starts it for one sign-in, `asobia-signin --recipe <id> --data <folder>`; it shows the
//! store's page, catches the code, prints it once on its standard output and exits
//! (`asobia_signin::program` has the line and the exit codes).
//!
//! **No console, still a standard output.** The program has the Windows subsystem in every
//! build, so no console window ever flashes. Its standard output is the pipe the daemon
//! hands it (`STARTF_USESTDHANDLES`, an inherited handle): Rust's `std::io::stdout()` writes
//! to whatever handle the process got, console or not, so the line reaches the daemon. The
//! fake window (`src/bin/fake-signin.rs`) has the same subsystem, and its test starts it
//! through the daemon's own process runner and reads its line (`tests/fake_program.rs`).
//! Started without a standard output at all (from Explorer), a written line goes nowhere.
//!
//! Other systems than Windows: the program exits with "unavailable" (3); the window needs
//! WebView2.

#![windows_subsystem = "windows"]

#[cfg(windows)]
mod window;

use asobia_signin::{Args, exit};

fn main() {
    let code = match Args::parse(std::env::args_os().skip(1)) {
        Some(args) => run(&args),
        None => exit::BAD_ARGS,
    };
    std::process::exit(code);
}

#[cfg(windows)]
fn run(args: &Args) -> i32 {
    window::run(args)
}

#[cfg(not(windows))]
fn run(_args: &Args) -> i32 {
    exit::UNAVAILABLE
}
