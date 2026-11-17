//! A process we start, followed together with everything it starts.

use std::process::{Child, Command};

use super::{ProcessError, os};

/// A process started by Asobia and the tree of processes it starts.
///
/// - **Windows:** the first process is created suspended, put into a new
///   Job Object, and only then let run. Everything it starts lands in the
///   same job, so nothing escapes the count, also when the first process
///   is a launcher stub that starts the real game and exits.
/// - **Linux:** the first process leads a new process group. Children
///   stay in it unless they leave on purpose (`setsid`).
///
/// Dropping a `TrackedTree`, closing Asobia or Asobia crashing never ends
/// the processes: the Job Object has no "kill on close" limit, and the
/// process group gets no signal. The game outlives the launcher.
///
/// The tree only counts processes. It sets no limits, no priority and no
/// affinity: touching a running game risks its anti-cheat.
pub struct TrackedTree {
    root: Child,
    tree: os::Tree,
}

impl TrackedTree {
    /// Starts `command` and begins following its tree.
    ///
    /// On Windows this sets the creation flags of `command` to
    /// `CREATE_SUSPENDED`, replacing flags set before. On Linux it sets the
    /// process group. If the process cannot be put into the job, it is
    /// ended before it ran and the call fails; the caller can then start it
    /// without a tree and follow it by its install folder instead.
    pub fn spawn(command: &mut Command) -> Result<Self, ProcessError> {
        let (root, tree) = os::spawn_tracked(command)?;
        Ok(Self { root, tree })
    }

    /// The pid of the first process.
    pub fn root_pid(&self) -> u32 {
        self.root.id()
    }

    /// Whether the first process has exited. A launcher stub exits within
    /// seconds while its children keep running; [`live_count`] still sees
    /// them.
    ///
    /// [`live_count`]: Self::live_count
    pub fn root_exited(&mut self) -> bool {
        matches!(self.root.try_wait(), Ok(Some(_)))
    }

    /// How many processes of the tree are alive now, the first one
    /// included. Zero means the whole tree has exited.
    pub fn live_count(&mut self) -> Result<usize, ProcessError> {
        self.tree.live_count(&mut self.root)
    }

    /// Ends every process of the tree. Only for tests.
    #[cfg(test)]
    pub(super) fn terminate(&mut self) {
        self.tree.terminate();
        let _ = self.root.wait();
    }
}

impl std::fmt::Debug for TrackedTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackedTree")
            .field("root_pid", &self.root.id())
            .finish()
    }
}
