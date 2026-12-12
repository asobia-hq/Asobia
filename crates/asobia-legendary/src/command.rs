//! The closed table of what Asobia asks legendary: every command it may run, with the
//! exact arguments, built here from checked values only ([`crate::ids`]), and the limits
//! each run gets ([`Profile`]). There is no other way to make an argument list.
//!
//! | Command | Arguments | Online | Why this way |
//! |---|---|---|---|
//! | [`Command::Version`] | `-V` | no | the program answers at all |
//! | [`Command::Status`] | `status --offline --json` | no | the account's name; without `--offline` it always asks legendary's own server |
//! | [`Command::List`] | `list --json` | yes | the games the account owns |
//! | [`Command::SignInCode`] | `auth --code <code>` | yes | the code Asobia's sign-in window caught, or the player pasted (`asobia-signin`), checked as 32 hex digits ([`Code`]); legendary turns it into tokens it keeps itself. It also asks legendary's server once: accepted, said in the window |
//! | [`Command::SignOut`] | `auth --delete` | no | forgets the account's tokens |
//! | [`Command::Install`] | `-y install <app> --base-path=<folder> --skip-dlcs --disable-sdl` | yes | `-y` is how legendary 0.21.1 skips the Windows components a game lists (it has no flag of its own for that; they are read from its output for later); `--disable-sdl`, not `--skip-sdl`, which still asks legendary's server |
//! | [`Command::Update`] | `-y install <app> --update-only --skip-dlcs --disable-sdl` | yes | as install |
//! | [`Command::Repair`] | `-y install <app> --repair --skip-dlcs --disable-sdl` | yes | as install |
//! | [`Command::Uninstall`] | `-y uninstall <app> --skip-uninstaller` | no | a game's own uninstaller is a program of its own (often asking for administrator rights): not run here, like the components |
//! | [`Command::LaunchPlan`] | `launch <app> --json [--offline]` | without `--offline` | what legendary would start, so Asobia starts it itself (`LaunchSpec`), not legendary (which starts a game through `cmd.exe`) |
//!
//! Never: `-v` (its debug output holds tokens), `launch` without `--json`, `auth --import`
//! (it signs the user out of Epic's own launcher), `egl-sync`, `--token`/`--sid`, plain
//! `auth` (legendary's own window, which the pinned 0.21.1 cannot open: it falls back to the
//! browser and waits for the code on an input Asobia never gives).
//!
//! **The code** passes through Asobia's memory and legendary's argument list only: the
//! argument list can be read by the same user's processes while `auth --code` runs (about
//! a second), like the tokens legendary keeps in `user.json` (accepted risk #13). Never a
//! log, a file or the window's state: [`Command::name`] says only `sign-in`, and the
//! command's `Debug` hides the code. Tokens never pass through Asobia at all.

use std::ffi::OsString;
use std::time::Duration;

use asobia_signin::Code;

use crate::ids::{AppName, BasePath};

/// One thing Asobia asks legendary. See the module docs. Its `Debug` never shows a code
/// ([`Code`] prints as hidden).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Version,
    Status,
    List,
    SignInCode { code: Code },
    SignOut,
    Install { app: AppName, base: BasePath },
    Update { app: AppName },
    Repair { app: AppName },
    Uninstall { app: AppName },
    LaunchPlan { app: AppName, offline: bool },
}

/// What one run of a command may take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Profile {
    /// The longest the whole run may take, or `None` for a download (which may take
    /// hours): it has [`Profile::stall`] instead.
    pub timeout: Option<Duration>,
    /// The longest legendary may stay silent (no line on either output) while it runs.
    pub stall: Option<Duration>,
    /// Processes at once (Windows job): legendary is a PyInstaller program (a starter and
    /// the program), and downloads add worker processes.
    pub processes: u32,
    /// Memory of all of them together (Windows job), in bytes.
    pub memory: usize,
    /// It goes online: not while the network switch is off.
    pub online: bool,
    /// The most bytes of standard output kept (the JSON answers), or `None`: its standard
    /// output is read line by line like the error output and not kept (a download's,
    /// where legendary prints the progress of a check of the files and the Windows
    /// components a game lists; any amount of it is fine).
    pub stdout_cap: Option<usize>,
}

const MIB: usize = 1024 * 1024;
const GIB: usize = 1024 * MIB;

/// The limits of a short command (a listing, a status): a minute, a few processes.
const SHORT: Profile = Profile {
    timeout: Some(Duration::from_secs(60)),
    stall: None,
    processes: 8,
    memory: GIB,
    online: false,
    stdout_cap: Some(32 * MIB),
};

/// The limits of a download: no end, but ten minutes of silence end it; its workers.
pub(crate) const DOWNLOAD: Profile = Profile {
    timeout: None,
    stall: Some(Duration::from_secs(600)),
    processes: 96,
    memory: 6 * GIB,
    online: true,
    stdout_cap: None,
};

impl Command {
    /// A short word for the log: the command's name and nothing of its arguments.
    pub fn name(&self) -> &'static str {
        match self {
            Self::Version => "version",
            Self::Status => "status",
            Self::List => "list",
            Self::SignInCode { .. } => "sign-in",
            Self::SignOut => "sign-out",
            Self::Install { .. } => "install",
            Self::Update { .. } => "update",
            Self::Repair { .. } => "repair",
            Self::Uninstall { .. } => "uninstall",
            Self::LaunchPlan { .. } => "launch-plan",
        }
    }

    /// The exact arguments after the program.
    pub fn args(&self) -> Vec<OsString> {
        let words = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        let download = |verb: &[&str], app: &AppName, rest: &[&str]| {
            let mut args = words(&["-y", "install", app.as_str()]);
            args.extend(words(verb));
            args.extend(words(rest));
            args
        };
        match self {
            Self::Version => words(&["-V"]),
            Self::Status => words(&["status", "--offline", "--json"]),
            Self::List => words(&["list", "--json"]),
            Self::SignInCode { code } => words(&["auth", "--code", code.as_str()]),
            Self::SignOut => words(&["auth", "--delete"]),
            Self::Install { app, base } => {
                let mut folder = OsString::from("--base-path=");
                folder.push(base.as_path().as_os_str());
                let mut args = words(&["-y", "install", app.as_str()]);
                args.push(folder);
                args.extend(words(&["--skip-dlcs", "--disable-sdl"]));
                args
            }
            Self::Update { app } => {
                download(&["--update-only"], app, &["--skip-dlcs", "--disable-sdl"])
            }
            Self::Repair { app } => download(&["--repair"], app, &["--skip-dlcs", "--disable-sdl"]),
            Self::Uninstall { app } => {
                words(&["-y", "uninstall", app.as_str(), "--skip-uninstaller"])
            }
            Self::LaunchPlan { app, offline } => {
                let mut args = words(&["launch", app.as_str(), "--json"]);
                if *offline {
                    args.push("--offline".into());
                }
                args
            }
        }
    }

    /// The limits of one run of it.
    pub fn profile(&self) -> Profile {
        match self {
            Self::Version | Self::Status => SHORT,
            Self::List => Profile {
                online: true,
                ..SHORT
            },
            Self::LaunchPlan { offline, .. } => Profile {
                online: !offline,
                ..SHORT
            },
            // One request to Epic with the code: no window of legendary's any more, so the
            // limits of a short command, online, two minutes.
            Self::SignInCode { .. } => Profile {
                timeout: Some(Duration::from_secs(120)),
                online: true,
                stdout_cap: None,
                ..SHORT
            },
            Self::SignOut => Profile {
                stdout_cap: None,
                ..SHORT
            },
            Self::Install { .. } | Self::Update { .. } | Self::Repair { .. } => DOWNLOAD,
            Self::Uninstall { .. } => Profile {
                timeout: Some(Duration::from_secs(1800)),
                stdout_cap: None,
                ..SHORT
            },
        }
    }

    /// Whether its standard output goes to its parser only, not scrubbed as text: the
    /// launch plan (its one-time code is needed), the list of games (the scrubber would
    /// hide app names of 32 hex digits, which many Epic games have; only the count and the
    /// app names are taken from it). It never reaches a log.
    pub fn stdout_parsed_only(&self) -> bool {
        matches!(self, Self::LaunchPlan { .. } | Self::List)
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;

    const CODE: &str = "0123456789abcdef0123456789abcdef";

    fn code() -> Code {
        Code::new(asobia_signin::EPIC.code, CODE).unwrap_or_else(|| panic!("a code"))
    }

    fn app() -> AppName {
        AppName::new("Sugar").unwrap_or_else(|| panic!("a plain name"))
    }

    fn strings(command: &Command) -> Vec<String> {
        command
            .args()
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn the_table_is_exactly_this() {
        let base = BasePath::new(&std::env::temp_dir().join("-Games here"))
            .unwrap_or_else(|| panic!("a plain folder"));
        let folder = format!("--base-path={}", base.as_path().display());
        let cases: Vec<(Command, Vec<String>)> = vec![
            (Command::Version, vec!["-V".into()]),
            (
                Command::Status,
                vec!["status".into(), "--offline".into(), "--json".into()],
            ),
            (Command::List, vec!["list".into(), "--json".into()]),
            (
                Command::SignInCode { code: code() },
                vec!["auth".into(), "--code".into(), CODE.into()],
            ),
            (Command::SignOut, vec!["auth".into(), "--delete".into()]),
            (
                Command::Install { app: app(), base },
                vec!["-y", "install", "Sugar"]
                    .into_iter()
                    .map(String::from)
                    .chain([folder, "--skip-dlcs".into(), "--disable-sdl".into()])
                    .collect(),
            ),
            (
                Command::Update { app: app() },
                [
                    "-y",
                    "install",
                    "Sugar",
                    "--update-only",
                    "--skip-dlcs",
                    "--disable-sdl",
                ]
                .map(String::from)
                .to_vec(),
            ),
            (
                Command::Repair { app: app() },
                [
                    "-y",
                    "install",
                    "Sugar",
                    "--repair",
                    "--skip-dlcs",
                    "--disable-sdl",
                ]
                .map(String::from)
                .to_vec(),
            ),
            (
                Command::Uninstall { app: app() },
                ["-y", "uninstall", "Sugar", "--skip-uninstaller"]
                    .map(String::from)
                    .to_vec(),
            ),
            (
                Command::LaunchPlan {
                    app: app(),
                    offline: true,
                },
                ["launch", "Sugar", "--json", "--offline"]
                    .map(String::from)
                    .to_vec(),
            ),
        ];
        for (command, args) in cases {
            assert_eq!(strings(&command), args, "{}", command.name());
        }
    }

    #[test]
    fn no_command_asks_for_debug_output_or_an_import_and_only_the_sign_in_has_a_code() {
        let base = BasePath::new(Path::new(&std::env::temp_dir().join("G")))
            .unwrap_or_else(|| panic!("a plain folder"));
        let all = [
            Command::Version,
            Command::Status,
            Command::List,
            Command::SignInCode { code: code() },
            Command::SignOut,
            Command::Install { app: app(), base },
            Command::Update { app: app() },
            Command::Repair { app: app() },
            Command::Uninstall { app: app() },
            Command::LaunchPlan {
                app: app(),
                offline: false,
            },
        ];
        for command in &all {
            let args = strings(command);
            // `--code` only in the sign-in, and always followed by the code.
            match command {
                Command::SignInCode { .. } => assert_eq!(args, ["auth", "--code", CODE]),
                _ => {
                    assert!(!args.iter().any(|a| a == "--code"), "{}", command.name());
                    assert!(!args.iter().any(|a| a == CODE), "{}", command.name());
                }
            }
            // Plain `auth` (legendary's own window) is gone.
            assert_ne!(args, ["auth"], "{}", command.name());
            for arg in args {
                for never in [
                    "-v",
                    "--debug",
                    "--import",
                    "--token",
                    "--sid",
                    "egl-sync",
                    "--skip-sdl",
                ] {
                    assert_ne!(arg, never, "{}", command.name());
                }
            }
        }
        // Only the launch plan and the list keep their output from the scrubber (parsed only).
        assert_eq!(all.iter().filter(|c| c.stdout_parsed_only()).count(), 2);
    }

    #[test]
    fn the_code_never_prints() {
        let command = Command::SignInCode { code: code() };
        let shown = format!("{command:?} {}", command.name());
        assert!(!shown.contains(CODE), "{shown}");
        assert_eq!(command.name(), "sign-in");
    }

    #[test]
    fn each_command_has_its_limits() {
        assert!(!Command::Status.profile().online);
        assert!(!Command::SignOut.profile().online);
        let sign_in = Command::SignInCode { code: code() }.profile();
        assert!(sign_in.online);
        assert!(
            sign_in
                .timeout
                .is_some_and(|t| t <= Duration::from_secs(120))
        );
        assert_eq!(sign_in.processes, Command::Status.profile().processes);
        assert!(Command::List.profile().online);
        let install = Command::Update { app: app() }.profile();
        assert!(install.timeout.is_none() && install.stall.is_some() && install.online);
        assert!(install.processes > Command::Status.profile().processes);
        // A download's standard output is read as lines, never kept: a check of the files
        // prints a line per file there (legendary 0.21.1, `verify_game`).
        assert_eq!(install.stdout_cap, None);
        assert!(Command::List.profile().stdout_cap.is_some());
        assert!(!Command::Uninstall { app: app() }.profile().online);
        assert!(
            Command::LaunchPlan {
                app: app(),
                offline: false
            }
            .profile()
            .online
        );
        assert!(
            !Command::LaunchPlan {
                app: app(),
                offline: true
            }
            .profile()
            .online
        );
    }
}
