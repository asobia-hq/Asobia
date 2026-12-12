//! The fake sign-in window as a real process, started the way the daemon starts the real
//! one: the platform's tool process (on Windows a job, no console, the two output pipes
//! inherited, no input). The fake has the Windows subsystem like the real window, so this
//! also shows that such a program's line reaches the pipe.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::io::Read;
use std::time::Duration;

use asobia_platform::processes::{ToolLimits, ToolProcess, ToolSpec};
use asobia_signin::fake::{DATA_FILE, SCENARIO_VAR, fake_code};
use asobia_signin::program::{Args, exit, read_code_line};
use asobia_signin::recipe::EPIC;

fn run(word: &str) -> (Option<i32>, String, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let args = Args {
        recipe: &EPIC,
        data: dir.path().to_path_buf(),
    };
    let spec = ToolSpec {
        program: env!("CARGO_BIN_EXE_fake-signin").into(),
        args: args.to_args(),
        env: vec![(SCENARIO_VAR.into(), Some(word.into()))],
        current_dir: None,
        limits: ToolLimits {
            processes: 4,
            memory: 256 * 1024 * 1024,
        },
    };
    let (mut process, mut outputs) = ToolProcess::spawn(&spec).unwrap();
    let mut out = String::new();
    outputs.stdout.read_to_string(&mut out).unwrap();
    let code = process.wait_timeout(Duration::from_secs(20));
    (code, out, dir)
}

#[test]
fn the_line_of_a_program_without_a_console_reaches_the_pipe() {
    let (code, out, dir) = run("code");
    assert_eq!(code, Some(exit::CAUGHT));
    assert_eq!(read_code_line(&EPIC, &out), Some(fake_code()));
    assert!(dir.path().join(DATA_FILE).is_file());
}

#[test]
fn a_closed_window_says_so_by_its_exit_code_alone() {
    let (code, out, _dir) = run("closed");
    assert_eq!(code, Some(exit::CLOSED));
    assert!(out.is_empty());
}
