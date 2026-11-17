//! Checks for paths and names that come from Steam's user-writable files.
//!
//! A library path or an install folder name from a file is never trusted:
//! a hostile `libraryfolders.vdf` could point at `\\attacker\share`
//! (Windows then sends the user's NTLM hash to that server), at a device
//! (`\\?\GLOBALROOT\...`), or climb out with `..`. These checks run on
//! every OS, because a file may come from a Windows disk.

use asobia_api::{HostOs, HostPath};

/// Whether `path` is an ordinary absolute path on a local disk of `os`:
/// on Windows `X:\...` (or `X:/...`); elsewhere `/...`. Refused: network
/// shares (`\\server\share`, `//server/share`), device and verbatim paths
/// (`\\?\`, `\\.\`, `\??\`), relative paths, and any `..` part.
pub(crate) fn is_local_absolute(path: &HostPath, os: HostOs) -> bool {
    let text = path.as_str();
    if text.contains('\0') || text.split(['/', '\\']).any(|part| part == "..") {
        return false;
    }
    match os {
        HostOs::Windows => {
            let bytes = text.as_bytes();
            bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && matches!(bytes[2], b'\\' | b'/')
        }
        HostOs::Linux | HostOs::MacOs => text.starts_with('/') && !text.starts_with("//"),
    }
}

/// Device names Windows opens as devices in any folder, with or without
/// an extension (`NUL`, `nul.txt`, `COM1.sav`).
const WINDOWS_DEVICES: &[&str] = &[
    "con", "prn", "aux", "nul", "conin$", "conout$", "com0", "com1", "com2", "com3", "com4",
    "com5", "com6", "com7", "com8", "com9", "com¹", "com²", "com³", "lpt0", "lpt1", "lpt2", "lpt3",
    "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9", "lpt¹", "lpt²", "lpt³",
];

/// One folder name that means exactly itself on every OS: it cannot
/// climb out of its folder, and Windows does not rewrite it into another
/// name or a device.
///
/// Refused: empty, longer than 255 bytes, `.` and `..` and other names of
/// dots only, names ending in a dot or a space (Windows drops those, so
/// `Game.` opens `Game`), separators, a drive colon, the characters
/// Windows forbids (`* ? < > | "`), control characters, and device names.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.ends_with(['.', ' '])
        && !name.contains(['/', '\\', ':', '*', '?', '<', '>', '|', '"'])
        && !name.chars().any(char::is_control)
        && !is_windows_device(name)
}

fn is_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    let stem = stem.to_lowercase();
    WINDOWS_DEVICES.contains(&stem.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_absolute_paths_pass() {
        let w = HostOs::Windows;
        let ok = |p: &str, os| is_local_absolute(&HostPath::new(p), os);
        assert!(ok(r"D:\SteamLibrary", w));
        assert!(ok("c:/program files (x86)/steam", w));
        for bad in [
            r"\\attacker\share",
            "//attacker/share",
            r"\\?\C:\Steam",
            r"\\.\C:\Steam",
            r"\??\C:\Steam",
            r"\\?\GLOBALROOT\Device\HarddiskVolume1",
            r"SteamLibrary",
            r"\SteamLibrary",
            r"C:SteamLibrary",
            r"D:\Lib\..\..\Windows",
            "",
        ] {
            assert!(!ok(bad, w), "{bad}");
        }
        let l = HostOs::Linux;
        assert!(ok("/srv/steam", l));
        for bad in [
            "srv/steam",
            "//srv/steam",
            "/srv/../etc",
            "./steam",
            "/srv/a\0b",
        ] {
            assert!(!ok(bad, l), "{bad:?}");
        }
    }

    #[test]
    fn names_windows_would_rewrite_are_refused() {
        assert!(is_plain_name("Game Ten"));
        assert!(is_plain_name("Game.Ten"));
        assert!(is_plain_name("console"), "only the exact device name");
        for bad in [
            "", ".", "..", "...", "Game.", "Game ", "Game. ", "a/b", r"a\b", "C:x", "a*", "a?",
            "a<b", "a>b", "a|b", "a\"b", "a\nb", "NUL", "nul.txt", "Con", "COM1", "lpt9.sav",
            "AUX .x", "com¹",
        ] {
            assert!(!is_plain_name(bad), "{bad:?}");
        }
        assert!(!is_plain_name(&"x".repeat(256)));
    }
}
