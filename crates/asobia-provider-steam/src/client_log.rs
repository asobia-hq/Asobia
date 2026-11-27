//! What Steam says about a launch it was asked for: the lines of its
//! console log, `logs/console_log.txt`, about the app (read only, like
//! every Steam file).
//!
//! Steam writes a line for each step of a launch (seen on Steam of
//! November 2026; the words of other versions may differ, and then nothing
//! is heard and the start timeout alone decides):
//!
//! ```text
//! [2026-11-27 01:07:23] GameAction [AppID 10, ActionID 1] : LaunchApp changed task to SynchronizingCloud with ""
//! [2026-11-27 01:07:24] GameAction [AppID 10, ActionID 1] : LaunchApp waiting for user response to ShowLaunchOption ""
//! [2026-11-27 01:07:24] GameAction [AppID 10, ActionID 1] : LaunchApp continues with user response "ShowLaunchOption"
//! [2026-11-27 01:07:24] GameAction [AppID 10, ActionID 1] : LaunchApp changed task to Completed with ""
//! [2026-11-27 01:08:25] GameAction [AppID 20, ActionID 2] : LaunchApp failed with AppError_5 with ""
//! ```
//!
//! | Line | Said |
//! |---|---|
//! | `failed with AppError_5` | refused: the signed-in account does not own the game (no licence) |
//! | `failed with AppError_18` | refused: not installed |
//! | `failed with AppError_<other>`, `changed task to Failed` | refused, other |
//! | `waiting for user response to <step>` | asking (Steam auto-answers some steps within the second; the core lets a question hold its clock only while no newer word comes) |
//! | `changed task to Completed` | started (Steam created the game's process) |
//! | any other `changed task to`, `continues with user response` | working |
//!
//! Only a line that starts with the time stamp and then `GameAction` counts:
//! Steam echoes text it is handed (a `steam://` link a web page opened), and
//! such text must not speak for it.
//!
//! The cursor is a byte offset in the file. Steam starts a new log when it
//! starts (the old one becomes `console_log.previous.txt`), so a file
//! shorter than the cursor is a new one and is read from its start: a cold
//! Steam that the launch woke up is heard too. Only whole lines are read;
//! a line being written is read next time.

use asobia_api::{
    ClientCursor, ClientNews, ClientRefusal, ClientSays, HostApi, HostError, HostPath,
    ProviderError,
};

/// The console log inside the Steam folder.
pub(crate) const CONSOLE_LOG: &str = "logs/console_log.txt";

/// The most read of it (real: Steam starts a new file at about 512 KiB).
pub(crate) const CONSOLE_LOG_MAX_BYTES: u64 = 8 * 1024 * 1024;

/// The longest line looked at (real lines are well under 1 KiB).
const MAX_LINE_BYTES: usize = 4 * 1024;

/// What Steam said about `app` since `since` (see the module docs).
pub(crate) fn launch_news(
    host: &dyn HostApi,
    steam: &HostPath,
    app: u32,
    since: Option<ClientCursor>,
) -> Result<ClientNews, ProviderError> {
    let bytes = match host.read_file(&steam.join(CONSOLE_LOG), CONSOLE_LOG_MAX_BYTES) {
        Ok(bytes) => bytes,
        // No log yet (a Steam that never ran): nothing said so far.
        Err(HostError::NotFound) => Vec::new(),
        Err(cause) => return Err(ProviderError::Host { cause }),
    };
    let len = bytes.len() as u64;
    let Some(since) = since else {
        return Ok(ClientNews {
            cursor: ClientCursor(len),
            said: None,
        });
    };
    let from = if since.0 > len { 0 } else { since.0 };
    let tail = usize::try_from(from)
        .ok()
        .and_then(|from| bytes.get(from..))
        .unwrap_or_default();
    let whole = tail.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    let said = last_word(&tail[..whole], app);
    Ok(ClientNews {
        cursor: ClientCursor(from + whole as u64),
        said,
    })
}

/// Steam's last word about `app` in these whole lines. A refusal keeps its
/// reason through the `changed task to Failed` that follows it.
fn last_word(lines: &[u8], app: u32) -> Option<ClientSays> {
    let marker = format!("GameAction [AppID {app}, ActionID ");
    let mut said = None;
    for line in lines.split(|&b| b == b'\n') {
        if line.len() > MAX_LINE_BYTES {
            continue;
        }
        let Ok(line) = std::str::from_utf8(line) else {
            continue;
        };
        // Only Steam's own words: the marker right after the time stamp,
        // never somewhere inside a line (Steam echoes text it was handed,
        // such as `ExecuteSteamURL: "<a link from a web page>"`).
        let Some(rest) = after_stamp(line).and_then(|rest| rest.strip_prefix(&marker)) else {
            continue;
        };
        // `<n>] : LaunchApp <what>`
        let Some((action, what)) = rest.split_once("] : LaunchApp ") else {
            continue;
        };
        if action.is_empty() || !action.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let Some(word) = word_of(what.trim_end()) else {
            continue;
        };
        let refused_before = matches!(said, Some(ClientSays::Refused { .. }));
        let generic_failure =
            word == ClientSays::Refused {
                reason: ClientRefusal::Other,
            } && what.starts_with("changed task to Failed");
        if refused_before && generic_failure {
            continue;
        }
        said = Some(word);
    }
    said
}

/// The line after its time stamp `[2026-11-27 01:07:23] `: digits, `-`, `:`
/// and spaces in brackets, at the very start. `None`: not a line of Steam's.
fn after_stamp(line: &str) -> Option<&str> {
    let (stamp, rest) = line.strip_prefix('[')?.split_once("] ")?;
    let plain = !stamp.is_empty()
        && stamp
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'-' | b':' | b' '));
    plain.then_some(rest)
}

/// What one `LaunchApp ...` line says, if it is one of the known words.
fn word_of(what: &str) -> Option<ClientSays> {
    if let Some(error) = what.strip_prefix("failed with AppError_") {
        let digits: String = error.chars().take_while(char::is_ascii_digit).collect();
        let reason = match digits.as_str() {
            "5" => ClientRefusal::NotOwned,
            "18" => ClientRefusal::NotInstalled,
            _ => ClientRefusal::Other,
        };
        return Some(ClientSays::Refused { reason });
    }
    if what.starts_with("waiting for user response to ") {
        return Some(ClientSays::Asking);
    }
    if what.starts_with("continues with user response") {
        return Some(ClientSays::Working);
    }
    let task = what.strip_prefix("changed task to ")?;
    let task = task.split(' ').next().unwrap_or_default();
    Some(match task {
        "Completed" => ClientSays::Started,
        "Failed" => ClientSays::Refused {
            reason: ClientRefusal::Other,
        },
        "" => return None,
        _ => ClientSays::Working,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_api::HostOs;
    use asobia_api::fake_host::FakeHost;

    const STEAM: &str = r"C:\Steam";

    fn line(app: u32, what: &str) -> String {
        format!("[2026-11-27 01:07:23] GameAction [AppID {app}, ActionID 1] : LaunchApp {what}\n")
    }

    fn host(text: &str) -> FakeHost {
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(&format!(r"{STEAM}\logs\console_log.txt"), text.as_bytes());
        host
    }

    fn news(host: &FakeHost, since: Option<u64>) -> ClientNews {
        launch_news(host, &HostPath::new(STEAM), 10, since.map(ClientCursor)).unwrap()
    }

    #[test]
    fn the_start_is_where_the_log_ends_and_says_nothing() {
        let text = line(10, "failed with AppError_5 with \"\"");
        let start = news(&host(&text), None);
        assert_eq!(start.cursor, ClientCursor(text.len() as u64));
        assert_eq!(start.said, None);
        // No log at all: nothing said, from the start.
        let none = launch_news(
            &FakeHost::new(HostOs::Windows),
            &HostPath::new(STEAM),
            10,
            None,
        )
        .unwrap();
        assert_eq!(none.cursor, ClientCursor(0));
    }

    #[test]
    fn steps_of_a_launch_read_as_words() {
        let before = line(10, "changed task to Completed with \"\"");
        let cases = [
            (
                "changed task to SynchronizingCloud with \"\"",
                ClientSays::Working,
            ),
            (
                "waiting for user response to ShowLaunchOption \"\"",
                ClientSays::Asking,
            ),
            (
                "continues with user response \"ShowLaunchOption\"",
                ClientSays::Working,
            ),
            ("changed task to Completed with \"\"", ClientSays::Started),
            (
                "failed with AppError_5 with \"\"",
                ClientSays::Refused {
                    reason: ClientRefusal::NotOwned,
                },
            ),
            (
                "failed with AppError_18 with \"\"",
                ClientSays::Refused {
                    reason: ClientRefusal::NotInstalled,
                },
            ),
            (
                "failed with AppError_51 with \"\"",
                ClientSays::Refused {
                    reason: ClientRefusal::Other,
                },
            ),
        ];
        for (what, said) in cases {
            let text = format!("{before}{}", line(10, what));
            let got = news(&host(&text), Some(before.len() as u64));
            assert_eq!(got.said, Some(said), "{what}");
            assert_eq!(got.cursor, ClientCursor(text.len() as u64));
        }
    }

    #[test]
    fn a_refusal_keeps_its_reason_through_the_failed_task() {
        let text = format!(
            "{}{}",
            line(10, "failed with AppError_5 with \"\""),
            line(10, "changed task to Failed with \"\"")
        );
        assert_eq!(
            news(&host(&text), Some(0)).said,
            Some(ClientSays::Refused {
                reason: ClientRefusal::NotOwned
            })
        );
    }

    #[test]
    fn other_apps_lines_and_odd_lines_say_nothing() {
        let text = [
            line(100, "failed with AppError_5 with \"\""),
            line(1, "changed task to Completed with \"\""),
            "[2026-11-27 01:08:25] ExecuteSteamURL: \"steam://rungameid/10\"\n".to_owned(),
            "GameAction [AppID 10, ActionID x] : LaunchApp changed task to Completed\n".to_owned(),
            format!(
                "{}\n",
                "GameAction [AppID 10, ActionID 1] : LaunchApp ".repeat(200)
            ),
            "\u{fffd}garbage\n".to_owned(),
        ]
        .concat();
        let mut bytes = text.into_bytes();
        bytes.extend_from_slice(b"\xff\xfe not text\n");
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(r"C:\Steam\logs\console_log.txt", bytes);
        assert_eq!(news(&host, Some(0)).said, None);
    }

    /// Red team: Steam echoes text handed to it (a `steam://` link from a web
    /// page, a game's own output). Such text must not speak for Steam: a
    /// fake refusal would end the launch as if nothing could run, while the
    /// game starts anyway.
    #[test]
    fn steams_words_only_at_the_start_of_a_line() {
        let fakes = [
            format!(
                "[2026-11-27 01:08:25] ExecuteSteamURL: \"steam://run/1/{}\"\n",
                line(10, "failed with AppError_5 with \"\"").trim_end()
            ),
            format!("junk {}", line(10, "changed task to Completed with \"\"")),
            "[not a time] GameAction [AppID 10, ActionID 1] : LaunchApp failed with AppError_5\n"
                .to_owned(),
        ];
        for fake in fakes {
            assert_eq!(news(&host(&fake), Some(0)).said, None, "{fake}");
        }
        // Steam's own line still counts.
        let real = line(10, "failed with AppError_5 with \"\"");
        assert_eq!(
            news(&host(&real), Some(0)).said,
            Some(ClientSays::Refused {
                reason: ClientRefusal::NotOwned
            })
        );
    }

    #[test]
    fn a_line_being_written_waits_for_its_end() {
        let done = line(10, "changed task to SynchronizingCloud with \"\"");
        let text = format!("{done}[2026-11-27 01:07:23] GameAction [AppID 10, Act");
        let got = news(&host(&text), Some(0));
        assert_eq!(got.said, Some(ClientSays::Working));
        assert_eq!(got.cursor, ClientCursor(done.len() as u64));
    }

    /// A cold Steam started a new log: shorter than the cursor, read from
    /// its start.
    #[test]
    fn a_new_log_is_read_from_its_start() {
        let text = line(10, "failed with AppError_5 with \"\"");
        let got = news(&host(&text), Some(500_000));
        assert_eq!(
            got.said,
            Some(ClientSays::Refused {
                reason: ClientRefusal::NotOwned
            })
        );
        assert_eq!(got.cursor, ClientCursor(text.len() as u64));
    }

    #[test]
    fn a_log_that_cannot_be_read_is_an_error() {
        let mut host = FakeHost::new(HostOs::Windows);
        host.add_file(
            r"C:\Steam\logs\console_log.txt",
            vec![b'a'; 9 * 1024 * 1024],
        );
        assert!(launch_news(&host, &HostPath::new(STEAM), 10, None).is_err());
    }
}
