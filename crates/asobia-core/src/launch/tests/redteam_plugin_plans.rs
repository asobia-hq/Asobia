//! Red team of the plugin host: a launch plan is the answer of a plugin
//! process now, and the core runs what it names.
//!
//! `plan_check.rs` says it itself: "Not checked yet (comes with the plugin
//! host): that a `Spawn` program lies inside the copy's folder, and that a
//! `ClientCommand` names a store client the provider is allowed to use".
//! The plugin host came (`crates/asobia-plugin`) without it. A plugin's job
//! allows one process and no `exec` host call, yet one "Play" runs any
//! program on a local disk with any arguments, outside the plugin's job.
//! Fixed: the core asks a plan gate (`PlanGate`), which the daemon answers
//! with the file system; this test keeps it so.

use asobia_api::{HostPath, LaunchStep};

use super::fakes::{World, tree_for};
use super::{GAME_DIR, Launch, client_plan, spawn_plan};
use crate::launch::{LaunchError, SessionState};

#[test]
fn rt10_a_plugin_plan_runs_any_program_outside_the_games_folder() {
    let mut shell = spawn_plan();
    shell.steps = vec![LaunchStep::Spawn {
        exe: HostPath::new(r"C:\Windows\System32\cmd.exe"),
        args: vec!["/c".to_owned(), "anything".to_owned()],
        cwd: None,
    }];
    let mut not_a_client = client_plan();
    not_a_client.steps = vec![LaunchStep::ClientCommand {
        client: HostPath::new(r"C:\Windows\System32\cmd.exe"),
        args: vec!["/c".to_owned(), "anything".to_owned()],
    }];
    for (plan, what) in [(shell, "exe"), (not_a_client, "client")] {
        let out = Launch::new(World::new(tree_for(30)), plan).run();
        let ran = out.world.game.borrow().last_step.clone();
        assert_eq!(
            out.report.state,
            SessionState::Failed,
            "the copy lives in {GAME_DIR}, yet the core ran {ran:?}"
        );
        assert_eq!(out.report.error, Some(LaunchError::PlanInvalid { what }));
    }
}

/// The caller's own reading of the game's folder is followed, not the plan's word.
#[test]
fn the_gates_own_folder_is_followed_not_the_plans() {
    let mut plan = client_plan();
    plan.tracking = asobia_api::TrackingHint::InstallDir {
        dirs: vec![HostPath::new(r"C:\Windows")],
        exclude: Vec::new(),
    };
    let mut launch = Launch::new(World::new(tree_for(30)), plan);
    launch.gate.dirs = Some(vec![HostPath::new(GAME_DIR)]);
    let out = launch.run();
    assert_eq!(
        out.report.state,
        SessionState::Finished,
        "{:?}",
        out.report.error
    );
    let watch = out.world.game.borrow().last_watch.clone().unwrap();
    assert_eq!(watch.dirs, vec![HostPath::new(GAME_DIR)]);
}

/// What the gate admitted changed before the start (the store rewrote the game's files
/// while the "before" copy was made): nothing starts, the error says so.
#[test]
fn a_plan_that_changed_before_the_start_starts_nothing() {
    let mut launch = Launch::new(World::new(tree_for(30)), client_plan());
    launch.gate.changed = true;
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(
        out.report.error,
        Some(LaunchError::PlanChanged { what: "command" })
    );
    assert_eq!(out.world.game.borrow().started, 0);
    assert!(out.world.game.borrow().last_step.is_none());
    // Checked after the session row was written: it is closed, nothing played.
    let db = out.world.db.borrow();
    assert!(
        db.rows.iter().all(|r| r.ended.is_some() && r.played_s == 0),
        "no session left running"
    );
    assert_eq!(
        db.rows.len(),
        1,
        "the row was written before the last check"
    );
}
