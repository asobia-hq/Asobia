//! The only door from the save engine to the disk.
//!
//! Everything the vault does to files goes through the [`Fs`] trait. The
//! real implementation is [`StdFs`]. Tests use a file system that stops
//! working after N operations, which is how the crash tests prove that a
//! killed process never leaves the vault broken.
//!
//! The trait is deliberately small: create, write, sync, rename, read,
//! list, lock, and delete a file. There is no "write a whole file in place"
//! and no "delete a folder": the vault never needs them, and not having
//! them makes some mistakes impossible.
//!
//! Every disk access of this crate goes through here, including the ones
//! still to come (walking save folders, restore). `cargo xtask check-deps`
//! fails if `std::fs` shows up anywhere else in the crate outside tests.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;

/// A file being written. The content counts as safe only after [`sync`].
///
/// [`sync`]: NewFile::sync
pub trait NewFile: Write {
    /// Flushes the content to the disk (`fsync`).
    fn sync(&mut self) -> io::Result<()>;
}

/// One entry of a folder listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirItem {
    /// File name. Names that are not valid Unicode are skipped by
    /// [`Fs::list_dir`]. That is fine for the vault, which never creates
    /// such names, but a save-folder walker must not use `list_dir` as it
    /// is: it would silently miss those files instead of recording them
    /// as skipped.
    pub name: String,
    pub is_dir: bool,
}

/// File system operations the save engine is allowed to use.
pub trait Fs {
    type File: NewFile;
    type Reader: Read;
    /// Holds a lock until dropped.
    type Lock;

    /// Creates a folder and its parents. Fine if it already exists.
    fn create_dir_all(&self, path: &Path) -> io::Result<()>;

    /// Creates a new file. Fails if the file already exists.
    fn create_new(&self, path: &Path) -> io::Result<Self::File>;

    /// Opens a file for reading.
    fn open(&self, path: &Path) -> io::Result<Self::Reader>;

    /// Renames a file. Replaces `to` if it exists, so callers that must not
    /// replace check with [`Fs::exists`] first.
    fn rename(&self, from: &Path, to: &Path) -> io::Result<()>;

    /// Whether a file or folder exists.
    fn exists(&self, path: &Path) -> io::Result<bool>;

    /// Lists a folder. A missing folder lists as empty.
    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>>;

    /// Deletes one file. Only for files this crate created itself and
    /// never published: drafts and export drafts. Never for game files.
    fn remove_file(&self, path: &Path) -> io::Result<()>;

    /// Makes a rename inside `path` durable (`fsync` on the folder).
    fn sync_dir(&self, path: &Path) -> io::Result<()>;

    /// Takes an exclusive lock on the file at `path`, creating it if
    /// needed. Fails with [`io::ErrorKind::WouldBlock`] if someone else
    /// holds it. Never waits.
    fn lock_exclusive(&self, path: &Path) -> io::Result<Self::Lock>;
}

/// The real file system, through `std::fs`.
#[derive(Debug, Clone, Copy, Default)]
pub struct StdFs;

impl NewFile for File {
    fn sync(&mut self) -> io::Result<()> {
        self.sync_all()
    }
}

impl Fs for StdFs {
    type File = File;
    type Reader = File;
    type Lock = File;

    fn create_dir_all(&self, path: &Path) -> io::Result<()> {
        fs::create_dir_all(path)
    }

    fn create_new(&self, path: &Path) -> io::Result<File> {
        File::create_new(path)
    }

    fn open(&self, path: &Path) -> io::Result<File> {
        File::open(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
        fs::rename(from, to)
    }

    fn exists(&self, path: &Path) -> io::Result<bool> {
        path.try_exists()
    }

    fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>> {
        let entries = match fs::read_dir(path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut items = Vec::new();
        for entry in entries {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            items.push(DirItem {
                name,
                is_dir: entry.file_type()?.is_dir(),
            });
        }
        items.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(items)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(path)
    }

    /// On Linux and macOS this syncs the folder, which makes renames in it
    /// survive a power cut.
    ///
    /// On Windows, `std` cannot open a folder (that needs a flag only the
    /// Windows API has) and the open fails with "access denied"; then this
    /// does nothing. So on Windows a rename is durable only as far as NTFS
    /// makes it so. A real folder flush belongs in `asobia-platform`, which
    /// may use the Windows API; see `docs/spec/saves-invariants.md`.
    fn sync_dir(&self, path: &Path) -> io::Result<()> {
        match File::open(path) {
            Ok(dir) => dir.sync_all(),
            Err(e) if e.kind() == io::ErrorKind::PermissionDenied => Ok(()),
            Err(e) => Err(e),
        }
    }

    fn lock_exclusive(&self, path: &Path) -> io::Result<File> {
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)?;
        match file.try_lock() {
            Ok(()) => Ok(file),
            Err(fs::TryLockError::WouldBlock) => Err(io::ErrorKind::WouldBlock.into()),
            Err(fs::TryLockError::Error(e)) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_dir_treats_only_a_missing_folder_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(StdFs.list_dir(&dir.path().join("missing")).unwrap(), vec![]);
        let file = dir.path().join("file.txt");
        std::fs::write(&file, b"x").unwrap();
        assert!(
            StdFs.list_dir(&file).is_err(),
            "a file is not an empty folder"
        );
    }

    #[test]
    fn a_second_lock_on_the_same_file_would_block() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lock");
        let held = StdFs.lock_exclusive(&path).unwrap();
        let err = StdFs.lock_exclusive(&path).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::WouldBlock);
        drop(held);
        StdFs.lock_exclusive(&path).unwrap();
    }
}
