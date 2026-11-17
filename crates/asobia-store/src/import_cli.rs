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
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportReport {
    pub games_added: u64,
    /// Games whose save rules came from the file (they had none).
    pub rules_set: u64,
    /// Games that already had save rules; those were left as they are.
    pub rules_kept: u64,
    /// Restore records added, or moved forward (started to done or failed).
    pub restores_imported: u64,
    /// Records of another vault, or of a game without a row.
    pub restores_skipped: u64,
    /// Restore records the store refused, by their undo snapshot id.
    pub restores_refused: Vec<Uuid>,
    /// Games the store refused (a rule it cannot parse, for example). Only
    /// their keys: a rule may hold a folder with the user's name.
    pub games_skipped: Vec<GameKey>,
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
    // Only where, never serde's text: it quotes the bad value, and a game
    // key or rule there can be a folder with the user's name.
    serde_json::from_slice(&bytes).map(Some).map_err(|e| {
        StoreError::invalid(
            file,
            format!("not readable at line {} column {}", e.line(), e.column()),
        )
    })
}

impl CliGame {
    fn card(&self, key: &GameKey, now: Timestamp) -> Game {
        // An empty title (`--title ""` was once accepted) falls back to
        // the key, as for the vault's games.
        let title = if self.title.trim().is_empty() {
            key.as_str().to_owned()
        } else {
            self.title.clone()
        };
        Game {
            title_by_user: true,
            ..Game::new(key.clone(), title, now)
        }
    }

    fn save_config(&self) -> Result<SaveConfig> {
        // The rule's own text is not repeated: it may hold a folder.
        let bad = |_| StoreError::invalid("save rule", "not a rule the save engine accepts");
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

/// How far a restore got. A record only ever moves forward.
fn progress(state: RestoreState) -> u8 {
    match state {
        RestoreState::Started => 0,
        RestoreState::Done | RestoreState::Failed => 1,
    }
}

impl Writer<'_> {
    /// Writes what the command line's files have and the database lacks.
    /// Sync the snapshot index first, so the games of the vault have rows.
    ///
    /// Nothing the database already knows is overwritten, so the import can
    /// run at every start: a game gets a row only if it has none (its title
    /// counts as typed by the user), and its rules only if it has none; a
    /// restore record is added, or moved forward from `started`, never
    /// back. A game the store refuses is skipped and named in the report.
    /// Restore records of other vaults are skipped.
    pub fn import_cli_data(
        &self,
        data: &CliData,
        vault: Uuid,
        now: Timestamp,
    ) -> Result<ImportReport> {
        let mut report = ImportReport::default();
        for (key, game) in &data.games {
            match self.attempt(|| self.import_game(key, game, now))? {
                Ok((added, rules_set)) => {
                    report.games_added += u64::from(added);
                    if rules_set {
                        report.rules_set += 1;
                    } else {
                        report.rules_kept += 1;
                    }
                }
                Err(_) => report.games_skipped.push(key.clone()),
            }
        }
        for restore in &data.restores {
            if restore.vault != vault || !self.reader().has_game(&restore.game)? {
                report.restores_skipped += 1;
                continue;
            }
            match self.attempt(|| self.import_restore(restore))? {
                Ok(true) => report.restores_imported += 1,
                Ok(false) => {}
                // A record the store cannot keep (a time after 2262):
                // named by its undo snapshot, the rest goes on.
                Err(_) => report.restores_refused.push(restore.pre_restore),
            }
        }
        Ok(report)
    }

    /// Returns whether the game row and its rules were added.
    fn import_game(&self, key: &GameKey, game: &CliGame, now: Timestamp) -> Result<(bool, bool)> {
        let added = self.add_game_if_missing(&game.card(key, now))?;
        if self.reader().save_config(key)?.is_some() {
            return Ok((added, false));
        }
        self.set_save_config(key, &game.save_config()?, now)?;
        Ok((added, true))
    }

    /// Returns whether the record was added or moved forward.
    fn import_restore(&self, restore: &CliRestore) -> Result<bool> {
        if let Some(known) = self.reader().restore(restore.pre_restore)?
            && progress(known.state) >= progress(restore.state)
        {
            return Ok(false);
        }
        self.put_restore(&RestoreRecord {
            game: restore.game.clone(),
            target: restore.target,
            pre_restore: restore.pre_restore,
            state: restore.state,
            at: restore.at,
        })?;
        Ok(true)
    }
}
