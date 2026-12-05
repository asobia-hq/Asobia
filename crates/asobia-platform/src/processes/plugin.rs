//! A plugin's process: one of Asobia's own helper programs that serves a
//! provider over its standard input and output (`docs/spec/plugins.md`).
//!
//! Unlike a game ([`TrackedTree`](super::TrackedTree)), a plugin is held on
//! a short leash:
//!
//! - **Windows:** it starts suspended without a console window, goes into
//!   its own Job Object and only then runs. The job ends it when Asobia
//!   closes the job (on purpose, or because the daemon exited or crashed:
//!   `KILL_ON_JOB_CLOSE`), allows **one** process (the plugin cannot start
//!   another program: everything goes through the host), caps the memory of
//!   the whole job, and lets a crash end it at once instead of waiting on
//!   Windows Error Reporting (`DIE_ON_UNHANDLED_EXCEPTION`).
//! - **Linux:** it leads its own process group; killing it kills the group.
//!   There is no memory or process limit yet.
//!
//! Its standard input and output are pipes to the daemon; its error output
//! goes nowhere (the daemon's log never takes text from a plugin).

use std::ffi::OsString;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use super::{ProcessError, os};

/// The memory one plugin may use, all of its job together (Windows). The
/// Steam provider reads Steam's `appinfo.vdf` whole (capped at 512 MiB),
/// and the protocol carries it as base64: room for both, with margin.
pub const PLUGIN_MEMORY_LIMIT: usize = 2 * 1024 * 1024 * 1024;

/// A running plugin.
pub struct PluginProcess {
    child: Child,
    job: os::PluginJob,
    /// Set once the child was waited for: its pid may belong to someone
    /// else afterwards, so nothing is killed by pid any more.
    reaped: bool,
}

/// The daemon's ends of the plugin's standard input and output.
pub struct PluginPipes {
    pub input: ChildStdin,
    pub output: ChildStdout,
}

impl PluginProcess {
    /// Starts `program` (an absolute path) with `args`, in the program's
    /// folder, with Asobia's own environment.
    pub fn spawn(
        program: &Path,
        args: &[OsString],
        memory_limit: usize,
    ) -> Result<(Self, PluginPipes), ProcessError> {
        if !program.is_absolute() {
            return Err(ProcessError::Spawn(std::io::ErrorKind::InvalidInput.into()));
        }
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if let Some(folder) = program.parent() {
            command.current_dir(folder);
        }
        let (mut child, job) = os::spawn_plugin(&mut command, memory_limit)?;
        let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
            // Cannot happen with piped streams; end it rather than hold a
            // process nobody can talk to.
            job.kill();
            let _ = child.kill();
            let _ = child.wait();
            return Err(ProcessError::Spawn(std::io::Error::other(
                "the plugin's pipes were not made",
            )));
        };
        let process = Self {
            child,
            job,
            reaped: false,
        };
        Ok((process, PluginPipes { input, output }))
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether it has ended (and is reaped).
    pub fn has_exited(&mut self) -> bool {
        if self.reaped {
            return true;
        }
        if matches!(self.child.try_wait(), Ok(Some(_))) {
            self.reaped = true;
        }
        self.reaped
    }

    /// Waits up to `within` for it to end by itself; true if it did.
    pub fn wait_timeout(&mut self, within: Duration) -> bool {
        let until = Instant::now() + within;
        loop {
            if self.has_exited() {
                return true;
            }
            if Instant::now() >= until {
                return false;
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    /// Ends it now, with anything it started, and reaps it.
    pub fn kill(&mut self) {
        if !self.reaped {
            self.job.kill();
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        self.reaped = true;
    }
}

impl Drop for PluginProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

impl std::fmt::Debug for PluginProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PluginProcess")
            .field("pid", &self.child.id())
            .field("reaped", &self.reaped)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Read, Write};

    use super::*;

    /// A program from the system that copies matching lines of its input
    /// to its output, and the arguments that make it match every line.
    fn echo_program() -> (std::path::PathBuf, Vec<OsString>) {
        if cfg!(windows) {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let findstr = Path::new(&root).join("System32").join("findstr.exe");
            (findstr, vec!["/r".into(), "^".into()])
        } else {
            ("/bin/cat".into(), Vec::new())
        }
    }

    #[test]
    fn it_talks_through_its_pipes_and_ends_with_its_input() {
        let (program, args) = echo_program();
        let (mut process, pipes) = PluginProcess::spawn(&program, &args, PLUGIN_MEMORY_LIMIT)
            .unwrap_or_else(|e| panic!("{e}"));
        let PluginPipes { mut input, output } = pipes;
        input.write_all(b"hello plugin\n").unwrap();
        drop(input);
        let mut line = String::new();
        BufReader::new(output).read_line(&mut line).unwrap();
        assert_eq!(line.trim_end(), "hello plugin");
        assert!(process.wait_timeout(Duration::from_secs(10)));
    }

    #[test]
    fn kill_ends_a_plugin_that_waits_for_ever() {
        let (program, args) = echo_program();
        let (mut process, pipes) = PluginProcess::spawn(&program, &args, PLUGIN_MEMORY_LIMIT)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(
            !process.wait_timeout(Duration::from_millis(100)),
            "it waits for input"
        );
        process.kill();
        assert!(process.has_exited());
        // Its output closed with it.
        let mut rest = Vec::new();
        let mut output = pipes.output;
        assert_eq!(output.read_to_end(&mut rest).unwrap_or(0), 0);
    }

    #[test]
    fn a_relative_program_is_refused() {
        assert!(PluginProcess::spawn(Path::new("plugin"), &[], PLUGIN_MEMORY_LIMIT).is_err());
    }

    /// The job allows one process: a plugin cannot start another program.
    #[cfg(windows)]
    #[test]
    fn a_plugin_cannot_start_another_program() {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let cmd = Path::new(&root).join("System32").join("cmd.exe");
        let args: Vec<OsString> = vec!["/d".into(), "/c".into(), "cmd /d /c echo inner".into()];
        let (mut process, pipes) = PluginProcess::spawn(&cmd, &args, PLUGIN_MEMORY_LIMIT)
            .unwrap_or_else(|e| panic!("{e}"));
        drop(pipes.input);
        let mut out = String::new();
        let mut output = pipes.output;
        let _ = output.read_to_string(&mut out);
        assert!(process.wait_timeout(Duration::from_secs(10)));
        assert!(!out.contains("inner"), "the inner program ran: {out:?}");
    }
}
