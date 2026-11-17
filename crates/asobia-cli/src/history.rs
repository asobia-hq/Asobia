//! The restores this computer's command line ran, in `restores.json` in
//! the data folder. `saves undo` needs it: a `pre_restore` snapshot is
//! taken before every restore, but the restore may then be refused or
//! fail. Only the undo snapshot of a restore that really ran is a point to
//! go back to. Like the games file, the future database replaces this.

use std::path::Path;

use asobia_saves::GameKey;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::files;
use crate::outcome::Fail;

const FILE: &str = "restores.json";
const FORMAT: u32 = 1;
/// Older records are dropped; undo only ever needs the newest one.
const KEEP: usize = 100;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The vault the snapshots are in.
    pub vault: Uuid,
    pub game: GameKey,
    /// The snapshot that was put back.
    pub target: Uuid,
    /// The undo snapshot taken right before.
    pub pre_restore: Uuid,
    pub state: State,
    pub at: Timestamp,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// Written right before the restore. Still there afterwards means the
    /// command was stopped: nobody knows whether the restore ran.
    Started,
    /// The restore ran: the files are the snapshot's.
    Done,
    /// The restore was refused or failed, and the files are as before (or
    /// will be, after `vault recover`). Not an undo point.
    Failed,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct History {
    format: u32,
    restores: Vec<Record>,
}

/// Saves a record, replacing the one with the same undo snapshot.
pub fn save(data_dir: &Path, record: &Record) -> Result<(), Fail> {
    let mut history = load(data_dir)?;
    history
        .restores
        .retain(|r| r.pre_restore != record.pre_restore);
    history.restores.push(record.clone());
    let excess = history.restores.len().saturating_sub(KEEP);
    history.restores.drain(..excess);
    files::replace(data_dir, FILE, &history)
}

/// The newest restore of `game` in `vault` that was not refused: the one
/// `saves undo` takes back. It may still be [`State::Started`].
pub fn last_restore(data_dir: &Path, vault: Uuid, game: &GameKey) -> Result<Option<Record>, Fail> {
    Ok(undo_point(&load(data_dir)?.restores, vault, game).cloned())
}

fn undo_point<'a>(records: &'a [Record], vault: Uuid, game: &GameKey) -> Option<&'a Record> {
    records
        .iter()
        .rev()
        .filter(|r| r.vault == vault && &r.game == game)
        .find(|r| r.state != State::Failed)
}

fn load(data_dir: &Path) -> Result<History, Fail> {
    let history = files::read::<History>(data_dir, FILE)?.unwrap_or(History {
        format: FORMAT,
        restores: Vec::new(),
    });
    if history.format != FORMAT {
        return Err(Fail::error(format!(
            "{FILE} has format {}; this build reads format {FORMAT}",
            history.format
        )));
    }
    Ok(history)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record(n: u128, game: &str, state: State) -> Record {
        Record {
            vault: Uuid::from_u128(1),
            game: GameKey::new(game).unwrap(),
            target: Uuid::from_u128(100 + n),
            pre_restore: Uuid::from_u128(n),
            state,
            at: Timestamp::UNIX_EPOCH,
        }
    }

    #[test]
    fn a_failed_restore_is_never_the_undo_point() {
        let game = GameKey::new("local-a").unwrap();
        let records = [
            record(1, "local-a", State::Done),
            record(2, "local-b", State::Done),
            record(3, "local-a", State::Failed),
        ];
        let chosen = undo_point(&records, Uuid::from_u128(1), &game).unwrap();
        assert_eq!(chosen.pre_restore, Uuid::from_u128(1));
        assert_eq!(undo_point(&records, Uuid::from_u128(9), &game), None);
    }

    #[test]
    fn an_unfinished_restore_is_reported_not_skipped() {
        let game = GameKey::new("local-a").unwrap();
        let records = [
            record(1, "local-a", State::Done),
            record(2, "local-a", State::Started),
        ];
        let chosen = undo_point(&records, Uuid::from_u128(1), &game).unwrap();
        assert_eq!(chosen.state, State::Started);
    }

    #[test]
    fn a_record_is_updated_in_place_and_old_ones_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        for n in 0..(KEEP as u128 + 5) {
            save(dir.path(), &record(n, "local-a", State::Started)).unwrap();
        }
        save(dir.path(), &record(7, "local-a", State::Done)).unwrap();
        let history = load(dir.path()).unwrap();
        assert_eq!(history.restores.len(), KEEP);
        let last = history.restores.last().unwrap();
        assert_eq!(
            (last.pre_restore, last.state),
            (Uuid::from_u128(7), State::Done)
        );
    }
}
