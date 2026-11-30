//! Games: the library cards (`game`, `game_ext_id`).
//!
//! A game's id is its vault game key, so the snapshot vault and the
//! database name a game the same way, and a rebuild keeps every id.

use std::collections::BTreeMap;

use asobia_saves::{GameInfo, GameKey};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};

use crate::access::{Reader, Writer};
use crate::codec::{time_from_db, time_to_db};
use crate::error::{Result, StoreError};

const TABLE: &str = "game";

/// A game card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub key: GameKey,
    pub title: String,
    /// The user changed the title; scans must not overwrite it.
    pub title_by_user: bool,
    pub favorite: bool,
    pub hidden: bool,
    /// The user's word that the game keeps no saves (`game.set_no_saves`,
    /// protocol 1.6): while it stands, nothing copies its saves. Kept here,
    /// not in the games file, because it must also hold for games that file
    /// never names (Steam's), and scans rewrite the file.
    pub no_save: bool,
    pub added_at: Timestamp,
    /// External ids by namespace (`"steam"` = `"1245620"`).
    pub ext: BTreeMap<String, String>,
}

impl Game {
    /// A new card with nothing set but its key and title.
    pub fn new(key: GameKey, title: impl Into<String>, added_at: Timestamp) -> Game {
        Game {
            key,
            title: title.into(),
            title_by_user: false,
            favorite: false,
            hidden: false,
            no_save: false,
            added_at,
            ext: BTreeMap::new(),
        }
    }

    /// A card for a game the vault knows, as its manifest names it. A
    /// manifest without a usable title (empty or blank) gives the card its
    /// game key as the title: the snapshot still counts.
    pub fn from_vault(info: &GameInfo, added_at: Timestamp) -> Game {
        let title = if info.title.trim().is_empty() {
            info.key.as_str().to_owned()
        } else {
            info.title.clone()
        };
        Game {
            ext: info.ext.clone(),
            ..Game::new(info.key.clone(), title, added_at)
        }
    }
}

/// The key the library sorts by: lower case, without trademark signs, with
/// single spaces. `"  The WITCHER®  3 "` sorts as `"the witcher 3"`.
pub fn sort_title(title: &str) -> String {
    let cleaned: String = title
        .chars()
        .filter(|c| !matches!(c, '\u{2122}' | '\u{00AE}' | '\u{00A9}'))
        .collect();
    cleaned
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn check_game(game: &Game) -> Result<()> {
    if game.title.trim().is_empty() {
        return Err(StoreError::invalid("game title", "must not be empty"));
    }
    if game.ext.keys().any(|ns| ns.is_empty()) {
        return Err(StoreError::BadExternalId);
    }
    Ok(())
}

impl Writer<'_> {
    /// Writes the game row as given: inserts it, or replaces every field
    /// of the existing one (external ids included).
    pub fn put_game(&self, game: &Game) -> Result<()> {
        check_game(game)?;
        self.conn().execute(
            "INSERT INTO game (key, title, sort_title, title_by_user, favorite, hidden,
                              no_save, added_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT (key) DO UPDATE SET
                 title = excluded.title, sort_title = excluded.sort_title,
                 title_by_user = excluded.title_by_user, favorite = excluded.favorite,
                 hidden = excluded.hidden, no_save = excluded.no_save,
                 added_at = excluded.added_at",
            params![
                game.key.as_str(),
                game.title,
                sort_title(&game.title),
                game.title_by_user,
                game.favorite,
                game.hidden,
                game.no_save,
                time_to_db(game.added_at)?,
            ],
        )?;
        self.conn().execute(
            "DELETE FROM game_ext_id WHERE game_key = ?1",
            [game.key.as_str()],
        )?;
        self.add_ext_ids(&game.key, &game.ext)
    }

    /// Inserts the game unless a row with its key exists. Returns whether
    /// it was inserted. An existing row is left as it is, except that
    /// external ids it lacks are added.
    pub fn add_game_if_missing(&self, game: &Game) -> Result<bool> {
        if self.reader().has_game(&game.key)? {
            self.add_ext_ids(&game.key, &game.ext)?;
            return Ok(false);
        }
        self.put_game(game)?;
        Ok(true)
    }

    /// Deletes a game and everything that hangs on it (copies, rules,
    /// sessions, restore records). Refused while it has snapshot rows:
    /// its snapshots are still in the vault.
    pub fn delete_game(&self, key: &GameKey) -> Result<()> {
        self.require_game(key)?;
        if !self.reader().snapshots_of_game(key)?.is_empty() {
            return Err(StoreError::GameHasSnapshots);
        }
        self.conn()
            .execute("DELETE FROM game WHERE key = ?1", [key.as_str()])?;
        Ok(())
    }

    /// Hides a game from the library, or brings it back (`game.set_hidden`,
    /// protocol 1.6). Nothing else of the row moves: a scan that rewrites
    /// the game keeps the flag. `NotFound` when there is no such game.
    pub fn set_hidden(&self, key: &GameKey, hidden: bool) -> Result<()> {
        self.require_game(key)?;
        self.conn().execute(
            "UPDATE game SET hidden = ?2 WHERE key = ?1",
            params![key.as_str(), hidden],
        )?;
        Ok(())
    }

    /// The user's word that a game keeps no saves, or its taking back
    /// (`game.set_no_saves`, protocol 1.6). `NotFound` for no such game.
    pub fn set_no_save(&self, key: &GameKey, no_save: bool) -> Result<()> {
        self.require_game(key)?;
        self.conn().execute(
            "UPDATE game SET no_save = ?2 WHERE key = ?1",
            params![key.as_str(), no_save],
        )?;
        Ok(())
    }

    fn add_ext_ids(&self, key: &GameKey, ext: &BTreeMap<String, String>) -> Result<()> {
        let mut stmt = self.conn().prepare(
            "INSERT OR IGNORE INTO game_ext_id (game_key, namespace, value) VALUES (?1, ?2, ?3)",
        )?;
        for (namespace, value) in ext {
            if namespace.is_empty() {
                return Err(StoreError::BadExternalId);
            }
            stmt.execute([key.as_str(), namespace, value])?;
        }
        Ok(())
    }
}

/// A game row before its external ids are attached.
struct RawGame {
    key: String,
    title: String,
    title_by_user: bool,
    favorite: bool,
    hidden: bool,
    no_save: bool,
    added_at: i64,
}

const COLUMNS: &str = "key, title, title_by_user, favorite, hidden, no_save, added_at";

impl RawGame {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<RawGame> {
        Ok(RawGame {
            key: row.get(0)?,
            title: row.get(1)?,
            title_by_user: row.get(2)?,
            favorite: row.get(3)?,
            hidden: row.get(4)?,
            no_save: row.get(5)?,
            added_at: row.get(6)?,
        })
    }

    fn into_game(self, ext: BTreeMap<String, String>) -> Result<Game> {
        Ok(Game {
            key: GameKey::new(self.key).map_err(|e| StoreError::bad_row(TABLE, e))?,
            title: self.title,
            title_by_user: self.title_by_user,
            favorite: self.favorite,
            hidden: self.hidden,
            no_save: self.no_save,
            added_at: time_from_db(TABLE, self.added_at)?,
            ext,
        })
    }
}

impl Reader<'_> {
    pub fn game(&self, key: &GameKey) -> Result<Option<Game>> {
        let raw = self
            .conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM game WHERE key = ?1"),
                [key.as_str()],
                RawGame::from_row,
            )
            .optional()?;
        match raw {
            Some(raw) => {
                let ext = self.ext_ids(Some(key))?.remove(key.as_str());
                Ok(Some(raw.into_game(ext.unwrap_or_default())?))
            }
            None => Ok(None),
        }
    }

    /// Every game, in library order (sort title, then key).
    pub fn games(&self) -> Result<Vec<Game>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM game ORDER BY sort_title, key"
        ))?;
        let raws = stmt
            .query_map([], RawGame::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut ext = self.ext_ids(None)?;
        raws.into_iter()
            .map(|raw| {
                let ids = ext.remove(&raw.key).unwrap_or_default();
                raw.into_game(ids)
            })
            .collect()
    }

    /// External ids of one game, or of all, grouped by game key.
    fn ext_ids(&self, key: Option<&GameKey>) -> Result<BTreeMap<String, BTreeMap<String, String>>> {
        let mut stmt = self.conn().prepare(
            "SELECT game_key, namespace, value FROM game_ext_id
             WHERE ?1 IS NULL OR game_key = ?1",
        )?;
        let rows = stmt.query_map([key.map(GameKey::as_str)], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
        for row in rows {
            let (game, namespace, value) = row?;
            out.entry(game).or_default().insert(namespace, value);
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sort_title_ignores_case_signs_and_spacing() {
        assert_eq!(sort_title("  The WITCHER\u{00AE}  3 "), "the witcher 3");
        assert_eq!(sort_title("Portal\u{2122} 2"), "portal 2");
        assert_eq!(sort_title("\u{00C9}lite"), "\u{00E9}lite");
    }
}
