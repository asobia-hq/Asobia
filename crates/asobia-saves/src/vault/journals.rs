//! Restore journals: `restores/<game key>/<op id>.json`.
//!
//! A journal says what a restore is about to do to live save files, so a
//! crash in the middle can be taken back. This file only stores and finds
//! journals; what they mean is `crate::restore`. The format is in
//! `docs/spec/restore.md`.
//!
//! Journals sit in one folder per game, so the game of a journal is known
//! even when the journal itself cannot be read: an unfinished restore
//! blocks its own game only.
//!
//! A journal is rewritten in one rename each time its state changes, and
//! deleted when the restore is finished, only by the restore that wrote
//! it. An abandoned journal is renamed to `<op id>.abandoned.json` and
//! kept until the user forgets it. Besides drafts and the quarantine
//! (`trash.rs`), journals are the only vault files that are ever deleted.
//! Retention and garbage collection never touch `restores/`.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::{RESTORES, Replace, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;
use crate::names::GameKey;

/// The two kinds of journal file, told apart by the end of the name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shelf {
    /// `<op>.json`: a restore still under way, or cut short.
    Pending,
    /// `<op>.abandoned.json`: a restore the user gave up.
    Abandoned,
}

impl Shelf {
    fn suffix(self) -> &'static str {
        match self {
            Shelf::Pending => ".json",
            Shelf::Abandoned => ".abandoned.json",
        }
    }
}

/// `restores/<game>`, relative to the vault.
fn game_folder(game: &GameKey) -> PathBuf {
    Path::new(RESTORES).join(game.as_str())
}

/// `restores/<game>/<op>.json` or `<op>.abandoned.json`, relative to the
/// vault.
fn journal_path(game: &GameKey, op: Uuid, shelf: Shelf) -> PathBuf {
    game_folder(game).join(format!("{op}{}", shelf.suffix()))
}

impl<F: Fs> Vault<F> {
    /// Writes (or replaces) the journal of restore `op`, synced and in one
    /// rename, so it is always either the old or the new version.
    pub(crate) fn write_restore_journal<T: Serialize>(
        &self,
        game: &GameKey,
        op: Uuid,
        journal: &T,
    ) -> Result<(), SavesError> {
        self.ensure_dir(&game_folder(game))?;
        self.write_json(
            &journal_path(game, op, Shelf::Pending),
            journal,
            Replace::Yes,
        )
    }

    /// Every unfinished restore in the vault, by game, oldest first. Only
    /// folders named like a game key and files named `<uuid>.json` count;
    /// anything else there is left alone.
    pub(crate) fn restore_journals(&self) -> Result<Vec<(GameKey, Uuid)>, SavesError> {
        self.journals(Shelf::Pending)
    }

    /// Every abandoned restore in the vault, by game, oldest first: files
    /// named `<uuid>.abandoned.json`.
    pub(crate) fn abandoned_journals(&self) -> Result<Vec<(GameKey, Uuid)>, SavesError> {
        self.journals(Shelf::Abandoned)
    }

    /// The unfinished restores of one game, oldest first.
    pub(crate) fn restore_journals_of(&self, game: &GameKey) -> Result<Vec<Uuid>, SavesError> {
        self.journals_of(game, Shelf::Pending)
    }

    /// The abandoned restores of one game, oldest first.
    pub(crate) fn abandoned_journals_of(&self, game: &GameKey) -> Result<Vec<Uuid>, SavesError> {
        self.journals_of(game, Shelf::Abandoned)
    }

    fn journals(&self, shelf: Shelf) -> Result<Vec<(GameKey, Uuid)>, SavesError> {
        let games = self
            .fs()
            .list_dir(&self.dir().join(RESTORES))
            .map_err(SavesError::io("list", RESTORES))?;
        let mut all = Vec::new();
        for item in games.into_iter().filter(|item| item.is_dir) {
            let Ok(game) = GameKey::new(item.name) else {
                continue;
            };
            for op in self.journals_of(&game, shelf)? {
                all.push((game.clone(), op));
            }
        }
        Ok(all)
    }

    /// The journals of one game on one shelf, oldest first. A pending
    /// name never matches an abandoned one: `<op>.abandoned` is no uuid.
    fn journals_of(&self, game: &GameKey, shelf: Shelf) -> Result<Vec<Uuid>, SavesError> {
        let folder = game_folder(game);
        let items = self
            .fs()
            .list_dir(&self.dir().join(&folder))
            .map_err(SavesError::io("list", shown_path(&folder)))?;
        let mut ops: Vec<Uuid> = items
            .iter()
            .filter(|item| !item.is_dir)
            .filter_map(|item| item.name.strip_suffix(shelf.suffix()))
            .filter_map(|stem| Uuid::try_parse(stem).ok())
            .collect();
        ops.sort();
        Ok(ops)
    }

    /// Reads the journal of restore `op`.
    pub(crate) fn read_restore_journal<T: DeserializeOwned>(
        &self,
        game: &GameKey,
        op: Uuid,
    ) -> Result<T, SavesError> {
        self.read_journal(game, op, Shelf::Pending)
    }

    /// Reads the journal of the abandoned restore `op`.
    pub(crate) fn read_abandoned_journal<T: DeserializeOwned>(
        &self,
        game: &GameKey,
        op: Uuid,
    ) -> Result<T, SavesError> {
        self.read_journal(game, op, Shelf::Abandoned)
    }

    fn read_journal<T: DeserializeOwned>(
        &self,
        game: &GameKey,
        op: Uuid,
        shelf: Shelf,
    ) -> Result<T, SavesError> {
        let path = journal_path(game, op, shelf);
        let mut bytes = Vec::new();
        self.fs()
            .open(&self.dir().join(&path))
            .and_then(|mut f| f.read_to_end(&mut bytes))
            .map_err(SavesError::io("read", shown_path(&path)))?;
        serde_json::from_slice(&bytes).map_err(|e| SavesError::BadJournal {
            op: op.to_string(),
            reason: e.to_string(),
        })
    }

    /// Deletes the journal of a finished restore.
    pub(crate) fn remove_restore_journal(
        &self,
        game: &GameKey,
        op: Uuid,
    ) -> Result<(), SavesError> {
        self.remove_journal(game, op, Shelf::Pending)
    }

    /// Deletes the journal of an abandoned restore, when the user forgets
    /// it. Never a pending one.
    pub(crate) fn remove_abandoned_journal(
        &self,
        game: &GameKey,
        op: Uuid,
    ) -> Result<(), SavesError> {
        self.remove_journal(game, op, Shelf::Abandoned)
    }

    fn remove_journal(&self, game: &GameKey, op: Uuid, shelf: Shelf) -> Result<(), SavesError> {
        let path = journal_path(game, op, shelf);
        self.fs()
            .remove_file(&self.dir().join(&path))
            .map_err(SavesError::io("remove", shown_path(&path)))?;
        // Best effort, as after any rename: the journal is gone either way.
        let _ = self.fs().sync_dir(&self.dir().join(game_folder(game)));
        Ok(())
    }

    /// Renames the journal of a restore given up to `<op>.abandoned.json`:
    /// no longer pending, but kept for a human.
    pub(crate) fn mark_restore_abandoned(
        &self,
        game: &GameKey,
        op: Uuid,
    ) -> Result<(), SavesError> {
        let from = journal_path(game, op, Shelf::Pending);
        let to = journal_path(game, op, Shelf::Abandoned);
        let full_to = self.dir().join(&to);
        if self
            .fs()
            .exists(&full_to)
            .map_err(SavesError::io("check", shown_path(&to)))?
        {
            return Err(SavesError::AlreadyExists(shown_path(&to)));
        }
        self.fs()
            .rename(&self.dir().join(&from), &full_to)
            .map_err(SavesError::io("rename", shown_path(&from)))?;
        let _ = self.fs().sync_dir(&self.dir().join(game_folder(game)));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn game(key: &str) -> GameKey {
        GameKey::new(key).unwrap()
    }

    #[test]
    fn journals_are_written_listed_read_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        assert!(vault.restore_journals().unwrap().is_empty());

        let (a, b) = (game("steam-1"), game("steam-2"));
        let op = Uuid::now_v7();
        vault.write_restore_journal(&a, op, &vec![1, 2]).unwrap();
        vault.write_restore_journal(&a, op, &vec![3]).unwrap(); // replaces
        std::fs::write(dir.path().join(game_folder(&a)).join("notes.json"), b"{}").unwrap();
        assert_eq!(vault.restore_journals().unwrap(), vec![(a.clone(), op)]);
        assert_eq!(vault.restore_journals_of(&a).unwrap(), vec![op]);
        assert!(
            vault.restore_journals_of(&b).unwrap().is_empty(),
            "per game"
        );
        assert_eq!(
            vault.read_restore_journal::<Vec<u8>>(&a, op).unwrap(),
            vec![3]
        );

        vault.remove_restore_journal(&a, op).unwrap();
        assert!(vault.restore_journals().unwrap().is_empty());
        assert!(
            dir.path().join(game_folder(&a)).join("notes.json").exists(),
            "other files are left alone"
        );
    }

    #[test]
    fn an_abandoned_journal_is_kept_but_no_longer_pending() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let (a, op) = (game("steam-1"), Uuid::now_v7());
        vault.write_restore_journal(&a, op, &vec![1]).unwrap();
        vault.mark_restore_abandoned(&a, op).unwrap();
        assert!(vault.restore_journals().unwrap().is_empty());
        let kept = dir
            .path()
            .join(game_folder(&a))
            .join(format!("{op}.abandoned.json"));
        assert!(kept.exists());
    }

    /// Forgetting an abandoned restore deletes its journal and nothing
    /// else: not a pending journal of the same game, not other files.
    #[test]
    fn forgetting_deletes_only_the_abandoned_journal() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let a = game("steam-1");
        let (gone, pending) = (Uuid::from_u128(1), Uuid::from_u128(2));
        vault.write_restore_journal(&a, gone, &vec![1]).unwrap();
        vault.mark_restore_abandoned(&a, gone).unwrap();
        vault.write_restore_journal(&a, pending, &vec![2]).unwrap();
        let folder = dir.path().join(game_folder(&a));
        std::fs::write(folder.join("notes.json"), b"{}").unwrap();
        assert_eq!(vault.abandoned_journals_of(&a).unwrap(), vec![gone]);
        assert_eq!(vault.restore_journals_of(&a).unwrap(), vec![pending]);
        assert_eq!(
            vault.read_abandoned_journal::<Vec<u8>>(&a, gone).unwrap(),
            vec![1]
        );

        vault.remove_abandoned_journal(&a, gone).unwrap();
        assert!(vault.abandoned_journals_of(&a).unwrap().is_empty());
        assert_eq!(vault.restore_journals_of(&a).unwrap(), vec![pending]);
        assert!(folder.join("notes.json").exists());
        // Only abandoned journals are removed this way.
        assert!(vault.remove_abandoned_journal(&a, pending).is_err());
        assert_eq!(vault.restore_journals_of(&a).unwrap(), vec![pending]);
    }

    #[test]
    fn an_unreadable_journal_is_reported_not_guessed() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let (a, op) = (game("steam-1"), Uuid::now_v7());
        std::fs::create_dir_all(dir.path().join(game_folder(&a))).unwrap();
        std::fs::write(
            dir.path().join(journal_path(&a, op, Shelf::Pending)),
            b"not json",
        )
        .unwrap();
        assert!(matches!(
            vault.read_restore_journal::<Vec<u8>>(&a, op),
            Err(SavesError::BadJournal { .. })
        ));
    }
}
