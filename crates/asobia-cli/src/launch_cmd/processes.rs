//! The core's process ports on top of `asobia-platform::processes`.
//!
//! - a [`LaunchStep::Spawn`] starts the program as a `TrackedTree` (a Job
//!   Object on Windows) and reports the tree and the install folder;
//! - a [`LaunchStep::ClientCommand`] starts the store client's program the
//!   same way, but reports only the install folder: the client may hand
//!   the request to a running copy of itself and exit, or keep running
//!   for hours, and its tree is never the game.
//!
//! Nothing here ends a process.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::path::PathBuf;

use asobia_api::{HostPath, LaunchStep};
use asobia_core::launch::{
    PortError, PortErrorKind, Processes, Sample, Tracker, TreeSample, Watch,
};
use asobia_platform::processes::{
    InstallDirMatcher, LaunchArgs, LaunchEnv, LaunchSpec, ProcessError, ProcessPoller, TrackedTree,
};

use crate::outcome::describe;

/// The processes of this computer.
pub struct OsProcesses;

impl Processes for OsProcesses {
    fn running_in(&mut self, watch: &Watch) -> Result<bool, PortError> {
        if watch.dirs.is_empty() {
            return Ok(false);
        }
        let processes = asobia_platform::processes::snapshot().map_err(port_error)?;
        Ok(!matcher(watch).find(&processes).is_empty())
    }

    fn start(&mut self, step: &LaunchStep, watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        let (spec, follow_tree) = match step {
            LaunchStep::Spawn { exe, args, cwd } => {
                let spec = LaunchSpec {
                    program: path(exe),
                    args: LaunchArgs::List(args.iter().map(OsString::from).collect()),
                    env: LaunchEnv::Inherit(Vec::new()),
                    current_dir: cwd.as_ref().map(path),
                };
                (spec, true)
            }
            LaunchStep::ClientCommand { client, args } => (
                LaunchSpec::new(path(client), args.iter().map(OsString::from)),
                false,
            ),
            _ => {
                return Err(PortError::failed(
                    "this kind of launch step is not supported",
                ));
            }
        };
        let tree = TrackedTree::spawn(&spec).map_err(port_error)?;
        Ok(Box::new(OsTracker {
            tree,
            follow_tree,
            poller: ProcessPoller::new(),
            matcher: matcher(watch),
        }))
    }
}

/// Follows one started step.
struct OsTracker {
    /// Kept for a client command too, so its process is not left
    /// unreaped; never reported then.
    tree: TrackedTree,
    follow_tree: bool,
    poller: ProcessPoller,
    matcher: InstallDirMatcher,
}

impl Tracker for OsTracker {
    fn sample(&mut self) -> Result<Sample, PortError> {
        let processes = self.poller.poll().map_err(port_error)?.to_vec();
        let tree_pids: BTreeSet<u32> = if self.follow_tree {
            self.tree
                .live_pids()
                .map_err(port_error)?
                .into_iter()
                .collect()
        } else {
            BTreeSet::new()
        };
        let in_dirs = self
            .matcher
            .find(&processes)
            .iter()
            .filter(|hit| !tree_pids.contains(&hit.process.pid))
            .count();
        let tree = if self.follow_tree {
            // A tree process the poll has not listed yet counts: ending a
            // session late is harmless, ending it early is not.
            let live = tree_pids
                .iter()
                .filter(|pid| {
                    let named = processes.iter().find(|p| p.pid == **pid);
                    named.is_none_or(|p| !self.matcher.is_excluded(&p.exe_name))
                })
                .count();
            Some(TreeSample {
                live,
                all_live: tree_pids.len(),
                root_exited: self.tree.root_exited(),
            })
        } else {
            None
        };
        Ok(Sample { tree, in_dirs })
    }
}

fn matcher(watch: &Watch) -> InstallDirMatcher {
    InstallDirMatcher::new(watch.dirs.iter().map(path)).excluding(watch.exclude.iter())
}

fn path(host: &HostPath) -> PathBuf {
    PathBuf::from(host.as_str())
}

fn port_error(err: ProcessError) -> PortError {
    let kind = match err {
        ProcessError::NeedsElevation => PortErrorKind::NeedsElevation,
        _ => PortErrorKind::Failed,
    };
    // Process errors never hold paths or names (`docs/spec/processes.md`).
    PortError::new(kind, describe(&err))
}
