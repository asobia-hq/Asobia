//! A process we start, followed together with everything it starts.

use std::process::Child;

use super::{InstallDirMatcher, LaunchSpec, ProcessError, ProcessInfo, os};

/// A process started by Asobia and the tree of processes it starts.
///
/// - **Windows:** the first process is created suspended, put into a new
///   Job Object, and only then let run. Everything it starts lands in the
///   same job, so nothing escapes the count, also when the first process
///   is a launcher stub that starts the real game and exits. A child that
///   asks to leave the job (`CREATE_BREAKAWAY_FROM_JOB`) may; it is then
///   not counted.
/// - **Linux:** the first process leads a new process group. Children
///   stay in it unless they leave on purpose (`setsid`).
///
/// Dropping a `TrackedTree`, closing Asobia or Asobia crashing never ends
/// the processes through this tree: the Job Object has no "kill on close"
/// limit, and the process group gets no signal. See
/// [`outer_job_kills_game`](Self::outer_job_kills_game) for the one case
/// where Windows itself would end the game with Asobia.
///
/// The tree only counts processes. It sets no priority and no affinity:
/// touching a running game risks its anti-cheat.
///
/// Whether the game's session is still alive is
/// [`live_count_for_session`](Self::live_count_for_session), not "the tree
/// is not empty": a game can start Steam or a tray helper that outlives it
/// for hours.
pub struct TrackedTree {
    root: Child,
    tree: os::Tree,
}

impl TrackedTree {
    /// Starts `spec` and begins following its tree.
    ///
    /// The game's standard streams are closed (connected to nothing).
    ///
    /// On Windows, if the process cannot be put into the job, it is ended
    /// before it ran and the call fails; the caller can then start it
    /// without a tree and follow it by its install folder instead. A
    /// program that asks for administrator rights fails with
    /// [`ProcessError::NeedsElevation`].
    pub fn spawn(spec: &LaunchSpec) -> Result<Self, ProcessError> {
        let (root, tree) = os::spawn_tracked(spec)?;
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

    /// Whether Windows will end this game when Asobia exits, because
    /// Asobia runs in a job that kills its processes on close and that job
    /// did not let the game leave. Asobia does not try to escape such a
    /// job; the core should warn the user. Always `false` on Linux. To ask
    /// before a launch, see [`outer_job_kills_games`](super::outer_job_kills_games).
    pub fn outer_job_kills_game(&self) -> bool {
        self.tree.outer_job_kills_game()
    }

    /// The pids of the processes of the tree that are alive now, the first
    /// one included. Empty means the whole tree has exited.
    pub fn live_pids(&mut self) -> Result<Vec<u32>, ProcessError> {
        self.tree.live_pids(&mut self.root)
    }

    /// How many processes of the tree are alive now, the first one
    /// included, whatever they are.
    pub fn live_count(&mut self) -> Result<usize, ProcessError> {
        Ok(self.live_pids()?.len())
    }

    /// How many processes keep the game's session alive. The session ends
    /// when this is zero (after the grace period). Counted are:
    ///
    /// - every process of the tree whose exe name is not on `game`'s
    ///   exclude list. The tree may run the game from outside its folder
    ///   (a stub starting `javaw`, `dotnet`, DOSBox or Wine), so being in
    ///   the tree is enough. What the core knows to outlive games (store
    ///   clients like `steam.exe`, crash handlers, redistributable
    ///   installers) belongs on the exclude list;
    /// - every other process `game` matches (by folder, or by name when
    ///   hidden), for parts of the game started outside the tree.
    ///
    /// `processes` is a recent [`ProcessPoller`](super::ProcessPoller)
    /// answer. A tree process missing from it (started after the poll) is
    /// counted: ending a session late is harmless, ending it early is not.
    pub fn live_count_for_session(
        &mut self,
        game: &InstallDirMatcher,
        processes: &[ProcessInfo],
    ) -> Result<usize, ProcessError> {
        let mut tree = self.live_pids()?;
        tree.sort_unstable();
        let in_tree = |pid: u32| tree.binary_search(&pid).is_ok();
        let tree_count = tree
            .iter()
            .filter(|&&pid| {
                let named = processes.iter().find(|p| p.pid == pid);
                named.is_none_or(|p| !game.is_excluded(&p.exe_name))
            })
            .count();
        let outside_count = game
            .find(processes)
            .iter()
            .filter(|hit| !in_tree(hit.process.pid))
            .count();
        Ok(tree_count + outside_count)
    }

    /// Ends every process of the tree. Only for tests.
    #[cfg(test)]
    pub(super) fn terminate(&mut self) {
        self.tree.terminate();
        let _ = self.root.wait();
    }

    /// The tree's OS part. Only for the Windows tests of the job.
    #[cfg(all(test, windows))]
    pub(super) fn os_tree(&self) -> &os::Tree {
        &self.tree
    }
}

impl std::fmt::Debug for TrackedTree {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TrackedTree")
            .field("root_pid", &self.root.id())
            .field("outer_job_kills_game", &self.outer_job_kills_game())
            .finish()
    }
}
