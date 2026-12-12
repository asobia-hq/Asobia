//! What one run of the daemon works with, from its options and variables.
//!
//! | Option | Variable | Default |
//! |---|---|---|
//! | `--channel <name>` | `ASOBIA_CHANNEL` | the user's channel (`ChannelName::for_current_user`) |
//! | `--data-dir <folder>` | `ASOBIA_DATA_DIR` | the Asobia data folder (`%LOCALAPPDATA%\Asobia`, `~/.local/share/asobia`) |
//! | `--steam-dir <folder>` | `ASOBIA_STEAM_DIR` | found by the Steam provider (registry, usual places) |
//! | | `ASOBIA_VAULT` | `vault` in the data folder (as for the command line): where launches keep the copies of the saves |
//! | `--linger-ms <n>` | | 30000: how long the daemon stays without any client |
//! | | `ASOBIA_STEAM_PROVIDER` | `plugin`: the Steam provider runs in its own process (`asobia-plugin-steam`, `docs/spec/plugins.md`); `in-process`: inside the daemon, as before |
//! | `--epic-provider <mode>` | `ASOBIA_EPIC_PROVIDER` | `plugin`: Epic's installed games come from `asobia-plugin-epic` when Epic's data folder is on this computer; `in-process`: the same provider inside the daemon; `off`: no Epic |
//! | | `ASOBIA_PLUGIN_DIR` | the daemon's own folder: where plugin programs are |
//! | `--epic-games-dir <folder>` | `ASOBIA_EPIC_GAMES_DIR` | `Games` in the user's home: where Asobia downloads Epic games (legendary's `--base-path`), until the window asks for a folder |
//!
//! Options win over variables. The window passes `--channel` only when it
//! was given a channel of its own; the variables reach the daemon because
//! it inherits the window's environment. Folders must be absolute.

use std::ffi::OsString;
use std::path::PathBuf;
use std::time::Duration;

use asobia_platform::channel::{ChannelError, ChannelName};

/// How long the daemon stays with no client connected: long enough for the
/// window to come back (Try again, a second window), short enough not to
/// linger in the background. With a tray (later) it stays.
pub const DEFAULT_LINGER: Duration = Duration::from_secs(30);

/// A connection must send `core.hello` within this time, or it is closed.
pub const HELLO_WITHIN: Duration = Duration::from_secs(5);

/// The most connections served at once; more are closed at once.
pub const MAX_CONNECTIONS: usize = 16;

#[derive(Debug, Clone)]
pub struct Config {
    pub channel: ChannelName,
    pub data_dir: PathBuf,
    pub steam_dir: Option<PathBuf>,
    /// `None`: `vault` in the data folder.
    pub vault_dir: Option<PathBuf>,
    pub linger: Duration,
    pub hello_within: Duration,
    pub max_connections: usize,
    /// Where the Steam provider runs.
    pub steam_runs: SteamRuns,
    /// Whether and where the Epic provider runs. `Off` also leaves out legendary and the
    /// Epic accounts.
    pub epic_runs: EpicRuns,
    /// Where Epic games are downloaded; `None`: `Games` in the user's home.
    pub epic_games_dir: Option<PathBuf>,
}

/// Whether and where the Epic provider runs (`ASOBIA_EPIC_PROVIDER`). In
/// every mode but `Off` the daemon looks for Epic's data folder at its
/// start, and leaves Epic out when it is not there (`plugins.rs`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EpicRuns {
    /// No Epic at all (tests that must not see the computer's own Epic).
    Off,
    /// Inside the daemon.
    InProcess,
    /// In its own process, `asobia-plugin-epic` in `dir` (or next to the
    /// daemon's own program); inside the daemon when the program is not
    /// there, as for Steam.
    Plugin { dir: Option<PathBuf> },
}

/// Where the Steam provider runs (`ASOBIA_STEAM_PROVIDER`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SteamRuns {
    /// Inside the daemon: the way before plugins, kept as the switch back.
    InProcess,
    /// In its own process, the program `asobia-plugin-steam` in `dir` (or
    /// next to the daemon's own program). When the program is not there, the
    /// daemon says so in its log and runs Steam inside itself.
    Plugin { dir: Option<PathBuf> },
}

/// Why the options were refused. Never holds a value given (it may be a
/// path).
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    #[error("unknown option, or an option without its value")]
    Usage,
    #[error("{0} must be an absolute folder")]
    NotAbsolute(&'static str),
    #[error("--linger-ms must be a number of milliseconds")]
    BadLinger,
    #[error("ASOBIA_STEAM_PROVIDER must be `plugin` or `in-process`")]
    BadSteamProvider,
    #[error("ASOBIA_EPIC_PROVIDER must be `plugin`, `in-process` or `off`")]
    BadEpicProvider,
    #[error("this computer does not say where the Asobia data folder is; use --data-dir")]
    NoDataDir,
    #[error("channel: {}", .0.kind())]
    Channel(#[from] ChannelError),
}

impl Config {
    /// Reads the options (without the program name) and the variables.
    pub fn from_args(
        args: impl IntoIterator<Item = OsString>,
        env: impl Fn(&str) -> Option<OsString>,
    ) -> Result<Config, ConfigError> {
        let mut channel = None;
        let mut data_dir = None;
        let mut steam_dir = None;
        let mut epic_provider = None;
        let mut epic_games_dir = None;
        let mut linger = DEFAULT_LINGER;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(ConfigError::Usage);
            match arg.to_str() {
                Some("--channel") => channel = Some(value()?),
                Some("--data-dir") => data_dir = Some(value()?),
                Some("--steam-dir") => steam_dir = Some(value()?),
                Some("--epic-provider") => epic_provider = Some(value()?),
                Some("--epic-games-dir") => epic_games_dir = Some(value()?),
                Some("--linger-ms") => {
                    let ms: u64 = value()?
                        .to_str()
                        .and_then(|v| v.parse().ok())
                        .ok_or(ConfigError::BadLinger)?;
                    linger = Duration::from_millis(ms);
                }
                _ => return Err(ConfigError::Usage),
            }
        }
        let channel = match channel.or_else(|| env("ASOBIA_CHANNEL")) {
            Some(name) => ChannelName::new(name.to_str().ok_or(ChannelError::InvalidName)?)?,
            None => ChannelName::for_current_user()?,
        };
        let data_dir = match data_dir.or_else(|| env("ASOBIA_DATA_DIR")) {
            Some(dir) => absolute(dir, "--data-dir")?,
            None => asobia_platform::asobia_data_dir().ok_or(ConfigError::NoDataDir)?,
        };
        let steam_dir = steam_dir
            .or_else(|| env("ASOBIA_STEAM_DIR"))
            .filter(|dir| !dir.is_empty())
            .map(|dir| absolute(dir, "--steam-dir"))
            .transpose()?;
        let vault_dir = env("ASOBIA_VAULT")
            .filter(|dir| !dir.is_empty())
            .map(|dir| absolute(dir, "ASOBIA_VAULT"))
            .transpose()?;
        let plugin_dir = || {
            env("ASOBIA_PLUGIN_DIR")
                .filter(|dir| !dir.is_empty())
                .map(|dir| absolute(dir, "ASOBIA_PLUGIN_DIR"))
                .transpose()
        };
        let steam_runs = match env("ASOBIA_STEAM_PROVIDER")
            .as_ref()
            .and_then(|v| v.to_str())
        {
            None | Some("") | Some("plugin") => SteamRuns::Plugin { dir: plugin_dir()? },
            Some("in-process") => SteamRuns::InProcess,
            Some(_) => return Err(ConfigError::BadSteamProvider),
        };
        let epic_runs = match epic_provider
            .or_else(|| env("ASOBIA_EPIC_PROVIDER"))
            .as_ref()
            .and_then(|v| v.to_str())
        {
            None | Some("") | Some("plugin") => EpicRuns::Plugin { dir: plugin_dir()? },
            Some("in-process") => EpicRuns::InProcess,
            Some("off") => EpicRuns::Off,
            Some(_) => return Err(ConfigError::BadEpicProvider),
        };
        let epic_games_dir = epic_games_dir
            .or_else(|| env("ASOBIA_EPIC_GAMES_DIR"))
            .filter(|dir| !dir.is_empty())
            .map(|dir| absolute(dir, "--epic-games-dir"))
            .transpose()?;
        Ok(Config {
            channel,
            data_dir,
            steam_dir,
            vault_dir,
            linger,
            hello_within: HELLO_WITHIN,
            max_connections: MAX_CONNECTIONS,
            steam_runs,
            epic_runs,
            epic_games_dir,
        })
    }
}

fn absolute(dir: OsString, what: &'static str) -> Result<PathBuf, ConfigError> {
    let dir = PathBuf::from(dir);
    if dir.is_absolute() {
        Ok(dir)
    } else {
        Err(ConfigError::NotAbsolute(what))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        list.iter().map(OsString::from).collect()
    }

    #[test]
    fn options_win_over_variables() {
        let dir = std::env::temp_dir();
        let dir_text = dir.to_str().unwrap();
        let env = |name: &str| match name {
            "ASOBIA_CHANNEL" => Some(OsString::from("asobia-from-env")),
            "ASOBIA_DATA_DIR" => Some(OsString::from("relative")),
            _ => None,
        };
        let config = Config::from_args(
            args(&[
                "--channel",
                "asobia-test-x",
                "--data-dir",
                dir_text,
                "--linger-ms",
                "5",
            ]),
            env,
        )
        .unwrap();
        assert_eq!(config.channel.as_str(), "asobia-test-x");
        assert_eq!(config.data_dir, dir);
        assert_eq!(config.linger, Duration::from_millis(5));
        assert_eq!((config.steam_dir, config.vault_dir), (None, None));
        assert_eq!(config.steam_runs, SteamRuns::Plugin { dir: None });
        // The variable's relative folder is refused, without echoing it.
        let err = Config::from_args(args(&[]), env).unwrap_err();
        assert!(matches!(err, ConfigError::NotAbsolute("--data-dir")));
        assert!(!err.to_string().contains("relative"));
    }

    #[test]
    fn steam_runs_in_its_own_process_unless_told_otherwise() {
        let dir = std::env::temp_dir();
        let with = |provider: &'static str, plugins: Option<OsString>| {
            let dir = dir.clone();
            Config::from_args(
                args(&["--data-dir", dir.to_str().unwrap()]),
                move |name| match name {
                    "ASOBIA_STEAM_PROVIDER" => Some(OsString::from(provider)),
                    "ASOBIA_PLUGIN_DIR" => plugins.clone(),
                    _ => None,
                },
            )
        };
        assert_eq!(
            with("in-process", None).unwrap().steam_runs,
            SteamRuns::InProcess
        );
        assert_eq!(
            with("plugin", Some(dir.clone().into_os_string()))
                .unwrap()
                .steam_runs,
            SteamRuns::Plugin {
                dir: Some(dir.clone())
            }
        );
        assert_eq!(
            with("", None).unwrap().steam_runs,
            SteamRuns::Plugin { dir: None }
        );
        assert!(matches!(
            with("both", None),
            Err(ConfigError::BadSteamProvider)
        ));
        assert!(matches!(
            with("plugin", Some("relative".into())),
            Err(ConfigError::NotAbsolute("ASOBIA_PLUGIN_DIR"))
        ));
    }

    #[test]
    fn epic_runs_in_its_own_process_unless_told_otherwise() {
        let dir = std::env::temp_dir();
        let with = |provider: &'static str, plugins: Option<OsString>| {
            let dir = dir.clone();
            Config::from_args(
                args(&["--data-dir", dir.to_str().unwrap()]),
                move |name| match name {
                    "ASOBIA_EPIC_PROVIDER" => Some(OsString::from(provider)),
                    "ASOBIA_PLUGIN_DIR" => plugins.clone(),
                    _ => None,
                },
            )
        };
        assert_eq!(with("off", None).unwrap().epic_runs, EpicRuns::Off);
        assert_eq!(
            with("in-process", None).unwrap().epic_runs,
            EpicRuns::InProcess
        );
        assert_eq!(
            with("", Some(dir.clone().into_os_string()))
                .unwrap()
                .epic_runs,
            EpicRuns::Plugin {
                dir: Some(dir.clone())
            }
        );
        assert!(matches!(
            with("yes", None),
            Err(ConfigError::BadEpicProvider)
        ));
        // The option wins over the variable.
        let option = Config::from_args(
            args(&[
                "--data-dir",
                dir.to_str().unwrap(),
                "--epic-provider",
                "off",
            ]),
            |name| (name == "ASOBIA_EPIC_PROVIDER").then(|| OsString::from("in-process")),
        );
        assert_eq!(option.unwrap().epic_runs, EpicRuns::Off);
    }

    #[test]
    fn odd_options_are_refused() {
        let none = |_: &str| None;
        for bad in [
            &["--what"][..],
            &["--channel"],
            &["--linger-ms", "soon"],
            &["--channel", "Not Valid"],
        ] {
            assert!(Config::from_args(args(bad), none).is_err(), "{bad:?}");
        }
    }
}
