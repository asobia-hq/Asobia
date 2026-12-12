//! What legendary prints, read strictly. legendary has no machine-readable progress: it
//! logs text to its error output, one line per message, as `[<logger>] <LEVEL>: <text>`,
//! and prints a few things on its standard output without that prefix (the progress of a
//! check of the files, the Windows components a game lists). This module knows a few of
//! those lines exactly and nothing else; a line it does not know is [`Line::Other`] (the
//! job then shows a bar without a percentage, never a guess).
//! The lines it knows were taken from legendary 0.21.1's source (the release Asobia pins)
//! and written down here in Asobia's own words; they are checked against the fake
//! legendary only, not yet against the real program.
//!
//! It also reads the JSON legendary answers on its standard output for `status`, `list`
//! and `launch --json`, and the list of installed games it keeps in the account's folder
//! (`installed.json`), taking only the fields Asobia needs.

use serde::Deserialize;

use crate::ids::AppName;

/// The level of a log line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    Debug,
    Info,
    Warning,
    Error,
    Critical,
}

/// One line of legendary's error output, as far as Asobia reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// `Install size: 1234.56 MiB`: bytes the game takes on disk.
    InstallSize(u64),
    /// `Download size: 1000.00 MiB (Compression savings: ...)`: bytes to download.
    DownloadSize(u64),
    /// `= Progress: 12.34% (123/1000), ...`: the share done, in hundredths of a percent.
    Progress(u32),
    /// ` - Downloaded: 123.45 MiB, Written: ...`: bytes downloaded so far.
    Downloaded(u64),
    /// `Skipping 12 files based on resume data.`: the download goes on from an earlier
    /// run, and its sizes and share count only what is left.
    Resumed,
    /// `This game lists the following prerequisites to be installed:` (printed on the
    /// standard output, without the log prefix).
    PrerequisitesFollow,
    /// `- <name>: <command>` right after [`Line::PrerequisitesFollow`] (the same).
    Prerequisite {
        name: String,
        command: String,
    },
    /// legendary began its work on the game: `Preparing download for ...`, `Verifying
    /// "..."` (a repair), `Removing "..." from "..."...` and `Uninstalling DLC ...` (an
    /// uninstall). Before such a line (or the sizes, the progress, resume data) it changed
    /// no file of the game.
    Began,
    /// The work ended well: `Finished installation process in ...`, `Game has been
    /// uninstalled.`, `Successfully logged in as ...`, `User data deleted.`.
    Done,
    /// Something went wrong, of this kind.
    Failure(Failure),
    Other,
}

/// What went wrong, as far as legendary's words tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    /// Not enough free space on the disk.
    NoSpace,
    /// The folder cannot be written to, or is not there.
    CannotWrite,
    /// The account's sign-in is gone or no longer valid.
    SignedOut,
    /// The account does not own the game.
    NotOwned,
    /// Epic's servers did not answer.
    Unreachable,
    /// legendary knows no such installed game.
    NotInstalled,
    /// legendary's own sign-in window was closed without a sign-in ("Login aborted by
    /// user"). Asobia no longer runs that window (plain `auth`): the line is still read, as
    /// a failure like any other.
    Aborted,
    /// An uninstall could not delete all of the game's files (legendary forgot the game
    /// all the same, and says to delete them by hand).
    FilesLeft,
    /// Some other error it named.
    Other,
}

/// Splits `[<logger>] <LEVEL>: <text>`; `None` for anything else (a traceback, a bare
/// line).
pub fn split(line: &str) -> Option<(&str, Level, &str)> {
    let rest = line.strip_prefix('[')?;
    let close = rest.find("] ")?;
    let logger = &rest[..close];
    if logger.is_empty() || logger.len() > 40 || logger.contains(char::is_whitespace) {
        return None;
    }
    let rest = &rest[close + 2..];
    let colon = rest.find(": ")?;
    let level = match &rest[..colon] {
        "DEBUG" => Level::Debug,
        "INFO" => Level::Info,
        "WARNING" => Level::Warning,
        "ERROR" => Level::Error,
        "CRITICAL" | "FATAL" => Level::Critical,
        _ => return None,
    };
    Some((logger, level, &rest[colon + 2..]))
}

/// Reads one line; `prerequisites` says whether the lines before announced a list of
/// Windows components (then `- <name>: <command>` lines are such components).
pub fn read(line: &str, prerequisites: bool) -> Line {
    let Some((logger, level, text)) = split(line) else {
        return bare(line, prerequisites);
    };
    let text = text.trim();
    // Components come from the cli (legendary prints them with `print()`, read also with
    // its log prefix): a download manager's ` - Downloaded: ...` line that comes late on
    // the other output, after the announcement, is not one.
    if prerequisites
        && logger == "cli"
        && level == Level::Info
        && let Some(item) = prerequisite(text)
    {
        return item;
    }
    if level >= Level::Error || (level == Level::Warning && is_network_failure(text)) {
        return Line::Failure(failure_of(text));
    }
    if level != Level::Info {
        return Line::Other;
    }
    if let Some(rest) = text.strip_prefix("Install size: ") {
        return mib(rest).map_or(Line::Other, Line::InstallSize);
    }
    if let Some(rest) = text.strip_prefix("Download size: ") {
        return mib(rest).map_or(Line::Other, Line::DownloadSize);
    }
    if let Some(rest) = text.strip_prefix("= Progress: ") {
        return rest
            .split_once('%')
            .and_then(|(p, _)| hundredths(p))
            .filter(|p| *p <= 10_000)
            .map_or(Line::Other, Line::Progress);
    }
    if let Some(rest) = text.strip_prefix("- Downloaded: ") {
        return rest
            .split_once(',')
            .and_then(|(n, _)| mib(n))
            .map_or(Line::Other, Line::Downloaded);
    }
    if text == PREREQUISITES {
        return Line::PrerequisitesFollow;
    }
    if text.starts_with("Skipping ") && text.ends_with(" files based on resume data.") {
        return Line::Resumed;
    }
    if text.starts_with("Preparing download for ")
        || text.starts_with("Verifying \"")
        || text.starts_with("Removing \"")
        || text.starts_with("Uninstalling DLC ")
    {
        return Line::Began;
    }
    if text.starts_with("Finished installation process in ")
        || text == "Game has been uninstalled."
        || text.starts_with("Successfully logged in as ")
        || text == "User data deleted."
    {
        return Line::Done;
    }
    Line::Other
}

/// What legendary prints before the Windows components a game lists.
const PREREQUISITES: &str = "This game lists the following prerequisites to be installed:";

/// `- <name>: <command>`: one Windows component.
fn prerequisite(text: &str) -> Option<Line> {
    let (name, command) = text.strip_prefix("- ")?.split_once(": ")?;
    (!name.is_empty()).then(|| Line::Prerequisite {
        name: cut(name, 200),
        command: cut(command, 1000),
    })
}

/// A line without the log prefix: what legendary prints on its standard output (the
/// Windows components after their announcement), or a Python traceback's last line, which
/// names the error.
fn bare(line: &str, prerequisites: bool) -> Line {
    let text = line.trim();
    if text == PREREQUISITES {
        return Line::PrerequisitesFollow;
    }
    if prerequisites && let Some(item) = prerequisite(text) {
        return item;
    }
    if is_network_failure(line) {
        Line::Failure(Failure::Unreachable)
    } else {
        Line::Other
    }
}

fn is_network_failure(text: &str) -> bool {
    [
        "ConnectionError",
        "Max retries exceeded",
        "Failed to establish a new connection",
        "NameResolutionError",
        "Temporary failure in name resolution",
        "getaddrinfo failed",
        "Read timed out",
        "ConnectTimeout",
        "RemoteDisconnected",
    ]
    .iter()
    .any(|w| text.contains(w))
}

fn failure_of(text: &str) -> Failure {
    if text.starts_with("Deleting") && text.contains("please remove") && text.ends_with("manually.")
    {
        Failure::FilesLeft
    } else if text.starts_with("Login aborted by user") {
        Failure::Aborted
    } else if text.contains("Not enough available disk space") {
        Failure::NoSpace
    } else if text.contains("No write access")
        || text.contains("make sure all necessary mounts are available")
        || (text.starts_with("Writing for ") && text.ends_with("failed!"))
    {
        Failure::CannotWrite
    } else if text.contains("Login failed")
        || text.contains("Log in failed")
        || text.contains("No saved credentials")
        || text.contains("not logged in")
        || text.contains("Login attempt failed")
    {
        Failure::SignedOut
    } else if text.starts_with("Could not find") && text.contains("in list of available games") {
        Failure::NotOwned
    } else if is_network_failure(text) {
        Failure::Unreachable
    } else if text.contains("is not installed")
        || text.contains("not installed!")
        || text.contains("not installed, cannot uninstall")
    {
        Failure::NotInstalled
    } else {
        Failure::Other
    }
}

/// `123.45 MiB` (the number, then exactly ` MiB`, maybe more after) as bytes.
fn mib(text: &str) -> Option<u64> {
    let (number, unit) = text.trim().split_once(' ')?;
    if !unit.starts_with("MiB") {
        return None;
    }
    let h = u64::from(hundredths(number)?);
    Some(h.checked_mul(1024 * 1024)? / 100)
}

/// `12.34`, `12.3` or `12` as hundredths; anything else is `None`.
fn hundredths(text: &str) -> Option<u32> {
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    if whole.is_empty()
        || whole.len() > 7
        || frac.len() > 2
        || !whole.bytes().all(|b| b.is_ascii_digit())
        || !frac.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let whole: u32 = whole.parse().ok()?;
    let frac: u32 = match frac.len() {
        0 => 0,
        1 => frac.parse::<u32>().ok()? * 10,
        _ => frac.parse().ok()?,
    };
    whole.checked_mul(100)?.checked_add(frac)
}

fn cut(text: &str, chars: usize) -> String {
    text.chars().take(chars).collect()
}

/// Bytes done so far, from what the lines of one run said: the share of the download
/// size when both are known, else the bytes downloaded, else nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tally {
    pub total: Option<u64>,
    pub share: Option<u32>,
    pub downloaded: Option<u64>,
}

impl Tally {
    /// Takes one line; true when the progress changed.
    pub fn take(&mut self, line: &Line) -> bool {
        match line {
            Line::DownloadSize(b) => self.total = Some(*b),
            Line::Progress(p) => self.share = Some(*p),
            Line::Downloaded(b) => self.downloaded = Some(*b),
            _ => return false,
        }
        true
    }

    /// `(done, total)` in bytes.
    pub fn bytes(&self) -> (u64, Option<u64>) {
        match (self.total, self.share, self.downloaded) {
            (Some(total), Some(share), _) => {
                let done = u128::from(total) * u128::from(share) / 10_000;
                (u64::try_from(done).unwrap_or(total).min(total), Some(total))
            }
            (total, _, Some(done)) => (total.map_or(done, |t| done.min(t)), total),
            (total, _, None) => (0, total),
        }
    }
}

// ----- JSON on standard output -----------------------------------------------------

/// What `status --offline --json` says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Status {
    /// The account's display name, `None` when not signed in. Personal: it goes to the
    /// window only.
    pub name: Option<String>,
    pub installed: u32,
}

/// The longest account name kept.
pub const MAX_NAME_CHARS: usize = 64;

/// Reads `status --json`; `None` when it is not that.
pub fn status(stdout: &str) -> Option<Status> {
    #[derive(Deserialize)]
    struct Raw {
        account: String,
        #[serde(default)]
        games_installed: u32,
    }
    let raw: Raw = serde_json::from_str(stdout.trim()).ok()?;
    let name = raw.account.trim();
    let signed_in = !name.is_empty() && name != "<not logged in>";
    Some(Status {
        name: signed_in.then(|| clean_name(name)),
        installed: raw.games_installed,
    })
}

/// A display name with control characters and the marks that turn the direction of text
/// dropped, at most [`MAX_NAME_CHARS`].
fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !turns_direction(*c))
        .take(MAX_NAME_CHARS)
        .collect()
}

/// The invisible marks that turn the direction of the text after them (a name holding
/// one would turn the words around it): U+061C, U+200E, U+200F, U+202A to U+202E, U+2066
/// to U+2069.
pub fn turns_direction(c: char) -> bool {
    matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// How many games `list --json` names; `None` when it is not a list.
pub fn games_listed(stdout: &str) -> Option<u32> {
    let list: Vec<serde::de::IgnoredAny> = serde_json::from_str(stdout.trim()).ok()?;
    u32::try_from(list.len()).ok()
}

/// What `list --json` says: how many games the account owns, and their app names (only
/// plain ones; at most [`MAX_LISTED_APPS`]). Nothing else of the answer is kept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub games: u32,
    pub apps: Vec<AppName>,
}

/// The most app names of a listing kept.
pub const MAX_LISTED_APPS: usize = 20_000;

/// Reads `list --json`; `None` when it is not a list.
pub fn listing(stdout: &str) -> Option<Listing> {
    #[derive(Deserialize)]
    struct Entry {
        #[serde(default)]
        app_name: Option<String>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Item {
        Game(Entry),
        Other(serde::de::IgnoredAny),
    }
    let list: Vec<Item> = serde_json::from_str(stdout.trim()).ok()?;
    let games = u32::try_from(list.len()).ok()?;
    let apps = list
        .into_iter()
        .filter_map(|item| match item {
            Item::Game(Entry {
                app_name: Some(name),
            }) => AppName::new(&name),
            _ => None,
        })
        .take(MAX_LISTED_APPS)
        .collect();
    Some(Listing { games, apps })
}

/// The folder legendary keeps for `app` in an account's `installed.json` (its
/// `install_path`); `None` when the list cannot be read, does not name the game, or names
/// no folder.
pub fn install_path(json: &str, app: &AppName) -> Option<String> {
    #[derive(Deserialize)]
    struct Game {
        #[serde(default)]
        install_path: Option<String>,
    }
    let map: std::collections::BTreeMap<String, serde_json::Value> =
        serde_json::from_str(json).ok()?;
    let game: Game = serde_json::from_value(map.get(app.as_str())?.clone()).ok()?;
    game.install_path.filter(|p| !p.is_empty())
}

/// The games legendary keeps as installed in an account's folder (`installed.json`, an
/// object keyed by app name). Names that are not plain app names are left out.
pub fn installed_apps(json: &str) -> Option<Vec<AppName>> {
    let map: std::collections::BTreeMap<String, serde::de::IgnoredAny> =
        serde_json::from_str(json).ok()?;
    Some(map.keys().filter_map(|k| AppName::new(k)).collect())
}

/// What `launch <app> --json` says legendary would start. Asobia starts it itself
/// (`LaunchSpec`, the launch step of the plan): not yet wired. Its arguments hold a
/// one-time code (`-AUTH_PASSWORD=`), so `Debug` shows no argument and no folder.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct LaunchPlan {
    pub game_executable: String,
    pub game_directory: String,
    pub working_directory: String,
    /// The game's own, Epic's, then the user's arguments, in that order.
    pub args: Vec<String>,
    pub environment: Vec<(String, String)>,
    /// A command legendary would run before the game: Asobia does not, and says so.
    pub pre_launch_command: Option<String>,
}

impl std::fmt::Debug for LaunchPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchPlan")
            .field("args", &self.args.len())
            .field("environment", &self.environment.len())
            .field("pre_launch_command", &self.pre_launch_command.is_some())
            .finish()
    }
}

/// Reads `launch --json`; `None` when it is not that (no program).
pub fn launch_plan(stdout: &str) -> Option<LaunchPlan> {
    #[derive(Deserialize)]
    struct Raw {
        #[serde(default)]
        game_executable: String,
        #[serde(default)]
        game_directory: String,
        #[serde(default)]
        working_directory: String,
        #[serde(default)]
        game_parameters: Vec<String>,
        #[serde(default)]
        egl_parameters: Vec<String>,
        #[serde(default)]
        user_parameters: Vec<String>,
        #[serde(default)]
        environment: std::collections::BTreeMap<String, String>,
        #[serde(default)]
        pre_launch_command: String,
    }
    let raw: Raw = serde_json::from_str(stdout.trim()).ok()?;
    if raw.game_executable.is_empty() {
        return None;
    }
    let mut args = raw.game_parameters;
    args.extend(raw.egl_parameters);
    args.extend(raw.user_parameters);
    Some(LaunchPlan {
        game_executable: raw.game_executable,
        game_directory: raw.game_directory,
        working_directory: raw.working_directory,
        args,
        environment: raw.environment.into_iter().collect(),
        pre_launch_command: (!raw.pre_launch_command.trim().is_empty())
            .then_some(raw.pre_launch_command),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    #[test]
    fn the_lines_of_a_download_are_read_exactly() {
        let cases = [
            (
                "[cli] INFO: Install size: 1234.56 MiB",
                Line::InstallSize(123_456 * MIB / 100),
            ),
            (
                "[cli] INFO: Download size: 64.00 MiB (Compression savings: 18.9%)",
                Line::DownloadSize(64 * MIB),
            ),
            (
                "[DLManager] INFO: = Progress: 12.34% (123/1000), Running for 00:00:10, ETA: 00:01:20",
                Line::Progress(1234),
            ),
            (
                "[DLManager] INFO:  - Downloaded: 32.00 MiB, Written: 40.00 MiB",
                Line::Downloaded(32 * MIB),
            ),
            (
                "[cli] INFO: Finished installation process in 12.34 seconds.",
                Line::Done,
            ),
            ("[cli] INFO: Game has been uninstalled.", Line::Done),
            (
                "[cli] INFO: Successfully logged in as \"Someone\" via WebView",
                Line::Done,
            ),
            ("[cli] INFO: User data deleted.", Line::Done),
        ];
        for (line, want) in cases {
            assert_eq!(read(line, false), want, "{line}");
        }
    }

    #[test]
    fn lines_that_are_almost_right_are_nothing() {
        for line in [
            "[DLManager] INFO: = Progress: 120.00% (1/1), ",
            "[DLManager] INFO: = Progress: 1e3% (1/1), ",
            "[DLManager] INFO: = Progress: -1.00% (1/1), ",
            "[DLManager] INFO: = Progress: 12.345% (1/1), ",
            "[cli] INFO: Download size: 12.00 GiB",
            "[cli] INFO: Download size: lots MiB",
            "[cli] DEBUG: Install size: 12.00 MiB",
            "[cli]INFO: Install size: 12.00 MiB",
            "cli INFO: Install size: 12.00 MiB",
            "[c l i] INFO: Install size: 12.00 MiB",
            "[cli] NOTICE: Install size: 12.00 MiB",
            "",
            "= Progress: 12.00% (1/1)",
        ] {
            assert_eq!(read(line, false), Line::Other, "{line:?}");
        }
    }

    #[test]
    fn failures_are_told_apart() {
        let cases = [
            (
                "[cli] CRITICAL:  ! Failure: Not enough available disk space! 1.00 GiB < 2.00 GiB",
                Failure::NoSpace,
            ),
            (
                "[cli] ERROR: No write access to \"X\"",
                Failure::CannotWrite,
            ),
            (
                "[cli] CRITICAL:  ! Failure: Install path \"X\" does not exist, make sure all necessary mounts are available.",
                Failure::CannotWrite,
            ),
            (
                "[cli] ERROR: Login failed! Cannot continue with download process.",
                Failure::SignedOut,
            ),
            (
                "[cli] ERROR: Login attempt failed, please see log for details.",
                Failure::SignedOut,
            ),
            (
                "[cli] ERROR: Could not find \"X\" in list of available games, did you type the name correctly?",
                Failure::NotOwned,
            ),
            (
                "[Core] ERROR: requests.exceptions.ConnectionError: Max retries exceeded",
                Failure::Unreachable,
            ),
            (
                "[cli] ERROR: Game \"X\" is not installed",
                Failure::NotInstalled,
            ),
            // legendary 0.21.1's own words (`uninstall_game` in its cli).
            (
                "[cli] ERROR: Game Sugar not installed, cannot uninstall!",
                Failure::NotInstalled,
            ),
            (
                "[Core] ERROR: Deleting \"X\" failed, please remove manually.",
                Failure::FilesLeft,
            ),
            (
                "[Core] ERROR: Deleting failed with PermissionError(13), please remove X manually.",
                Failure::FilesLeft,
            ),
            (
                "[WebViewLogin] ERROR: Login aborted by user.",
                Failure::Aborted,
            ),
            (
                "[cli] CRITICAL: Installation cannot proceed, exiting.",
                Failure::Other,
            ),
        ];
        for (line, want) in cases {
            assert_eq!(read(line, false), Line::Failure(want), "{line}");
        }
        assert_eq!(
            read(
                "requests.exceptions.ConnectionError: HTTPSConnectionPool(...): Max retries exceeded",
                false
            ),
            Line::Failure(Failure::Unreachable)
        );
        assert_eq!(
            read("[cli] WARNING: Something odd, carrying on", false),
            Line::Other
        );
    }

    /// legendary 0.21.1 prints them with `print()` on its standard output, without the log
    /// prefix (`_handle_postinstall` in its cli).
    #[test]
    fn components_are_read_only_after_their_announcement() {
        assert_eq!(
            read(
                "This game lists the following prerequisites to be installed:",
                false
            ),
            Line::PrerequisitesFollow
        );
        let item = "- Visual C++ 2019: Redist/vc_redist.x64.exe /quiet /norestart";
        let want = Line::Prerequisite {
            name: "Visual C++ 2019".into(),
            command: "Redist/vc_redist.x64.exe /quiet /norestart".into(),
        };
        assert_eq!(read(item, true), want);
        assert_eq!(read(item, false), Line::Other);
        // The same with the log prefix is read too, but only the cli's: a download's
        // progress line that comes late on the other output is no component.
        assert_eq!(read(&format!("[cli] INFO: {item}"), true), want);
        assert!(!matches!(
            read(
                "[DLManager] INFO:  - Downloaded: 60.40 MiB, Written: 80.00 MiB",
                true
            ),
            Line::Prerequisite { .. }
        ));
    }

    #[test]
    fn a_download_that_goes_on_says_so() {
        assert_eq!(
            read(
                "[DLManager] INFO: Skipping 12 files based on resume data.",
                false
            ),
            Line::Resumed
        );
        assert_eq!(
            read("Skipping 12 files based on resume data.", false),
            Line::Other
        );
    }

    /// The lines legendary 0.21.1 prints as it begins its work on a game (read from its
    /// source): before them it changed no file.
    #[test]
    fn the_start_of_the_work_is_read() {
        for line in [
            "[cli] INFO: Preparing download for \"Fake Sugar\" (Sugar)...",
            "[cli] INFO: Verifying \"Fake Sugar\" version \"1\"",
            "[cli] INFO: Removing \"Fake Sugar\" from \"somewhere\"...",
            "[cli] INFO: Uninstalling DLC \"Extra\"...",
        ] {
            assert_eq!(read(line, false), Line::Began, "{line}");
        }
        assert_eq!(read("Preparing download for x", false), Line::Other);
        assert_eq!(
            read("[cli] INFO: Preparing something else", false),
            Line::Other
        );
    }

    #[test]
    fn the_tally_turns_lines_into_bytes() {
        let mut tally = Tally::default();
        assert_eq!(tally.bytes(), (0, None));
        assert!(tally.take(&Line::DownloadSize(100 * MIB)));
        assert_eq!(tally.bytes(), (0, Some(100 * MIB)));
        assert!(tally.take(&Line::Progress(2500)));
        assert_eq!(tally.bytes(), (25 * MIB, Some(100 * MIB)));
        assert!(!tally.take(&Line::Other));
        let mut bytes_only = Tally::default();
        bytes_only.take(&Line::Downloaded(7 * MIB));
        assert_eq!(bytes_only.bytes(), (7 * MIB, None));
    }

    #[test]
    fn status_gives_the_name_or_none() {
        let signed = r#"{"account": "Some Player", "games_available": 12, "games_installed": 2, "egl_sync_enabled": false, "config_directory": "x"}"#;
        assert_eq!(
            status(signed),
            Some(Status {
                name: Some("Some Player".into()),
                installed: 2
            })
        );
        let out = r#"{"account": "<not logged in>", "games_available": 0, "games_installed": 0}"#;
        assert_eq!(
            status(out),
            Some(Status {
                name: None,
                installed: 0
            })
        );
        assert_eq!(status("not json"), None);
        let long = format!(
            r#"{{"account": "{}\u0007", "games_installed": 0}}"#,
            "n".repeat(100)
        );
        let name = status(&long).and_then(|s| s.name).unwrap_or_default();
        assert_eq!(name.chars().count(), MAX_NAME_CHARS);
        // A mark that turns the direction of the text goes too.
        let turned = r#"{"account": "Evil\u202eyalP", "games_installed": 0}"#;
        assert_eq!(
            status(turned).and_then(|s| s.name).as_deref(),
            Some("EvilyalP")
        );
    }

    #[test]
    fn lists_and_installed_games_are_counted_and_checked() {
        assert_eq!(
            games_listed(r#"[{"app_name": "A"}, {"app_name": "B"}]"#),
            Some(2)
        );
        assert_eq!(games_listed("{}"), None);
        let installed = installed_apps(r#"{"Sugar": {"title": "x"}, "-bad": {}, "Kinglet": {}}"#)
            .unwrap_or_default();
        let names: Vec<&str> = installed.iter().map(AppName::as_str).collect();
        assert_eq!(names, ["Kinglet", "Sugar"]);
        assert_eq!(installed_apps("[]"), None);
    }

    #[test]
    fn a_launch_plan_joins_its_arguments_and_hides_them_in_debug() {
        let json = r#"{"game_executable": "Game.exe", "game_directory": "D:/G/Sugar",
            "working_directory": "D:/G/Sugar", "game_parameters": ["-a"],
            "egl_parameters": ["-AUTH_PASSWORD=secret", "-epicapp=Sugar"],
            "user_parameters": ["-u"], "environment": {"X": "1"}, "pre_launch_command": ""}"#;
        let plan = launch_plan(json).unwrap_or_default();
        assert_eq!(
            plan.args,
            ["-a", "-AUTH_PASSWORD=secret", "-epicapp=Sugar", "-u"]
        );
        assert_eq!(plan.pre_launch_command, None);
        assert!(!format!("{plan:?}").contains("secret"));
        assert_eq!(launch_plan(r#"{"game_executable": ""}"#), None);
    }
}
