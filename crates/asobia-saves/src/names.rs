//! Checked names: game keys, root tokens and relative paths.
//!
//! These types exist so that a bad name cannot get far. A value of type
//! [`RelPath`] is already known to stay inside its root, so code that turns
//! it into a real path cannot escape the folder it writes to (invariant 9).
//! All three types check themselves when built and when read from JSON.

use std::fmt;
use std::path::{Component, Path, PathBuf, Prefix};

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
/// The longest file name NTFS accepts, in UTF-16 units. Checked that way
/// for names in paths (a 100-letter Japanese save name is about 300 bytes
/// of UTF-8 and still a valid Windows name). Other uses count bytes, which
/// is never more permissive.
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

    /// A token from a fixed name in the code, such as a placeholder name.
    /// Not checked here; the tests of the callers check every such name.
    pub(crate) fn known_valid(name: &'static str) -> Self {
        Self(name.to_owned())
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
/// - not empty, not `.` or `..`, at most 255 UTF-16 units (the NTFS limit;
///   such a name may be longer than the 255 bytes Linux file systems allow);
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
    value.split('/').find_map(name_problem)
}

/// What is wrong with one part of a [`RelPath`] (one file or folder name),
/// or `None` if it is a plain name.
pub(crate) fn name_problem(part: &str) -> Option<&'static str> {
    if part.is_empty() {
        return Some("has an empty part (leading, trailing or double '/')");
    }
    if part == "." || part == ".." {
        return Some("'.' and '..' are not allowed");
    }
    if part.encode_utf16().count() > MAX_PART_LEN {
        return Some("a part is longer than 255 UTF-16 units (the NTFS limit)");
    }
    if part.ends_with(['.', ' ']) {
        return Some("a part must not end with a dot or a space");
    }
    if part.chars().any(is_forbidden_char) {
        return Some(
            "characters Windows forbids in names (\\ : < > \" | ? * and control characters)",
        );
    }
    if is_windows_device_name(part) {
        return Some("Windows device names (CON, NUL, COM1, ...) are not allowed");
    }
    None
}

/// Characters Windows does not allow in a file name (besides control
/// characters). `/` is the separator of [`RelPath`] itself.
const FORBIDDEN: [char; 9] = ['\\', '/', ':', '<', '>', '"', '|', '?', '*'];

/// A stand-in for a name that breaks the [`RelPath`] rules, so that the
/// file can still be recorded (as skipped, `unsupported_name`) and shown
/// to the user. It is for reading, not for restoring:
///
/// - `%` and every forbidden or control character become `%XX`;
/// - a dot or space at the end becomes `%2E` or `%20`;
/// - the first letter of a Windows device name becomes `%XX` (`%41ux.sav`);
/// - a name longer than 255 bytes is cut and ends with `~` (never in the
///   middle of a `%XX`).
///
/// The result always passes [`name_problem`].
pub(crate) fn display_name(name: &str) -> String {
    // Build the name as units (a character, or one `%XX` escape for a
    // character), so the cut at the end never splits an escape.
    let mut units: Vec<String> = name
        .chars()
        .map(|c| {
            if c == '%' || is_forbidden_char(c) {
                escaped(c)
            } else {
                c.to_string()
            }
        })
        .collect();
    if is_windows_device_name(&units.concat())
        && let Some(first) = units.first_mut()
    {
        *first = first.chars().map(escaped).collect();
    }
    if let Some(last) = units.last_mut()
        && (last == "." || last == " ")
    {
        *last = last.chars().map(escaped).collect();
    }
    let mut out = String::new();
    for (i, unit) in units.iter().enumerate() {
        let is_last = i + 1 == units.len();
        let room = if is_last {
            MAX_PART_LEN
        } else {
            MAX_PART_LEN - 1
        };
        if out.len() + unit.len() > room {
            out.push('~');
            return out;
        }
        out.push_str(unit);
    }
    if out.is_empty() {
        out.push_str("%00");
    }
    out
}

/// Whether Windows forbids `c` in a file name.
pub(crate) fn is_forbidden_char(c: char) -> bool {
    FORBIDDEN.contains(&c) || c.is_control()
}

/// `c` as `%XX`, one escape per UTF-8 byte.
fn escaped(c: char) -> String {
    let mut buf = [0; 4];
    c.encode_utf8(&mut buf)
        .bytes()
        .map(|b| format!("%{b:02X}"))
        .collect()
}

/// How names are compared: as Windows does (letter case does not count) or
/// as Linux does (exactly). Each computer's rule comes from
/// `asobia-platform`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameCase {
    Insensitive,
    Sensitive,
}

impl NameCase {
    /// The form of `text` in which two names are equal exactly when this
    /// rule says they are the same name.
    pub(crate) fn key(self, text: &str) -> String {
        match self {
            NameCase::Insensitive => case_key(text),
            NameCase::Sensitive => text.to_owned(),
        }
    }

    /// The parts of a real path in a form fit for comparing two paths:
    /// each name by [`NameCase::key`], and the drive written the same way
    /// whether the path starts with `C:` or `\\?\C:`. Not a canonical
    /// path (that would follow links); it is for paths built from
    /// placeholder folders and listed names, and for folders the caller
    /// names, such as the vault.
    pub(crate) fn path_parts(self, path: &Path) -> Vec<String> {
        path.components()
            .filter_map(|part| match part {
                Component::Prefix(prefix) => Some(match prefix.kind() {
                    Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => {
                        format!("{}:", char::from(drive.to_ascii_uppercase()))
                    }
                    Prefix::UNC(server, share) | Prefix::VerbatimUNC(server, share) => self.key(
                        &format!("//{}/{}", server.to_string_lossy(), share.to_string_lossy()),
                    ),
                    _ => self.key(&prefix.as_os_str().to_string_lossy()),
                }),
                Component::RootDir => Some("/".to_owned()),
                Component::CurDir => None,
                Component::ParentDir => Some("..".to_owned()),
                Component::Normal(name) => Some(self.key(&name.to_string_lossy())),
            })
            .collect()
    }
}

/// How Windows compares names: letter case does not count.
///
/// NTFS folds case one character at a time with its own upper-case table,
/// which this cannot read. So this folds a little more than NTFS does, on
/// purpose: each character goes to upper case and back to lower case,
/// where each step is kept only if it gives a single character. That
/// joins all the usual pairs (`a`/`A`, `ä`/`Ä`), the titlecase and iota
/// forms NTFS joins (`ᾳ`/`ᾼ`), and also some pairs NTFS keeps apart
/// (`ı`/`I`, `ς`/`σ`, `ſ`/`s`).
///
/// Erring that way is the safe side: two names this joins but NTFS does
/// not cost one file a "listed twice" refusal (the snapshot says it is
/// incomplete); two names NTFS joins but this did not would make a
/// snapshot that cannot be restored.
pub(crate) fn case_key(text: &str) -> String {
    text.chars()
        .map(|c| {
            let upper = single(c.to_uppercase(), c);
            single(upper.to_lowercase(), upper)
        })
        .collect()
}

/// The one character of a case mapping, or `fallback` if the mapping
/// gives several (`ß` upper-cases to `SS`).
fn single(mut mapped: impl Iterator<Item = char>, fallback: char) -> char {
    match (mapped.next(), mapped.next()) {
        (Some(only), None) => only,
        _ => fallback,
    }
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
        assert_eq!(case_key("ΑΣ"), case_key("ασ"));
        assert_ne!(case_key("ß"), case_key("SS"), "no multi-letter folding");
        // Found by review: NTFS joins these two, and an earlier version of
        // case_key did not (the upper case of `ᾳ` is two letters).
        assert_eq!(case_key("\u{1FB3}"), case_key("\u{1FBC}"));
        // Joined here although NTFS keeps them apart: the safe side.
        assert_eq!(case_key("ας"), case_key("ασ"));
        assert_eq!(case_key("ı"), case_key("I"));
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

    #[test]
    fn display_names_are_plain_names_that_still_read_well() {
        assert_eq!(display_name("a:b"), "a%3Ab");
        assert_eq!(display_name("100%"), "100%25");
        assert_eq!(display_name("aux.sav"), "%61ux.sav");
        assert_eq!(display_name("save. "), "save.%20");
        assert_eq!(display_name("dots.."), "dots.%2E");
        assert_eq!(display_name("\u{FFFD}bad"), "\u{FFFD}bad");
        let long = display_name(&"\u{e9}".repeat(200));
        assert!(long.len() <= 255 && long.ends_with('~'));
    }

    proptest! {
        #[test]
        fn display_name_always_gives_a_plain_name(name in "\\PC{0,300}") {
            let shown = display_name(&name);
            prop_assert_eq!(name_problem(&shown), None, "{:?} -> {:?}", name, shown);
        }
    }

    /// The cut of a long display name lands exactly at 255 bytes, and never
    /// inside a `%XX`.
    #[test]
    fn display_names_are_cut_at_the_limit_and_not_inside_an_escape() {
        let a = |n| "a".repeat(n);
        assert_eq!(display_name(&a(255)), a(255));
        assert_eq!(display_name(&a(256)), format!("{}~", a(254)));
        assert_eq!(
            display_name(&format!("{}:b", a(253))),
            format!("{}~", a(253))
        );
        assert_eq!(
            display_name(&format!("{}:", a(252))),
            format!("{}%3A", a(252))
        );
    }

    /// A drive written as `C:` and as `\\?\C:` is one drive; the same for
    /// network shares. Only checked where the OS reads such prefixes.
    #[test]
    fn verbatim_and_plain_prefixes_compare_equal() {
        let parts = |text: &str| NameCase::Insensitive.path_parts(Path::new(text));
        let windows = matches!(
            Path::new(r"C:\x").components().next(),
            Some(Component::Prefix(_))
        );
        if windows {
            assert_eq!(parts(r"\\?\C:\x"), parts(r"c:\x"));
            assert_eq!(parts(r"\\?\UNC\srv\share\x"), parts(r"\\SRV\share\x"));
            assert_ne!(parts(r"C:\x"), parts(r"D:\x"));
        }
        assert_eq!(parts("/a/B"), parts("/a/b"));
    }
}
