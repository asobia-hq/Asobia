//! Tests against real processes. The only processes started are copies of
//! this test binary running `child_helper` below (they sleep, maybe start
//! one more copy or touch a file, and exit on their own) and, on Linux,
//! `/bin/sh` and a copy of `/bin/sleep`. Nothing else is launched.
//!
//! Image paths are user paths, so assertions compare them without
//! printing them.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::*;

/// Tells a started copy of this binary what to do:
/// - `<ms>`: sleep that long;
/// - `stub:<ms>`: start another copy that sleeps `<ms>`, then exit at once,
///   like a launcher stub;
/// - `also:<exe>|<exe ms>|<ms>`: start `<exe>` sleeping `<exe ms>`, then
///   sleep `<ms>`, like a game that starts a long-lived helper;
/// - `touch:<file>|<ms>`: create `<file>`, then sleep `<ms>`.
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
    let sleep = |ms: &str| thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
    if let Some(ms) = plan.strip_prefix("stub:") {
        let _ = helper(&this_exe(), ms).spawn();
    } else if let Some(rest) = plan.strip_prefix("also:") {
        let parts: Vec<&str> = rest.split('|').collect();
        if let [exe, exe_ms, ms] = parts[..] {
            let _ = helper(Path::new(exe), exe_ms).spawn();
            sleep(ms);
        }
    } else if let Some(rest) = plan.strip_prefix("touch:") {
        if let Some((file, ms)) = rest.rsplit_once('|') {
            let _ = std::fs::write(file, b"ran");
            sleep(ms);
        }
    } else {
        sleep(&plan);
    }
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
fn eventually(check: impl FnMut() -> bool) -> bool {
    within(DEADLINE, check)
}

fn within(deadline: Duration, mut check: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < deadline {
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

fn spawn_tree(plan: &str) -> TrackedTree {
    TrackedTree::spawn(&helper(&this_exe(), plan))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"))
}

/// A temp folder with a copy of this test binary in `Game/<name>`.
fn game_folder(name: &str) -> (tempfile::TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap_or_else(|e| panic!("no temp dir: {e}"));
    let game_dir = root.path().join("Game");
    std::fs::create_dir(&game_dir).unwrap_or_else(|e| panic!("no game dir: {e}"));
    let game_exe = game_dir.join(name);
    std::fs::copy(this_exe(), &game_exe).unwrap_or_else(|e| panic!("no copy: {e}"));
    (root, game_dir, game_exe)
}

fn this_exe_name() -> String {
    this_exe()
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[test]
fn the_snapshot_sees_this_test_with_its_image_start_time_and_session() {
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
    assert!(me.is_some_and(|p| p.session.is_some() && p.session == current_session()));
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

/// The logic is pinned with a fake OS in `poller.rs`; this checks that the
/// real bare pid list agrees with the real full list often enough for the
/// shortcut to work. Builds and other tests start processes all the time,
/// so it only asks for one poll answered from memory.
#[test]
fn the_real_poller_sometimes_answers_from_memory() {
    let mut poller = ProcessPoller::new();
    let mut answered_from_memory = false;
    for _ in 0..500 {
        let before = poller.full_lists();
        assert!(poller.poll().is_ok_and(|list| !list.is_empty()));
        if before > 0 && poller.full_lists() == before {
            answered_from_memory = true;
            break;
        }
    }
    assert!(answered_from_memory);
}

#[test]
fn a_tracked_tree_is_running_until_its_child_exits() {
    let mut tree = spawn_tree(&CHILD_SLEEP_MS.to_string());
    assert!(tree.live_count().unwrap_or(0) >= 1);
    assert!(
        tree.live_pids()
            .is_ok_and(|pids| pids.contains(&tree.root_pid()))
    );
    assert!(!tree.root_exited());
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
    let mut tree = spawn_tree(&format!("stub:{}", CHILD_SLEEP_MS * 2));
    assert!(eventually(|| tree.root_exited()));
    // The stub is gone; the copy it started still sleeps.
    assert!(tree.live_count().unwrap_or(0) >= 1);
    assert!(eventually(|| tree.live_count().ok() == Some(0)));
}

/// A game that starts a long-lived helper outside its folder (Steam via
/// `SteamAPI_RestartAppIfNecessary`, a tray helper): the tree stays busy,
/// but the game itself is gone.
#[test]
fn only_game_processes_of_the_tree_count_as_the_game() {
    let (_root, game_dir, game_exe) = game_folder(&this_exe_name());
    let plan = format!("also:{}|60000|{CHILD_SLEEP_MS}", this_exe().display());
    let mut tree = TrackedTree::spawn(&helper(&game_exe, &plan))
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    let game = InstallDirMatcher::new([&game_dir]);
    let mut poller = ProcessPoller::new();
    let mut game_count = |tree: &mut TrackedTree| {
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        tree.live_count_matching(&game, &list).unwrap_or(usize::MAX)
    };
    assert!(eventually(|| tree.live_count().unwrap_or(0) == 2));
    assert_eq!(game_count(&mut tree), 1);
    // The game exits; its helper outside the folder keeps running.
    assert!(eventually(|| game_count(&mut tree) == 0));
    assert_eq!(tree.live_count().unwrap_or(0), 1);
    tree.terminate();
    assert!(eventually(|| tree.live_count().ok() == Some(0)));
}

#[test]
fn dropping_the_tree_does_not_end_the_game() {
    let tree = spawn_tree(&CHILD_SLEEP_MS.to_string());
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
    let mut tree = spawn_tree("stub:60000");
    assert!(eventually(|| tree.root_exited()));
    assert!(tree.live_count().unwrap_or(0) >= 1);
    tree.terminate();
    assert!(eventually(|| tree.live_count().ok() == Some(0)));
}

#[test]
fn the_callers_command_is_not_changed_by_a_tracked_start() {
    let command = helper(&this_exe(), "100");
    let mut tree =
        TrackedTree::spawn(&command).unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    // The documented fallback: start the same command plainly. It must
    // run, not hang suspended.
    let mut command = command;
    let mut plain = command
        .spawn()
        .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
    let plain_ran = eventually(|| matches!(plain.try_wait(), Ok(Some(_))));
    if !plain_ran {
        let _ = plain.kill();
    }
    let _ = plain.wait();
    assert!(plain_ran);
    assert!(eventually(|| tree.root_exited()));
}

#[test]
fn a_game_is_found_by_its_install_folder_until_it_exits() {
    let (root, game_dir, game_exe) = game_folder(&this_exe_name());
    let other_dir = root.path().join("Gam");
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

#[cfg(windows)]
mod windows_only {
    use windows_sys::Win32::System::JobObjects::{
        JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    use super::super::windows::{breakaway_plan, outer_job, resume_first_thread, start_suspended};
    use super::*;

    #[test]
    fn the_job_lets_children_break_away_and_never_kills_on_close() {
        let mut tree = spawn_tree("100");
        let flags = tree.os_tree().limit_flags();
        assert!(flags & JOB_OBJECT_LIMIT_BREAKAWAY_OK != 0);
        assert!(flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE == 0);
        assert!(eventually(|| tree.root_exited()));
    }

    #[test]
    fn the_pid_list_of_the_job_grows_until_it_fits() {
        let plan = format!("also:{}|60000|60000", this_exe().display());
        let mut tree = spawn_tree(&plan);
        assert!(eventually(|| tree.live_count().unwrap_or(0) == 2));
        let mut small = tree
            .os_tree()
            .live_pids_starting_small()
            .unwrap_or_default();
        let mut normal = tree.live_pids().unwrap_or_default();
        small.sort_unstable();
        normal.sort_unstable();
        tree.terminate();
        assert_eq!(small.len(), 2);
        assert_eq!(small, normal);
    }

    #[test]
    fn the_outer_job_warning_follows_the_job_this_test_runs_in() {
        let mut tree = spawn_tree("100");
        let expected = breakaway_plan(outer_job()).game_dies_with_asobia;
        assert_eq!(tree.outer_job_kills_game(), expected);
        assert!(eventually(|| tree.root_exited()));
    }

    /// The child must not run before it is in the job, and must run once
    /// it is resumed. A second resume is refused: the thread was not
    /// suspended once any more.
    #[test]
    fn a_tracked_start_is_suspended_until_resumed_once() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("no temp dir: {e}"));
        let mark = dir.path().join("ran");
        let plan = format!("touch:{}|{CHILD_SLEEP_MS}", mark.display());
        let mut child = start_suspended(&helper(&this_exe(), &plan), false)
            .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
        thread::sleep(Duration::from_millis(500));
        let ran_while_suspended = mark.exists();
        let resumed = resume_first_thread(child.id());
        let ran = eventually(|| mark.exists());
        let resumed_again = resume_first_thread(child.id());
        let _ = child.kill();
        let _ = child.wait();
        assert!(!ran_while_suspended);
        assert!(resumed.is_ok() && ran);
        assert!(resumed_again.is_err());
    }
}

#[cfg(not(windows))]
mod linux_only {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// The kernel cuts the short name to 15 bytes, here inside a Cyrillic
    /// letter. The process must still be listed and counted.
    #[test]
    fn a_program_whose_short_name_is_cut_inside_a_letter_is_seen() {
        let (_root, game_dir, game_exe) = game_folder("игратестдлинная");
        let mut tree = TrackedTree::spawn(&helper(&game_exe, &CHILD_SLEEP_MS.to_string()))
            .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
        let pid = tree.root_pid();
        assert!(tree.live_count().unwrap_or(0) >= 1);
        let list = snapshot().unwrap_or_default();
        let game = InstallDirMatcher::new([&game_dir]);
        assert!(game.find(&list).iter().any(|hit| hit.process.pid == pid));
        assert!(eventually(|| tree.live_count().ok() == Some(0)));
    }

    /// A start script that `exec`s the game keeps its pid, parent, start
    /// time and (cut) short name; only the program file changes.
    #[test]
    fn a_script_that_execs_the_game_is_seen_as_the_game() {
        let root = tempfile::tempdir().unwrap_or_else(|e| panic!("no temp dir: {e}"));
        let game_dir = root.path().join("Game");
        std::fs::create_dir(&game_dir).unwrap_or_else(|e| panic!("no game dir: {e}"));
        let game_bin = game_dir.join("VeryLongGameName.x86_64");
        std::fs::copy("/bin/sleep", &game_bin).unwrap_or_else(|e| panic!("no copy: {e}"));
        let script = root.path().join("VeryLongGameName.sh");
        let text = format!("#!/bin/sh\nsleep 1\nexec '{}' 3\n", game_bin.display());
        std::fs::write(&script, text).unwrap_or_else(|e| panic!("no script: {e}"));
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .unwrap_or_else(|e| panic!("no permissions: {e}"));

        let mut child = Command::new(&script)
            .stdin(Stdio::null())
            .spawn()
            .unwrap_or_else(|e| panic!("could not start the script: {e}"));
        let pid = child.id();
        let game = InstallDirMatcher::new([&game_dir]);
        let mut poller = ProcessPoller::new();
        let mut matched = || {
            let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
            game.find(&list).iter().any(|hit| hit.process.pid == pid)
        };
        // Before the exec the process is the shell, outside the folder.
        assert!(!matched());
        // After it, well before the 15 s full-list limit.
        assert!(within(Duration::from_secs(3), &mut matched));
        let _ = child.wait();
    }

    /// An exited child that nobody reaped yet is a zombie: gone, though
    /// its pid still shows in `/proc`.
    #[test]
    fn an_exited_unreaped_game_is_gone_at_once() {
        let (_root, game_dir, game_exe) = game_folder(&this_exe_name());
        let mut child = helper(&game_exe, "300")
            .spawn()
            .unwrap_or_else(|e| panic!("could not start the helper: {e}"));
        let game = InstallDirMatcher::new([&game_dir]);
        let mut poller = ProcessPoller::new();
        let mut running = || {
            let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
            !game.find(&list).is_empty()
        };
        assert!(running());
        // Not reaped: `child.wait()` comes only at the end.
        assert!(within(Duration::from_secs(5), || !running()));
        let _ = child.wait();
    }
}
