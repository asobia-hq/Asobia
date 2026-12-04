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

/// What all of a game's own sessions add up to, for the game's history
/// page (the sessions themselves come as a page, see
/// [`Reader::recent_sessions_of_game`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SessionTotals {
    pub count: u64,
    /// Seconds played over all sessions (saturating).
    pub total_s: u64,
    /// The longest single session, in seconds.
    pub longest_s: u64,
}

/// One store count of a game, as [`Reader::imported_playtimes_of_game`]
/// gives it: which account, how long, when last.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPlaytime {
    pub provider: ProviderId,
    pub account: AccountId,
    pub seconds: u64,
    pub last_played_at: Option<Timestamp>,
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

/// The most one session can count: 31 days. A heartbeat that says more is
/// a bug or a broken clock, and is capped so that one session cannot swamp
/// a game's playtime.
pub const MAX_SESSION_SECONDS: u64 = 31 * 24 * 60 * 60;

impl Writer<'_> {
    /// Opens a session. A game has at most one open session, and a session
    /// id is used once.
    pub fn start_session(
        &self,
        id: Uuid,
        game: &GameKey,
        copy: Option<CopyId>,
        origin: SessionOrigin,
        at: Timestamp,
    ) -> Result<()> {
        self.require_game(game)?;
        if self.reader().session(id)?.is_some() {
            return Err(StoreError::Duplicate { what: "session" });
        }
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
    /// how long it has really run so far. Both only grow: a clock set back
    /// (an NTP fix, a dead battery) leaves the later time, and a smaller
    /// count leaves the larger one. The count is capped at
    /// [`MAX_SESSION_SECONDS`].
    pub fn touch_session(&self, id: Uuid, at: Timestamp, played_s: u64) -> Result<()> {
        self.update_open_session(
            "UPDATE play_session
             SET last_seen_at = max(last_seen_at, ?2), played_s = max(played_s, ?3)
             WHERE id = ?1 AND ended_at IS NULL",
            params![id.to_string(), time_to_db(at)?, capped(played_s)?],
        )
    }

    /// Closes an open session at `at`. The count is kept as for
    /// [`Writer::touch_session`].
    ///
    /// The clock may have jumped:
    /// - an end before the last heartbeat (the clock was set back during
    ///   the session) ends it at the heartbeat;
    /// - an end before the session's start means the start (and every
    ///   heartbeat) came from a clock that was ahead. Those times are
    ///   wrong, so the session becomes a zero-length one at `at`: start,
    ///   last heartbeat and end all at `at`, and it counts 0 seconds. That
    ///   way no future time stays behind to show as "last played".
    pub fn end_session(
        &self,
        id: Uuid,
        at: Timestamp,
        played_s: u64,
        reason: EndReason,
    ) -> Result<()> {
        let open = self
            .reader()
            .session(id)?
            .filter(|s| s.ended_at.is_none())
            .ok_or(StoreError::NotFound {
                what: "open session",
            })?;
        let reason = word_to_db("end reason", &reason)?;
        if at < open.started_at {
            return self.update_open_session(
                "UPDATE play_session
                 SET started_at = ?2, last_seen_at = ?2, ended_at = ?2, played_s = 0,
                     end_reason = ?3
                 WHERE id = ?1 AND ended_at IS NULL",
                params![id.to_string(), time_to_db(at)?, reason],
            );
        }
        self.update_open_session(
            "UPDATE play_session
             SET ended_at = max(last_seen_at, ?2), last_seen_at = max(last_seen_at, ?2),
                 played_s = max(played_s, ?3), end_reason = ?4
             WHERE id = ?1 AND ended_at IS NULL",
            params![id.to_string(), time_to_db(at)?, capped(played_s)?, reason],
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

    /// Closes the open session of one game at its last heartbeat, as
    /// [`Writer::close_open_sessions`] does for all. For a caller that
    /// knows no launch of this game runs now (it holds the game's launch
    /// lock), while other games may still be running. Returns how many
    /// were closed (0 or 1).
    pub fn close_open_sessions_of_game(&self, game: &GameKey) -> Result<u64> {
        let n = self.conn().execute(
            "UPDATE play_session SET ended_at = last_seen_at, end_reason = ?1
             WHERE ended_at IS NULL AND game_key = ?2",
            params![
                word_to_db("end reason", &EndReason::ClosedAtStart)?,
                game.as_str()
            ],
        )?;
        Ok(n as u64)
    }

    /// Records the store's own playtime count for one game and account
    /// (minutes, as providers report it, stored as seconds).
    ///
    /// The count belongs to one copy row: the account's own copy of the
    /// game if there is one, otherwise the copy without an account (Steam
    /// installs). So a store app attached to two cards counts on one of
    /// them only. The account and the copy must be stored already.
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
        let copy = self.copy_for_playtime(provider, record)?;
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
            "INSERT INTO playtime_import (provider, account, external_id, copy_id, seconds,
                 last_played_at, imported_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT (provider, account, external_id) DO UPDATE SET
                 copy_id = excluded.copy_id, seconds = excluded.seconds,
                 last_played_at = excluded.last_played_at, imported_at = excluded.imported_at",
            params![
                provider.0,
                record.account.0,
                record.external_id.0,
                copy.0,
                count_to_db("playtime", seconds)?,
                opt_time_to_db(last_played)?,
                time_to_db(imported_at)?,
            ],
        )?;
        Ok(())
    }

    fn copy_for_playtime(&self, provider: &ProviderId, record: &PlaytimeRecord) -> Result<CopyId> {
        let reader = self.reader();
        let own = reader.find_copy(provider, Some(&record.account), &record.external_id)?;
        let shared = || reader.find_copy(provider, None, &record.external_id);
        match own {
            Some(copy) => Ok(copy.id),
            None => shared()?
                .map(|copy| copy.id)
                .ok_or(StoreError::NotFound { what: "copy" }),
        }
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

/// A session count as stored: at most [`MAX_SESSION_SECONDS`].
fn capped(played_s: u64) -> Result<i64> {
    count_to_db("played", played_s.min(MAX_SESSION_SECONDS))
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

    /// The newest `limit` sessions of a game, newest first.
    pub fn recent_sessions_of_game(&self, game: &GameKey, limit: u32) -> Result<Vec<Session>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM play_session WHERE game_key = ?1
             ORDER BY started_at DESC, id DESC LIMIT ?2"
        ))?;
        let raws = stmt
            .query_map(
                params![game.as_str(), i64::from(limit)],
                RawSession::from_row,
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(RawSession::into_session).collect()
    }

    /// The count, total and longest of all of a game's own sessions.
    pub fn session_totals(&self, game: &GameKey) -> Result<SessionTotals> {
        // Summed here with saturation, as in `playtime` (SQLite's sum() can overflow).
        let mut stmt = self
            .conn()
            .prepare("SELECT played_s FROM play_session WHERE game_key = ?1")?;
        let rows = stmt
            .query_map([game.as_str()], |r| r.get::<_, i64>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut totals = SessionTotals::default();
        for seconds in rows {
            let seconds = count_from_db(TABLE, seconds)?;
            totals.count += 1;
            totals.total_s = totals.total_s.saturating_add(seconds);
            totals.longest_s = totals.longest_s.max(seconds);
        }
        Ok(totals)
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
    /// for the game's copies (each store count belongs to one copy).
    pub fn playtime(&self, game: &GameKey) -> Result<Playtime> {
        self.playtime_counting(game, |_, _| true)
    }

    /// [`Reader::playtime`], but a store count belonging to an account for which
    /// `include` says no is left out of the imported time and the last play time. The
    /// rows stay in the database: only what the library adds up changes (an account
    /// the user deleted or hid; see `docs/spec/store.md`, "Gone accounts"). The game's
    /// own sessions always count.
    pub fn playtime_counting(
        &self,
        game: &GameKey,
        include: impl Fn(&ProviderId, &AccountId) -> bool,
    ) -> Result<Playtime> {
        // Summed here with saturation rather than by SQLite, whose sum()
        // fails with "integer overflow" and would make the game's playtime
        // unreadable.
        let own = self.counts(
            "SELECT played_s, last_seen_at FROM play_session WHERE game_key = ?1",
            game,
        )?;
        let (mut imported_seconds, mut last_played_at) = (0u64, own.1);
        for count in self.imported_playtimes_of_game(game)? {
            if include(&count.provider, &count.account) {
                imported_seconds = imported_seconds.saturating_add(count.seconds);
                last_played_at = last_played_at.max(count.last_played_at);
            }
        }
        Ok(Playtime {
            own_seconds: own.0,
            imported_seconds,
            last_played_at,
        })
    }

    /// The saturating sum of the first column and the latest time of the
    /// second, over the rows of `sql` for `game`.
    fn counts(&self, sql: &str, game: &GameKey) -> Result<(u64, Option<Timestamp>)> {
        let mut stmt = self.conn().prepare(sql)?;
        let rows = stmt
            .query_map([game.as_str()], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let mut sum = 0u64;
        let mut last = None;
        for (seconds, at) in rows {
            sum = sum.saturating_add(count_from_db(TABLE, seconds)?);
            last = last.max(opt_time_from_db(TABLE, at)?);
        }
        Ok((sum, last))
    }

    /// The store counts that belong to the game's copies, one per account,
    /// by provider and account id.
    pub fn imported_playtimes_of_game(&self, game: &GameKey) -> Result<Vec<ImportedPlaytime>> {
        let mut stmt = self.conn().prepare(
            "SELECT provider, account, seconds, last_played_at FROM playtime_import
             WHERE copy_id IN (SELECT id FROM game_copy WHERE game_key = ?1)
             ORDER BY provider, account",
        )?;
        let rows = stmt
            .query_map([game.as_str()], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, Option<i64>>(3)?,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(provider, account, seconds, at)| {
                Ok(ImportedPlaytime {
                    provider: ProviderId(provider),
                    account: AccountId(account),
                    seconds: count_from_db("playtime_import", seconds)?,
                    last_played_at: opt_time_from_db("playtime_import", at)?,
                })
            })
            .collect()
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
