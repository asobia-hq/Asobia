//! Adding the user's own games, without Qt: what a file dragged over the window is (by its
//! name, at once, for the drop overlay), what the daemon says about a dropped or picked file
//! (`library.inspect`), adding it (`library.add`), and the system's file dialog for the
//! window's + button (`asobia-platform`'s `file_picker`).
//!
//! ```text
//! drag over the window ── drop_kind(urls) ──> "game" | "other" | "many" (the overlay's words)
//! drop / pick ── local_path(url) ── inspect ──> sheet: icon, title, Add / Cancel
//!                                               (a Steam game: "it comes from Steam")
//! Add ── add(path, title) ──> GameSummary ──> a new row of the grid
//! ```
//!
//! The paths travel only between the window, this module and the daemon: never into the log,
//! which gets machine keys only. All calls to the daemon block: the bridge runs them on a
//! background thread.

use asobia_rpc::CallError;
use asobia_rpc::methods::add::{
    AddParams, FileKind, InspectParams, InspectResult, LibraryAdd, LibraryInspect,
};
use asobia_rpc::methods::library::GameSummary;

use crate::daemon_link::{Link, LinkError};
use crate::library_rows;

/// The hello feature of a daemon that answers `library.inspect` and `library.add` (1.5).
pub const FEATURE_ADD_GAMES: &str = "add_games";
/// The protocol minor of those methods.
pub const ADD_GAMES_MINOR: u32 = 5;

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

/// `library.add`: the new game as the library lists it.
pub fn add(link: &Link, path: &str, title: &str) -> Result<GameSummary, Refusal> {
    link.client
        .call::<LibraryAdd>(&AddParams {
            path: path.to_owned(),
            title: title.trim().to_owned(),
            args: None,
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
