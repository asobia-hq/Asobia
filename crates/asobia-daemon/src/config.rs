//! What one run of the daemon works with, from its options and variables.
//!
//! | Option | Variable | Default |
//! |---|---|---|
//! | `--channel <name>` | `ASOBIA_CHANNEL` | the user's channel (`ChannelName::for_current_user`) |
//! | `--data-dir <folder>` | `ASOBIA_DATA_DIR` | the Asobia data folder (`%LOCALAPPDATA%\Asobia`, `~/.local/share/asobia`) |
//! | `--steam-dir <folder>` | `ASOBIA_STEAM_DIR` | found by the Steam provider (registry, usual places) |
//! | | `ASOBIA_VAULT` | `vault` in the data folder (as for the command line): where launches keep the copies of the saves |
//! | `--linger-ms <n>` | | 30000: how long the daemon stays without any client |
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
        let mut linger = DEFAULT_LINGER;
        let mut args = args.into_iter();
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or(ConfigError::Usage);
            match arg.to_str() {
                Some("--channel") => channel = Some(value()?),
                Some("--data-dir") => data_dir = Some(value()?),
                Some("--steam-dir") => steam_dir = Some(value()?),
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
        Ok(Config {
            channel,
            data_dir,
            steam_dir,
            vault_dir,
            linger,
            hello_within: HELLO_WITHIN,
            max_connections: MAX_CONNECTIONS,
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
        // The variable's relative folder is refused, without echoing it.
        let err = Config::from_args(args(&[]), env).unwrap_err();
        assert!(matches!(err, ConfigError::NotAbsolute("--data-dir")));
        assert!(!err.to_string().contains("relative"));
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
