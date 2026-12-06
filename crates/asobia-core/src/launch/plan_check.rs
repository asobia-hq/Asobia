//! Checking a provider's plan before anything runs.
//!
//! A plan is plugin data: whatever it names, the core would start or
//! watch. So every path in it must be a local absolute path
//! ([`HostPath::is_local_absolute`]: no network share, no device or
//! verbatim path, nothing relative or drive-relative, no `..`), a program
//! is never a drive root, and every folder to watch is one the process
//! matcher really uses (not a drive or file system root). Anything else is
//! [`LaunchError::PlanInvalid`].
//!
//! Then the caller's [`PlanGate`] admits the step, or not, and hands back
//! the step that runs: a store client command it built itself (its own
//! client program, arguments from the copy's checked id), or a `Spawn` of
//! a provider it trusts with one (games added by hand). A plugin's plan
//! can start nothing else.

use asobia_api::{CopyRecord, HostOs, HostPath, LaunchPlan, LaunchStep, TrackingHint};

use super::error::LaunchError;
use super::journal::Tracking;
use super::ports::{PlanGate, Watch};

/// What a plan becomes once checked: the step, how to follow it, what to
/// expect.
pub(super) struct Checked {
    pub step: LaunchStep,
    pub tracking: Tracking,
    pub watch: Watch,
    pub expect: asobia_api::LaunchExpectations,
}

/// Whether `path` names a drive or file system root (`C:\`, `C:\.`, `/`).
fn is_root(path: &HostPath, os: HostOs) -> bool {
    path.comparison_key(os)
        .split('/')
        .filter(|part| !part.is_empty())
        .count()
        <= usize::from(os == HostOs::Windows)
}

/// Whether `dir` is a folder the process matcher can watch: local,
/// absolute, and not a root (a root would match half the system, so the
/// matcher drops it). The same rule decides whether a "running" check
/// checks anything at all.
pub fn usable_dir(dir: &HostPath, os: HostOs) -> bool {
    dir.is_local_absolute(os) && !is_root(dir, os)
}

/// A program the core may start: local, absolute, not a root.
fn usable_program(path: &HostPath, os: HostOs) -> bool {
    path.is_local_absolute(os) && !is_root(path, os)
}

/// Checks `plan` for `copy` on a host running `os`.
pub(super) fn check_plan(
    plan: &LaunchPlan,
    copy: &CopyRecord,
    os: HostOs,
    gate: &dyn PlanGate,
) -> Result<Checked, LaunchError> {
    // v0.1 runs exactly one step of a kind it knows.
    let step = match plan.single_step() {
        Some(step @ (LaunchStep::Spawn { .. } | LaunchStep::ClientCommand { .. })) => step,
        _ => return Err(LaunchError::UnsupportedPlan),
    };
    match step {
        LaunchStep::Spawn { exe, cwd, .. } => {
            if !usable_program(exe, os) {
                return Err(LaunchError::PlanInvalid { what: "exe" });
            }
            if cwd.as_ref().is_some_and(|cwd| !cwd.is_local_absolute(os)) {
                return Err(LaunchError::PlanInvalid { what: "cwd" });
            }
        }
        LaunchStep::ClientCommand { client, .. } => {
            if !usable_program(client, os) {
                return Err(LaunchError::PlanInvalid { what: "client" });
            }
        }
        _ => return Err(LaunchError::UnsupportedPlan),
    }
    // From here on the step is the gate's, not the plan's.
    let step = gate
        .admit(step, copy)
        .map_err(|what| LaunchError::PlanInvalid { what })?;
    let (tracking, watch) = match (&step, &plan.tracking) {
        // The tree is the game; the copy's folder is the fallback for a
        // stub that hands over, if it is one the matcher can watch (a
        // game in a drive root has none).
        (LaunchStep::Spawn { .. }, TrackingHint::ProcessTree) => {
            let dirs = copy
                .install
                .installation()
                .map(|i| i.dir.clone())
                .filter(|dir| usable_dir(dir, os))
                .into_iter()
                .collect();
            (
                Tracking::ProcessTree,
                Watch {
                    dirs,
                    exclude: Vec::new(),
                },
            )
        }
        (_, TrackingHint::InstallDir { dirs, exclude }) => {
            // The caller's own reading of the game's folder, when it has one (the same
            // reading it admitted the step from), wins over the plan's word.
            let dirs = &gate.tracking_dirs(copy).unwrap_or_else(|| dirs.clone());
            if dirs.is_empty() || dirs.iter().any(|dir| !usable_dir(dir, os)) {
                return Err(LaunchError::PlanInvalid {
                    what: "tracking dir",
                });
            }
            (
                Tracking::InstallDir,
                Watch {
                    dirs: dirs.clone(),
                    exclude: exclude.clone(),
                },
            )
        }
        // A store client's own tree is never the game; an unknown kind
        // follows nothing.
        _ => return Err(LaunchError::UnsupportedPlan),
    };
    Ok(Checked {
        step,
        tracking,
        watch,
        expect: plan.expect.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_and_foreign_paths_are_not_usable_folders() {
        let w = HostOs::Windows;
        let ok = |p: &str| usable_dir(&HostPath::new(p), w);
        assert!(ok(r"C:\Games\Game"));
        assert!(ok("c:/games/game"));
        for bad in [
            r"C:\",
            "C:/",
            r"C:\.",
            r"C:\\",
            "C:",
            "C:Games",
            r"Games\Game",
            r"\\server\share\Game",
            r"\\?\C:\Games",
            r"\\.\C:\Games",
            r"C:\Games\..\Windows",
            "",
        ] {
            assert!(!ok(bad), "{bad}");
        }
        let l = HostOs::Linux;
        assert!(usable_dir(&HostPath::new("/srv/games/x"), l));
        for bad in ["/", "//", "/.", "games/x", "//server/share"] {
            assert!(!usable_dir(&HostPath::new(bad), l), "{bad}");
        }
    }
}
