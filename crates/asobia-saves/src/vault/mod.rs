//! The vault: where snapshots live on disk.
//!
//! The vault only ever adds files, except through the quarantine
//! (`trash.rs`), and restore journals that are finished or that the user
//! forgets (`journals.rs`). Every file is first written as a draft in
//! `tmp/`, synced, and only then renamed to its final name. So a file under
//! its final name is always complete, and a crash leaves at most drafts,
//! which are cleared the next time the vault is opened.
//!
//! This file opens and creates vaults and owns the draft-then-rename
//! machinery. The rest is split by subject, each file adding its own
//! `impl Vault` block:
//!
//! | File | Subject |
//! |---|---|
//! | `objects.rs` | storing and reading file contents |
//! | `manifests.rs` | writing, listing and reading snapshot manifests |
//! | `passports.rs` | game passports and device names |
//! | `pins.rs` | pins: snapshots retention must never drop |
//! | `trash.rs` | the quarantine where removed files wait 7 days |
//! | `journals.rs` | restore journals (the restore itself is `crate::restore`) |
//!
//! Features built on top of the vault (`writer`, `export`, `verify`,
//! `restore`, `retention`, `gc`) live in their own modules at the
//! crate root and follow the same pattern.
//!
//! One process uses a vault at a time: opening it takes an exclusive lock
//! on `locks/vault.lock`, held until the [`Vault`] is dropped. A second open
//! gets [`SavesError::VaultBusy`] instead of deleting the first one's drafts.
//!
//! What lives where is described in `docs/spec/vault-format.md`.

mod journals;
mod manifests;
mod objects;
mod passports;
// Added for retention and garbage collection.
mod pins;
mod trash;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

pub use manifests::ManifestRef;
pub use objects::StoredObject;
pub use passports::DeviceInfo;
pub use trash::QUARANTINE_DAYS;
pub(crate) use trash::{TRASH, TrashBatch};

use crate::error::SavesError;
use crate::fs::{Fs, NewFile, StdFs};

/// The version of the vault layout and its `VAULT` marker.
pub const VAULT_FORMAT: u32 = 1;

const MARKER: &str = "VAULT";
const OBJECTS: &str = "objects";
pub(crate) const SNAPSHOTS: &str = "snapshots";
const GAMES: &str = "games";
pub(crate) const DEVICES: &str = "devices";
const DRAFTS: &str = "tmp";
const DAMAGED: &str = "damaged";
const LOCKS: &str = "locks";
const LOCK_FILE: &str = "vault.lock";
/// Journals of restores that are not finished (see `journals.rs`).
const RESTORES: &str = "restores";
const LAYOUT: [&str; 8] = [
    OBJECTS, SNAPSHOTS, GAMES, DEVICES, DRAFTS, DAMAGED, LOCKS, RESTORES,
];
const DRAFT_SUFFIX: &str = ".part";

/// Contents of the `VAULT` marker file.
#[derive(Debug, Serialize, Deserialize)]
struct Marker {
    format: u32,
    vault: Uuid,
    hash: String,
    compression: String,
}

/// A snapshot vault in one folder.
pub struct Vault<F: Fs = StdFs> {
    /// The vault folder (the one that holds `VAULT`).
    dir: PathBuf,
    fs: F,
    id: Uuid,
    /// Held for the life of the value; released on drop.
    _lock: F::Lock,
    /// Quarantine batches made through this value since the last garbage
    /// collection. GC does not date them as "first seen" in the same run
    /// that made them (see `trash.rs`).
    fresh_batches: std::collections::BTreeSet<String>,
}

impl<F: Fs> std::fmt::Debug for Vault<F> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vault")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl Vault<StdFs> {
    /// Opens the vault in `dir`, creating it first if the folder is empty
    /// or does not exist.
    pub fn open_or_create(dir: &Path) -> Result<Self, SavesError> {
        Self::open_or_create_with(StdFs, dir)
    }

    /// Opens an existing vault.
    pub fn open(dir: &Path) -> Result<Self, SavesError> {
        Self::open_with(StdFs, dir)
    }
}

impl<F: Fs> Vault<F> {
    /// Like [`Vault::open_or_create`], with a chosen file system.
    ///
    /// Refuses a folder that holds anything else, so a wrong path never
    /// mixes the vault into someone's documents. The leftovers of an
    /// interrupted create are not "anything else": create just finishes.
    pub fn open_or_create_with(fs: F, dir: &Path) -> Result<Self, SavesError> {
        let dir = &absolute(dir)?;
        if fs
            .exists(&dir.join(MARKER))
            .map_err(SavesError::io("check", MARKER))?
        {
            return Self::open_with(fs, dir);
        }
        if !is_empty_or_unfinished_vault(&fs, dir)? {
            return Err(SavesError::NotAVault);
        }
        create_layout(&fs, dir)?;
        // Lock first, then write the marker: two processes creating the
        // same vault at once cannot both write one.
        let lock = take_lock(&fs, dir)?;
        if !fs
            .exists(&dir.join(MARKER))
            .map_err(SavesError::io("check", MARKER))?
        {
            let marker = Marker {
                format: VAULT_FORMAT,
                vault: Uuid::now_v7(),
                hash: "blake3".into(),
                compression: "zstd".into(),
            };
            write_marker(&fs, dir, &marker)?;
        }
        Self::open_locked(fs, dir, lock)
    }

    /// Like [`Vault::open`], with a chosen file system. Takes the vault lock
    /// and clears leftover drafts from a previous crash.
    pub fn open_with(fs: F, dir: &Path) -> Result<Self, SavesError> {
        let dir = &absolute(dir)?;
        let lock = take_lock(&fs, dir)?;
        Self::open_locked(fs, dir, lock)
    }

    /// The common end of both opens, once the lock is held: read and check
    /// the marker, put back missing layout folders (copy tools drop empty
    /// ones), clear drafts.
    fn open_locked(fs: F, dir: &Path, lock: F::Lock) -> Result<Self, SavesError> {
        let marker: Marker = {
            let mut text = Vec::new();
            fs.open(&dir.join(MARKER))
                .and_then(|mut f| f.read_to_end(&mut text))
                .map_err(SavesError::io("read", MARKER))?;
            serde_json::from_slice(&text).map_err(|e| SavesError::BadMarker(e.to_string()))?
        };
        if marker.format != VAULT_FORMAT {
            return Err(SavesError::UnsupportedFormat {
                found: marker.format,
                supported: VAULT_FORMAT,
            });
        }
        if marker.hash != "blake3" || marker.compression != "zstd" {
            return Err(SavesError::BadMarker(format!(
                "unknown hash {:?} or compression {:?}",
                marker.hash, marker.compression
            )));
        }
        create_layout(&fs, dir)?;
        let vault = Self {
            dir: dir.to_path_buf(),
            fs,
            id: marker.vault,
            _lock: lock,
            fresh_batches: Default::default(),
        };
        vault.clear_drafts();
        Ok(vault)
    }

    /// The vault's own id, from the `VAULT` marker.
    pub fn id(&self) -> Uuid {
        self.id
    }

    /// The vault folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub(crate) fn fs(&self) -> &F {
        &self.fs
    }

    // ----- drafts: write in tmp/, sync, rename ------------------------------

    /// Creates `tmp/<new id>.part` for writing.
    fn new_draft(&self) -> Result<(PathBuf, F::File), SavesError> {
        let name = format!("{}{DRAFT_SUFFIX}", Uuid::now_v7());
        let path = self.dir.join(DRAFTS).join(&name);
        let file = self
            .fs
            .create_new(&path)
            .map_err(SavesError::io("create draft", format!("{DRAFTS}/{name}")))?;
        Ok((path, file))
    }

    /// Best effort: a draft that cannot be removed now is removed at the
    /// next open.
    fn drop_draft(&self, draft: &Path) {
        let _ = self.fs.remove_file(draft);
    }

    /// Syncs a finished draft and renames it to `final_path` (relative to
    /// the vault). The draft is gone afterwards, whatever the result.
    fn publish(
        &self,
        draft: &Path,
        mut file: F::File,
        final_path: &Path,
    ) -> Result<(), SavesError> {
        let synced = file.sync();
        drop(file); // Windows cannot rename or delete a file that is still open
        if let Err(e) = synced {
            self.drop_draft(draft);
            return Err(SavesError::io("sync", shown_path(final_path))(e));
        }
        let full = self.dir.join(final_path);
        if let Err(e) = self.fs.rename(draft, &full) {
            self.drop_draft(draft);
            return Err(SavesError::io("rename", shown_path(final_path))(e));
        }
        // The file is in place now. A failed folder sync makes it less
        // durable against a power cut, but reporting failure here would be
        // a lie: the file exists and callers would think it does not.
        if let Some(parent) = full.parent() {
            let _ = self.fs.sync_dir(parent);
        }
        Ok(())
    }

    /// Creates a folder (relative to the vault) if it is missing, and syncs
    /// its parent so the new folder survives a power cut.
    fn ensure_dir(&self, path: &Path) -> Result<(), SavesError> {
        let full = self.dir.join(path);
        if self
            .fs
            .exists(&full)
            .map_err(SavesError::io("check", shown_path(path)))?
        {
            return Ok(());
        }
        self.fs
            .create_dir_all(&full)
            .map_err(SavesError::io("create folder", shown_path(path)))?;
        if let Some(parent) = full.parent() {
            self.fs
                .sync_dir(parent)
                .map_err(SavesError::io("sync folder", shown_path(path)))?;
        }
        Ok(())
    }

    /// Writes `value` as pretty JSON to `path` (relative to the vault)
    /// through a draft. The parent folder must exist.
    fn write_json<T: Serialize>(
        &self,
        path: &Path,
        value: &T,
        replace: Replace,
    ) -> Result<(), SavesError> {
        let text = to_json(path, value)?;
        let full = self.dir.join(path);
        if replace == Replace::No
            && self
                .fs
                .exists(&full)
                .map_err(SavesError::io("check", shown_path(path)))?
        {
            return Err(SavesError::AlreadyExists(shown_path(path)));
        }
        let (draft, mut file) = self.new_draft()?;
        if let Err(e) = file.write_all(&text) {
            drop(file);
            self.drop_draft(&draft);
            return Err(SavesError::io("write", shown_path(path))(e));
        }
        self.publish(&draft, file, path)
    }

    /// Removes leftover drafts. Only files named like a draft are touched;
    /// anything else in `tmp/` is left alone.
    fn clear_drafts(&self) {
        // Best effort: a draft that an antivirus or indexer holds open stays
        // until the next open. A stuck draft must not stop every snapshot.
        let Ok(drafts) = self.fs.list_dir(&self.dir.join(DRAFTS)) else {
            return;
        };
        for item in drafts
            .into_iter()
            .filter(|i| !i.is_dir && is_draft_name(&i.name))
        {
            let _ = self.fs.remove_file(&self.dir.join(DRAFTS).join(&item.name));
        }
    }
}

/// Whether a write may replace an existing file. Manifests and the marker
/// never do; passports and device names may.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Replace {
    Yes,
    No,
}

/// The vault folder as an absolute path, so a later change of the current
/// folder cannot send writes somewhere else. No disk access.
fn absolute(dir: &Path) -> Result<PathBuf, SavesError> {
    std::path::absolute(dir).map_err(SavesError::io("resolve", "."))
}

fn create_layout<F: Fs>(fs: &F, dir: &Path) -> Result<(), SavesError> {
    for folder in LAYOUT {
        fs.create_dir_all(&dir.join(folder))
            .map_err(SavesError::io("create folder", folder))?;
    }
    Ok(())
}

/// Takes the exclusive vault lock, or reports that someone else has it.
fn take_lock<F: Fs>(fs: &F, dir: &Path) -> Result<F::Lock, SavesError> {
    let lock_path = Path::new(LOCKS).join(LOCK_FILE);
    fs.create_dir_all(&dir.join(LOCKS))
        .map_err(SavesError::io("create folder", LOCKS))?;
    match fs.lock_exclusive(&dir.join(&lock_path)) {
        Ok(lock) => Ok(lock),
        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => Err(SavesError::VaultBusy),
        Err(e) => Err(SavesError::io("lock", shown_path(&lock_path))(e)),
    }
}

/// Writes the `VAULT` marker through a draft, before the vault is open
/// (the lock and the draft helpers need an open vault).
fn write_marker<F: Fs>(fs: &F, dir: &Path, marker: &Marker) -> Result<(), SavesError> {
    let text = to_json(Path::new(MARKER), marker)?;
    let draft = dir
        .join(DRAFTS)
        .join(format!("{}{DRAFT_SUFFIX}", Uuid::now_v7()));
    let mut file = fs
        .create_new(&draft)
        .map_err(SavesError::io("create draft", MARKER))?;
    let written = file.write_all(&text).and_then(|()| file.sync());
    drop(file);
    let target = dir.join(MARKER);
    let result = written
        .and_then(|()| {
            if fs.exists(&target)? {
                Err(std::io::Error::from(std::io::ErrorKind::AlreadyExists))
            } else {
                fs.rename(&draft, &target)
            }
        })
        .and_then(|()| fs.sync_dir(dir));
    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = fs.remove_file(&draft);
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                Err(SavesError::AlreadyExists(MARKER.into()))
            } else {
                Err(SavesError::io("write", MARKER)(e))
            }
        }
    }
}

/// Pretty JSON with a final newline.
fn to_json<T: Serialize>(path: &Path, value: &T) -> Result<Vec<u8>, SavesError> {
    let mut text = serde_json::to_vec_pretty(value).map_err(|e| SavesError::Serialize {
        path: shown_path(path),
        reason: e.to_string(),
    })?;
    text.push(b'\n');
    Ok(text)
}

/// Drafts are named `<uuid>.part`. Nothing else in `tmp/` is ever deleted.
fn is_draft_name(name: &str) -> bool {
    name.strip_suffix(DRAFT_SUFFIX)
        .is_some_and(|stem| Uuid::try_parse(stem).is_ok())
}

/// Whether `dir` may become a vault: it is empty, or it holds only what an
/// interrupted [`Vault::open_or_create_with`] leaves behind: empty layout
/// folders, drafts in `tmp/` and the lock file. Anything else means the
/// folder belongs to someone else.
fn is_empty_or_unfinished_vault<F: Fs>(fs: &F, dir: &Path) -> Result<bool, SavesError> {
    for item in fs.list_dir(dir).map_err(SavesError::io("list", "."))? {
        if !item.is_dir || !LAYOUT.contains(&item.name.as_str()) {
            return Ok(false);
        }
        let inside = fs
            .list_dir(&dir.join(&item.name))
            .map_err(SavesError::io("list", item.name.clone()))?;
        let is_leftover = |i: &crate::fs::DirItem| {
            let draft = item.name == DRAFTS && is_draft_name(&i.name);
            let lock = item.name == LOCKS && i.name == LOCK_FILE;
            !i.is_dir && (draft || lock)
        };
        if !inside.iter().all(is_leftover) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// A path relative to the vault, as text with `/`, for error messages.
pub(crate) fn shown_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_the_layout_and_opens_again() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        for name in [
            "objects",
            "snapshots",
            "games",
            "devices",
            "tmp",
            "damaged",
            "locks",
            "VAULT",
        ] {
            assert!(dir.path().join(name).exists(), "{name} is missing");
        }
        let id = vault.id();
        drop(vault);
        assert_eq!(Vault::open(dir.path()).unwrap().id(), id);
        assert_eq!(Vault::open_or_create(dir.path()).unwrap().id(), id);
    }

    #[test]
    fn refuses_a_folder_with_other_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("homework.docx"), b"x").unwrap();
        assert!(matches!(
            Vault::open_or_create(dir.path()),
            Err(SavesError::NotAVault)
        ));
        assert!(Vault::open(dir.path()).is_err());
    }

    #[test]
    fn refuses_a_layout_folder_with_foreign_files() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("objects")).unwrap();
        std::fs::write(dir.path().join("objects").join("photo.jpg"), b"x").unwrap();
        assert!(matches!(
            Vault::open_or_create(dir.path()),
            Err(SavesError::NotAVault)
        ));
    }

    #[test]
    fn finishes_an_interrupted_create() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tmp")).unwrap();
        std::fs::create_dir_all(dir.path().join("objects")).unwrap();
        let draft = format!("{}.part", Uuid::now_v7());
        std::fs::write(dir.path().join("tmp").join(&draft), b"half a marker").unwrap();
        Vault::open_or_create(dir.path()).unwrap();
        assert!(dir.path().join("VAULT").exists());
        assert!(!dir.path().join("tmp").join(&draft).exists());
    }

    /// Found by review: a folder whose only content is `tmp/` with the
    /// user's own files must not be taken for a half-made vault (opening
    /// it would delete those files as "drafts").
    #[test]
    fn a_users_tmp_folder_is_not_a_half_made_vault() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("tmp")).unwrap();
        std::fs::write(dir.path().join("tmp").join("thesis.docx"), b"mine").unwrap();
        assert!(matches!(
            Vault::open_or_create(dir.path()),
            Err(SavesError::NotAVault)
        ));
        assert_eq!(
            std::fs::read(dir.path().join("tmp").join("thesis.docx")).unwrap(),
            b"mine"
        );
    }

    #[test]
    fn only_draft_names_are_cleared_from_tmp() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        let foreign = dir.path().join("tmp").join("notes.txt");
        std::fs::write(&foreign, b"keep me").unwrap();
        drop(Vault::open(dir.path()).unwrap());
        assert!(foreign.exists());
    }

    #[test]
    fn a_second_open_is_refused_while_the_first_is_alive() {
        let dir = tempfile::tempdir().unwrap();
        let first = Vault::open_or_create(dir.path()).unwrap();
        assert!(matches!(
            Vault::open(dir.path()),
            Err(SavesError::VaultBusy)
        ));
        drop(first);
        Vault::open(dir.path()).unwrap();
    }

    #[test]
    fn refuses_a_newer_format() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        let marker = dir.path().join("VAULT");
        let text = std::fs::read_to_string(&marker)
            .unwrap()
            .replace("\"format\": 1", "\"format\": 2");
        std::fs::write(&marker, text).unwrap();
        assert!(matches!(
            Vault::open(dir.path()),
            Err(SavesError::UnsupportedFormat {
                found: 2,
                supported: 1
            })
        ));
    }

    /// Found by review: a copy tool that drops empty folders must not leave
    /// a vault that opens but cannot store anything.
    #[test]
    fn missing_layout_folders_come_back_on_open() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        std::fs::remove_dir(dir.path().join("tmp")).unwrap();
        let vault = Vault::open(dir.path()).unwrap();
        vault.put_object(&mut &b"x"[..]).unwrap();
    }

    #[test]
    fn leftover_drafts_are_cleared_on_open() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        let draft = dir
            .path()
            .join("tmp")
            .join(format!("{}.part", Uuid::now_v7()));
        std::fs::write(&draft, b"half written").unwrap();
        Vault::open(dir.path()).unwrap();
        assert!(!draft.exists());
    }

    #[test]
    fn the_vault_has_a_real_id_and_shows_it() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        assert!(!vault.id().is_nil());
        assert!(format!("{vault:?}").contains(&vault.id().to_string()));
    }

    #[test]
    fn refuses_an_unknown_compression() {
        let dir = tempfile::tempdir().unwrap();
        drop(Vault::open_or_create(dir.path()).unwrap());
        let marker = dir.path().join("VAULT");
        let text = std::fs::read_to_string(&marker)
            .unwrap()
            .replace("\"zstd\"", "\"lz4\"");
        std::fs::write(&marker, text).unwrap();
        assert!(matches!(
            Vault::open(dir.path()),
            Err(SavesError::BadMarker(_))
        ));
    }

    /// What may and may not sit in a folder before it becomes a vault.
    #[test]
    fn leftovers_of_an_interrupted_create_are_told_from_foreign_files() {
        let accepted = |setup: &dyn Fn(&Path)| {
            let dir = tempfile::tempdir().unwrap();
            setup(dir.path());
            Vault::open_or_create(dir.path()).is_ok()
        };
        // A leftover lock file is fine.
        assert!(accepted(&|d| {
            std::fs::create_dir_all(d.join("locks")).unwrap();
            std::fs::write(d.join("locks").join("vault.lock"), b"").unwrap();
        }));
        // A file named like a layout folder is not.
        assert!(!accepted(
            &|d| std::fs::write(d.join("objects"), b"x").unwrap()
        ));
        // Any other file in locks/ is not.
        assert!(!accepted(&|d| {
            std::fs::create_dir_all(d.join("locks")).unwrap();
            std::fs::write(d.join("locks").join("other.txt"), b"x").unwrap();
        }));
        // A lock-file name outside locks/ is not.
        assert!(!accepted(&|d| {
            std::fs::create_dir_all(d.join("tmp")).unwrap();
            std::fs::write(d.join("tmp").join("vault.lock"), b"x").unwrap();
        }));
        // A draft-like name outside tmp/ is not.
        assert!(!accepted(&|d| {
            std::fs::create_dir_all(d.join("objects")).unwrap();
            std::fs::write(
                d.join("objects").join(format!("{}.part", Uuid::now_v7())),
                b"x",
            )
            .unwrap();
        }));
        // An empty folder that is not part of the layout is not.
        assert!(!accepted(
            &|d| std::fs::create_dir_all(d.join("photos")).unwrap()
        ));
        // A folder inside tmp/ is not.
        assert!(!accepted(&|d| std::fs::create_dir_all(
            d.join("tmp").join("sub")
        )
        .unwrap()));
    }
}
