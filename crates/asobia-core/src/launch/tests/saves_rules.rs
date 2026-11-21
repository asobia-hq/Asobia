//! The rules where a mistake loses saves (`docs/spec/launch.md`,
//! "Invariants"). Each test names the invariant it checks.

use super::fakes::{Happening, World, tree_for};
use super::{Launch, secs, spawn_plan};
use crate::launch::{Comparison, Note, PreSnapshot, SessionState, SnapshotKind, Stage};

/// L1: no "before" snapshot, no launch: whichever kind it was to be.
#[test]
fn l1_a_failed_before_snapshot_means_no_launch() {
    for kind in [SnapshotKind::PreLaunch, SnapshotKind::ExternalChange] {
        let world = World::new(tree_for(30));
        if kind == SnapshotKind::ExternalChange {
            // An earlier launch left a snapshot; the files changed since.
            Launch::new(world.clone(), spawn_plan()).run();
            world.vault.borrow_mut().version += 1;
        }
        let before = world.snapshots();
        let sessions = world.db.borrow().rows.len();
        world.vault.borrow_mut().failing.push(kind);
        let out = Launch::new(world, spawn_plan()).run();
        assert_eq!(out.report.state, SessionState::Failed, "{kind:?}");
        assert_eq!(out.error_key(), Some("launch.pre_snapshot_failed"));
        assert_eq!(out.world.game.borrow().started, 0);
        assert_eq!(out.world.snapshots(), before, "nothing half written");
        assert_eq!(
            out.world.db.borrow().rows.len(),
            sessions,
            "no session for a launch that never ran"
        );
    }
}

/// L1: an incomplete "before" snapshot stops the launch, unless the user
/// allowed it. A snapshot that was written is kept and named.
#[test]
fn l1_an_incomplete_before_snapshot_stops_the_launch_unless_allowed() {
    // The scan already says incomplete: nothing is written.
    let world = World::new(tree_for(30));
    world.vault.borrow_mut().scan_incomplete = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.error_key(), Some("launch.pre_snapshot_incomplete"));
    assert!(out.world.snapshots().is_empty());
    assert_eq!(out.world.game.borrow().started, 0);

    // A file was busy while read: the snapshot is written, says it is
    // incomplete, is kept, and the game does not start.
    let world = World::new(tree_for(30));
    world.vault.borrow_mut().reads_incomplete = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.error_key(), Some("launch.pre_snapshot_incomplete"));
    let kept = out.world.vault.borrow().snapshots[0].id;
    assert_eq!(
        out.report.error,
        Some(crate::launch::LaunchError::PreSnapshotIncomplete {
            snapshot: Some(kept)
        })
    );
    assert_eq!(out.world.game.borrow().started, 0);

    // Allowed: the launch goes on, and the journal says the snapshot is
    // incomplete.
    let world = World::new(tree_for(30));
    world.vault.borrow_mut().scan_incomplete = true;
    let mut launch = Launch::new(world, spawn_plan());
    launch.options.pre_snapshot = PreSnapshot::AllowIncomplete;
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.report.before.is_some_and(|b| !b.complete));
    assert!(out.has_note(|n| matches!(n, Note::SnapshotIncomplete(_))));
}

/// L1: launching without a snapshot only on explicit request, and it is
/// written down.
#[test]
fn l1_launching_without_a_snapshot_needs_the_flag_and_is_journaled() {
    let world = World::new(tree_for(30));
    world.vault.borrow_mut().has_rules = false;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.error_key(), Some("launch.unknown_save_paths"));
    assert_eq!(out.world.game.borrow().started, 0);

    let world = World::new(tree_for(30));
    world.vault.borrow_mut().has_rules = false;
    let mut launch = Launch::new(world, spawn_plan());
    launch.options.pre_snapshot = PreSnapshot::Skip;
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.report.before.is_none());
    assert!(out.has_note(|n| matches!(n, Note::PreSnapshotSkipped)));
    assert!(out.has_note(|n| matches!(n, Note::NoSavePaths)));

    // With rules, Skip still takes the "after" snapshot.
    let mut launch = Launch::new(World::new(tree_for(30)), spawn_plan());
    launch.options.pre_snapshot = PreSnapshot::Skip;
    let out = launch.run();
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PostExit, 1)]);
}

/// L2: files changed since the last state Asobia knows get an
/// `external_change` snapshot before the launch; unchanged files get a
/// plain `pre_launch`. Exactly one "before" snapshot per launch.
#[test]
fn l2_files_changed_outside_get_an_external_change_snapshot() {
    let world = World::new(tree_for(30));
    let out = Launch::new(world.clone(), spawn_plan()).run();
    assert_eq!(
        out.world.snapshots(),
        [(SnapshotKind::PreLaunch, 1), (SnapshotKind::PostExit, 1)]
    );
    assert!(out.has_note(|n| *n == Note::Compared(Comparison::NoSnapshot)));

    // Unchanged since the last snapshot.
    let out = Launch::new(world.clone(), spawn_plan()).run();
    assert!(out.has_note(|n| *n == Note::Compared(Comparison::Same)));
    assert_eq!(
        out.report.before.map(|b| b.kind),
        Some(SnapshotKind::PreLaunch)
    );

    // A cloud sync changed the files between two launches.
    world.vault.borrow_mut().version = 7;
    let out = Launch::new(world.clone(), spawn_plan()).run();
    let before = out.report.before.map(|b| b.kind);
    assert_eq!(before, Some(SnapshotKind::ExternalChange));
    let snapshots = out.world.snapshots();
    assert_eq!(
        snapshots[snapshots.len() - 2],
        (SnapshotKind::ExternalChange, 7)
    );
    let befores = snapshots
        .iter()
        .filter(|(k, _)| *k != SnapshotKind::PostExit)
        .count();
    assert_eq!(befores, 3, "one before snapshot per launch: {snapshots:?}");
}

/// L2: a comparison that cannot be made still gets a "before" snapshot.
#[test]
fn l2_when_the_comparison_fails_a_before_snapshot_is_still_taken() {
    let world = World::new(tree_for(30));
    world.vault.borrow_mut().compare_fails = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert_eq!(
        out.report.before.map(|b| b.kind),
        Some(SnapshotKind::PreLaunch)
    );
    assert!(out.has_note(|n| matches!(n, Note::CompareFailed { .. })));
}

/// L3: after the exit, the pipeline waits the grace period with no game
/// process, then until the files stop changing, and only then takes the
/// "after" snapshot, which holds what the game wrote last.
#[test]
fn l3_the_after_snapshot_waits_for_the_grace_and_for_quiet_files() {
    let world = World::new(tree_for(30));
    // The game keeps writing for 6 s after its last process is gone.
    world.vault.borrow_mut().changing_until = Some(secs(30 + 4 + 6));
    world.clock.at(secs(20), Happening::WriteSaves);
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    let vault = out.world.vault.borrow();
    let after = vault.snapshots.last().unwrap();
    assert_eq!(after.kind, SnapshotKind::PostExit);
    assert_eq!(
        after.version, vault.version,
        "the last write is in the snapshot"
    );
    let started = out.world.game.borrow().started_at.unwrap();
    let gone = started + secs(30);
    assert!(
        after.at >= gone + secs(4),
        "taken before the grace was over"
    );
    // The last write is seen at the last look before 40 s (39 s); the
    // files must then stay the same for the quiet time.
    assert!(
        after.at >= secs(39) + secs(2),
        "taken before the files were quiet"
    );
    assert!(out.has_note(|n| matches!(n, Note::Settled)));
}

/// L3: files that never stop changing are snapshotted after the limit, and
/// the journal says so.
#[test]
fn l3_files_that_never_settle_are_snapshotted_after_the_limit() {
    let world = World::new(tree_for(10));
    world.vault.borrow_mut().changing_until = Some(secs(100_000));
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| matches!(n, Note::SettleTimedOut)));
    let vault = out.world.vault.borrow();
    let after = vault.snapshots.last().unwrap();
    let exit_seen = out
        .report
        .journal
        .iter()
        .find(|e| e.note == Note::Exited)
        .map(|e| e.after)
        .unwrap();
    assert!(after.at <= exit_seen + secs(31), "waited too long");
    assert!(vault.fingerprints >= 30);
}

/// L4: a failing "after" snapshot loses nothing: the session is closed
/// with its play time, the "before" snapshot stays, nothing half written
/// is left, and the launch says it failed.
#[test]
fn l4_a_failed_after_snapshot_keeps_the_session_and_the_before_snapshot() {
    let world = World::new(tree_for(120));
    world
        .vault
        .borrow_mut()
        .failing
        .push(SnapshotKind::PostExit);
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(out.error_key(), Some("launch.post_snapshot_failed"));
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    let db = out.world.db.borrow();
    assert!(db.rows[0].played_s >= 118, "{:?}", db.rows[0]);
    assert!(out.report.before.is_some());
    let failed_in = out
        .report
        .journal
        .iter()
        .find(|e| matches!(e.note, Note::Failed(_)))
        .map(|e| e.stage);
    assert_eq!(failed_in, Some(Stage::Notify));
}

/// L4: a failure to start leaves the "before" snapshot and a closed
/// zero-length session, and takes no "after" snapshot (nothing ran).
#[test]
fn l4_a_failed_start_leaves_the_before_snapshot_and_a_closed_session() {
    let world = World::new(tree_for(30));
    world.game.borrow_mut().start_error = Some(crate::launch::PortError::failed("no such file"));
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.error_key(), Some("launch.spawn_failed"));
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
    let db = out.world.db.borrow();
    assert_eq!(db.rows.len(), 1);
    assert_eq!(db.rows[0].played_s, 0);
    assert_eq!(
        out.states(),
        [
            SessionState::Preparing,
            SessionState::Starting,
            SessionState::Failed
        ]
    );
}

/// L4: a session that cannot be opened stops the launch before anything
/// starts; the "before" snapshot stays.
#[test]
fn l4_a_session_that_cannot_be_recorded_starts_nothing() {
    let world = World::new(tree_for(30));
    world.db.borrow_mut().start_fails = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.error_key(), Some("launch.session_store_failed"));
    assert_eq!(out.world.game.borrow().started, 0);
    assert_eq!(out.world.snapshots(), [(SnapshotKind::PreLaunch, 1)]);
}
