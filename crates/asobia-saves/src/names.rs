//! Checked names: game keys, root tokens and relative paths.
//!
//! These types exist so that a bad name cannot get far. A value of type
//! [`RelPath`] is already known to stay inside its root, so code that turns
//! it into a real path cannot escape the folder it writes to (invariant 9).
//! All three types check themselves when built and when read from JSON.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// A name that failed its check.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid {what} {value:?}: {reason}")]
pub struct InvalidName {
    pub what: &'static str,
    pub value: String,
    pub reason: &'static str,
}

const MAX_KEY_LEN: usize = 100;
const MAX_PATH_LEN: usize = 4096;
/// The longest file name NTFS and ext4 accept, in bytes (NTFS counts
/// UTF-16 units, so this is a safe lower bound).
const MAX_PART_LEN: usize = 255;

/// Stable key of a game in the vault, such as `steam-1245620` or
/// `local-<uuid>`. Lowercase ASCII letters, digits and `-`; it is also a
/// folder name inside the vault.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct GameKey(String);

impl GameKey {
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidName> {
        let value = value.into();
        let fail = |reason| InvalidName {
            what: "game key",
            value: value.clone(),
            reason,
        };
        if value.is_empty() || value.len() > MAX_KEY_LEN {
            return Err(fail("must be 1 to 100 characters"));
        }
        if !value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err(fail("only a-z, 0-9 and '-' are allowed"));
        }
        if value.starts_with('-') || value.ends_with('-') {
            return Err(fail("must not start or end with '-'"));
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Name of a save root inside one snapshot, such as `winAppData` or
/// `steamUser:12345`. ASCII letters, digits, `_`, `-` and `:`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RootToken(String);

impl RootToken {
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidName> {
        let value = value.into();
        let fail = |reason| InvalidName {
            what: "root token",
            value: value.clone(),
            reason,
        };
        if value.is_empty() || value.len() > MAX_KEY_LEN {
            return Err(fail("must be 1 to 100 characters"));
        }
        if !value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b':'))
        {
            return Err(fail("only letters, digits, '_', '-' and ':' are allowed"));
        }
        let token = Self(value.clone());
        if token.folder_name().len() > MAX_PART_LEN {
            return Err(fail("its folder name would be longer than 255 bytes"));
        }
        Ok(token)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// A folder name for this root that is safe on every OS: every byte
    /// other than a letter, digit, `_` or `-` becomes `%XX`. So
    /// `steamUser:12345` becomes `steamUser%3A12345`.
    ///
    /// Different tokens give different names, but on a case-insensitive
    /// file system (Windows) `ab` and `AB` still land in the same folder;
    /// [`crate::SnapshotManifest::check`] refuses such pairs.
    pub fn folder_name(&self) -> String {
        let mut out = String::with_capacity(self.0.len());
        for b in self.0.bytes() {
            if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' {
                out.push(char::from(b));
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
        out
    }
}

/// A path relative to a save root, written with `/`.
///
/// Every part is a plain name that means the same on Windows and Linux:
/// - not empty, not `.` or `..`, at most 255 bytes;
/// - no `\`, `:` or NUL;
/// - no space or dot at the end (Windows silently drops them, so `a.` and
///   `a` would be the same file);
/// - no Windows device name like `CON`, `nul.txt` or `CONOUT$`.
///
/// So [`RelPath::under`] always gives a path inside the folder it is
/// given. Files whose names break these rules are recorded as skipped
/// with [`crate::SkipReason::UnsupportedName`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RelPath(String);

impl RelPath {
    pub fn new(value: impl Into<String>) -> Result<Self, InvalidName> {
        let value = value.into();
        if let Some(reason) = rel_path_problem(&value) {
            return Err(InvalidName {
                what: "relative path",
                value,
                reason,
            });
        }
        Ok(Self(value))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The parts of the path, in order.
    pub fn parts(&self) -> impl Iterator<Item = &str> {
        self.0.split('/')
    }

    /// The real path of this relative path inside `base`.
    pub fn under(&self, base: &Path) -> PathBuf {
        let mut path = base.to_path_buf();
        for part in self.parts() {
            path.push(part);
        }
        path
    }
}

fn rel_path_problem(value: &str) -> Option<&'static str> {
    if value.is_empty() || value.len() > MAX_PATH_LEN {
        return Some("must be 1 to 4096 bytes");
    }
    for part in value.split('/') {
        if part.is_empty() {
            return Some("has an empty part (leading, trailing or double '/')");
        }
        if part == "." || part == ".." {
            return Some("'.' and '..' are not allowed");
        }
        if part.len() > MAX_PART_LEN {
            return Some("a part is longer than 255 bytes");
        }
        if part.ends_with(['.', ' ']) {
            return Some("a part must not end with a dot or a space");
        }
        if part.contains(['\\', ':', '<', '>', '"', '|', '?', '*']) || part.chars().any(|c| c < ' ')
        {
            return Some(
                "characters Windows forbids in names (\\ : < > \" | ? * and control characters)",
            );
        }
        if is_windows_device_name(part) {
            return Some("Windows device names (CON, NUL, COM1, ...) are not allowed");
        }
    }
    None
}

/// How Windows compares names: letter case does not count. NTFS folds case
/// one character at a time with a simple upper-case table, so this does the
/// same: each character becomes its upper-case form when that is a single
/// character, and stays as it is otherwise (so `ß` stays `ß`, and the Greek
/// final sigma `ς` matches `Σ` like NTFS does, unlike `str::to_lowercase`).
pub(crate) fn case_key(text: &str) -> String {
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => c,
            }
        })
        .collect()
}

/// `CON`, `nul.txt`, `Com1.sav` and the like open devices on Windows
/// instead of files, whatever the extension. Windows also treats the
/// superscript digits ¹ ² ³ as digits here (`COM¹`).
fn is_windows_device_name(part: &str) -> bool {
    let stem = part.split('.').next().unwrap_or(part).trim_end_matches(' ');
    let upper = stem.to_ascii_uppercase();
    match upper.as_str() {
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$" => true,
        // `get` instead of slicing: the name may contain non-ASCII letters,
        // and slicing in the middle of one would panic.
        _ => match (upper.get(..3), upper.get(3..)) {
            (Some("COM" | "LPT"), Some(digit)) => {
                matches!(
                    digit,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            }
            _ => false,
        },
    }
}

macro_rules! string_newtype_impls {
    ($ty:ident) => {
        impl TryFrom<String> for $ty {
            type Error = InvalidName;
            fn try_from(value: String) -> Result<Self, Self::Error> {
                Self::new(value)
            }
        }

        impl From<$ty> for String {
            fn from(value: $ty) -> String {
                value.0
            }
        }

        impl fmt::Display for $ty {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
    };
}

string_newtype_impls!(GameKey);
string_newtype_impls!(RootToken);
string_newtype_impls!(RelPath);

#[cfg(test)]
mod tests {
    use std::path::Component;

    use proptest::prelude::*;

    use super::*;

    #[test]
    fn game_keys() {
        assert!(GameKey::new("steam-1245620").is_ok());
        assert!(GameKey::new("local-0193a5e2-7c1d-7000-8000-000000000000").is_ok());
        for bad in ["", "Steam-1", "steam_1", "-steam", "steam-", "a/b", "a..b"] {
            assert!(GameKey::new(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn root_tokens_and_their_folders() {
        let token = RootToken::new("steamUser:12345").unwrap();
        assert_eq!(token.folder_name(), "steamUser%3A12345");
        assert_eq!(
            RootToken::new("winAppData").unwrap().folder_name(),
            "winAppData"
        );
        for bad in ["", "a/b", "a\\b", "a b", "a.b"] {
            assert!(RootToken::new(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn good_relative_paths() {
        for good in [
            "save.dat",
            "EldenRing/7656/ER0000.sl2",
            "a b/c.d.e",
            "console.log",
            "com10",
            "lpt0.x",
        ] {
            assert!(RelPath::new(good).is_ok(), "{good:?} should be accepted");
        }
    }

    #[test]
    fn bad_relative_paths() {
        for bad in [
            "",
            "/abs",
            "trailing/",
            "a//b",
            ".",
            "a/./b",
            "..",
            "a/../b",
            "C:/x",
            "c:",
            "a\\b",
            "a\0b",
            "CON",
            "nul.txt",
            "Com1.sav",
            "dir/LPT9",
            "aux ",
        ] {
            assert!(RelPath::new(bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn case_keys_fold_like_windows() {
        assert_eq!(case_key("Save.dat"), case_key("SAVE.DAT"));
        assert_eq!(case_key("ΑΣ"), case_key("ας"), "final sigma");
        assert_eq!(case_key("ΑΣ"), case_key("ασ"));
        assert_ne!(case_key("ß"), case_key("SS"), "no multi-letter folding");
    }

    #[test]
    fn long_root_folders_are_rejected() {
        assert!(
            RootToken::new(":".repeat(86)).is_err(),
            "86 * 3 = 258 bytes as a folder"
        );
        assert!(RootToken::new(":".repeat(85)).is_ok());
    }

    /// Names that mean something else on Windows, found by review.
    #[test]
    fn names_windows_would_change_are_rejected() {
        for bad in [
            "slot?.sav",
            "a<b",
            "a>b",
            "a\"b",
            "a|b",
            "star*",
            "tab\tname",
            "bell\u{7}",
            "aux.x",
            "CONOUT$",
            "conin$.txt",
            "COM¹",
            "lpt³.log",
            "save.",
            "save ",
            ".. ",
            "...",
            "dir./x",
        ] {
            assert!(RelPath::new(bad).is_err(), "{bad:?} should be rejected");
        }
        assert!(RelPath::new("a".repeat(256)).is_err());
        assert!(RelPath::new("a".repeat(255)).is_ok());
    }

    #[test]
    fn json_is_checked_on_read() {
        assert!(serde_json::from_str::<RelPath>("\"a/../b\"").is_err());
        assert!(serde_json::from_str::<GameKey>("\"BAD\"").is_err());
        let ok: RelPath = serde_json::from_str("\"a/b\"").unwrap();
        assert_eq!(serde_json::to_string(&ok).unwrap(), "\"a/b\"");
    }

    proptest! {
        /// Whatever string comes in, an accepted path never leaves its base.
        #[test]
        fn accepted_paths_stay_inside_the_base(s in "\\PC{0,40}") {
            if let Ok(path) = RelPath::new(s) {
                let base = Path::new("base");
                let joined = path.under(base);
                prop_assert!(joined.starts_with(base));
                let extra: Vec<_> = joined.strip_prefix(base).unwrap().components().collect();
                prop_assert!(!extra.is_empty());
                prop_assert!(extra.iter().all(|c| matches!(c, Component::Normal(_))));
            }
        }

        /// Paths made of plain parts are accepted and come back unchanged.
        #[test]
        fn plain_paths_round_trip(parts in proptest::collection::vec("[a-zA-Z0-9_ ]{0,8}[a-zA-Z0-9_]", 1..5)) {
            let text = parts.join("/");
            prop_assume!(parts.iter().all(|p| !is_windows_device_name(p)));
            let path = RelPath::new(text.clone()).unwrap();
            prop_assert_eq!(path.as_str(), text.as_str());
        }
    }

    #[test]
    fn token_text_and_safe_characters_are_kept() {
        let token = RootToken::new("my_root-2").unwrap();
        assert_eq!(token.as_str(), "my_root-2");
        assert_eq!(
            token.folder_name(),
            "my_root-2",
            "'_' and '-' are not escaped"
        );
        assert_eq!(GameKey::new("steam-1").unwrap().as_str(), "steam-1");
    }

    #[test]
    fn whole_path_length_is_limited() {
        let part = "a".repeat(200);
        let ok = vec![part.as_str(); 20].join("/"); // 20 * 200 + 19 = 4019 bytes
        assert!(RelPath::new(ok.clone()).is_ok());
        let too_long = format!("{ok}/{}", "b".repeat(77)); // 4096 + 1 bytes
        assert_eq!(too_long.len(), 4097);
        assert!(RelPath::new(too_long).is_err());
        let exactly = format!("{ok}/{}", "b".repeat(76));
        assert_eq!(exactly.len(), 4096);
        assert!(RelPath::new(exactly).is_ok());
    }
}
