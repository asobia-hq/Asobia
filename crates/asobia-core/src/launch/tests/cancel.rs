//! Cancelling is honest: it never ends the game, it says what it did not
//! do, and once the game has exited it only cuts the wait short.

use super::fakes::{Happening, World, folder_between, tree_for};
use super::{Launch, client_plan, secs, spawn_plan};
use crate::launch::{Note, SessionState, SnapshotKind};

#[test]
fn cancelled_before_the_start_nothing_starts() {
    let launch = Launch::new(World::new(tree_for(30)), spawn_plan());
    launch.cancel.cancel();
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Cancelled);
    assert_eq!(
        out.states(),
        [SessionState::Preparing, SessionState::Cancelled]
    );
    assert!(out.world.snapshots().is_empty());
    assert!(!out.report.game_may_still_run);
    assert!(out.has_note(|n| *n == Note::CancelRequested));
}

#[test]
fn cancelled_while_the_game_runs_it_keeps_running_and_no_after_snapshot_is_taken() {
    let world = World::new(tree_for(3600));
    world.clock.at(secs(120), Happening::Cancel);
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Cancelled);
    assert!(out.report.game_may_still_run);
    // Only the "before" snapshot: an "after" one while the game may still
    // write would not be a safe state.
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    // The play time so far is kept.
    let played = out.world.db.borrow().rows[0].played_s;
    assert!((118..=122).contains(&played), "{played}");
    assert_eq!(out.report.error, None);
}

#[test]
fn cancelled_while_waiting_for_a_store_game() {
    let world = World::new(folder_between(10_000, 10_100));
    world.clock.at(secs(30), Happening::Cancel);
    let out = Launch::new(world, client_plan()).run();
    assert_eq!(out.report.state, SessionState::Cancelled);
    assert!(
        out.report.game_may_still_run,
        "the client may still start it"
    );
    assert!(
        out.world.clock.elapsed() < secs(40),
        "stopped waiting at once"
    );
}

#[test]
fn cancelled_after_the_exit_the_after_snapshot_is_still_taken() {
    let world = World::new(tree_for(60));
    // The files keep changing for long after the exit; the user stops
    // while the pipeline waits for them.
    world.vault.borrow_mut().changing_until = Some(secs(10_000));
    world.clock.at(secs(70), Happening::Cancel);
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| *n == Note::CancelAfterExit));
    assert!(out.report.after.is_some());
    assert!(!out.report.game_may_still_run);
    assert!(
        out.world.clock.elapsed() < secs(80),
        "the wait was cut short"
    );
}
