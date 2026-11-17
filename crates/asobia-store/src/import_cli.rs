//! Importing what the command line kept before the database existed:
//! `games.json` (titles and save rules) and `restores.json` (restores that
//! ran). Both formats are described in `docs/cli.md`; the shapes here
//! mirror format 1 of each and are read only, never written.
//!
//! Reading the files happens on the caller's thread ([`CliData::read`]),
//! writing on the writer ([`Writer::import_cli_data`]). The files are left
//! as they are, and importing twice gives the same result.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use asobia_saves::{Exclusion, GameKey, SaveRule};
use jiff::Timestamp;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::access::Writer;
use crate::error::{Result, StoreError};
use crate::games::Game;
use crate::restores::{RestoreRecord, RestoreState};
use crate::save_rules::SaveConfig;

const GAMES_FILE: &str = "games.json";
const RESTORES_FILE: &str = "restores.json";
const FORMAT: u32 = 1;

/// The command line's files, read and checked.
#[derive(Debug, Clone, Default)]
pub struct CliData {
    pub games: BTreeMap<GameKey, CliGame>,
    pub restores: Vec<CliRestore>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CliGame {
    pub title: String,
    pub rules: Vec<String>,
    #[serde(default)]
    pub exclusions: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CliRestore {
    pub vault: Uuid,
    pub game: GameKey,
    pub target: Uuid,
    pub pre_restore: Uuid,
    pub state: RestoreState,
    pub at: Timestamp,
}

#[derive(Deserialize)]
struct GamesFile {
    format: u32,
    games: BTreeMap<GameKey, CliGame>,
}

#[derive(Deserialize)]
struct RestoresFile {
    format: u32,
    restores: Vec<CliRestore>,
}

/// What an import did.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub games_added: u64,
    /// Games whose save rules were set from the file.
    pub rules_set: u64,
    pub restores_imported: u64,
    /// Records of another vault, or of a game without a row.
    pub restores_skipped: u64,
}

impl CliData {
    /// Reads both files from the command line's data folder. A missing
    /// file means nothing to import; a file in another format is an error.
    pub fn read(data_dir: &Path) -> Result<CliData> {
        let games = read_file::<GamesFile>(data_dir, GAMES_FILE)?
            .map(|f| check_format(GAMES_FILE, f.format).map(|()| f.games))
            .transpose()?
            .unwrap_or_default();
        let restores = read_file::<RestoresFile>(data_dir, RESTORES_FILE)?
            .map(|f| check_format(RESTORES_FILE, f.format).map(|()| f.restores))
            .transpose()?
            .unwrap_or_default();
        Ok(CliData { games, restores })
    }
}

fn check_format(file: &'static str, format: u32) -> Result<()> {
    if format == FORMAT {
        Ok(())
    } else {
        Err(StoreError::invalid(
            file,
            format!("format {format} is not {FORMAT}"),
        ))
    }
}

fn read_file<T: DeserializeOwned>(dir: &Path, file: &'static str) -> Result<Option<T>> {
    let bytes = match std::fs::read(dir.join(file)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(source) => {
            return Err(StoreError::Io {
                action: "read",
                file,
                source,
            });
        }
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| StoreError::invalid(file, e.to_string()))
}

impl CliGame {
    fn save_config(&self, key: &GameKey) -> Result<SaveConfig> {
        let bad = |e: asobia_saves::RuleError| {
            StoreError::invalid("save rule", format!("game {key}: {e}"))
        };
        Ok(SaveConfig {
            rules: self
                .rules
                .iter()
                .map(|r| SaveRule::parse(r).map_err(bad))
                .collect::<Result<_>>()?,
            exclusions: self
                .exclusions
                .iter()
                .map(|x| Exclusion::parse(x).map_err(bad))
                .collect::<Result<_>>()?,
            ludusavi_entry: None,
            ludusavi_confirmed: false,
        })
    }
}

impl Writer<'_> {
    /// Writes the command line's games and restore records. Sync the
    /// snapshot index first, so the games of the vault have rows.
    ///
    /// A game gets a row if it has none (its title counts as typed by the
    /// user); its rules and exclusions replace the game's save rules.
    /// Restore records of `vault` are imported; others are skipped.
    pub fn import_cli_data(
        &self,
        data: &CliData,
        vault: Uuid,
        now: Timestamp,
    ) -> Result<ImportReport> {
        let mut report = ImportReport::default();
        for (key, game) in &data.games {
            let card = Game {
                title_by_user: true,
                ..Game::new(key.clone(), game.title.clone(), now)
            };
            if self.add_game_if_missing(&card)? {
                report.games_added += 1;
            }
            self.set_save_config(key, &game.save_config(key)?, now)?;
            report.rules_set += 1;
        }
        for restore in &data.restores {
            if restore.vault != vault || !self.reader().has_game(&restore.game)? {
                report.restores_skipped += 1;
                continue;
            }
            self.put_restore(&RestoreRecord {
                game: restore.game.clone(),
                target: restore.target,
                pre_restore: restore.pre_restore,
                state: restore.state,
                at: restore.at,
            })?;
            report.restores_imported += 1;
        }
        Ok(report)
    }
}
