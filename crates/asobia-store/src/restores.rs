//! Restores that were started (`restore_op`), so undo knows which ones
//! really ran.
//!
//! A `pre_restore` snapshot is taken before every restore, but the restore
//! may then be refused or fail; only the undo snapshot of a restore that
//! ran is a point to go back to. Same rules as the command line's
//! `restores.json` (`docs/cli.md`, "undo"), which this table replaces.

use asobia_saves::GameKey;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Reader, Writer};
use crate::codec::{time_from_db, time_to_db, uuid_from_db, word_from_db, word_to_db};
use crate::error::{Result, StoreError};

const TABLE: &str = "restore_op";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestoreState {
    /// Written right before the restore. Still there afterwards means the
    /// process stopped: nobody knows whether the restore ran.
    Started,
    /// The restore ran.
    Done,
    /// The restore was refused or failed; the files are as before.
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RestoreRecord {
    pub game: GameKey,
    /// The snapshot that was put back.
    pub target: Uuid,
    /// The undo snapshot taken right before. Identifies the record.
    pub pre_restore: Uuid,
    pub state: RestoreState,
    pub at: Timestamp,
}

impl Writer<'_> {
    /// Saves a record, replacing the one with the same undo snapshot.
    pub fn put_restore(&self, record: &RestoreRecord) -> Result<()> {
        self.require_game(&record.game)?;
        self.conn().execute(
            "INSERT INTO restore_op (pre_restore, game_key, target, state, at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (pre_restore) DO UPDATE SET
                 game_key = excluded.game_key, target = excluded.target,
                 state = excluded.state, at = excluded.at",
            params![
                record.pre_restore.to_string(),
                record.game.as_str(),
                record.target.to_string(),
                word_to_db("restore state", &record.state)?,
                time_to_db(record.at)?,
            ],
        )?;
        Ok(())
    }
}

impl Reader<'_> {
    /// The newest record of a game that did not fail: the undo point, or a
    /// `Started` one that undo must refuse.
    pub fn last_restore(&self, game: &GameKey) -> Result<Option<RestoreRecord>> {
        let raw = self
            .conn()
            .query_row(
                "SELECT pre_restore, target, state, at FROM restore_op
                 WHERE game_key = ?1 AND state <> 'failed'
                 ORDER BY at DESC, pre_restore DESC LIMIT 1",
                [game.as_str()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((pre_restore, target, state, at)) = raw else {
            return Ok(None);
        };
        Ok(Some(RestoreRecord {
            game: game.clone(),
            target: uuid_from_db(TABLE, &target)?,
            pre_restore: uuid_from_db(TABLE, &pre_restore)?,
            state: word_from_db(TABLE, state)?,
            at: time_from_db(TABLE, at)?,
        }))
    }

    /// A record by its undo snapshot.
    pub fn restore(&self, pre_restore: Uuid) -> Result<Option<RestoreRecord>> {
        let raw = self
            .conn()
            .query_row(
                "SELECT game_key, target, state, at FROM restore_op WHERE pre_restore = ?1",
                [pre_restore.to_string()],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                    ))
                },
            )
            .optional()?;
        let Some((game, target, state, at)) = raw else {
            return Ok(None);
        };
        Ok(Some(RestoreRecord {
            game: GameKey::new(game).map_err(|e| StoreError::bad_row(TABLE, e))?,
            target: uuid_from_db(TABLE, &target)?,
            pre_restore,
            state: word_from_db(TABLE, state)?,
            at: time_from_db(TABLE, at)?,
        }))
    }
}
