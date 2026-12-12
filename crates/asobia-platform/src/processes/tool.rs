//! An outside tool's process: a program Asobia did not write and runs as a
//! program of its own (the first one is legendary, `docs/spec/legendary.md`),
//! with its output read back.
//!
//! Like a plugin ([`PluginProcess`](super::PluginProcess)), a tool is held
//! on a leash, but a looser one, since a tool is a real program with real
//! work to do:
//!
//! - **Windows:** it is created inside its own Job Object (no moment outside
//!   it), without a console window and without the "app starting" cursor.
//!   The job ends every process in it when Asobia closes the job (on
//!   purpose, or because the daemon exited or crashed: `KILL_ON_JOB_CLOSE`),
//!   allows at most [`ToolLimits::processes`] processes at once (legendary is
//!   a PyInstaller program: a starter and the program, and its downloads run
//!   in worker processes), caps the memory of the whole job, and lets a
//!   crash end it at once. It inherits exactly its two output pipes; its
//!   input is none.
//! - **Linux:** it leads its own process group; killing it kills the group.
//!   No memory or process limit yet.
//!
//! **Its environment** is Asobia's own with the caller's changes: a value
//! sets a variable, `None` removes it (on Windows names compare without
//! case, as Windows does).
//!
//! **What this does not do:** contain a hostile program. A tool runs with
//! the user's rights. The job contains crashes and runaway children, not
//! intent.
//!
//! [`ToolProcess::kill`] never waits.

use std::ffi::OsString;
use std::io::Read;
use std::path::PathBuf;
use std::time::Duration;

use super::{ProcessError, os};

/// What one run of a tool may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ToolLimits {
    /// Processes at once in its job, itself included (Windows). At least 1.
    pub processes: u32,
    /// Memory of its whole job, in bytes (Windows).
    pub memory: usize,
}

/// Everything a tool's start needs. Plain data.
#[derive(Clone, PartialEq, Eq)]
pub struct ToolSpec {
    /// An absolute path.
    pub program: PathBuf,
    pub args: Vec<OsString>,
    /// Changes to Asobia's own environment: a value sets, `None` removes.
    pub env: Vec<(OsString, Option<OsString>)>,
    /// The working folder, or `None` for the program's own folder.
    pub current_dir: Option<PathBuf>,
    pub limits: ToolLimits,
}

// Not derived: the program, the folder, the arguments and the environment
// may hold user paths.
impl std::fmt::Debug for ToolSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolSpec")
            .field("args", &self.args.len())
            .field("env", &self.env.len())
            .field("current_dir", &self.current_dir.is_some())
            .field("limits", &self.limits)
            .finish()
    }
}

/// The daemon's ends of a tool's standard output and error output.
pub struct ToolOutputs {
    pub stdout: Box<dyn Read + Send>,
    pub stderr: Box<dyn Read + Send>,
}

/// A running tool.
pub struct ToolProcess {
    child: os::PluginChild,
}

impl ToolProcess {
    /// Starts the tool; see the module docs.
    pub fn spawn(spec: &ToolSpec) -> Result<(Self, ToolOutputs), ProcessError> {
        if !spec.program.is_absolute() || spec.limits.processes == 0 {
            return Err(ProcessError::Spawn(std::io::ErrorKind::InvalidInput.into()));
        }
        let dir = spec
            .current_dir
            .as_deref()
            .or_else(|| spec.program.parent());
        let (child, stdout, stderr) = os::spawn_tool(
            &spec.program,
            &spec.args,
            &spec.env,
            dir,
            spec.limits.processes,
            spec.limits.memory,
        )?;
        let outputs = ToolOutputs {
            stdout: Box::new(stdout),
            stderr: Box::new(stderr),
        };
        Ok((Self { child }, outputs))
    }

    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// Waits up to `within` for the tool (the program started, not its
    /// children) to end; its exit code once it has. A code the OS could not
    /// tell is `-1`.
    pub fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
        if self.child.wait(within) {
            Some(self.child.exit_code().unwrap_or(-1))
        } else {
            None
        }
    }

    /// Ends it now, with anything it started that stayed in its job or
    /// group. Never waits.
    pub fn kill(&mut self) {
        self.child.kill();
    }
}

impl Drop for ToolProcess {
    fn drop(&mut self) {
        self.kill();
    }
}

impl std::fmt::Debug for ToolProcess {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolProcess")
            .field("pid", &self.child.id())
            .finish()
    }
}

/// Asobia's own environment with `changes` applied, in the order the OS
/// keeps it (Windows: names without case, sorted; Linux: as they came).
pub(super) fn environment(changes: &[(OsString, Option<OsString>)]) -> Vec<(OsString, OsString)> {
    let same = |a: &OsString, b: &OsString| {
        if super::NAMES_IGNORE_CASE {
            a.to_string_lossy().to_uppercase() == b.to_string_lossy().to_uppercase()
        } else {
            a == b
        }
    };
    let mut vars: Vec<(OsString, OsString)> = std::env::vars_os()
        .filter(|(key, _)| !changes.iter().any(|(changed, _)| same(key, changed)))
        .collect();
    for (key, value) in changes {
        if let Some(value) = value {
            vars.retain(|(k, _)| !same(k, key));
            vars.push((key.clone(), value.clone()));
        }
    }
    if super::NAMES_IGNORE_CASE {
        vars.sort_by_key(|(key, _)| key.to_string_lossy().to_uppercase());
    }
    vars
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;

    const LIMITS: ToolLimits = ToolLimits {
        processes: 4,
        memory: 256 * 1024 * 1024,
    };

    /// A program from the system that prints a variable of its environment
    /// to its output, and the arguments for it.
    fn env_program(name: &str) -> (PathBuf, Vec<OsString>) {
        if cfg!(windows) {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let cmd = std::path::Path::new(&root).join("System32").join("cmd.exe");
            let line = format!("echo [%{name}%] & echo err 1>&2 & exit 7");
            (cmd, vec!["/d".into(), "/c".into(), line.into()])
        } else {
            let line = format!("echo \"[${{{name}:-%{name}%}}]\"; echo err 1>&2; exit 7");
            ("/bin/sh".into(), vec!["-c".into(), line.into()])
        }
    }

    fn spec(
        program: PathBuf,
        args: Vec<OsString>,
        env: Vec<(OsString, Option<OsString>)>,
    ) -> ToolSpec {
        ToolSpec {
            program,
            args,
            env,
            current_dir: None,
            limits: LIMITS,
        }
    }

    fn read_all(mut r: Box<dyn Read + Send>) -> String {
        let mut out = String::new();
        let _ = r.read_to_string(&mut out);
        out
    }

    #[test]
    fn it_sets_a_variable_and_gives_both_outputs_and_the_exit_code() {
        let (program, args) = env_program("ASOBIA_TOOL_TEST");
        let env = vec![("ASOBIA_TOOL_TEST".into(), Some("set by asobia".into()))];
        let (mut tool, outputs) =
            ToolProcess::spawn(&spec(program, args, env)).unwrap_or_else(|e| panic!("{e}"));
        let ToolOutputs { stdout, stderr } = outputs;
        let err = std::thread::spawn(move || read_all(stderr));
        let out = read_all(stdout);
        assert_eq!(tool.wait_timeout(Duration::from_secs(10)), Some(7));
        assert!(out.contains("[set by asobia]"), "{out:?}");
        assert!(err.join().unwrap_or_default().contains("err"));
    }

    #[test]
    fn it_removes_a_variable_of_asobias_own_environment() {
        // A variable every environment of the OS has; removed (in another case of
        // its name on Windows), the tool's whole environment lacks it.
        let (program, args, name, removed): (PathBuf, Vec<OsString>, &str, &str) = if cfg!(windows)
        {
            let root = std::env::var_os("SystemRoot").unwrap_or_default();
            let cmd = std::path::Path::new(&root).join("System32").join("cmd.exe");
            let args = vec!["/d".into(), "/c".into(), "set".into()];
            (cmd, args, "NUMBER_OF_PROCESSORS", "number_of_processors")
        } else {
            ("/usr/bin/env".into(), Vec::new(), "PATH", "PATH")
        };
        let env = vec![(removed.into(), None)];
        let (mut tool, outputs) =
            ToolProcess::spawn(&spec(program, args, env)).unwrap_or_else(|e| panic!("{e}"));
        drop(outputs.stderr);
        let out = read_all(outputs.stdout);
        assert_eq!(tool.wait_timeout(Duration::from_secs(10)), Some(0));
        let prefix = format!("{name}=");
        assert!(out.lines().count() > 1, "the rest is there");
        assert!(!out.lines().any(|l| l.to_uppercase().starts_with(&prefix)));
    }

    #[test]
    fn kill_ends_a_tool_that_waits_for_ever() {
        let (program, args) = if cfg!(windows) {
            let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
            let ping = std::path::Path::new(&root)
                .join("System32")
                .join("ping.exe");
            (ping, vec!["-n".into(), "60".into(), "127.0.0.1".into()])
        } else {
            ("/bin/sleep".into(), vec!["60".into()])
        };
        let (mut tool, outputs) =
            ToolProcess::spawn(&spec(program, args, Vec::new())).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(tool.wait_timeout(Duration::from_millis(100)), None);
        let asked = std::time::Instant::now();
        tool.kill();
        assert!(
            asked.elapsed() < Duration::from_millis(500),
            "kill does not wait"
        );
        assert!(tool.wait_timeout(Duration::from_secs(5)).is_some());
        // Its outputs closed with it: reading them ends.
        drop(outputs.stderr);
        let _ = read_all(outputs.stdout);
    }

    #[test]
    fn a_relative_program_and_no_processes_are_refused() {
        let mut bad = spec("tool".into(), Vec::new(), Vec::new());
        assert!(ToolProcess::spawn(&bad).is_err());
        bad.program = std::env::current_exe().unwrap_or_default();
        bad.limits.processes = 0;
        assert!(ToolProcess::spawn(&bad).is_err());
    }

    /// The job allows the processes it was given, and no more.
    #[cfg(windows)]
    #[test]
    fn a_tool_cannot_start_more_processes_than_its_limit() {
        let root = std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into());
        let cmd = std::path::Path::new(&root).join("System32").join("cmd.exe");
        let args: Vec<OsString> = vec!["/d".into(), "/c".into(), "cmd /d /c echo inner".into()];
        let mut one = spec(cmd, args, Vec::new());
        one.limits.processes = 1;
        let (mut tool, outputs) = ToolProcess::spawn(&one).unwrap_or_else(|e| panic!("{e}"));
        drop(outputs.stderr);
        let out = read_all(outputs.stdout);
        assert!(tool.wait_timeout(Duration::from_secs(10)).is_some());
        assert!(!out.contains("inner"), "the inner program ran: {out:?}");
    }

    #[test]
    fn the_environment_applies_changes_and_drops_removed_names() {
        let vars = environment(&[
            ("ASOBIA_ENV_A".into(), Some("1".into())),
            ("ASOBIA_ENV_B".into(), None),
        ]);
        assert!(vars.iter().any(|(k, v)| k == "ASOBIA_ENV_A" && v == "1"));
        assert!(!vars.iter().any(|(k, _)| k == "ASOBIA_ENV_B"));
    }
}
