//! The save rules of a game (`save_config`, `save_rule`).
//!
//! Rules are stored as the save engine's parsed types write them, so they
//! are always in placeholder form (`<winAppData>/Game`): the parser refuses
//! a rule that does not start with a folder placeholder, and that is the
//! only way into this table. See `docs/spec/save-paths.md`.

use asobia_saves::{Exclusion, GameKey, SaveRule};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};

use crate::access::{Reader, Writer};
use crate::codec::time_to_db;
use crate::error::{Result, StoreError};

const TABLE: &str = "save_rule";

/// Where a game's saves are, as the user and the ludusavi match say.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SaveConfig {
    /// Rules the user wrote (or confirmed), in order.
    pub rules: Vec<SaveRule>,
    /// Exclusions, in order.
    pub exclusions: Vec<Exclusion>,
    /// The ludusavi manifest entry the game matched, if any.
    pub ludusavi_entry: Option<String>,
    /// A human confirmed that match (an exact Steam id match needs none).
    pub ludusavi_confirmed: bool,
}

const RULE: &str = "rule";
const EXCLUSION: &str = "exclusion";

impl Writer<'_> {
    /// Replaces the save rules of a game.
    pub fn set_save_config(
        &self,
        game: &GameKey,
        config: &SaveConfig,
        now: Timestamp,
    ) -> Result<()> {
        self.require_game(game)?;
        self.conn().execute(
            "INSERT INTO save_config (game_key, ludusavi_entry, ludusavi_confirmed, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (game_key) DO UPDATE SET
                 ludusavi_entry = excluded.ludusavi_entry,
                 ludusavi_confirmed = excluded.ludusavi_confirmed,
                 updated_at = excluded.updated_at",
            params![
                game.as_str(),
                config.ludusavi_entry,
                config.ludusavi_confirmed,
                time_to_db(now)?,
            ],
        )?;
        self.conn()
            .execute("DELETE FROM save_rule WHERE game_key = ?1", [game.as_str()])?;
        let rules = config.rules.iter().map(SaveRule::as_str);
        let exclusions = config.exclusions.iter().map(Exclusion::as_str);
        self.insert_rule_texts(game, RULE, rules)?;
        self.insert_rule_texts(game, EXCLUSION, exclusions)
    }

    /// Removes the save rules of a game. Returns whether it had any.
    pub fn clear_save_config(&self, game: &GameKey) -> Result<bool> {
        let n = self.conn().execute(
            "DELETE FROM save_config WHERE game_key = ?1",
            [game.as_str()],
        )?;
        Ok(n > 0)
    }

    fn insert_rule_texts<'t>(
        &self,
        game: &GameKey,
        kind: &str,
        texts: impl Iterator<Item = &'t str>,
    ) -> Result<()> {
        let mut stmt = self.conn().prepare(
            "INSERT INTO save_rule (game_key, kind, position, text) VALUES (?1, ?2, ?3, ?4)",
        )?;
        for (position, text) in texts.enumerate() {
            let position = i64::try_from(position)
                .map_err(|_| StoreError::invalid("save rules", "too many"))?;
            stmt.execute(params![game.as_str(), kind, position, text])?;
        }
        Ok(())
    }
}

impl Reader<'_> {
    /// The save rules of a game, or `None` if it has none set.
    pub fn save_config(&self, game: &GameKey) -> Result<Option<SaveConfig>> {
        let head = self
            .conn()
            .query_row(
                "SELECT ludusavi_entry, ludusavi_confirmed FROM save_config WHERE game_key = ?1",
                [game.as_str()],
                |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?)),
            )
            .optional()?;
        let Some((ludusavi_entry, ludusavi_confirmed)) = head else {
            return Ok(None);
        };
        let rules = self
            .rule_texts(game, RULE)?
            .iter()
            .map(|t| SaveRule::parse(t).map_err(|e| StoreError::bad_row(TABLE, e)))
            .collect::<Result<_>>()?;
        let exclusions = self
            .rule_texts(game, EXCLUSION)?
            .iter()
            .map(|t| Exclusion::parse(t).map_err(|e| StoreError::bad_row(TABLE, e)))
            .collect::<Result<_>>()?;
        Ok(Some(SaveConfig {
            rules,
            exclusions,
            ludusavi_entry,
            ludusavi_confirmed,
        }))
    }

    fn rule_texts(&self, game: &GameKey, kind: &str) -> Result<Vec<String>> {
        let mut stmt = self.conn().prepare(
            "SELECT text FROM save_rule WHERE game_key = ?1 AND kind = ?2 ORDER BY position",
        )?;
        let texts = stmt
            .query_map([game.as_str(), kind], |r| r.get(0))?
            .collect::<rusqlite::Result<Vec<String>>>()?;
        Ok(texts)
    }
}
