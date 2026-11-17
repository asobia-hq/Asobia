//! Tests against real processes. The only processes started are copies of
//! this test binary running `child_helper` below: they sleep, maybe start
//! one more copy, and exit on their own. Nothing else is launched.
//!
//! Image paths are user paths, so assertions compare them without
//! printing them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::*;

/// Tells a started copy of this binary what to do: `<ms>` sleeps that
/// long; `stub:<ms>` starts another copy that sleeps `<ms>` and exits at
/// once, like a launcher stub.
const PLAN_VAR: &str = "ASOBIA_TEST_CHILD_PLAN";
const HELPER_TEST: &str = "processes::tests::child_helper";

/// Long enough to be seen by a few polls, short enough to keep tests fast.
const CHILD_SLEEP_MS: u64 = 1500;
const DEADLINE: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(100);

// Not a test of its own: copies of this binary run it as the child
// process of the tests below. Without the plan variable it does nothing.
#[test]
#[ignore = "runs only as a child process started by the other tests"]
fn child_helper() {
    let Ok(plan) = std::env::var(PLAN_VAR) else {
        return;
    };
    if let Some(ms) = plan.strip_prefix("stub:") {
        let exe = std::env::current_exe().unwrap_or_default();
        let _ = helper(&exe, ms).spawn();
        return;
    }
    thread::sleep(Duration::from_millis(plan.parse().unwrap_or(0)));
}

/// A command that runs `child_helper` in the binary at `exe`.
fn helper(exe: &Path, plan: &str) -> Command {
    let mut command = Command::new(exe);
    command
        .args([
            HELPER_TEST,
            "--exact",
            "--ignored",
            "--test-threads=1",
            "-q",
        ])
        .env(PLAN_VAR, plan)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

fn this_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// Polls `check` until it is true or the deadline passes.
fn eventually(mut check: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < DEADLINE {
        if check() {
            return true;
        }
        thread::sleep(POLL);
    }
    false
}

fn find(pid: u32) -> Option<ProcessInfo> {
    snapshot()
        .unwrap_or_default()
        .into_iter()
        .find(|p| p.pid == pid)
}

#[test]
fn the_snapshot_sees_this_test_with_its_image_and_start_time() {
    let me = find(std::process::id());
    let me = me.as_ref();
    let image_is_this_exe = me
        .and_then(|p| p.image.as_ref())
        .is_some_and(|image| *image == this_exe());
    assert!(image_is_this_exe, "the image path of this test is wrong");
    let name = this_exe().file_name().map(ToOwned::to_owned);
    assert_eq!(me.map(|p| p.exe_name.clone()), name);
    let started = me.and_then(|p| p.started);
    assert!(started.is_some_and(|t| t <= SystemTime::now()));
    assert!(me.is_some_and(|p| p.parent_pid != 0));
}

#[test]
fn the_poller_sees_new_processes_and_keeps_old_details() {
    let mut poller = ProcessPoller::new();
    let first = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
    assert!(first.len() > 1);
    let mut child = helper(&this_exe(), &CHILD_SLEEP_MS.to_string())
        .spawn()
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    let second = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
    let new = second.iter().find(|p| p.pid == child.id());
    assert!(new.is_some_and(|p| p.image.as_ref() == Some(&this_exe())));
    let me = |list: &[ProcessInfo]| list.iter().find(|p| p.pid == std::process::id()).cloned();
    assert!(me(&first).is_some() && me(&first) == me(&second));
    let _ = child.wait();
}

#[test]
fn the_poller_answers_from_memory_while_the_pids_stay_the_same() {
    let mut poller = ProcessPoller::new();
    let polls = 50;
    for _ in 0..polls {
        assert!(poller.poll().is_ok_and(|list| !list.is_empty()));
    }
    // Other tests start processes meanwhile, so some polls take the full
    // list again; back-to-back polls mostly see the same pids.
    assert!(poller.full_lists() >= 1);
    assert!(poller.full_lists() < polls);
}

#[test]
fn a_tracked_tree_is_running_until_its_child_exits() {
    let mut tree = TrackedTree::spawn(&mut helper(&this_exe(), &CHILD_SLEEP_MS.to_string()))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    assert!(tree.live_count().unwrap_or(0) >= 1);
    let mut detector = ExitDetector::new(Duration::from_millis(300));
    let exited = eventually(|| {
        let running = tree.live_count().unwrap_or(0) > 0;
        detector.observe(running, Instant::now()) == Presence::Exited
    });
    assert!(exited);
    assert!(tree.root_exited());
}

#[test]
fn a_launcher_stub_exiting_leaves_its_child_counted() {
    let plan = format!("stub:{}", CHILD_SLEEP_MS * 2);
    let mut tree = TrackedTree::spawn(&mut helper(&this_exe(), &plan))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    assert!(eventually(|| tree.root_exited()));
    // The stub is gone; the copy it started still sleeps.
    assert!(tree.live_count().unwrap_or(0) >= 1);
    assert!(eventually(|| tree.live_count().ok() == Some(0)));
}

#[test]
fn dropping_the_tree_does_not_end_the_game() {
    let tree = TrackedTree::spawn(&mut helper(&this_exe(), &CHILD_SLEEP_MS.to_string()))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    let pid = tree.root_pid();
    let before = find(pid).and_then(|p| p.started);
    assert!(before.is_some());
    drop(tree);
    thread::sleep(Duration::from_millis(200));
    // Still the same process (same start time), still running.
    assert_eq!(find(pid).and_then(|p| p.started), before);
    // And it exits on its own.
    assert!(eventually(|| find(pid).and_then(|p| p.started) != before));
}

#[test]
fn terminate_ends_the_whole_tree() {
    let plan = format!("stub:{}", 60_000);
    let mut tree = TrackedTree::spawn(&mut helper(&this_exe(), &plan))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    assert!(eventually(|| tree.root_exited()));
    assert!(tree.live_count().unwrap_or(0) >= 1);
    tree.terminate();
    assert!(eventually(|| tree.live_count().ok() == Some(0)));
}

#[test]
fn a_game_is_found_by_its_install_folder_until_it_exits() {
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("no temp dir: {e}"));
    let game_dir = root.path().join("Game");
    let other_dir = root.path().join("Gam");
    std::fs::create_dir(&game_dir).unwrap_or_else(|e| panic!("no game dir: {e}"));
    let exe_name = this_exe()
        .file_name()
        .map(ToOwned::to_owned)
        .unwrap_or_default();
    let game_exe = game_dir.join(&exe_name);
    std::fs::copy(this_exe(), &game_exe).unwrap_or_else(|e| panic!("no copy: {e}"));

    let mut child = helper(&game_exe, &CHILD_SLEEP_MS.to_string())
        .spawn()
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    let game = InstallDirMatcher::new([&game_dir]);
    let other = InstallDirMatcher::new([&other_dir]);

    let mut poller = ProcessPoller::new();
    let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
    let hits = game.find(&list);
    assert!(
        hits.iter()
            .any(|hit| hit.process.pid == child.id() && hit.by == MatchedBy::ImagePath)
    );
    // This test binary has the same exe name but lives elsewhere.
    assert!(hits.iter().all(|hit| hit.process.pid != std::process::id()));
    assert!(other.find(&list).is_empty());

    let mut detector = ExitDetector::new(Duration::from_millis(300));
    let exited = eventually(|| {
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        let running = !game.find(&list).is_empty();
        detector.observe(running, Instant::now()) == Presence::Exited
    });
    assert!(exited);
    let _ = child.wait();
}

#[test]
fn debug_hides_image_paths() {
    let me = find(std::process::id());
    let shown = format!("{me:?}");
    assert!(shown.contains("known"));
    let dir = this_exe()
        .parent()
        .map(|d| d.to_string_lossy().into_owned());
    assert!(dir.is_some_and(|dir| !shown.contains(&dir)));
}
