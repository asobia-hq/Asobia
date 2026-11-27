//! Adding the user's own games, without Qt: what a file dragged over the window is (by its
//! name, at once, for the drop overlay), what the daemon says about a dropped or picked file
//! (`library.inspect`), adding it (`library.add`), and the system's file dialog for the
//! window's + button (`asobia-platform`'s `file_picker`).
//!
//! ```text
//! drag over the window ── drop_kind(urls) ──> "game" | "other" | "many" (the overlay's words)
//! drop / pick ── local_path(url) ── inspect ──> sheet: icon, title, Add / Cancel
//!                                               (a Steam game: "it comes from Steam")
//!   a program ── identify (1.6) ──> "Is it X?": the best guess and up to 2 others, Yes / No
//! Add ── add(path, title, guess said yes to) ──> GameSummary ──> a new row of the grid
//! ```
//!
//! The paths travel only between the window, this module and the daemon: never into the log,
//! which gets machine keys only. All calls to the daemon block: the bridge runs them on a
//! background thread.

use asobia_rpc::CallError;
use asobia_rpc::methods::add::{
    AddParams, FileKind, IdentifyCandidate, InspectParams, InspectResult, LibraryAdd,
    LibraryIdentify, LibraryInspect,
};
use asobia_rpc::methods::library::GameSummary;

use crate::daemon_link::{Link, LinkError, supports_since};
use crate::library_rows;

/// The hello feature of a daemon that answers `library.inspect` and `library.add` (1.5).
pub const FEATURE_ADD_GAMES: &str = "add_games";
/// The protocol minor of those methods.
pub const ADD_GAMES_MINOR: u32 = 5;
/// The hello feature of a daemon that answers `library.identify` (1.6).
pub const FEATURE_IDENTIFY: &str = "identify";
/// The most guesses "Is it X?" offers: the best one and two others.
pub const MAX_GUESSES: usize = 3;
/// The sources of a guess the window knows; a guess from any other is left out.
const GUESS_SOURCES: [&str; 3] = ["ludusavi_folder", "ludusavi_name", "steam_store"];

/// The extensions a drop can be a game by: a program, a shortcut, an Internet shortcut.
const GAME_EXTENSIONS: [&str; 3] = ["exe", "lnk", "url"];

/// What a drag over the window carries, judged by its names only (nothing is read while it
/// is dragged): `"game"` (one file that may be a game), `"many"` (more than one file: one at
/// a time), `"other"` (a file that is not a program, a shortcut or a link, a folder, a web
/// address), `"none"` (nothing to drop).
pub fn drop_kind(urls: &[String]) -> &'static str {
    match urls {
        [] => "none",
        [one] => match local_path(one) {
            Some(path) if GAME_EXTENSIONS.contains(&extension(&path).as_str()) => "game",
            _ => "other",
        },
        _ => "many",
    }
}

/// The extension of a path's last part, lower case ("" for none).
pub fn extension(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or("");
    name.rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .unwrap_or_default()
}

/// The local path of a `file:` URL as Qt gives a dropped file (`file:///C:/Games/x.exe`,
/// `file:///srv/games/x.exe`), percent escapes decoded and, on Windows, with backslashes; a
/// plain absolute path is taken as it is. `None` for anything else: another scheme, a file on
/// a server (`file://server/share/x.exe`), a path that is not valid UTF-8 once decoded.
pub fn local_path(url: &str) -> Option<String> {
    let rest = match url.get(..8) {
        Some(head) if head.eq_ignore_ascii_case("file:///") => &url[8..],
        _ if url
            .get(..5)
            .is_some_and(|h| h.eq_ignore_ascii_case("file:")) =>
        {
            return None;
        }
        _ if std::path::Path::new(url).is_absolute() => return Some(url.to_owned()),
        _ => return None,
    };
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = rest.get(i + 1..i + 3)?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    let path = String::from_utf8(out).ok()?;
    // A fourth slash (`file:////server/share`) names a server too.
    if path.chars().any(char::is_control) || path.starts_with(['/', '\\']) {
        return None;
    }
    // `C:/...` on Windows; `/srv/...` elsewhere (the URL's third slash is the root).
    let drive =
        path.len() >= 2 && path.as_bytes()[1] == b':' && path.as_bytes()[0].is_ascii_alphabetic();
    Some(if drive {
        path.replace('/', "\\")
    } else {
        format!("/{path}")
    })
}

/// What the daemon said about a file, ready for the sheet. Texts are plain and short; the
/// icon is a URL the window may load (the cover's rules) or "".
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inspected {
    /// `"program"` or `"steam"`.
    pub kind: &'static str,
    pub title: String,
    pub file_name: String,
    pub from_shortcut: bool,
    pub icon: String,
    /// `#rrggbb`, or "".
    pub seed_color: String,
    /// The library's game this already is, or "".
    pub in_library: String,
}

/// Why a file was not taken, as the window words it: the machine key and its values.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Refusal {
    pub kind: String,
    /// `add.unsupported_file`: the extension, when the daemon named one.
    pub ext: String,
    /// `add.already_added`: the game it is.
    pub game: String,
}

impl Refusal {
    fn of(error: LinkError) -> Self {
        let mut refusal = Refusal {
            kind: error.kind(),
            ..Refusal::default()
        };
        if let LinkError::Call(CallError::Rpc(e)) = &error {
            let short = |name: &str| {
                e.params
                    .get(name)
                    .and_then(|v| v.as_str())
                    .filter(|v| {
                        v.len() <= 100 && v.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    })
                    .unwrap_or_default()
                    .to_owned()
            };
            refusal.ext = short("ext");
            refusal.game = short("game");
        }
        refusal
    }

    fn key(kind: &str) -> Self {
        Refusal {
            kind: kind.to_owned(),
            ..Refusal::default()
        }
    }
}

/// `library.inspect`.
pub fn inspect(link: &Link, path: &str) -> Result<Inspected, Refusal> {
    let found: InspectResult = link
        .client
        .call::<LibraryInspect>(&InspectParams {
            path: path.to_owned(),
        })
        .map_err(|e| Refusal::of(LinkError::Call(e)))?;
    let plain = |text: Option<&str>, max: usize| crate::plain_text(text.unwrap_or_default(), max);
    let kind = match found.kind {
        FileKind::Program => "program",
        FileKind::Steam => "steam",
        FileKind::Unknown => return Err(Refusal::key("add.unsupported_file")),
    };
    Ok(Inspected {
        kind,
        title: plain(found.title.as_deref(), 200).trim().to_owned(),
        file_name: plain(found.file_name.as_deref(), 120),
        from_shortcut: found.from_shortcut,
        icon: found
            .icon
            .as_deref()
            .and_then(library_rows::cover_url)
            .unwrap_or_default(),
        seed_color: found
            .seed_color
            .filter(|c| crate::scheme::parse_hex(c).is_some())
            .unwrap_or_default(),
        in_library: found.in_library.map(|g| g.0).unwrap_or_default(),
    })
}

/// Whether the daemon guesses what a program is (minor 6 and the feature).
pub fn can_identify(link: &Link) -> bool {
    supports_since(link, 6, FEATURE_IDENTIFY)
}

/// A guess as the window may show it and send back: a plain title, an app id of digits
/// only, a source the window knows. `None` for one that is not.
pub fn clean_guess(guess: IdentifyCandidate) -> Option<IdentifyCandidate> {
    // One plain line, without the characters that reorder or hide the text around them.
    let title: String = crate::plain_text(&guess.title, 200)
        .chars()
        .filter(|c| {
            !matches!(c, '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{206F}' | '\u{FEFF}')
        })
        .collect();
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    let app_ok = guess
        .steam_app
        .as_deref()
        .is_none_or(|a| !a.is_empty() && a.len() <= 10 && a.bytes().all(|b| b.is_ascii_digit()));
    (!title.is_empty() && app_ok && GUESS_SOURCES.contains(&guess.source.as_str())).then_some(
        IdentifyCandidate {
            title,
            steam_app: guess.steam_app,
            source: guess.source,
            save_rules: guess.save_rules,
        },
    )
}

/// `library.identify`: what the program may be, best first, at most [`MAX_GUESSES`], each
/// cleaned ([`clean_guess`]); a guess the window cannot take is left out. Nothing is applied:
/// the window asks "Is it X?".
pub fn identify(link: &Link, path: &str) -> Result<Vec<IdentifyCandidate>, Refusal> {
    let found = link
        .client
        .call::<LibraryIdentify>(&InspectParams {
            path: path.to_owned(),
        })
        .map_err(|e| Refusal::of(LinkError::Call(e)))?;
    let mut guesses: Vec<IdentifyCandidate> = Vec::new();
    for guess in found.candidates.into_iter().filter_map(clean_guess) {
        if guesses.len() < MAX_GUESSES && !guesses.iter().any(|g| g.title == guess.title) {
            guesses.push(guess);
        }
    }
    Ok(guesses)
}

/// `library.add`: the new game as the library lists it. `guess` is the one the user said
/// yes to ("Is it X?"), if any.
pub fn add(
    link: &Link,
    path: &str,
    title: &str,
    guess: Option<IdentifyCandidate>,
) -> Result<GameSummary, Refusal> {
    link.client
        .call::<LibraryAdd>(&AddParams {
            path: path.to_owned(),
            title: title.trim().to_owned(),
            args: None,
            guess: guess.and_then(clean_guess),
        })
        .map(|r| r.game)
        .map_err(|e| Refusal::of(LinkError::Call(e)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dragged_files_are_judged_by_their_names() {
        let urls = |list: &[&str]| list.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            drop_kind(&urls(&["file:///C:/Games/Ember/Ember.EXE"])),
            "game"
        );
        assert_eq!(
            drop_kind(&urls(&["file:///D:/Shortcuts/Ember.lnk"])),
            "game"
        );
        assert_eq!(
            drop_kind(&urls(&["file:///D:/Shortcuts/Hades.url"])),
            "game"
        );
        assert_eq!(drop_kind(&urls(&["file:///C:/Games/notes.txt"])), "other");
        assert_eq!(drop_kind(&urls(&["file:///C:/Games"])), "other");
        assert_eq!(drop_kind(&urls(&["https://example.com/game.exe"])), "other");
        assert_eq!(drop_kind(&urls(&["file://server/share/game.exe"])), "other");
        assert_eq!(
            drop_kind(&urls(&["file:///C:/a.exe", "file:///C:/b.exe"])),
            "many"
        );
        assert_eq!(drop_kind(&[]), "none");
    }

    #[test]
    fn guesses_the_window_cannot_take_are_left_out() {
        let guess = |title: &str, app: Option<&str>, source: &str| IdentifyCandidate {
            title: title.to_owned(),
            steam_app: app.map(str::to_owned),
            source: source.to_owned(),
            save_rules: 1,
        };
        let kept = clean_guess(guess(" Ember\u{202e} Tide ", Some("77"), "steam_store")).unwrap();
        assert_eq!(kept.title, "Ember Tide");
        for bad in [
            guess("  ", None, "ludusavi_name"),
            guess("Ember", Some("7x"), "ludusavi_name"),
            guess("Ember", Some(""), "ludusavi_name"),
            guess("Ember", None, "a_rumour"),
        ] {
            assert_eq!(clean_guess(bad.clone()), None, "{bad:?}");
        }
    }

    #[test]
    fn the_fake_daemon_guesses_by_the_path_and_takes_a_yes() {
        let transport = crate::fake_daemon::start_in(crate::fake_daemon::Mode::Normal)
            .unwrap()
            .0;
        let link = crate::daemon_link::connect_over(transport).unwrap();
        assert!(can_identify(&link));
        let guesses = identify(&link, r"C:\Games\Ember Tide\ember.exe").unwrap();
        assert_eq!(guesses.len(), 3);
        assert_eq!(guesses[0].title, "Ember Tide");
        assert!(
            identify(&link, r"C:\Games\Nothing\x.exe")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn file_urls_become_local_paths() {
        assert_eq!(
            local_path("file:///C:/Games/My%20Game/%D0%98%D0%B3%D1%80%D0%B0.exe").as_deref(),
            Some(r"C:\Games\My Game\Игра.exe")
        );
        assert_eq!(
            local_path("file:///srv/games/game.exe").as_deref(),
            Some("/srv/games/game.exe")
        );
        for bad in [
            "file://server/share/x.exe",
            "file:////server/share/x.exe",
            "file:///%2F%2Fserver/share/x.exe",
            "http://example.com/x.exe",
            "file:///C:/bad%zz.exe",
            "file:///C:/nul%00.exe",
            "relative.exe",
        ] {
            assert_eq!(local_path(bad), None, "{bad}");
        }
    }
}
