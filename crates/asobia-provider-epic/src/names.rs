//! Checks for names and paths that come from the launcher's
//! user-writable files.
//!
//! An install location or an executable name from a manifest is never
//! trusted: a hostile `.item` could point at `\\attacker\share` (Windows
//! then sends the user's NTLM hash to that server), at a device, or climb
//! out with `..`. An id from a manifest ends up inside a URL handed to the
//! launcher, so it must be plain letters and digits.
//!
//! These checks run on every OS, because a file may come from a Windows
//! disk. The host keeps the first part of them too
//! (`HostPath::is_local_absolute`); the provider checks first so a refused
//! path becomes an issue, not a failed call. The folder-name rules are the
//! same as the Steam provider's (kept as a small copy: providers see only
//! `asobia-api`).

use asobia_api::{HostOs, HostPath};

use crate::limits::MAX_ID_CHARS;

/// An id the provider may put into a launch URL: ASCII letters, digits,
/// `-`, `_` and `.` (Unreal Engine installs are `UE_5.3`), starting with a
/// letter or digit, at most [`MAX_ID_CHARS`] long. Real ids are 32 hex
/// characters or a short word. Nothing here needs escaping in a URL or on
/// a command line.
pub(crate) fn is_epic_id(text: &str) -> bool {
    text.chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric())
        && text.chars().count() <= MAX_ID_CHARS
        && text
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
}

/// Whether `path` is a folder path the provider may hand to the host: a
/// local absolute path with at least one name after the drive or root, and
/// every such part a plain name. One trailing separator is fine. A drive
/// root (`C:\`) or the file system's root (`/`) is never a game's folder:
/// as `<base>` its saves would be the whole drive.
pub(crate) fn is_safe_folder_path(path: &HostPath, os: HostOs) -> bool {
    if !path.is_local_absolute(os) {
        return false;
    }
    let separators = separators(os);
    let text = path.as_str();
    let text = text.strip_suffix(separators).unwrap_or(text);
    // The first part is the drive (`C:`) or the empty root of `/...`.
    let mut names = text.split(separators).skip(1).peekable();
    names.peek().is_some() && names.all(is_plain_name)
}

/// Whether `path` is the user's home folder or a folder that holds it
/// (the folder that holds every profile): never a game's folder, for the same reason as a drive
/// root. Compared as the system compares names.
pub(crate) fn is_home_or_above(path: &HostPath, home: &HostPath, os: HostOs) -> bool {
    let path = path.comparison_key(os);
    let home = home.comparison_key(os);
    home == path || home.starts_with(&format!("{}/", path.trim_end_matches('/')))
}

/// A path inside an install folder (`Game/Binaries/Win64/Game.exe`):
/// relative, with every part a plain name. Either separator is accepted
/// (Epic writes whatever the publisher typed).
pub(crate) fn is_safe_relative_path(text: &str) -> bool {
    text.split(['/', '\\']).all(is_plain_name)
}

fn separators(os: HostOs) -> &'static [char] {
    match os {
        HostOs::Windows => &['/', '\\'],
        HostOs::Linux | HostOs::MacOs => &['/'],
    }
}

/// Device names Windows opens as devices in any folder, with or without an
/// extension (`NUL`, `nul.txt`, `COM1.sav`).
const WINDOWS_DEVICES: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$", "com0", "com1", "com2", "com3", "com4",
    "com5", "com6", "com7", "com8", "com9", "com¹", "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3",
    "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "lpt¹", "lpt²", "lpt³",
];

/// Windows allows 255 UTF-16 units per name.
const MAX_NAME_UTF16: usize = 255;

/// One folder or file name that means exactly itself on every OS: it
/// cannot climb out of its folder, Windows does not rewrite it into another
/// name or a device, and it does not hide what it says.
///
/// Refused: empty, longer than 255 UTF-16 units, `.` and `..` and other
/// names of dots only, names ending in a dot or a space, separators, a
/// drive colon, the characters Windows forbids (`* ? < > | "`), control
/// characters, invisible format characters (a right-to-left override makes
/// `exe.txt` show as `txt.exe`), and device names.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.encode_utf16().count() <= MAX_NAME_UTF16
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '<', '>', '|', '"'])
        && !name.chars().any(|c| c.is_control() || is_format_char(c))
        && !is_windows_device(name)
}

fn is_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_lowercase();
    WINDOWS_DEVICES.contains(&stem.as_str())
}

/// Unicode general category Cf ("format"): invisible characters that
/// change how text shows (bidirectional marks and overrides, zero-width
/// joiners, the byte-order mark, tag characters).
pub(crate) fn is_format_char(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x0600..=0x0605
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x0890..=0x0891
            | 0x08E2
            | 0x180E
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFEFF
            | 0xFFF9..=0xFFFB
            | 0x110BD
            | 0x110CD
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0001
            | 0xE0020..=0xE007F
    )
}

/// The folder that holds `path`: `D:\Games\Thing` gives `D:\Games`, and
/// `D:\Thing` gives `D:\`. A path with no parent gives itself.
pub(crate) fn parent_of(path: &HostPath, os: HostOs) -> HostPath {
    let separators = separators(os);
    let trimmed = path.as_str().trim_end_matches(separators);
    let Some(cut) = trimmed.rfind(separators) else {
        return path.clone();
    };
    let is_root = match os {
        HostOs::Windows => cut == 2 && trimmed.as_bytes().get(1) == Some(&b':'),
        HostOs::Linux | HostOs::MacOs => cut == 0,
    };
    // The cut is at a separator (one byte), so both slices are valid text.
    HostPath::new(&trimmed[..if is_root { cut + 1 } else { cut }])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roots_and_the_home_are_never_a_games_folder() {
        let win = HostOs::Windows;
        for root in [r"C:\", "C:/", r"D:\"] {
            assert!(!is_safe_folder_path(&HostPath::new(root), win), "{root}");
        }
        assert!(!is_safe_folder_path(&HostPath::new("/"), HostOs::Linux));
        assert!(is_safe_folder_path(&HostPath::new(r"D:\Games"), win));
        assert!(is_safe_folder_path(&HostPath::new("/games"), HostOs::Linux));
        let home = HostPath::new(r"C:\Profiles\Someone");
        for refused in [
            r"C:\Profiles\Someone",
            r"c:\profiles\someone\",
            r"C:\Profiles",
            r"C:\",
        ] {
            assert!(
                is_home_or_above(&HostPath::new(refused), &home, win),
                "{refused}"
            );
        }
        for fine in [
            r"C:\Profiles\Someone\Games\X",
            r"C:\Profiles\SomeoneElse",
            r"D:\Games",
        ] {
            assert!(
                !is_home_or_above(&HostPath::new(fine), &home, win),
                "{fine}"
            );
        }
        let home = HostPath::new("/profiles/someone");
        assert!(is_home_or_above(
            &HostPath::new("/profiles"),
            &home,
            HostOs::Linux
        ));
        assert!(is_home_or_above(
            &HostPath::new("/profiles/someone"),
            &home,
            HostOs::Linux
        ));
        assert!(!is_home_or_above(
            &HostPath::new("/profiles/someone/games"),
            &home,
            HostOs::Linux
        ));
    }

    #[test]
    fn only_plain_ids_may_reach_a_url() {
        for good in [
            "Sugar",
            "9d2d0eb64d5c44529cece33fe2a46482",
            "UE_5.3",
            "a-b_c",
        ] {
            assert!(is_epic_id(good), "{good}");
        }
        let long = "a".repeat(MAX_ID_CHARS + 1);
        for bad in [
            "", ".x", "-x", "a b", "a%3Ab", "a:b", "a&b", "a?b", "a/b", "a\\b", "a\nb", "a\0b",
            "Ünï", "a#b", "a\"b", &long,
        ] {
            assert!(!is_epic_id(bad), "{bad:?}");
        }
    }

    #[test]
    fn only_safe_folder_paths_pass() {
        let ok = |p: &str, os| is_safe_folder_path(&HostPath::new(p), os);
        let w = HostOs::Windows;
        for good in [r"D:\Games\Thing", r"D:\Games\Thing\", "c:/games/x"] {
            assert!(ok(good, w), "{good}");
        }
        for bad in [
            r"\\attacker\share",
            "//attacker/share",
            r"\\?\C:\Games",
            r"\\.\pipe\x",
            r"C:Games",
            r"games\x",
            r"D:\Games\..\..\Windows",
            r"D:\NUL\x",
            r"D:\Games \x",
            r"D:\Games.\x",
            "D:\\Games\\a\u{202E}b",
            "",
            // A drive root is never a game's folder.
            r"D:\",
        ] {
            assert!(!ok(bad, w), "{bad}");
        }
        assert!(ok("/opt/games/x", HostOs::Linux));
        assert!(!ok("//server/x", HostOs::Linux));
    }

    #[test]
    fn relative_executables_are_plain_parts() {
        for good in ["Game.exe", "Game/Binaries/Win64/Game.exe", r"Bin\Game.exe"] {
            assert!(is_safe_relative_path(good), "{good}");
        }
        for bad in [
            "",
            "../x.exe",
            r"..\x.exe",
            "/x.exe",
            r"C:\x.exe",
            "a//b.exe",
            "NUL",
            "a/./b.exe",
        ] {
            assert!(!is_safe_relative_path(bad), "{bad}");
        }
    }

    #[test]
    fn parents() {
        let w = HostOs::Windows;
        let p = |s: &str, os| parent_of(&HostPath::new(s), os).into_string();
        assert_eq!(p(r"D:\Games\Thing", w), r"D:\Games");
        assert_eq!(p(r"D:\Games\Thing\", w), r"D:\Games");
        assert_eq!(p(r"D:\Thing", w), r"D:\");
        assert_eq!(p("/games/thing", HostOs::Linux), "/games");
        assert_eq!(p("/thing", HostOs::Linux), "/");
    }
}
