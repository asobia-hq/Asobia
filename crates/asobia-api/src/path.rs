//! `HostPath`: a path on the user's computer, as plain text.
//!
//! Providers never hold a `std::path::PathBuf`: they get paths from the
//! host and hand them back. A path is text so it can cross the wire to a
//! plugin process unchanged. The host decides what it means.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::host::HostOs;

/// A path on the user's computer, exactly as the host or a store file
/// spelled it (`C:\Games\Steam`, `c:/program files (x86)/steam`).
///
/// `Debug` prints only the length: a path usually holds the user's name,
/// and `Debug` output ends up in logs and test failures.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct HostPath(String);

impl HostPath {
    pub fn new(path: impl Into<String>) -> Self {
        Self(path.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }

    /// The separator this path already uses: `\` if it has one and no
    /// `/`, otherwise `/`. Joining keeps one style per path, so a Windows
    /// path from the registry and one from a store file both stay readable.
    pub fn separator(&self) -> char {
        if self.0.contains('\\') && !self.0.contains('/') {
            '\\'
        } else {
            '/'
        }
    }

    /// Appends `rel` (parts separated by `/`) with this path's separator.
    ///
    /// `rel` is trusted: the caller checks names that come from files
    /// (a store file could say `..\..\Windows`) before joining them.
    pub fn join(&self, rel: &str) -> HostPath {
        let sep = self.separator();
        let base = self.0.trim_end_matches(['/', '\\']);
        let rel = rel.trim_matches('/');
        if rel.is_empty() {
            return HostPath(self.0.clone());
        }
        let rel = if sep == '/' {
            rel.to_owned()
        } else {
            rel.replace('/', "\\")
        };
        HostPath(format!("{base}{sep}{rel}"))
    }

    /// The last part of the path, if there is one.
    pub fn file_name(&self) -> Option<&str> {
        self.0
            .trim_end_matches(['/', '\\'])
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
    }

    /// The same path with every separator turned into `sep`.
    pub fn with_separator(&self, sep: char) -> HostPath {
        HostPath(self.0.replace(['/', '\\'], &sep.to_string()))
    }

    /// Whether this is an ordinary absolute path on a local disk of `os`,
    /// the only kind a host opens (see [`HostApi`](crate::host::HostApi)):
    /// on Windows `X:\...` (or `X:/...`); elsewhere `/...`.
    ///
    /// Refused: network shares (`\\server\share`, `//server/share`; opening
    /// one makes Windows send the user's NTLM hash to that server), device
    /// and verbatim paths (`\\?\`, `\\.\`, `\??\`), relative paths, any
    /// `..` part, and NUL characters.
    pub fn is_local_absolute(&self, os: HostOs) -> bool {
        let text = self.0.as_str();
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

    /// A key that is equal for two spellings of the same folder on `os`.
    /// Used to drop duplicates, never to open files.
    ///
    /// Only the spelling is compared, never the disk:
    /// - everywhere: repeated and trailing separators and `.` parts do not
    ///   matter;
    /// - on Windows also: `\` or `/`, letter case, and dots and spaces at
    ///   the end of a name (Windows drops them: `Steam.` is `Steam`).
    ///
    /// Not caught: links and junctions, 8.3 short names (`PROGRA~2`), and
    /// rare letters where NTFS's own case table differs from Unicode
    /// lower case. Those need the disk, that is the host.
    pub fn comparison_key(&self, os: HostOs) -> String {
        let windows = os == HostOs::Windows;
        let separators: &[char] = if windows { &['/', '\\'] } else { &['/'] };
        let mut parts: Vec<&str> = Vec::new();
        for (i, part) in self.0.split(separators).enumerate() {
            if i > 0 && (part.is_empty() || part == ".") {
                continue;
            }
            let part = if windows && part != ".." {
                match part.trim_end_matches(['.', ' ']) {
                    "" => part,
                    trimmed => trimmed,
                }
            } else {
                part
            };
            parts.push(part);
        }
        let key = match parts.join("/") {
            key if key.is_empty() && self.0.starts_with(separators) => "/".to_owned(),
            key => key,
        };
        if windows { key.to_lowercase() } else { key }
    }
}

impl fmt::Debug for HostPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "HostPath(<{} chars>)", self.0.chars().count())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn join_keeps_the_style_of_the_path() {
        let win = HostPath::new(r"D:\Library\");
        assert_eq!(
            win.join("steamapps/common/Game").as_str(),
            r"D:\Library\steamapps\common\Game"
        );
        let unix = HostPath::new("/srv/steam");
        assert_eq!(unix.join("steamapps").as_str(), "/srv/steam/steamapps");
        let mixed = HostPath::new("c:/program files/steam");
        assert_eq!(mixed.join("a/b").as_str(), "c:/program files/steam/a/b");
        assert_eq!(unix.join("").as_str(), "/srv/steam");
    }

    #[test]
    fn file_name_ignores_trailing_separators() {
        assert_eq!(HostPath::new(r"D:\Games\Steam\").file_name(), Some("Steam"));
        assert_eq!(HostPath::new("/").file_name(), None);
    }

    #[test]
    fn comparison_key_on_windows_ignores_case_and_separators() {
        let a = HostPath::new("c:/program files (x86)/steam");
        let b = HostPath::new(r"C:\Program Files (x86)\Steam\");
        assert_eq!(
            a.comparison_key(HostOs::Windows),
            b.comparison_key(HostOs::Windows)
        );
        assert_ne!(
            a.comparison_key(HostOs::Linux),
            b.comparison_key(HostOs::Linux)
        );
    }

    #[test]
    fn comparison_key_drops_lexical_noise() {
        let key = |p: &str, os| HostPath::new(p).comparison_key(os);
        let w = HostOs::Windows;
        let steam = key(r"C:\Steam", w);
        for same in [
            r"C:\Steam\.",
            r"C:\\Steam",
            r"C:\.\Steam\",
            r"C:\Steam.",
            r"C:\Steam. . ",
        ] {
            assert_eq!(key(same, w), steam, "{same}");
        }
        assert_ne!(key(r"C:\Steam\..", w), steam);
        let l = HostOs::Linux;
        assert_eq!(key("/srv//steam/./", l), "/srv/steam");
        assert_eq!(key("/", l), "/");
        assert_ne!(
            key("/srv/steam.", l),
            "/srv/steam",
            "Linux keeps trailing dots"
        );
        assert_ne!(
            key(r"/srv/a\b", l),
            "/srv/a/b",
            "on Linux `\\` is part of a name"
        );
    }

    #[test]
    fn only_local_absolute_paths_are_local() {
        let ok = |p: &str, os| HostPath::new(p).is_local_absolute(os);
        let w = HostOs::Windows;
        assert!(ok(r"D:\SteamLibrary", w));
        assert!(ok("c:/program files (x86)/steam", w));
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
    fn debug_never_shows_the_path() {
        let path = HostPath::new(r"C:\Somebody\Steam");
        assert!(!format!("{path:?}").contains("Somebody"));
    }
}
