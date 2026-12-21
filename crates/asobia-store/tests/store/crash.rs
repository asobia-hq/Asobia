//! A process killed in the middle of writing (invariant 5 of
//! `docs/spec/store.md`): after reopening, the file is intact and every
//! transaction is either all there or not at all.
//!
//! The test runs this same test binary again as a child that writes big
//! transactions in a loop, and kills it (TerminateProcess on Windows,
//! SIGKILL on Linux) while it writes.

use std::io::{BufRead, BufReader};
use std::path::Path;
use std::process::{ChildStdout, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use asobia_store::{Game, Store};

use crate::support::*;

/// Set only in the child: the database it writes to.
const CHILD_DB: &str = "ASOBIA_STORE_CRASH_CHILD_DB";
/// Games written by one transaction.
const PER_WRITE: usize = 300;
/// What the child prints once writes are flowing. libtest may print its
/// own `test ... ` in front on the same line.
const MARKER: &str = "asobia-crash-child-writing";
/// How long the parent waits for the marker before giving up.
const START_TIMEOUT: Duration = Duration::from_secs(120);

/// The child's work. A no-op in a normal test run (the variable is unset).
#[test]
fn crash_child() {
    let Some(path) = std::env::var_os(CHILD_DB) else {
        return;
    };
    let store = Store::open(Path::new(&path)).unwrap();
    for batch in 0..=usize::MAX {
        store
            .write(move |w| {
                for i in 0..PER_WRITE {
                    let name = format!("local-b{batch}-{i}");
                    let mut game = Game::new(key(&name), name.clone(), now());
                    game.ext.insert("batch".into(), batch.to_string());
                    w.put_game(&game)?;
                }
                Ok(())
            })
            .unwrap();
        if batch == 1 {
            // Tells the parent that writes are flowing.
            println!("{MARKER}");
        }
    }
}

#[test]
fn a_killed_writer_leaves_only_whole_transactions() {
    for round in 0..3u64 {
        let dir = tempfile::tempdir().unwrap();
        let db = dir.path().join("asobia.db");
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "crash::crash_child",
                "--exact",
                "--nocapture",
                "--test-threads=1",
            ])
            .env(CHILD_DB, &db)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let started = wait_for_marker(child.stdout.take().unwrap());
        if !started {
            let _ = child.kill();
            let _ = child.wait();
            panic!("round {round}: the child did not start writing");
        }
        // Kill at a different point of a transaction each round.
        std::thread::sleep(Duration::from_millis(5 + round * 13));
        child.kill().unwrap();
        child.wait().unwrap();

        let store = Store::open(&db).unwrap();
        let health = store.check().unwrap();
        assert!(health.is_ok(), "round {round}: {health:?}");
        let games = store.read(|r| r.games()).unwrap();
        assert!(
            games.len() >= 2 * PER_WRITE,
            "round {round}: {}",
            games.len()
        );
        assert_eq!(
            games.len() % PER_WRITE,
            0,
            "round {round}: half a write is there"
        );
        let mut per_batch = std::collections::BTreeMap::<String, usize>::new();
        for game in &games {
            *per_batch.entry(game.ext["batch"].clone()).or_default() += 1;
        }
        assert!(per_batch.values().all(|n| *n == PER_WRITE), "round {round}");
    }
}

/// Reads the child's output on a helper thread until the marker shows up.
/// `false` if it does not within the timeout or the child ends first, so
/// the test fails instead of hanging.
fn wait_for_marker(stdout: ChildStdout) -> bool {
    let (seen, wait) = mpsc::channel();
    std::thread::spawn(move || {
        let found = BufReader::new(stdout)
            .lines()
            .any(|line| line.is_ok_and(|l| l.contains(MARKER)));
        let _ = seen.send(found);
    });
    wait.recv_timeout(START_TIMEOUT).unwrap_or(false)
}
