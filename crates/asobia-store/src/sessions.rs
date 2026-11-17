//! Play sessions and playtime (`play_session`, `playtime_import`).
//!
//! A session is opened when a game starts (from Asobia or, seen by the
//! guard, from outside), gets a heartbeat while it runs, and is closed when
//! it exits. If the daemon dies, the next start closes open sessions at
//! their last heartbeat. Playtime shown is `max(own, imported)`, never the
//! sum: the store counts the same launches (plan, section 8.4).

use asobia_api::{AccountId, PlaytimeRecord, ProviderId};
use asobia_saves::GameKey;
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::access::{Reader, Writer};
use crate::accounts::check_provider;
use crate::codec::{
    count_from_db, count_to_db, opt_time_from_db, opt_time_to_db, time_from_db, time_to_db,
    uuid_from_db, word_from_db, word_to_db,
};
use crate::copies::CopyId;
use crate::error::{Result, StoreError};

const TABLE: &str = "play_session";

/// Who started the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionOrigin {
    /// Asobia launched it.
    Asobia,
    /// It was started outside Asobia and the guard saw it.
    Outside,
}

/// Why a session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// The game's processes exited.
    Exited,
    /// Asobia stopped while the game ran; the session was closed at its
    /// last heartbeat when Asobia started again.
    ClosedAtStart,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub id: Uuid,
    pub game: GameKey,
    pub copy: Option<CopyId>,
    pub origin: SessionOrigin,
    pub started_at: Timestamp,
    /// The last heartbeat.
    pub last_seen_at: Timestamp,
    pub ended_at: Option<Timestamp>,
    /// Seconds the game really ran (sleep left out).
    pub played_s: u64,
    pub end_reason: Option<EndReason>,
}

/// The playtime of one game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Playtime {
    /// Seconds counted by Asobia's own sessions.
    pub own_seconds: u64,
    /// Seconds the stores count, summed over accounts.
    pub imported_seconds: u64,
    pub last_played_at: Option<Timestamp>,
}

impl Playtime {
    /// What the library shows: the larger of the two, never the sum.
    pub fn shown_seconds(&self) -> u64 {
        self.own_seconds.max(self.imported_seconds)
    }
}

impl Writer<'_> {
    /// Opens a session. A game has at most one open session.
    pub fn start_session(
        &self,
        id: Uuid,
        game: &GameKey,
        copy: Option<CopyId>,
        origin: SessionOrigin,
        at: Timestamp,
    ) -> Result<()> {
        self.require_game(game)?;
        if self.reader().open_session_of_game(game)?.is_some() {
            return Err(StoreError::invalid(
                "session",
                "the game already has an open session",
            ));
        }
        let at = time_to_db(at)?;
        self.conn().execute(
            "INSERT INTO play_session (id, game_key, copy_id, origin, started_at, last_seen_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            params![
                id.to_string(),
                game.as_str(),
                copy.map(|c| c.0),
                word_to_db("origin", &origin)?,
                at,
            ],
        )?;
        Ok(())
    }

    /// The heartbeat of an open session: when it was last seen running and
    /// how long it has really run so far.
    pub fn touch_session(&self, id: Uuid, at: Timestamp, played_s: u64) -> Result<()> {
        self.update_open_session(
            "UPDATE play_session SET last_seen_at = ?2, played_s = ?3
             WHERE id = ?1 AND ended_at IS NULL",
            params![
                id.to_string(),
                time_to_db(at)?,
                count_to_db("played", played_s)?
            ],
        )
    }

    /// Closes an open session.
    pub fn end_session(
        &self,
        id: Uuid,
        at: Timestamp,
        played_s: u64,
        reason: EndReason,
    ) -> Result<()> {
        let at = time_to_db(at)?;
        self.update_open_session(
            "UPDATE play_session SET last_seen_at = max(last_seen_at, ?2), ended_at = ?2,
                 played_s = ?3, end_reason = ?4
             WHERE id = ?1 AND ended_at IS NULL",
            params![
                id.to_string(),
                at,
                count_to_db("played", played_s)?,
                word_to_db("end reason", &reason)?,
            ],
        )
    }

    /// Closes every open session at its last heartbeat. Call it at start,
    /// before any game can run. Returns how many were closed.
    pub fn close_open_sessions(&self) -> Result<u64> {
        let n = self.conn().execute(
            "UPDATE play_session SET ended_at = last_seen_at, end_reason = ?1
             WHERE ended_at IS NULL",
            [word_to_db("end reason", &EndReason::ClosedAtStart)?],
        )?;
        Ok(n as u64)
    }

    /// Records the store's own playtime count for one game and account
    /// (minutes, as providers report it, stored as seconds). The account
    /// must be stored already.
    pub fn put_playtime_import(
        &self,
        provider: &ProviderId,
        record: &PlaytimeRecord,
        imported_at: Timestamp,
    ) -> Result<()> {
        check_provider(provider)?;
        if self.reader().account(provider, &record.account)?.is_none() {
            return Err(StoreError::NotFound { what: "account" });
        }
        let seconds = record
            .minutes
            .checked_mul(60)
            .ok_or_else(|| StoreError::invalid("playtime", "too large"))?;
        let last_played = record
            .last_played_unix
            .map(|s| {
                i64::try_from(s)
                    .ok()
                    .and_then(|s| Timestamp::from_second(s).ok())
                    .ok_or_else(|| StoreError::invalid("last played time", "out of range"))
            })
            .transpose()?;
        self.conn().execute(
            "INSERT INTO playtime_import (provider, account, external_id, seconds,
                 last_played_at, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (provider, account, external_id) DO UPDATE SET
                 seconds = excluded.seconds, last_played_at = excluded.last_played_at,
                 imported_at = excluded.imported_at",
            params![
                provider.0,
                record.account.0,
                record.external_id.0,
                count_to_db("playtime", seconds)?,
                opt_time_to_db(last_played)?,
                time_to_db(imported_at)?,
            ],
        )?;
        Ok(())
    }

    fn update_open_session(&self, sql: &str, params: impl rusqlite::Params) -> Result<()> {
        match self.conn().execute(sql, params)? {
            0 => Err(StoreError::NotFound {
                what: "open session",
            }),
            _ => Ok(()),
        }
    }
}

const COLUMNS: &str =
    "id, game_key, copy_id, origin, started_at, last_seen_at, ended_at, played_s, end_reason";

struct RawSession {
    id: String,
    game_key: String,
    copy_id: Option<i64>,
    origin: String,
    started_at: i64,
    last_seen_at: i64,
    ended_at: Option<i64>,
    played_s: i64,
    end_reason: Option<String>,
}

impl RawSession {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<RawSession> {
        Ok(RawSession {
            id: row.get(0)?,
            game_key: row.get(1)?,
            copy_id: row.get(2)?,
            origin: row.get(3)?,
            started_at: row.get(4)?,
            last_seen_at: row.get(5)?,
            ended_at: row.get(6)?,
            played_s: row.get(7)?,
            end_reason: row.get(8)?,
        })
    }

    fn into_session(self) -> Result<Session> {
        Ok(Session {
            id: uuid_from_db(TABLE, &self.id)?,
            game: GameKey::new(self.game_key).map_err(|e| StoreError::bad_row(TABLE, e))?,
            copy: self.copy_id.map(CopyId),
            origin: word_from_db(TABLE, self.origin)?,
            started_at: time_from_db(TABLE, self.started_at)?,
            last_seen_at: time_from_db(TABLE, self.last_seen_at)?,
            ended_at: opt_time_from_db(TABLE, self.ended_at)?,
            played_s: count_from_db(TABLE, self.played_s)?,
            end_reason: self
                .end_reason
                .map(|r| word_from_db(TABLE, r))
                .transpose()?,
        })
    }
}

impl Reader<'_> {
    pub fn session(&self, id: Uuid) -> Result<Option<Session>> {
        Ok(self.sessions("WHERE id = ?1", [id.to_string()])?.pop())
    }

    /// The sessions of a game, oldest first.
    pub fn sessions_of_game(&self, game: &GameKey) -> Result<Vec<Session>> {
        self.sessions("WHERE game_key = ?1", [game.as_str()])
    }

    /// Every session that has not ended.
    pub fn open_sessions(&self) -> Result<Vec<Session>> {
        self.sessions("WHERE ended_at IS NULL", [])
    }

    fn open_session_of_game(&self, game: &GameKey) -> Result<Option<Session>> {
        Ok(self
            .sessions("WHERE game_key = ?1 AND ended_at IS NULL", [game.as_str()])?
            .pop())
    }

    /// The playtime of a game: its own sessions and what the stores count
    /// for its copies (matched by provider and external id, over all
    /// accounts).
    pub fn playtime(&self, game: &GameKey) -> Result<Playtime> {
        let (own, own_last): (i64, Option<i64>) = self.conn().query_row(
            "SELECT ifnull(sum(played_s), 0), max(last_seen_at)
             FROM play_session WHERE game_key = ?1",
            [game.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let (imported, imported_last): (i64, Option<i64>) = self.conn().query_row(
            "SELECT ifnull(sum(seconds), 0), max(last_played_at) FROM playtime_import
             WHERE (provider, external_id) IN
                 (SELECT provider, external_id FROM game_copy WHERE game_key = ?1)",
            [game.as_str()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let last = own_last.max(imported_last);
        Ok(Playtime {
            own_seconds: count_from_db(TABLE, own)?,
            imported_seconds: count_from_db("playtime_import", imported)?,
            last_played_at: opt_time_from_db(TABLE, last)?,
        })
    }

    /// The store's count for one account and game, in seconds.
    pub fn imported_playtime(
        &self,
        provider: &ProviderId,
        account: &AccountId,
        external_id: &str,
    ) -> Result<Option<u64>> {
        self.conn()
            .query_row(
                "SELECT seconds FROM playtime_import
                 WHERE provider = ?1 AND account = ?2 AND external_id = ?3",
                [&provider.0, &account.0, external_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .map(|s| count_from_db("playtime_import", s))
            .transpose()
    }

    fn sessions(&self, filter: &str, params: impl rusqlite::Params) -> Result<Vec<Session>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM play_session {filter} ORDER BY started_at, id"
        ))?;
        let raws = stmt
            .query_map(params, RawSession::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(RawSession::into_session).collect()
    }
}
