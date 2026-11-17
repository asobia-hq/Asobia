//! Restore journals: `restores/<op id>.json`.
//!
//! A journal says what a restore is about to do to live save files, so a
//! crash in the middle can be taken back. This file only stores and finds
//! journals; what they mean is `crate::restore`. The format is in
//! `docs/spec/restore.md`.
//!
//! A journal is rewritten in one rename each time its state changes, and
//! deleted when the restore is finished. It is the only vault file besides
//! drafts that is ever deleted, and only by the restore that wrote it.

use std::io::Read;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use super::{RESTORES, Replace, Vault, shown_path};
use crate::error::SavesError;
use crate::fs::Fs;

/// `restores/<op>.json`, relative to the vault.
fn journal_path(op: Uuid) -> PathBuf {
    Path::new(RESTORES).join(format!("{op}.json"))
}

impl<F: Fs> Vault<F> {
    /// Writes (or replaces) the journal of restore `op`, synced and in one
    /// rename, so it is always either the old or the new version.
    pub(crate) fn write_restore_journal<T: Serialize>(
        &self,
        op: Uuid,
        journal: &T,
    ) -> Result<(), SavesError> {
        self.ensure_dir(Path::new(RESTORES))?;
        self.write_json(&journal_path(op), journal, Replace::Yes)
    }

    /// The ids of every restore journal in the vault, oldest first. Only
    /// files named `<uuid>.json` count; anything else there is left alone.
    pub(crate) fn restore_journals(&self) -> Result<Vec<Uuid>, SavesError> {
        let items = self
            .fs()
            .list_dir(&self.dir().join(RESTORES))
            .map_err(SavesError::io("list", RESTORES))?;
        let mut ops: Vec<Uuid> = items
            .iter()
            .filter(|item| !item.is_dir)
            .filter_map(|item| item.name.strip_suffix(".json"))
            .filter_map(|stem| Uuid::try_parse(stem).ok())
            .collect();
        ops.sort();
        Ok(ops)
    }

    /// Reads the journal of restore `op`.
    pub(crate) fn read_restore_journal<T: DeserializeOwned>(
        &self,
        op: Uuid,
    ) -> Result<T, SavesError> {
        let path = journal_path(op);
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
    pub(crate) fn remove_restore_journal(&self, op: Uuid) -> Result<(), SavesError> {
        let path = journal_path(op);
        self.fs()
            .remove_file(&self.dir().join(&path))
            .map_err(SavesError::io("remove", shown_path(&path)))?;
        // Best effort, as after any rename: the journal is gone either way.
        let _ = self.fs().sync_dir(&self.dir().join(RESTORES));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journals_are_written_listed_read_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        assert!(vault.restore_journals().unwrap().is_empty());

        let op = Uuid::now_v7();
        vault.write_restore_journal(op, &vec![1, 2]).unwrap();
        vault.write_restore_journal(op, &vec![3]).unwrap(); // replaces
        std::fs::write(dir.path().join(RESTORES).join("notes.json"), b"{}").unwrap();
        assert_eq!(vault.restore_journals().unwrap(), vec![op]);
        assert_eq!(vault.read_restore_journal::<Vec<u8>>(op).unwrap(), vec![3]);

        vault.remove_restore_journal(op).unwrap();
        assert!(vault.restore_journals().unwrap().is_empty());
        assert!(
            dir.path().join(RESTORES).join("notes.json").exists(),
            "other files are left alone"
        );
    }

    #[test]
    fn an_unreadable_journal_is_reported_not_guessed() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let op = Uuid::now_v7();
        std::fs::write(dir.path().join(journal_path(op)), b"not json").unwrap();
        assert!(matches!(
            vault.read_restore_journal::<Vec<u8>>(op),
            Err(SavesError::BadJournal { .. })
        ));
    }
}
