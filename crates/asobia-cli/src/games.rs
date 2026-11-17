//! The games file: the save rules of each game, so they need not be typed
//! again. A stand-in for the game library, which will replace it; see
//! `docs/cli.md`, "The games file".

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use asobia_saves::{Anchor, Exclusion, GameInfo, GameKey, SaveRule};
use serde::{Deserialize, Serialize};

use crate::args::Args;
use crate::outcome::{Fail, describe};

const GAMES_FILE: &str = "games.json";
const GAMES_FORMAT: u32 = 1;

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct GamesFile {
    pub format: u32,
    pub games: BTreeMap<GameKey, GameEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GameEntry {
    pub title: String,
    pub rules: Vec<String>,
    #[serde(default)]
    pub exclusions: Vec<String>,
}

/// A game ready to scan: who it is and where its saves are.
pub struct Game {
    pub info: GameInfo,
    pub rules: Vec<SaveRule>,
    pub exclusions: Vec<Exclusion>,
}

impl GamesFile {
    /// Reads the games file of the data folder; no file means no games.
    pub fn load(data_dir: &Path) -> Result<GamesFile, Fail> {
        let bytes = match fs::read(path(data_dir)) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Ok(GamesFile {
                    format: GAMES_FORMAT,
                    ..GamesFile::default()
                });
            }
            Err(e) => {
                return Err(Fail::error(format!(
                    "reading {GAMES_FILE} failed: {}",
                    describe(&e)
                )));
            }
        };
        let file: GamesFile = serde_json::from_slice(&bytes)
            .map_err(|e| Fail::error(format!("{GAMES_FILE} is damaged: {e}")))?;
        if file.format != GAMES_FORMAT {
            return Err(Fail::error(format!(
                "{GAMES_FILE} has format {}; this build reads format {GAMES_FORMAT}",
                file.format
            )));
        }
        Ok(file)
    }

    /// Writes the whole file through a draft and a rename, so a crash
    /// leaves the old file or the new one, never half of one.
    pub fn save(&self, data_dir: &Path) -> Result<(), Fail> {
        let failed =
            |e: io::Error| Fail::error(format!("writing {GAMES_FILE} failed: {}", describe(&e)));
        let text = serde_json::to_vec_pretty(self).map_err(|e| Fail::error(e.to_string()))?;
        fs::create_dir_all(data_dir).map_err(failed)?;
        let draft = data_dir.join(format!("{GAMES_FILE}.part"));
        let mut file = fs::File::create(&draft).map_err(failed)?;
        file.write_all(&text)
            .and_then(|()| file.sync_all())
            .map_err(failed)?;
        drop(file);
        fs::rename(&draft, path(data_dir)).map_err(failed)
    }
}

fn path(data_dir: &Path) -> PathBuf {
    data_dir.join(GAMES_FILE)
}

/// Reads a game key from the command line.
pub fn game_key(text: &str) -> Result<GameKey, Fail> {
    GameKey::new(text).map_err(|e| Fail::Usage(e.to_string()))
}

/// Reads a rule and refuses what the command line cannot fill in yet:
/// `<root>` and `<base>` need a game library, and value placeholders
/// (`<storeUserId>`) need a store. Such a rule would quietly find nothing.
pub fn parse_rule(text: &str) -> Result<SaveRule, Fail> {
    let rule = SaveRule::parse(text).map_err(|e| Fail::Usage(format!("{text}: {e}")))?;
    if matches!(rule.anchor(), Anchor::Root | Anchor::Base) {
        return Err(Fail::Usage(format!(
            "{text}: <{}> needs the game library, which does not exist yet",
            rule.anchor().name()
        )));
    }
    // `<` cannot be part of a name, so any `<` after the folder
    // placeholder's own starts a value placeholder.
    if rule.as_str().matches('<').count() > 1 {
        return Err(Fail::Usage(format!(
            "{text}: value placeholders such as <storeUserId> are not supported yet"
        )));
    }
    Ok(rule)
}

pub fn parse_exclusion(text: &str) -> Result<Exclusion, Fail> {
    Exclusion::parse(text).map_err(|e| Fail::Usage(format!("{text}: {e}")))
}

/// The game a command works on: from the games file, with `--rule` and
/// `--exclude` replacing its rules and exclusions for this run. A game
/// that is not in the file needs `--rule`.
pub fn resolve(data_dir: &Path, args: &Args, key: &str) -> Result<Game, Fail> {
    let key = game_key(key)?;
    let file = GamesFile::load(data_dir)?;
    let entry = file.games.get(&key);
    let rule_texts: Vec<String> = match args.values("--rule") {
        given if !given.is_empty() => given.into_iter().map(str::to_owned).collect(),
        _ => match entry {
            Some(entry) => entry.rules.clone(),
            None => {
                return Err(Fail::Usage(format!(
                    "{key} has no rules: add it with `asobia saves add` or give --rule"
                )));
            }
        },
    };
    let exclusion_texts: Vec<String> = match args.values("--exclude") {
        given if !given.is_empty() => given.into_iter().map(str::to_owned).collect(),
        _ => entry.map(|e| e.exclusions.clone()).unwrap_or_default(),
    };
    Ok(Game {
        info: game_info(&key, entry.map(|e| e.title.as_str())),
        rules: unique(&rule_texts)
            .into_iter()
            .map(parse_rule)
            .collect::<Result<_, _>>()?,
        exclusions: unique(&exclusion_texts)
            .into_iter()
            .map(parse_exclusion)
            .collect::<Result<_, _>>()?,
    })
}

/// The game as a snapshot names it. A `steam-<app id>` key also gets its
/// Steam id, as the Steam provider will write it.
pub fn game_info(key: &GameKey, title: Option<&str>) -> GameInfo {
    let mut ext = BTreeMap::new();
    if let Some(app) = key.as_str().strip_prefix("steam-") {
        ext.insert("steam".to_owned(), app.to_owned());
    }
    GameInfo {
        key: key.clone(),
        title: title.unwrap_or(key.as_str()).to_owned(),
        ext,
    }
}

/// The texts without repeats, in their first order.
fn unique(texts: &[String]) -> Vec<&str> {
    let mut seen = BTreeSet::new();
    texts
        .iter()
        .map(String::as_str)
        .filter(|t| seen.insert(*t))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_the_command_line_cannot_fill_in_are_refused() {
        assert!(parse_rule("<winAppData>/Game/*.sav").is_ok());
        assert!(parse_rule("<home>").is_ok());
        for text in [
            "<base>/saves",
            "<root>/userdata",
            "<winDocuments>/<game>",
            "<home>/x/<storeUserId>",
            "Game/saves",
        ] {
            assert!(matches!(parse_rule(text), Err(Fail::Usage(_))), "{text}");
        }
    }

    #[test]
    fn a_steam_key_gets_its_steam_id() {
        let info = game_info(&GameKey::new("steam-1245620").unwrap(), None);
        assert_eq!(info.ext.get("steam").map(String::as_str), Some("1245620"));
        assert_eq!(info.title, "steam-1245620");
    }
}
