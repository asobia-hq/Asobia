//! The only values that reach legendary's command line, each checked when it is made: an
//! Epic app name, the folder games go to, and the key of an account (which names its
//! folder, never an argument). Nothing the window sends becomes an argument without
//! passing through one of these.

use std::path::{Path, PathBuf};

/// The longest app name taken.
pub const MAX_APP_NAME: usize = 64;

/// The longest folder for games taken (characters).
pub const MAX_BASE_PATH: usize = 200;

/// An Epic app name (`AppName`): ASCII letters and digits, `-`, `_` and `.`, starting
/// with a letter or digit, at most [`MAX_APP_NAME`] long. Real ones are 32 hex digits or a
/// short word. It can never read as an option (`-x`) or hold a space or a quote.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AppName(String);

impl AppName {
    pub fn new(text: &str) -> Option<Self> {
        let ok = text
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphanumeric())
            && text.len() <= MAX_APP_NAME
            && text
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
        ok.then(|| Self(text.to_owned()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The key of an Epic account in Asobia: 16 lowercase hex digits Asobia made up when the
/// account was added. Never the store's own id. It names the account's folder.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct AccountKey(String);

impl AccountKey {
    pub fn new(text: &str) -> Option<Self> {
        let ok = text.len() == 16
            && text
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        ok.then(|| Self(text.to_owned()))
    }

    /// A new random key.
    pub fn random() -> Self {
        let hex = uuid::Uuid::new_v4().simple().to_string();
        Self(hex.chars().take(16).collect())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// The folder new games go to: absolute, below a drive or the root (never the root
/// itself), at most [`MAX_BASE_PATH`] characters, valid Unicode without control
/// characters or quotes. It is passed as `--base-path=<folder>`, so even a folder that
/// starts with `-` cannot read as an option.
#[derive(Clone, PartialEq, Eq)]
pub struct BasePath(PathBuf);

impl BasePath {
    pub fn new(path: &Path) -> Option<Self> {
        let text = path.to_str()?;
        let ok = path.is_absolute()
            && path.parent().is_some()
            && path.file_name().is_some()
            && text.chars().count() <= MAX_BASE_PATH
            && !text.chars().any(|c| c.is_control() || c == '"');
        ok.then(|| Self(path.to_path_buf()))
    }

    pub fn as_path(&self) -> &Path {
        &self.0
    }

    /// The disk it is on, as jobs share disks: the drive letter (`D`), else the first part
    /// below the root.
    pub fn disk(&self) -> String {
        use std::path::Component;
        for part in self.0.components() {
            match part {
                Component::Prefix(prefix) => {
                    let text = prefix.as_os_str().to_string_lossy();
                    return text.trim_end_matches(':').to_uppercase();
                }
                Component::RootDir => {}
                Component::Normal(name) => return name.to_string_lossy().into_owned(),
                _ => {}
            }
        }
        "/".to_owned()
    }
}

// Not derived: the folder may hold the user's name.
impl std::fmt::Debug for BasePath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BasePath(..)")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_app_names_are_taken() {
        for good in [
            "Fortnite",
            "9d2d0eb64d5c44529cece33fe2a46482",
            "UE_5.3",
            "a-b",
        ] {
            assert!(AppName::new(good).is_some(), "{good}");
        }
        let long = "a".repeat(MAX_APP_NAME + 1);
        for bad in [
            "",
            "-y",
            "--base-path",
            "a b",
            "a\"b",
            "../x",
            "a/b",
            "a\\b",
            "ä",
            "a\n",
            "a;b",
            "a&b",
            "a|b",
            "%PATH%",
            "$HOME",
            long.as_str(),
        ] {
            assert!(AppName::new(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn account_keys_are_sixteen_lowercase_hex_digits() {
        let key = AccountKey::random();
        assert!(AccountKey::new(key.as_str()).is_some());
        assert_ne!(AccountKey::random(), AccountKey::random());
        for bad in [
            "",
            "0123456789ABCDEF",
            "0123456789abcde",
            "0123456789abcdef0",
            "../../../../../x",
        ] {
            assert!(AccountKey::new(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn a_base_path_is_absolute_plain_and_not_a_root() {
        let root = std::env::temp_dir();
        let games = root.join("Games");
        assert!(BasePath::new(&games).is_some());
        assert!(BasePath::new(Path::new("Games")).is_none());
        assert!(BasePath::new(&root.join("a\"b")).is_none());
        assert!(BasePath::new(&root.join("a\nb")).is_none());
        let long = root.join("x".repeat(MAX_BASE_PATH));
        assert!(BasePath::new(&long).is_none());
        let top: PathBuf = games
            .ancestors()
            .last()
            .map(Path::to_path_buf)
            .unwrap_or_default();
        assert!(BasePath::new(&top).is_none(), "a root is never the folder");
        assert!(!format!("{:?}", BasePath::new(&games)).contains("Games"));
    }

    #[test]
    fn the_disk_of_a_folder_is_its_drive_or_its_first_part() {
        let games = std::env::temp_dir().join("Games");
        let disk = BasePath::new(&games).map(|b| b.disk()).unwrap_or_default();
        assert!(!disk.is_empty());
        assert!(!disk.contains(':') && !disk.contains('\\'));
    }
}
