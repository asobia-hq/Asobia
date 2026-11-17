//! A process we start, followed together with everything it starts.

use std::process::{Child, Command, Stdio};

use super::{InstallDirMatcher, ProcessError, ProcessInfo, os};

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
/// A tree can hold more than the game: Steam started by the game's
/// `SteamAPI_RestartAppIfNecessary`, crash handlers, tray helpers. They
/// can outlive the game for hours. The session should therefore end when
/// no *game* process is alive: [`live_count_matching`] counts only the
/// processes inside the install folders.
///
/// [`live_count_matching`]: Self::live_count_matching
pub struct TrackedTree {
    root: Child,
    tree: os::Tree,
}

impl TrackedTree {
    /// Starts a copy of `command` and begins following its tree.
    ///
    /// The copy takes the program, the arguments, the environment changes
    /// (`env`, `env_remove`) and the working folder of `command`; `command`
    /// itself is not changed and can still be used, for example to start
    /// the program plainly when this call fails. Not copied, because
    /// `Command` does not tell: `env_clear`, standard streams and Windows
    /// creation flags.
    ///
    /// The standard streams of the game are closed (connected to nothing):
    /// a game must not hold the daemon's pipes. Capturing a game's output,
    /// if ever needed, will be a separate call.
    ///
    /// On Windows, if the process cannot be put into the job, it is ended
    /// before it ran and the call fails; the caller can then start it
    /// without a tree and follow it by its install folder instead. A
    /// program that asks for administrator rights fails with
    /// [`ProcessError::NeedsElevation`].
    pub fn spawn(command: &Command) -> Result<Self, ProcessError> {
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

    /// Whether Windows will end the game when Asobia exits, because Asobia
    /// itself runs in a job that kills its processes on close (some
    /// terminals and IDEs do this) and that job does not let children
    /// leave. Asobia does not try to escape such a job; the core should
    /// warn the user instead. Always `false` on Linux.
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

    /// How many processes of the tree are alive now and belong to the game
    /// by `game`'s rules (inside the install folders, not excluded, or
    /// matched by name when their path is hidden). `processes` is a recent
    /// [`ProcessPoller`](super::ProcessPoller) answer; a tree process that
    /// started after it is counted from the next poll on.
    pub fn live_count_matching(
        &mut self,
        game: &InstallDirMatcher,
        processes: &[ProcessInfo],
    ) -> Result<usize, ProcessError> {
        let mut alive = self.live_pids()?;
        alive.sort_unstable();
        let count = game
            .find(processes)
            .iter()
            .filter(|hit| alive.binary_search(&hit.process.pid).is_ok())
            .count();
        Ok(count)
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

/// A fresh command with the program, arguments, environment changes and
/// working folder of `command`, and the standard streams closed.
pub(super) fn own_command(command: &Command) -> Command {
    let mut own = Command::new(command.get_program());
    own.args(command.get_args());
    for (key, value) in command.get_envs() {
        match value {
            Some(value) => own.env(key, value),
            None => own.env_remove(key),
        };
    }
    if let Some(dir) = command.get_current_dir() {
        own.current_dir(dir);
    }
    own.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    own
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_own_command_copies_program_arguments_environment_and_folder() {
        let mut command = Command::new("game");
        command
            .args(["-a", "b"])
            .env("SET_ME", "1")
            .env_remove("DROP_ME")
            .current_dir("dir");
        let own = own_command(&command);
        assert_eq!(own.get_program(), "game");
        assert!(own.get_args().eq(["-a", "b"]));
        let envs: Vec<_> = own.get_envs().collect();
        assert!(envs.contains(&("SET_ME".as_ref(), Some("1".as_ref()))));
        assert!(envs.contains(&("DROP_ME".as_ref(), None)));
        assert_eq!(own.get_current_dir(), Some("dir".as_ref()));
    }
}
