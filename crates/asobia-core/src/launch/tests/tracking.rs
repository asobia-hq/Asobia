//! Following the game: the tree, the install folder, the launcher stub,
//! restarts, failed looks.

use std::time::Duration;

use asobia_api::LaunchStep;

use super::fakes::{World, folder_between, tree_for};
use super::{GAME_DIR, Launch, client_plan, secs, spawn_plan};
use crate::launch::{
    NEVER_THE_GAME, Note, PortError, Sample, SessionState, SnapshotKind, TreeSample,
};

#[test]
fn a_game_we_start_runs_until_its_tree_is_gone() {
    let out = Launch::new(World::new(tree_for(600)), spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert_eq!(
        out.states(),
        [
            SessionState::Preparing,
            SessionState::Starting,
            SessionState::WaitingProcess,
            SessionState::Running,
            SessionState::Exiting,
            SessionState::Finalizing,
            SessionState::Finished,
        ]
    );
    // 600 s, give or take the last poll interval.
    let played = out.report.played;
    assert!(played >= secs(598) && played <= secs(602), "{played:?}");
    assert!(out.report.after.is_some());
    // The fallback folder and the core's own exclusions are watched.
    let watch = out.world.game.borrow().last_watch.clone().unwrap();
    assert_eq!(watch.dirs[0].as_str(), GAME_DIR);
    for name in NEVER_THE_GAME {
        assert!(watch.exclude.iter().any(|e| e == name), "{name}");
    }
}

#[test]
fn a_restart_within_the_grace_keeps_the_session() {
    // Gone for 2 s at 100 s (a settings restart), then runs to 200 s.
    let world = World::new(|t: Duration| {
        let gap = t >= secs(100) && t < secs(102);
        let alive = t < secs(200) && !gap;
        Ok(Sample {
            tree: Some(TreeSample {
                live: usize::from(alive),
                root_exited: t >= secs(100),
            }),
            in_dirs: 0,
        })
    });
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| *n == Note::CameBack));
    let states = out.states();
    let running = states
        .iter()
        .filter(|s| **s == SessionState::Running)
        .count();
    assert_eq!(running, 2, "{states:?}");
    assert_eq!(out.world.db.borrow().rows.len(), 1, "one session, not two");
    // One "after" snapshot, after the real exit.
    let snaps = out.world.snapshots();
    assert_eq!(
        snaps
            .iter()
            .filter(|(k, _)| *k == SnapshotKind::PostExit)
            .count(),
        1
    );
}

#[test]
fn a_launcher_stub_hands_over_to_the_install_folder() {
    // The stub runs 2 s and leaves its tree empty; the real game shows up
    // in the folder 8 s after the start and runs for 5 minutes.
    let world = World::new(|t: Duration| {
        let stub = t < secs(2);
        Ok(Sample {
            tree: Some(TreeSample {
                live: usize::from(stub),
                root_exited: !stub,
            }),
            in_dirs: usize::from(t >= secs(8) && t < secs(308)),
        })
    });
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| *n == Note::SwitchedToInstallDir));
    assert_eq!(
        out.states(),
        [
            SessionState::Preparing,
            SessionState::Starting,
            SessionState::WaitingProcess,
            SessionState::Running,
            SessionState::WaitingProcess,
            SessionState::Running,
            SessionState::Exiting,
            SessionState::Finalizing,
            SessionState::Finished,
        ]
    );
    // The wait for the hand-off is not play time; the game's 300 s are.
    let played = out.report.played;
    assert!(played >= secs(300) && played <= secs(306), "{played:?}");
    // The notice reached the events too.
    assert!(out.events.iter().any(|e| e.name() == "session.notice"));
}

#[test]
fn a_store_client_launch_waits_for_the_game_in_its_folder() {
    // Steam shows an update for 40 s, then the game runs 10 minutes.
    let out = Launch::new(World::new(folder_between(40, 640)), client_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    let step = out.world.game.borrow().last_step.clone().unwrap();
    assert!(matches!(step, LaunchStep::ClientCommand { .. }));
    let played = out.report.played;
    assert!(played >= secs(598) && played <= secs(602), "{played:?}");
    assert!(out.report.after.is_some());
}

#[test]
fn a_store_game_that_never_shows_up_fails_without_an_after_snapshot() {
    let out = Launch::new(World::new(folder_between(10_000, 10_001)), client_plan()).run();
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(out.error_key(), Some("launch.game_not_seen"));
    assert!(
        out.report.game_may_still_run,
        "the client may still start it"
    );
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    assert_eq!(out.world.db.borrow().rows[0].played_s, 0);
    // It waited the plan's start timeout, not less.
    assert!(out.world.clock.elapsed() >= secs(300));
}

#[test]
fn a_program_that_exits_at_once_still_gets_its_after_snapshot() {
    // Ran for less than one poll: the first look finds the tree empty.
    let out = Launch::new(World::new(tree_for(0)), spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.report.after.is_some());
}

#[test]
fn a_poll_that_fails_is_not_an_exit() {
    // Every look between 50 s and 80 s fails; the game runs to 120 s.
    let world = World::new(|t: Duration| {
        if t >= secs(50) && t < secs(80) {
            return Err(PortError::failed("the process list is busy"));
        }
        tree_for(120)(t)
    });
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    let failures = out
        .report
        .journal
        .iter()
        .filter(|e| matches!(e.note, Note::PollFailed { .. }))
        .count();
    assert_eq!(failures, 1, "written once per run of failures");
    // No exit while looks failed, and the failed span is not play time.
    let exited_at = out
        .report
        .journal
        .iter()
        .find(|e| e.note == Note::Exited)
        .map(|e| e.after)
        .unwrap();
    assert!(exited_at >= secs(120));
    let played = out.report.played;
    assert!(played >= secs(86) && played <= secs(92), "{played:?}");
}

#[test]
fn tracking_that_never_comes_back_gives_up_without_an_after_snapshot() {
    let world = World::new(|t: Duration| {
        if t >= secs(60) {
            return Err(PortError::failed("access denied"));
        }
        tree_for(10_000)(t)
    });
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(out.error_key(), Some("launch.tracking_lost"));
    assert!(out.report.game_may_still_run);
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    let played = out.world.db.borrow().rows[0].played_s;
    assert!((58..=62).contains(&played), "{played}");
}
