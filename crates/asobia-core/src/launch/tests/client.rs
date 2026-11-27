//! What the store client says while the game has not shown up (a refusal,
//! a question, a cold start), and how soon an exit is told.

use asobia_api::{ClientRefusal, ClientSays};

use super::fakes::{World, folder_between, tree_for};
use super::{Launch, client_plan, secs, spawn_plan};
use crate::launch::{LaunchError, Note, SessionState, SnapshotKind};

/// The author's first real Steam launch that failed: the account signed in
/// to Steam did not own the game, Steam said so at once, and the launch
/// waited five minutes for nothing. Now the refusal ends it at once.
#[test]
fn a_refusal_of_the_store_client_ends_the_wait_at_once() {
    let world = World::new(folder_between(10_000, 10_000));
    let mut launch = Launch::new(world, client_plan());
    launch.words = vec![(
        2,
        ClientSays::Refused {
            reason: ClientRefusal::NotOwned,
        },
    )];
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(
        out.report.error,
        Some(LaunchError::StoreRefused {
            reason: ClientRefusal::NotOwned
        })
    );
    // Heard at the second look, two seconds after the step.
    let failed_at = out
        .report
        .journal
        .iter()
        .find(|e| matches!(e.note, Note::Failed(_)))
        .map(|e| e.after)
        .unwrap();
    assert!(failed_at <= secs(3), "{failed_at:?}");
    // Nothing ran: no "after" snapshot, nothing that may still run.
    assert!(!out.report.game_may_still_run);
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    assert_eq!(out.world.db.borrow().rows[0].played_s, 0);
}

/// A read of the client's words that fails is tried again: a refusal
/// after two failed reads still ends the wait at once (red team,
/// 27.11.2026: one failure used to turn the words off for the launch).
#[test]
fn a_failed_read_of_the_client_is_tried_again() {
    let world = World::new(folder_between(10_000, 10_000));
    let mut launch = Launch::new(world, client_plan());
    launch.words = vec![(
        1,
        ClientSays::Refused {
            reason: ClientRefusal::NotOwned,
        },
    )];
    launch.failing_reads = 2;
    let out = launch.run();
    assert_eq!(
        out.report.error,
        Some(LaunchError::StoreRefused {
            reason: ClientRefusal::NotOwned
        })
    );
}

/// A question in the client's own window (a launch option, a cloud
/// conflict) holds the start timeout: the user may take minutes.
#[test]
fn a_question_of_the_store_client_holds_the_start_timeout() {
    // The client asks at once; the user answers after 20 minutes, and the
    // game shows up a minute later.
    let world = World::new(folder_between(1_260, 1_500));
    let mut launch = Launch::new(world, client_plan());
    launch.words = vec![(1, ClientSays::Asking), (601, ClientSays::Started)];
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished, "{:?}", out.report);
    assert!(out.has_note(|n| *n == Note::Client(ClientSays::Asking)));
    assert!(out.has_note(|n| *n == Note::Client(ClientSays::Started)));
    let played = out.report.played;
    assert!(played >= secs(238) && played <= secs(242), "{played:?}");

    // Without the client's words the same launch gives up after 300 s.
    let world = World::new(folder_between(1_260, 1_500));
    let out = Launch::new(world, client_plan()).run();
    assert_eq!(out.error_key(), Some("launch.game_not_seen"));
}

/// A cold store client: it says nothing for a while, then works on the
/// launch (an update, the cloud); each word starts the wait again.
#[test]
fn a_store_client_at_work_keeps_the_wait_going() {
    // Words at 290 s and 580 s; the game shows up at 800 s.
    let world = World::new(folder_between(800, 900));
    let mut launch = Launch::new(world, client_plan());
    launch.words = vec![(146, ClientSays::Working), (291, ClientSays::Working)];
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished, "{:?}", out.report);
}

/// The client said it started the game, but nothing shows up in the game's
/// folders: the game runs from elsewhere, or closed at once. That is told
/// after a minute, not five, and says the client started it.
#[test]
fn a_game_the_store_client_started_but_never_seen_is_told_soon() {
    let world = World::new(folder_between(10_000, 10_000));
    let mut launch = Launch::new(world, client_plan());
    launch.words = vec![(3, ClientSays::Started)];
    let out = launch.run();
    assert_eq!(
        out.report.error,
        Some(LaunchError::GameNotSeen {
            client_started: true
        })
    );
    assert!(out.report.game_may_still_run);
    let failed_at = out
        .report
        .journal
        .iter()
        .find(|e| matches!(e.note, Note::Failed(_)))
        .map(|e| e.after)
        .unwrap();
    assert!(
        failed_at >= secs(64) && failed_at <= secs(67),
        "{failed_at:?}"
    );
}

/// A program we start has no client to hear: the provider is not asked.
#[test]
fn a_spawned_game_hears_no_client() {
    let mut launch = Launch::new(World::new(tree_for(30)), spawn_plan());
    launch.words = vec![(
        1,
        ClientSays::Refused {
            reason: ClientRefusal::Other,
        },
    )];
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(!out.has_note(|n| matches!(n, Note::Client(_))));
}

/// A tracker that wakes when a process of the game ends lets the grace
/// start at the exit, not at the next poll; the looks during the grace come
/// every half second, so the exit is told 4 s after it happened.
#[test]
fn an_exit_the_tracker_can_wait_for_is_told_sooner() {
    let world = World::new(tree_for(601));
    world.game.borrow_mut().ends_at = Some(secs(601));
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    let started = out.world.game.borrow().started_at.unwrap();
    let exited_at = out
        .report
        .journal
        .iter()
        .find(|e| e.note == Note::Exited)
        .map(|e| e.after)
        .unwrap()
        .saturating_sub(started);
    assert_eq!(exited_at, secs(605), "{exited_at:?}");

    // Without it: the exit is seen at the next poll (602 s), then the grace.
    let out = Launch::new(World::new(tree_for(601)), spawn_plan()).run();
    let started = out.world.game.borrow().started_at.unwrap();
    let exited_at = out
        .report
        .journal
        .iter()
        .find(|e| e.note == Note::Exited)
        .map(|e| e.after)
        .unwrap()
        .saturating_sub(started);
    assert_eq!(exited_at, secs(606), "{exited_at:?}");
}

/// No save rules: the pipeline neither waits for files nor tries a copy
/// after the game.
#[test]
fn without_save_rules_the_end_does_not_wait_for_files() {
    let world = World::new(tree_for(60));
    world.vault.borrow_mut().has_rules = false;
    let mut launch = Launch::new(world, spawn_plan());
    launch.options.pre_snapshot = crate::launch::PreSnapshot::Skip;
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| *n == Note::NoSavePaths));
    assert_eq!(out.world.vault.borrow().fingerprints, 0);
    assert!(out.report.after.is_none());
}
