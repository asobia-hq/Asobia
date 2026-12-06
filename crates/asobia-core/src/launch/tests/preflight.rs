//! Checks before anything happens: the lock, the plan, "already running".

use asobia_api::{HostPath, LaunchPlan, LaunchStep, ProviderError, TrackingHint};

use super::fakes::{World, tree_for};
use super::{Launch, client_plan, spawn_plan};
use crate::launch::{LaunchError, SessionState};

/// What every refused launch shares: refused while preparing, nothing
/// started, no snapshot, no session.
fn assert_refused_early(out: &super::Outcome, key: &str) {
    assert_eq!(out.report.state, SessionState::Failed);
    assert_eq!(out.error_key(), Some(key));
    assert_eq!(
        out.states(),
        [SessionState::Preparing, SessionState::Failed]
    );
    assert!(
        out.world.snapshots().is_empty(),
        "{key}: a snapshot was taken"
    );
    assert!(
        out.world.db.borrow().rows.is_empty(),
        "{key}: a session was opened"
    );
}

#[test]
fn a_running_game_is_not_launched_again() {
    let world = World::new(tree_for(30));
    world.game.borrow_mut().already_running = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_refused_early(&out, "launch.already_running");
}

#[test]
fn a_game_another_launch_holds_is_not_launched() {
    let world = World::new(tree_for(30));
    world.db.borrow_mut().locked_elsewhere = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_refused_early(&out, "launch.already_running");
    // The lock of the other launch was not taken away.
    assert!(out.world.db.borrow().locked_elsewhere);

    let world = World::new(tree_for(30));
    world.db.borrow_mut().lock_fails = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_refused_early(&out, "launch.preflight_failed");
}

#[test]
fn no_plan_no_launch() {
    let mut launch = Launch::new(World::new(tree_for(30)), spawn_plan());
    launch.plan = Err(ProviderError::NotLaunchable);
    let out = launch.run();
    assert_refused_early(&out, "launch.no_plan");
    assert_eq!(
        out.report.error,
        Some(LaunchError::NoPlan {
            cause: ProviderError::NotLaunchable
        })
    );
}

#[test]
fn plans_this_version_cannot_run_are_refused_before_any_snapshot() {
    let mut unknown_step = spawn_plan();
    unknown_step.steps = vec![LaunchStep::Unknown];
    let mut two_steps = spawn_plan();
    two_steps.steps.push(two_steps.steps[0].clone());
    let mut no_steps = spawn_plan();
    no_steps.steps.clear();
    let mut unknown_tracking = spawn_plan();
    unknown_tracking.tracking = TrackingHint::Unknown;
    let mut client_tree = client_plan();
    client_tree.tracking = TrackingHint::ProcessTree;
    for plan in [
        unknown_step,
        two_steps,
        no_steps,
        unknown_tracking,
        client_tree,
    ] {
        let out = Launch::new(World::new(tree_for(30)), plan).run();
        assert_refused_early(&out, "launch.unsupported_plan");
    }
}

fn with_exe(exe: &str) -> LaunchPlan {
    let mut plan = spawn_plan();
    plan.steps = vec![LaunchStep::Spawn {
        exe: HostPath::new(exe),
        args: Vec::new(),
        cwd: None,
    }];
    plan
}

fn with_client(client: &str) -> LaunchPlan {
    let mut plan = client_plan();
    plan.steps = vec![LaunchStep::ClientCommand {
        client: HostPath::new(client),
        args: vec!["/c".to_owned(), "calc".to_owned()],
    }];
    plan
}

fn with_dirs(dirs: &[&str]) -> LaunchPlan {
    let mut plan = client_plan();
    plan.tracking = TrackingHint::InstallDir {
        dirs: dirs.iter().map(|d| HostPath::new(*d)).collect(),
        exclude: Vec::new(),
    };
    plan
}

/// Red team M5 and L6: a plan is plugin data, and every path in it is
/// checked before anything runs or is watched.
#[test]
fn m5_plans_that_name_unusable_paths_are_refused_before_any_snapshot() {
    let mut cwd_share = spawn_plan();
    cwd_share.steps = vec![LaunchStep::Spawn {
        exe: HostPath::new(r"C:\Games\Fake\game.exe"),
        args: Vec::new(),
        cwd: Some(HostPath::new(r"\\attacker\share")),
    }];
    let cases = [
        (with_exe(r"\\attacker\share\game.exe"), "exe"),
        (with_exe("game.exe"), "exe"),
        (with_exe(r"bin\game.exe"), "exe"),
        (with_exe(r"C:game.exe"), "exe"),
        (with_exe(r"\\?\C:\Games\game.exe"), "exe"),
        (with_exe(r"\\.\pipe\game"), "exe"),
        (with_exe(r"C:\Games\..\Windows\System32\cmd.exe"), "exe"),
        (with_exe(r"C:\"), "exe"),
        (cwd_share, "cwd"),
        (with_client("cmd.exe"), "client"),
        (with_client(r"\\attacker\share\steam.exe"), "client"),
        (with_dirs(&[]), "tracking dir"),
        (with_dirs(&["Games"]), "tracking dir"),
        (with_dirs(&[r"C:Games"]), "tracking dir"),
        (with_dirs(&[r"C:\"]), "tracking dir"),
        (
            with_dirs(&[r"C:\Games\Fake", r"\\attacker\share"]),
            "tracking dir",
        ),
        (with_dirs(&[r"\\?\C:\Games\Fake"]), "tracking dir"),
    ];
    for (plan, what) in cases {
        let out = Launch::new(World::new(tree_for(30)), plan).run();
        assert_refused_early(&out, "launch.plan_invalid");
        assert_eq!(out.report.error, Some(LaunchError::PlanInvalid { what }));
    }
}

/// Red team L6: a game whose program sits in a drive root has no folder to
/// watch; it is followed by its tree alone, and its "already running"
/// check has nothing to look at (never half the system).
#[test]
fn l6_a_game_in_a_drive_root_is_followed_by_its_tree_only() {
    let mut launch = Launch::new(World::new(tree_for(60)), with_exe(r"C:\game.exe"));
    launch.copy.install = asobia_api::InstallState::Installed(asobia_api::Installation {
        library: HostPath::new(r"C:\"),
        dir: HostPath::new(r"C:\"),
        size_bytes: None,
        build: None,
    });
    let out = launch.run();
    assert_eq!(out.report.state, SessionState::Finished);
    let watch = out.world.game.borrow().last_watch.clone().unwrap();
    assert!(watch.dirs.is_empty(), "a drive root is never watched");
}

#[test]
fn every_error_has_its_own_code_in_the_launch_range() {
    let errors = [
        LaunchError::AlreadyRunning,
        LaunchError::NoPlan {
            cause: ProviderError::Unsupported,
        },
        LaunchError::UnsupportedPlan,
        LaunchError::Preflight {
            message: String::new(),
        },
        LaunchError::UnknownSavePaths,
        LaunchError::PreSnapshotIncomplete { snapshot: None },
        LaunchError::PreSnapshotFailed {
            message: String::new(),
        },
        LaunchError::SessionStore {
            message: String::new(),
        },
        LaunchError::SpawnFailed {
            message: String::new(),
        },
        LaunchError::NeedsElevation,
        LaunchError::GameNotSeen {
            client_started: false,
        },
        LaunchError::TrackingLost,
        LaunchError::PostSnapshotFailed {
            message: String::new(),
        },
        LaunchError::PlanInvalid { what: "exe" },
        LaunchError::PlanChanged { what: "command" },
        LaunchError::StoreRefused {
            reason: asobia_api::ClientRefusal::NotOwned,
        },
    ];
    let mut codes: Vec<i32> = errors.iter().map(LaunchError::code).collect();
    let mut keys: Vec<&str> = errors.iter().map(LaunchError::key).collect();
    assert!(codes.iter().all(|c| (3001..4000).contains(c)));
    assert!(keys.iter().all(|k| k.starts_with("launch.")));
    codes.dedup();
    keys.sort_unstable();
    keys.dedup();
    assert_eq!(codes.len(), errors.len());
    assert_eq!(keys.len(), errors.len());
    // The spec's table lists every code with its key.
    let spec = include_str!("../../../../../docs/spec/launch.md");
    for error in &errors {
        let row = format!("| {} | `{}` |", error.code(), error.key());
        assert!(spec.contains(&row), "docs/spec/launch.md lacks {row}");
    }
}
