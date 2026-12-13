//! A fake sign-in window for tests: it reads the window program's arguments, then does what
//! the test asks instead of opening a window, and never goes online. The program
//! `fake-signin` runs it as a process (with the Windows subsystem, like the real one); the
//! daemon's tests run it inside the test.
//!
//! **How a test steers it:** one word, in the variable [`SCENARIO_VAR`] (the program) or
//! given directly (inside a test):
//!
//! | Word | What it does |
//! |---|---|
//! | `code` (or none) | prints the line for [`FAKE_CODE`], exits 0 |
//! | `closed` | the player closed the window: exits 2 |
//! | `unavailable` | no WebView2: exits 3 |
//! | `hang` | waits until it is killed |
//! | `garbage` | prints a line that is no code, exits 0 |
//! | `noise` | prints a line that is no code (as a message of WebView2's might be), then as `code` |
//! | `late` | waits 200 ms, then as `code` |
//!
//! Like WebView2 it leaves a file in its data folder ([`DATA_FILE`]), so a test sees the
//! folder go after the sign-in; a missing data folder ends it with code 4, as bad
//! arguments.

use std::ffi::OsString;
use std::io::Write;
use std::time::Duration;

use crate::code::Code;
use crate::program::{self, Args, exit};

/// The code the fake catches. The fake legendary takes exactly this one.
pub const FAKE_CODE: &str = "f00dfeedf00dfeedf00dfeedf00dfeed";

/// The variable the program reads its word from.
pub const SCENARIO_VAR: &str = "ASOBIA_FAKE_SIGNIN";

/// The file it leaves in its data folder, as WebView2 leaves its profile.
pub const DATA_FILE: &str = "fake-webview-profile";

/// [`FAKE_CODE`] as a code.
pub fn fake_code() -> Code {
    // Made directly: a constant of Epic's shape (its test checks the shape).
    Code(FAKE_CODE.to_owned())
}

/// Runs the fake with `args` (after the program) and the test's `word`; returns its exit
/// code. `sleep` says whether to go on (false: it was killed).
pub fn main_with(
    args: Vec<OsString>,
    word: Option<&str>,
    out: &mut dyn Write,
    sleep: &dyn Fn(Duration) -> bool,
) -> i32 {
    let Some(args) = Args::parse(args) else {
        return exit::BAD_ARGS;
    };
    if !args.data.is_dir() {
        return exit::BAD_ARGS;
    }
    let _ = std::fs::write(args.data.join(DATA_FILE), b"cookies and cache");
    let print = |out: &mut dyn Write, line: &str| {
        if writeln!(out, "{line}").and_then(|()| out.flush()).is_ok() {
            exit::CAUGHT
        } else {
            exit::FAILED
        }
    };
    match word.unwrap_or("code") {
        "closed" => exit::CLOSED,
        "unavailable" => exit::UNAVAILABLE,
        "hang" => {
            while sleep(Duration::from_millis(20)) {}
            exit::CLOSED
        }
        "garbage" => print(out, r#"{"code":"not a code"}"#),
        "noise" => {
            print(out, "[webview2] a message of its own");
            print(out, &program::code_line(&fake_code()))
        }
        "late" => {
            if !sleep(Duration::from_millis(200)) {
                return exit::CLOSED;
            }
            print(out, &program::code_line(&fake_code()))
        }
        _ => print(out, &program::code_line(&fake_code())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(word: &str, data: &std::path::Path) -> (i32, String) {
        let args = Args {
            recipe: &crate::recipe::EPIC,
            data: data.to_path_buf(),
        };
        let mut out = Vec::new();
        let code = main_with(args.to_args(), Some(word), &mut out, &|_| false);
        (code, String::from_utf8_lossy(&out).into_owned())
    }

    #[test]
    fn the_fake_code_has_epics_shape() {
        assert!(crate::recipe::EPIC.code.fits(FAKE_CODE));
    }

    #[test]
    fn the_fake_does_what_it_is_told() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let (code, line) = run("code", dir.path());
        assert_eq!(code, exit::CAUGHT);
        assert_eq!(
            program::read_code_line(&crate::recipe::EPIC, &line),
            Some(fake_code())
        );
        assert!(dir.path().join(DATA_FILE).is_file());
        assert_eq!(run("closed", dir.path()).0, exit::CLOSED);
        assert_eq!(run("unavailable", dir.path()).0, exit::UNAVAILABLE);
        assert_eq!(run("hang", dir.path()).0, exit::CLOSED);
        let (code, line) = run("garbage", dir.path());
        assert_eq!(code, exit::CAUGHT);
        assert_eq!(program::read_code_line(&crate::recipe::EPIC, &line), None);
        let (code, lines) = run("noise", dir.path());
        assert_eq!(code, exit::CAUGHT);
        let lines: Vec<&str> = lines.lines().collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(
            program::read_code_line(&crate::recipe::EPIC, lines[0]),
            None
        );
        assert_eq!(
            program::read_code_line(&crate::recipe::EPIC, lines[1]),
            Some(fake_code())
        );
        assert_eq!(
            run("code", &dir.path().join("gone")).0,
            exit::BAD_ARGS,
            "no data folder"
        );
    }
}
