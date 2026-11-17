//! Checks for paths and names that come from Steam's user-writable files.
//!
//! A library path or an install folder name from a file is never trusted:
//! a hostile `libraryfolders.vdf` could point at `\\attacker\share`
//! (Windows then sends the user's NTLM hash to that server), at a device
//! (`\\?\GLOBALROOT\...`), or climb out with `..`. These checks run on
//! every OS, because a file may come from a Windows disk. The host keeps
//! the first part of them too (`HostPath::is_local_absolute`); the
//! provider checks first so a refused path is an issue, not a failed call.

use asobia_api::{HostOs, HostPath};

/// Whether `path` is a folder path the provider may hand to the host: a
/// local absolute path ([`HostPath::is_local_absolute`]) whose every part
/// after the drive or root is a plain name ([`is_plain_name`]). So
/// `D:\Lib...\x`, `D:\NUL\x`, `D:\Lib \x` and `D:\Lib\.\x` are refused,
/// like a network share or a relative path. One trailing separator is
/// fine.
pub(crate) fn is_safe_folder_path(path: &HostPath, os: HostOs) -> bool {
    if !path.is_local_absolute(os) {
        return false;
    }
    let separators: &[char] = match os {
        HostOs::Windows => &['/', '\\'],
        HostOs::Linux | HostOs::MacOs => &['/'],
    };
    let text = path.as_str();
    let text = text.strip_suffix(separators).unwrap_or(text);
    // The first part is the drive (`C:`) or the empty root of `/...`.
    text.split(separators).skip(1).all(is_plain_name)
}

/// Device names Windows opens as devices in any folder, with or without
/// an extension (`NUL`, `nul.txt`, `COM1.sav`).
const WINDOWS_DEVICES: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$", "com0", "com1", "com2", "com3", "com4",
    "com5", "com6", "com7", "com8", "com9", "com¹", "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3",
    "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "lpt¹", "lpt²", "lpt³",
];

/// Windows allows 255 UTF-16 units per name.
const MAX_NAME_UTF16: usize = 255;

/// One folder name that means exactly itself on every OS: it cannot
/// climb out of its folder, Windows does not rewrite it into another name
/// or a device, and it does not hide what it says.
///
/// Refused: empty, longer than 255 UTF-16 units, `.` and `..` and other
/// names of dots only, names ending in a dot or a space (Windows drops
/// those, so `Game.` opens `Game`), separators, a drive colon, the
/// characters Windows forbids (`* ? < > | "`), control characters,
/// invisible format characters (a right-to-left override makes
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

/// Unicode general category Cf ("format"), from the Unicode 15.1 tables:
/// invisible characters that change how text shows (bidirectional marks
/// and overrides, zero-width joiners, the byte-order mark, tag
/// characters). The standard library has no lookup for this category.
fn is_format_char(c: char) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_safe_folder_paths_pass() {
        let ok = |p: &str, os| is_safe_folder_path(&HostPath::new(p), os);
        let w = HostOs::Windows;
        for good in [
            r"D:\SteamLibrary",
            r"D:\SteamLibrary\",
            "c:/program files (x86)/steam",
            r"C:\Program Files (x86)\Steam",
            r"D:\",
        ] {
            assert!(ok(good, w), "{good}");
        }
        for bad in [
            r"\\attacker\share",
            "//attacker/share",
            r"\\?\C:\Steam",
            r"\\.\C:\Steam",
            r"\??\C:\Steam",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1",
            "SteamLibrary",
            r"\SteamLibrary",
            "C:SteamLibrary",
            r"D:\Lib\..\..\Windows",
            r"D:\...\Lib",
            r"D:\NUL\Lib",
            r"D:\com1.x\Lib",
            r"D:\Lib.\x",
            r"D:\Lib \x",
            r"D:\Lib\.\x",
            r"D:\\Lib",
            r"D:\Lib:stream",
            "D:\\Li\u{202E}b",
            "",
        ] {
            assert!(!ok(bad, w), "{bad}");
        }
        let l = HostOs::Linux;
        assert!(ok("/srv/steam", l));
        assert!(ok("/srv/steam/", l));
        for bad in [
            "srv/steam",
            "//srv/steam",
            "/srv/../etc",
            "./steam",
            "/srv/a\0b",
            "/srv/.../steam",
            "/srv/steam./x",
        ] {
            assert!(!ok(bad, l), "{bad:?}");
        }
    }

    #[test]
    fn names_windows_would_rewrite_are_refused() {
        assert!(is_plain_name("Game Ten"));
        assert!(is_plain_name("Game.Ten"));
        assert!(is_plain_name("Игра"));
        assert!(is_plain_name("console"), "only the exact device name");
        for bad in [
            "", ".", "..", "...", "Game.", "Game ", "Game. ", "a/b", r"a\b", "C:x", "a*", "a?",
            "a<b", "a>b", "a|b", "a\"b", "a\nb", "NUL", "nul.txt", "Con", "COM1", "lpt9.sav",
            "AUX .x", "com¹",
        ] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
    }

    #[test]
    fn invisible_format_characters_are_refused() {
        for c in [
            '\u{202E}',
            '\u{200E}',
            '\u{200F}',
            '\u{2066}',
            '\u{2069}',
            '\u{FEFF}',
            '\u{200B}',
            '\u{E0041}',
        ] {
            assert!(
                !is_plain_name(&format!("Game{c}Ten")),
                "U+{:04X}",
                u32::from(c)
            );
        }
    }

    #[test]
    fn the_length_limit_counts_utf16_units() {
        assert!(is_plain_name(&"x".repeat(255)));
        assert!(!is_plain_name(&"x".repeat(256)));
        // 255 Cyrillic letters: 510 bytes, 255 UTF-16 units. Fine.
        assert!(is_plain_name(&"я".repeat(255)));
        // 128 emoji: 512 bytes, 256 UTF-16 units (surrogate pairs). Too long.
        assert!(!is_plain_name(&"\u{1F408}".repeat(128)));
        assert!(is_plain_name(&"\u{1F408}".repeat(127)));
    }
}
