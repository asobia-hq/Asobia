//! The games file (`games.json` in the data folder): the user's own list
//! of games, shared by the command line and the daemon. The command line
//! keeps each game's save rules and how it starts there (`docs/cli.md`,
//! "The games file"); the window adds games to it through the daemon
//! (`library.add`). Its games that say how they start are this provider's
//! whole store ([`GamesFile::manual_games`]).
//!
//! Only the format lives here: reading and writing the file is the
//! caller's (a provider reaches the disk only through `HostApi`), each with
//! a whole file written through a draft. Two writers at once each write a
//! whole file; the later one wins.
//!
//! | Field | Written by | Meaning |
//! |---|---|---|
//! | `title` | both | the game's title |
//! | `rules`, `exclusions` | `asobia saves add` | where the saves are (empty: unknown) |
//! | `launch` | `asobia launch add`, the window | the program, its arguments and folders |
//! | `icon` | the window | the program's icon, a PNG in the data folder (`icons/<name>.png`) |
//! | `color` | the window | the icon's colour (`#rrggbb`), the window's scheme for the game |
//! | `steam_app` | the window | the Steam app the user said the game is ("Is it X?"): its pictures from Steam's library, the manifest's rules by its id |
//! | `known_as` | the window | the ludusavi manifest's name of the game the user said it is: the manifest's rules by that name |
//!
//! Format 1 throughout: the fields after `launch` are optional, and builds
//! before them ignore them (and keep them when they rewrite the file only
//! if they know them; the command line does).

use std::collections::BTreeMap;

use asobia_api::{ExternalId, HostOs, HostPath};
use serde::{Deserialize, Serialize};

use crate::ManualGame;

/// The file's name in the data folder.
pub const GAMES_FILE: &str = "games.json";
/// The one format this build reads and writes.
pub const GAMES_FORMAT: u32 = 1;
/// Keys of the games of a store provider (`steam-<app id>`, `epic-<AppName>`):
/// never games of the manual provider, whatever the file says about them. An
/// entry under such a key that says how it starts (written by an older build,
/// or by hand) is refused, not renamed: it is left out of the manual games
/// (the daemon's log counts it), so the store's game of that key stays the
/// store's, and the entry's save rules still apply to it, as for Steam.
pub const STORE_KEY_PREFIXES: &[&str] = &["steam-", "epic-"];

/// Whether `key` is reserved for a store's games ([`STORE_KEY_PREFIXES`]).
pub fn is_store_key(key: &str) -> bool {
    STORE_KEY_PREFIXES.iter().any(|p| key.starts_with(p))
}
/// The folder of the data folder the icons are kept in (`icon` names a
/// file there).
pub const ICONS_DIR: &str = "icons";

/// The whole file. Keys are game keys of the vault (`a-z`, `0-9`, `-`);
/// whoever reads the file checks them.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GamesFile {
    pub format: u32,
    pub games: BTreeMap<String, GameEntry>,
}

impl Default for GamesFile {
    fn default() -> Self {
        Self {
            format: GAMES_FORMAT,
            games: BTreeMap::new(),
        }
    }
}

/// One game of the file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct GameEntry {
    pub title: String,
    /// Where the game keeps its saves. Empty for a game added only with
    /// `launch add` or by the window: it can be launched only without a
    /// snapshot. Always written (older readers need it).
    #[serde(default)]
    pub rules: Vec<String>,
    #[serde(default)]
    pub exclusions: Vec<String>,
    /// How to start the game. Holds absolute paths: local data, never
    /// printed or logged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launch: Option<LaunchEntry>,
    /// The program's icon: a file name in [`ICONS_DIR`] (`icons/<name>.png`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The icon's colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// The Steam app the user said this game is (the window's "Is it X?"), digits only.
    /// Only a person's yes sets it; nothing guesses it in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steam_app: Option<String>,
    /// The name the ludusavi manifest knows the game by, set the same way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_as: Option<String>,
}

impl GameEntry {
    /// A game with a title and nothing else.
    pub fn titled(title: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            rules: Vec::new(),
            exclusions: Vec::new(),
            launch: None,
            icon: None,
            color: None,
            steam_app: None,
            known_as: None,
        }
    }

    /// The external ids the user said the game has (`steam` = the app id, `ludusavi` =
    /// the manifest's name), as a game's external ids in the store.
    pub fn external_ids(&self) -> Vec<(&'static str, String)> {
        let mut ids = Vec::new();
        if let Some(app) = self
            .steam_app
            .as_ref()
            .filter(|a| !a.is_empty() && a.len() <= 10 && a.bytes().all(|b| b.is_ascii_digit()))
        {
            ids.push(("steam", app.clone()));
        }
        if let Some(name) = self.known_as.as_ref().filter(|n| !n.trim().is_empty()) {
            ids.push(("ludusavi", name.clone()));
        }
        ids
    }
}

/// The program that starts a game added by hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchEntry {
    /// The program, an absolute path.
    pub exe: String,
    #[serde(default)]
    pub args: Vec<String>,
    /// The working folder; none for the game's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cwd: Option<String>,
    /// The game's folder, where its programs run from; none for the
    /// program's folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install_dir: Option<String>,
}

/// Why the file's text could not be taken.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum GamesFileError {
    /// Not JSON, or not this shape. Never holds the text.
    #[error("the games file is damaged")]
    Damaged,
    #[error("the games file has format {0}; this build reads format {GAMES_FORMAT}")]
    Format(u32),
}

impl GamesFile {
    /// Reads the file's bytes.
    pub fn from_json(bytes: &[u8]) -> Result<GamesFile, GamesFileError> {
        let file: GamesFile = serde_json::from_slice(bytes).map_err(|_| GamesFileError::Damaged)?;
        if file.format != GAMES_FORMAT {
            return Err(GamesFileError::Format(file.format));
        }
        Ok(file)
    }

    /// The file's bytes, as it is written: pretty JSON.
    pub fn to_json(&self) -> Vec<u8> {
        // A map of plain strings and structs cannot fail to serialize.
        serde_json::to_vec_pretty(self).unwrap_or_default()
    }

    /// The games that say how they start, as the provider takes them.
    /// `icon_path` turns an icon's file name into its absolute path (the
    /// data folder is the caller's); `None` drops the icon.
    ///
    /// A store's game ([`STORE_KEY_PREFIXES`]) is left out: the command line
    /// may say how it starts one (`launch add steam-10`), but in the library
    /// it stays the store's, with the store's title and launch.
    pub fn manual_games(&self, icon_path: impl Fn(&str) -> Option<HostPath>) -> Vec<ManualGame> {
        self.games
            .iter()
            .filter(|(key, _)| !is_store_key(key))
            .filter_map(|(key, entry)| {
                let launch = entry.launch.as_ref()?;
                Some(ManualGame {
                    id: ExternalId(key.clone()),
                    title: entry.title.clone(),
                    exe: HostPath::new(&launch.exe),
                    args: launch.args.clone(),
                    cwd: launch.cwd.as_deref().map(HostPath::new),
                    install_dir: launch.install_dir.as_deref().map(HostPath::new),
                    icon: entry.icon.as_deref().and_then(&icon_path),
                })
            })
            .collect()
    }

    /// The key of the game that starts `exe` with `args`, if there is one.
    /// Two spellings of one path on `os` are the same program (on Windows:
    /// `\` or `/`, letter case, `.` parts; see `HostPath::comparison_key`).
    pub fn game_with_program(&self, exe: &str, args: &[String], os: HostOs) -> Option<&str> {
        let wanted = HostPath::new(exe).comparison_key(os);
        self.games
            .iter()
            .find(|(_, e)| {
                e.launch.as_ref().is_some_and(|l| {
                    l.args == args && HostPath::new(&l.exe).comparison_key(os) == wanted
                })
            })
            .map(|(key, _)| key.as_str())
    }

    /// A key for a new game titled `title`: `local-` and the title in
    /// `a-z`, `0-9` and `-` (at most 40 of them), or `local-game` for a
    /// title without such letters; `-2`, `-3`, ... when the key is taken.
    ///
    /// Taken means named in this file or `elsewhere` says so. The caller
    /// passes every key the library still knows: a game removed from this
    /// file keeps its row, its save rules and its copies under its key, and
    /// a new game under that key would inherit them all (hidden, "no saves",
    /// the copies of another game's saves).
    pub fn new_key(&self, title: &str, elsewhere: impl Fn(&str) -> bool) -> String {
        let taken = |key: &str| self.games.contains_key(key) || elsewhere(key);
        let mut slug = String::new();
        for c in title.chars().flat_map(char::to_lowercase) {
            if c.is_ascii_lowercase() || c.is_ascii_digit() {
                slug.push(c);
            } else if !slug.is_empty() && !slug.ends_with('-') {
                slug.push('-');
            }
            if slug.len() >= 40 {
                break;
            }
        }
        let slug = slug.trim_end_matches('-');
        let base = if slug.is_empty() {
            "local-game".to_owned()
        } else {
            format!("local-{slug}")
        };
        if !taken(&base) {
            return base;
        }
        (2u32..)
            .map(|n| format!("{base}-{n}"))
            .find(|key| !taken(key))
            .unwrap_or(base)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn launch(exe: &str) -> LaunchEntry {
        LaunchEntry {
            exe: exe.to_owned(),
            args: Vec::new(),
            cwd: None,
            install_dir: None,
        }
    }

    #[test]
    fn the_file_reads_what_the_command_line_wrote_and_keeps_new_fields() {
        // As `asobia saves add` and `launch add` write it.
        let text = r#"{
          "format": 1,
          "games": {
            "local-mygame": {
              "title": "My Game",
              "rules": ["<winAppData>/MyGame"],
              "exclusions": [],
              "launch": { "exe": "C:\\Games\\My\\my.exe", "args": ["-windowed"] }
            },
            "steam-10": { "title": "Rules only", "rules": ["<home>/x"] }
          }
        }"#;
        let mut file = GamesFile::from_json(text.as_bytes()).unwrap();
        assert_eq!(file.games.len(), 2);
        let entry = file.games.get_mut("local-mygame").unwrap();
        entry.icon = Some("ab.png".into());
        entry.color = Some("#336699".into());
        entry.steam_app = Some("1001".into());
        entry.known_as = Some("Lantern Valley™".into());
        let back = GamesFile::from_json(&file.to_json()).unwrap();
        assert_eq!(back, file);
        // `rules` is always written, `launch`, `icon` and `color` only when set.
        let json: serde_json::Value = serde_json::from_slice(&back.to_json()).unwrap();
        assert_eq!(json["games"]["steam-10"]["rules"][0], "<home>/x");
        assert!(json["games"]["steam-10"].get("launch").is_none());
        assert!(json["games"]["steam-10"].get("icon").is_none());
        assert!(json["games"]["steam-10"].get("steam_app").is_none());
        assert_eq!(
            back.games["local-mygame"].external_ids(),
            [
                ("steam", "1001".to_owned()),
                ("ludusavi", "Lantern Valley™".to_owned())
            ]
        );
        let mut odd = GameEntry::titled("Odd");
        odd.steam_app = Some("12a".into());
        assert!(odd.external_ids().is_empty(), "only digits are an app id");
    }

    #[test]
    fn odd_files_are_refused_without_their_text() {
        assert_eq!(
            GamesFile::from_json(b"{\"format\": 2, \"games\": {}}"),
            Err(GamesFileError::Format(2))
        );
        let err = GamesFile::from_json(b"C:\\secret not json").unwrap_err();
        assert_eq!(err, GamesFileError::Damaged);
        assert!(!err.to_string().contains("secret"));
    }

    #[test]
    fn only_games_that_start_are_the_providers() {
        let mut file = GamesFile::default();
        file.games
            .insert("steam-10".into(), GameEntry::titled("Rules only"));
        // Red team: a store's game with a program (`launch add steam-20`)
        // became a manual game, titled with its key in the library.
        let mut steam = GameEntry::titled("steam-20");
        steam.launch = Some(launch(r"C:\Games\Twenty\twenty.exe"));
        file.games.insert("steam-20".into(), steam);
        // The same for Epic's keys.
        let mut epic = GameEntry::titled("epic-thing");
        epic.launch = Some(launch(r"C:\Games\Thing\thing.exe"));
        file.games.insert("epic-thing".into(), epic);
        let mut one = GameEntry::titled("One");
        one.launch = Some(launch(r"C:\Games\One\one.exe"));
        one.icon = Some("one.png".into());
        file.games.insert("local-one".into(), one);
        let games = file.manual_games(|name| Some(HostPath::new(format!(r"C:\Data\icons\{name}"))));
        assert_eq!(games.len(), 1);
        assert_eq!(games[0].id.0, "local-one");
        assert_eq!(
            games[0].icon.as_ref().map(HostPath::as_str),
            Some(r"C:\Data\icons\one.png")
        );
        let w = HostOs::Windows;
        assert_eq!(
            file.game_with_program(r"c:\games\ONE\one.EXE", &[], w),
            Some("local-one")
        );
        // Red team: other spellings of the same path added the program twice.
        for spelling in [r"C:/Games/One/one.exe", r"C:\Games\.\One\one.exe"] {
            assert_eq!(
                file.game_with_program(spelling, &[], w),
                Some("local-one"),
                "{spelling}"
            );
        }
        assert_eq!(
            file.game_with_program(r"C:\Games\One\one.exe", &["-x".into()], w),
            None
        );
        assert_eq!(
            file.game_with_program(r"C:\Games\One\one.exe", &[], HostOs::Linux),
            Some("local-one")
        );
    }

    #[test]
    fn new_keys_come_from_the_title_and_never_repeat() {
        let mut file = GamesFile::default();
        assert_eq!(
            file.new_key("Hollow Knight: Silksong", |_| false),
            "local-hollow-knight-silksong"
        );
        assert_eq!(file.new_key("  ~Ёлка~  ", |_| false), "local-game");
        assert_eq!(file.new_key("東方", |_| false), "local-game");
        let long = file.new_key(&"a".repeat(300), |_| false);
        assert!(long.len() <= "local-".len() + 40, "{long}");
        file.games
            .insert("local-celeste".into(), GameEntry::titled("Celeste"));
        file.games
            .insert("local-celeste-2".into(), GameEntry::titled("Celeste"));
        assert_eq!(file.new_key("Celeste", |_| false), "local-celeste-3");
        // A key the library still knows (a removed game's) is taken too.
        assert_eq!(
            file.new_key("Ёлка", |key| key == "local-game"),
            "local-game-2"
        );
        assert_eq!(
            file.new_key("Celeste", |key| key == "local-celeste-3"),
            "local-celeste-4"
        );
    }
}
