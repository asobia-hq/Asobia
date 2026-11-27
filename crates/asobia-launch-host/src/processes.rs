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
use std::time::{Duration, Instant, SystemTime};

/// The least time between two looks when a wait comes back early: a game
/// whose helper processes come and go all the time must not make the
/// tracker list the processes over and over while it plays.
pub const MIN_LOOK_GAP: Duration = Duration::from_millis(500);

use asobia_api::{HostPath, LaunchStep};
use asobia_core::launch::{
    Clock, PortError, PortErrorKind, Processes, Sample, Tracker, TreeSample, Watch,
};
use asobia_platform::processes::{
    InstallDirMatcher, LaunchArgs, LaunchEnv, LaunchSpec, ProcessError, ProcessPoller, TrackedTree,
};

use crate::describe;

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
            counted: Vec::new(),
            looked: Instant::now(),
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
    /// The processes the last look counted as the game (pid, start time):
    /// what [`Tracker::wait`] waits on.
    counted: Vec<(u32, Option<SystemTime>)>,
    /// When the last look was taken.
    looked: Instant,
}

impl Tracker for OsTracker {
    fn sample(&mut self) -> Result<Sample, PortError> {
        self.looked = Instant::now();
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
        let hits = self.matcher.find(&processes);
        let outside: Vec<_> = hits
            .iter()
            .filter(|hit| !tree_pids.contains(&hit.process.pid))
            .collect();
        let in_dirs = outside.len();
        self.counted = outside
            .iter()
            .map(|hit| (hit.process.pid, hit.process.started))
            .collect();
        let tree = if self.follow_tree {
            // A tree process the poll has not listed yet counts: ending a
            // session late is harmless, ending it early is not.
            let live: Vec<(u32, Option<SystemTime>)> = tree_pids
                .iter()
                .filter_map(|pid| {
                    let named = processes.iter().find(|p| p.pid == *pid);
                    named
                        .is_none_or(|p| !self.matcher.is_excluded(&p.exe_name))
                        .then(|| (*pid, named.and_then(|p| p.started)))
                })
                .collect();
            let count = live.len();
            self.counted.extend(live);
            Some(TreeSample {
                live: count,
                all_live: tree_pids.len(),
                root_exited: self.tree.root_exited(),
            })
        } else {
            None
        };
        Ok(Sample { tree, in_dirs })
    }

    /// Waits on the processes the last look counted: an exit wakes it at
    /// once, so the grace period starts when the game ends, not up to a
    /// poll later. The look after it decides; a wrong wake only costs a
    /// look. Real time, not `clock`: this is the system's tracker.
    fn wait(&mut self, clock: &dyn Clock, most: Duration) {
        if self.counted.is_empty() {
            clock.sleep(most);
            return;
        }
        if asobia_platform::processes::wait_for_exit(&self.counted, most) {
            let gap = MIN_LOOK_GAP.min(most);
            let since = self.looked.elapsed();
            if since < gap {
                std::thread::sleep(gap - since);
            }
        }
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

/// Whether a store client runs now (read-only; nothing is ended): a process whose program
/// lies in the client's folder `dir`, or, wherever it runs from, one in this session named
/// like one of `names` (letter case aside on Windows). The second half also catches a client
/// whose program path the OS hides (an elevated one) or that runs from another copy. Errs
/// towards "runs": a process list that cannot be read is an error, which callers take as
/// "runs". The error carries no path.
pub fn client_running(dir: &HostPath, names: &[&str]) -> Result<bool, String> {
    let processes = asobia_platform::processes::snapshot().map_err(|e| describe(&e))?;
    let in_dir = InstallDirMatcher::new([path(dir)]).or_by_name_when_hidden(names);
    if !in_dir.find(&processes).is_empty() {
        return Ok(true);
    }
    let session = asobia_platform::processes::current_session();
    let windows = asobia_platform::host_os() == asobia_api::HostOs::Windows;
    Ok(processes.iter().any(|process| {
        let name = process.exe_name.to_string_lossy();
        session.is_some()
            && process.session == session
            && names.iter().any(|wanted| {
                if windows {
                    wanted.eq_ignore_ascii_case(&name)
                } else {
                    *wanted == name
                }
            })
    }))
}
