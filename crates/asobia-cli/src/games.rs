//! The games file: the save rules of each game, so they need not be typed
//! again, and how the games added by hand start. Its format is shared with
//! the daemon, which adds the window's games to it
//! (`asobia_provider_manual::games_file`); see `docs/cli.md`, "The games
//! file".

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use asobia_provider_manual::games_file::{self, GAMES_FILE, GAMES_FORMAT};
use asobia_saves::{Anchor, Exclusion, GameInfo, GameKey, SaveRule};

use crate::args::Args;
use crate::files;
use crate::outcome::Fail;

/// One game of the file and how it starts: the shared format, which the
/// daemon writes too (`asobia_provider_manual::games_file`).
pub use asobia_provider_manual::games_file::{GameEntry, LaunchEntry};

/// The games file with its keys checked as game keys.
#[derive(Debug, Default)]
pub struct GamesFile {
    pub games: BTreeMap<GameKey, GameEntry>,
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
        let Some(file) = files::read::<games_file::GamesFile>(data_dir, GAMES_FILE)? else {
            return Ok(GamesFile::default());
        };
        if file.format != GAMES_FORMAT {
            return Err(Fail::error(format!(
                "{GAMES_FILE} has format {}; this build reads format {GAMES_FORMAT}",
                file.format
            )));
        }
        let mut games = BTreeMap::new();
        for (key, entry) in file.games {
            let key = GameKey::new(key)
                .map_err(|e| Fail::error(format!("{GAMES_FILE}: a game key {e}")))?;
            games.insert(key, entry);
        }
        Ok(GamesFile { games })
    }

    /// Writes the whole file. Two commands (or a command and the daemon)
    /// writing at once each write a whole file; the later one wins.
    pub fn save(&self, data_dir: &Path) -> Result<(), Fail> {
        let file = games_file::GamesFile {
            format: GAMES_FORMAT,
            games: self
                .games
                .iter()
                .map(|(key, entry)| (key.as_str().to_owned(), entry.clone()))
                .collect(),
        };
        files::replace(data_dir, GAMES_FILE, &file)
    }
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

/// Whether the rule names no folder of its own: `<winAppData>`,
/// `<home>/**`, `<home>/*`. The scan warns about such a rule
/// (`ScanWarning::WholeKnownFolder`); this is the same test, made before
/// any scan, for rules that are about to be stored.
pub fn takes_whole_folder(rule: &SaveRule) -> bool {
    rule.as_str()
        .split('/')
        .skip(1)
        .all(|part| part.chars().all(|c| c == '*' || c == '?'))
}

/// Refuses a rule that takes a whole known folder: restoring it could
/// remove every other program's files there.
pub fn refuse_whole_folder(rule: &SaveRule) -> Result<(), Fail> {
    if takes_whole_folder(rule) {
        return Err(Fail::Usage(format!(
            "{rule} takes the whole <{}> folder; name the game's own folder in it",
            rule.anchor().name()
        )));
    }
    Ok(())
}

pub fn parse_exclusion(text: &str) -> Result<Exclusion, Fail> {
    Exclusion::parse(text).map_err(|e| Fail::Usage(format!("{text}: {e}")))
}

/// The game as the launch sees it: its entry in the games file, and its
/// rules if it has any (`None` when it has none: Asobia does not know where
/// its saves are).
pub fn resolve_for_launch(data_dir: &Path, key: &str) -> Result<(GameEntry, Option<Game>), Fail> {
    let key = game_key(key)?;
    let file = GamesFile::load(data_dir)?;
    let Some(entry) = file.games.get(&key).cloned() else {
        return Err(Fail::Usage(format!(
            "{key} is not in the games file; add how it starts with `asobia launch add`"
        )));
    };
    if entry.rules.is_empty() {
        return Ok((entry, None));
    }
    let from_file =
        |fail: Fail| Fail::error(format!("{GAMES_FILE}, game {key}: {}", fail.message()));
    let rules = unique(&entry.rules)
        .into_iter()
        .map(|text| parse_rule(text).map_err(from_file))
        .collect::<Result<_, _>>()?;
    let exclusions = unique(&entry.exclusions)
        .into_iter()
        .map(|text| parse_exclusion(text).map_err(from_file))
        .collect::<Result<_, _>>()?;
    let game = Game {
        info: game_info(&key, Some(entry.title.as_str())),
        rules,
        exclusions,
    };
    Ok((entry, Some(game)))
}

/// The game a command works on: from the games file, with `--rule` and
/// `--exclude` replacing its rules and exclusions for this run. A game
/// that is not in the file needs `--rule`.
pub fn resolve(data_dir: &Path, args: &Args, key: &str) -> Result<Game, Fail> {
    let key = game_key(key)?;
    let file = GamesFile::load(data_dir)?;
    let entry = file.games.get(&key);
    // A mistake in the games file is not a mistake on the command line:
    // say where it is, and exit with 1.
    let from_file =
        |fail: Fail| Fail::error(format!("{GAMES_FILE}, game {key}: {}", fail.message()));
    if let Some(entry) = entry {
        for text in &entry.rules {
            parse_rule(text).map_err(from_file)?;
        }
        for text in &entry.exclusions {
            parse_exclusion(text).map_err(from_file)?;
        }
    }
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
    if rule_texts.is_empty() {
        // A game added only with `launch add`.
        return Err(Fail::Usage(format!(
            "{key} has no rules: add them with `asobia saves add` or give --rule"
        )));
    }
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
    fn rules_without_a_folder_of_their_own_take_the_whole_folder() {
        for text in [
            "<home>",
            "<home>/",
            "<home>/**",
            "<home>/*",
            "<winAppData>/**/*",
            "<home>/?",
        ] {
            assert!(takes_whole_folder(&parse_rule(text).unwrap()), "{text}");
        }
        for text in ["<home>/*.sav", "<winAppData>/Game", "<home>/**/Game/*"] {
            assert!(!takes_whole_folder(&parse_rule(text).unwrap()), "{text}");
        }
    }

    #[test]
    fn a_steam_key_gets_its_steam_id() {
        let info = game_info(&GameKey::new("steam-1245620").unwrap(), None);
        assert_eq!(info.ext.get("steam").map(String::as_str), Some("1245620"));
        assert_eq!(info.title, "steam-1245620");
    }
}
