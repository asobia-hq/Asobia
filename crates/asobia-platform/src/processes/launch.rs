//! What to start: program, arguments, environment, folder.

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use super::ProcessError;

/// Everything [`TrackedTree::spawn`](super::TrackedTree::spawn) needs to
/// start a program. Plain data, so nothing the caller set can be lost on
/// the way (a `std::process::Command` does not tell its raw arguments or
/// whether its environment was cleared).
///
/// The standard streams are never part of it: a game's input, output and
/// error are always closed (connected to nothing), so a game cannot hold
/// the daemon's pipes. Capturing a game's output, if ever needed, will be
/// a separate call.
#[derive(Clone, PartialEq, Eq)]
pub struct LaunchSpec {
    pub program: PathBuf,
    pub args: LaunchArgs,
    pub env: LaunchEnv,
    /// The working folder, or `None` for Asobia's own.
    pub current_dir: Option<PathBuf>,
}

/// The arguments after the program.
#[derive(Clone, PartialEq, Eq)]
pub enum LaunchArgs {
    /// One string per argument. Quoted for the OS as needed.
    List(Vec<OsString>),
    /// Windows only: the rest of the command line after the program,
    /// passed exactly as written. For games whose arguments do not follow
    /// the usual quoting rules (store clients often hand these over). On
    /// Linux, starting with it fails with
    /// [`ProcessError::RawCommandLineIsWindowsOnly`].
    RawCommandLine(OsString),
}

/// The environment of the started program.
#[derive(Clone, PartialEq, Eq)]
pub enum LaunchEnv {
    /// Asobia's own environment with these changes: a value sets the
    /// variable, `None` removes it.
    Inherit(Vec<(OsString, Option<OsString>)>),
    /// Only these variables. On Windows many programs need at least
    /// `SystemRoot` to start.
    Exactly(Vec<(OsString, OsString)>),
}

impl LaunchSpec {
    /// A program with plain arguments and Asobia's own environment.
    pub fn new<I, A>(program: impl Into<PathBuf>, args: I) -> Self
    where
        I: IntoIterator<Item = A>,
        A: Into<OsString>,
    {
        Self {
            program: program.into(),
            args: LaunchArgs::List(args.into_iter().map(Into::into).collect()),
            env: LaunchEnv::Inherit(Vec::new()),
            current_dir: None,
        }
    }

    /// The command that starts exactly this, with the standard streams
    /// closed.
    pub(super) fn to_command(&self) -> Result<Command, ProcessError> {
        let mut command = Command::new(&self.program);
        match &self.args {
            LaunchArgs::List(args) => {
                command.args(args);
            }
            LaunchArgs::RawCommandLine(line) => add_raw_command_line(&mut command, line)?,
        }
        match &self.env {
            LaunchEnv::Inherit(changes) => {
                for (key, value) in changes {
                    match value {
                        Some(value) => command.env(key, value),
                        None => command.env_remove(key),
                    };
                }
            }
            LaunchEnv::Exactly(vars) => {
                command.env_clear();
                command.envs(vars.iter().map(|(key, value)| (key, value)));
            }
        }
        if let Some(dir) = &self.current_dir {
            command.current_dir(dir);
        }
        command
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        Ok(command)
    }
}

#[cfg(windows)]
fn add_raw_command_line(command: &mut Command, line: &OsString) -> Result<(), ProcessError> {
    use std::os::windows::process::CommandExt;
    command.raw_arg(line);
    Ok(())
}

#[cfg(not(windows))]
fn add_raw_command_line(_command: &mut Command, _line: &OsString) -> Result<(), ProcessError> {
    Err(ProcessError::RawCommandLineIsWindowsOnly)
}

// Not derived: the program, folder and arguments may hold user paths, and
// the environment may hold anything.
impl std::fmt::Debug for LaunchSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let args = match &self.args {
            LaunchArgs::List(args) => format!("{} args", args.len()),
            LaunchArgs::RawCommandLine(_) => "raw command line".to_owned(),
        };
        let env = match &self.env {
            LaunchEnv::Inherit(changes) => format!("inherited, {} changes", changes.len()),
            LaunchEnv::Exactly(vars) => format!("exactly {} variables", vars.len()),
        };
        f.debug_struct("LaunchSpec")
            .field("args", &args)
            .field("env", &env)
            .field("current_dir", &self.current_dir.is_some())
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_has_program_arguments_environment_and_folder() {
        let spec = LaunchSpec {
            env: LaunchEnv::Inherit(vec![
                ("SET_ME".into(), Some("1".into())),
                ("DROP_ME".into(), None),
            ]),
            current_dir: Some("dir".into()),
            ..LaunchSpec::new("game", ["-a", "b"])
        };
        let command = spec.to_command().unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(command.get_program(), "game");
        assert!(command.get_args().eq(["-a", "b"]));
        let envs: Vec<_> = command.get_envs().collect();
        assert!(envs.contains(&("SET_ME".as_ref(), Some("1".as_ref()))));
        assert!(envs.contains(&("DROP_ME".as_ref(), None)));
        assert_eq!(command.get_current_dir(), Some("dir".as_ref()));
    }

    #[cfg(not(windows))]
    #[test]
    fn a_raw_command_line_is_refused_outside_windows() {
        let spec = LaunchSpec {
            args: LaunchArgs::RawCommandLine("-x".into()),
            ..LaunchSpec::new("game", Vec::<OsString>::new())
        };
        assert!(matches!(
            spec.to_command(),
            Err(ProcessError::RawCommandLineIsWindowsOnly)
        ));
    }

    #[test]
    fn debug_hides_paths_and_values() {
        let spec = LaunchSpec {
            env: LaunchEnv::Exactly(vec![("SECRET".into(), "value".into())]),
            current_dir: Some("/srv/someone".into()),
            ..LaunchSpec::new("/srv/someone/game", ["--user=someone"])
        };
        let shown = format!("{spec:?}");
        assert!(!shown.contains("someone") && !shown.contains("value"));
        assert!(shown.contains("exactly 1 variables"));
    }
}
