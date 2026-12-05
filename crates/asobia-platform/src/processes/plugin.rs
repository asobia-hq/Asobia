//! A plugin's process: one of Asobia's own helper programs that serves a
//! provider over its standard input and output (`docs/spec/plugins.md`).
//!
//! Unlike a game ([`TrackedTree`](super::TrackedTree)), a plugin is held on
//! a short leash:
//!
//! - **Windows:** it is created inside its own Job Object (the job is an
//!   attribute of the creation, so it never runs or waits outside it),
//!   without a console window and without the "app starting" cursor, and
//!   inherits only its two pipe ends. The job ends it when Asobia closes the
//!   job (on purpose, or because the daemon exited or crashed:
//!   `KILL_ON_JOB_CLOSE`), allows **one** process (the plugin cannot start
//!   another program with `CreateProcess`), caps the memory of the whole
//!   job, and lets a crash end it at once (`DIE_ON_UNHANDLED_EXCEPTION`).
//! - **Linux:** it leads its own process group; killing it kills the group.
//!   The leader is not reaped before the group is killed, so the group id
//!   cannot be someone else's. No memory or process limit yet.
//!
//! **What this does not do:** contain a hostile program. A plugin still
//! runs with the user's rights: it can read files itself, and ask the
//! system to start a program for it (WMI on Windows, `setsid` and a double
//! fork on Linux). The job contains crashes and runaway children, not
//! intent. An OS sandbox is stage 2 (`docs/spec/plugins.md`).
//!
//! Its standard input and output are pipes to the daemon; its error output
//! goes nowhere (the daemon's log never takes text from a plugin).
//! [`PluginProcess::kill`] never waits.

use std::ffi::OsString;
use std::io::{Read, Write};
use std::path::Path;
use std::time::Duration;

use super::{ProcessError, os};

/// The memory one plugin may use, all of its job together (Windows). The
/// Steam provider reads Steam's appinfo whole (at most 128 MiB through
/// the host), and the protocol carries it as base64: room for both, with
/// margin.
pub const PLUGIN_MEMORY_LIMIT: usize = 1024 * 1024 * 1024;

/// A running plugin.
pub struct PluginProcess {
    child: os::PluginChild,
}

/// The daemon's ends of the plugin's standard input and output.
pub struct PluginPipes {
    pub input: Box<dyn Write + Send>,
    pub output: Box<dyn Read + Send>,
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
        let (child, input, output) =
            os::spawn_plugin(program, args, program.parent(), memory_limit)?;
        let pipes = PluginPipes {
            input: Box::new(input),
            output: Box::new(output),
        };
        Ok((Self { child }, pipes))
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Whether it has ended.
    pub fn has_exited(&mut self) -> bool {
        self.child.wait(Duration::ZERO)
    }

    /// Waits up to `within` for it to end by itself; true if it did.
    pub fn wait_timeout(&mut self, within: Duration) -> bool {
        self.child.wait(within)
    }

    /// Ends it now, with anything it started that stayed in its job or
    /// group. Never waits.
    pub fn kill(&mut self) {
        self.child.kill();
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
        let asked = std::time::Instant::now();
        process.kill();
        assert!(
            asked.elapsed() < Duration::from_millis(500),
            "kill does not wait"
        );
        assert!(process.wait_timeout(Duration::from_secs(5)));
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
