//! The only door from the save engine to the disk.
//!
//! Everything the vault does to files goes through the [`Fs`] trait. The
//! real implementation is [`StdFs`]. Tests use a file system that stops
//! working after N operations, which is how the crash tests prove that a
//! killed process never leaves the vault broken.
//!
//! The trait is deliberately small: create, write, sync, rename, read,
//! list, lock, and delete a file, plus two read-only calls for scanning
//! save folders ([`Fs::list_save_dir`], [`Fs::metadata`]), plus a move
//! that never replaces ([`Fs::move_no_replace`], for restore). There is no
//! "write a whole file in place" and no "delete a folder with its content":
//! the engine never needs them, and not having them makes some mistakes
//! impossible. Only an empty folder can be deleted ([`Fs::remove_empty_dir`],
//! for tidying the quarantine and restore's own folders).
//!
//! Every disk access of this crate goes through here. `cargo xtask
//! check-deps` fails if `std::fs` shows up anywhere else in the crate
//! outside tests.

use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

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
    /// A real folder. A link or junction to a folder is not one: listings
    /// never follow links, so code that walks the vault by `is_dir` never
    /// leaves it (the quarantine relies on this).
    pub is_dir: bool,
}

/// What an entry in a save folder is. Links are never followed, so a
/// link to a folder is [`EntryKind::NotAFile`], not [`EntryKind::Dir`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    File,
    Dir,
    /// A symbolic link, a junction or a special file (device, socket).
    NotAFile,
}

/// Size and time of an entry, read without following links.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EntryMeta {
    pub kind: EntryKind,
    pub len: u64,
    /// Modification time in nanoseconds since 1970, if the OS has one.
    pub mtime_ns: Option<i64>,
}

/// One entry of a save folder, as [`Fs::list_save_dir`] lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveDirItem {
    /// The name as the OS gives it. It may not be valid Unicode; the scan
    /// records such names as unsupported instead of dropping them.
    pub name: OsString,
    pub meta: EntryMeta,
}

/// How [`Fs::move_no_replace`] moved a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moved {
    /// A hard link under the new name, then the old name removed. A file
    /// that appeared at the destination in the meantime is never replaced.
    Linked,
    /// Checked that the destination is free, then renamed: the file system
    /// has no hard links (FAT, exFAT) or the file is read-only. A file that
    /// appears between the check and the rename would be replaced.
    Renamed,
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

    /// Deletes one file. Only for files this crate created itself: drafts,
    /// export drafts, pins on unpin, restore journals (finished, or
    /// abandoned and forgotten), a restore's drafts and the old files it
    /// moved aside once their content is proven to be in the vault, and
    /// quarantine entries whose 7 days are over. Never for game files in
    /// place.
    fn remove_file(&self, path: &Path) -> io::Result<()>;

    /// Makes a rename inside `path` durable (`fsync` on the folder).
    fn sync_dir(&self, path: &Path) -> io::Result<()>;

    /// Takes an exclusive lock on the file at `path`, creating it if
    /// needed. Fails with [`io::ErrorKind::WouldBlock`] if someone else
    /// holds it. Never waits.
    fn lock_exclusive(&self, path: &Path) -> io::Result<Self::Lock>;

    /// Lists every entry of a save folder, sorted by name, without
    /// following links. Unlike [`Fs::list_dir`], a missing folder is an
    /// error ([`io::ErrorKind::NotFound`]), and names that are not valid
    /// Unicode are kept.
    fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>>;

    /// Size, time and kind of one entry, without following links.
    fn metadata(&self, path: &Path) -> io::Result<EntryMeta>;

    /// The path with every link and short name resolved, to tell whether
    /// two paths are one place. Only for that check; the scan itself never
    /// follows links.
    fn canonical(&self, path: &Path) -> io::Result<PathBuf>;

    /// Whether a failed open or read means "another program holds the
    /// file", which is worth a retry. The default knows only the portable
    /// error kinds; see the note in the [`StdFs`] implementation.
    fn is_busy(&self, err: &io::Error) -> bool {
        matches!(
            err.kind(),
            io::ErrorKind::ResourceBusy | io::ErrorKind::WouldBlock
        )
    }

    // ----- added for garbage collection and restore ---------------------------

    /// Deletes a folder that is empty, and fails if it is not. It cannot
    /// delete content: a folder that still holds anything (say, a file
    /// someone else put there) stays. Garbage collection uses it to tidy
    /// the folders of an emptied quarantine batch. Restore uses it only for
    /// folders it made itself: its work folders, and folders it created for
    /// a restored file and takes back in a rollback. (Both features added
    /// this call on their own; it is one call now.)
    fn remove_empty_dir(&self, path: &Path) -> io::Result<()>;

    // ----- added for restore (restore/) ----------------------------------------

    /// Moves a file to `to`, never replacing anything there: fails with
    /// [`io::ErrorKind::AlreadyExists`] if any entry is at `to`, a dangling
    /// link too. [`Fs::rename`] replaces on Windows, and "check, then
    /// rename" loses a file written in between; this does not, except
    /// where it has to fall back (see [`Moved::Renamed`]). A crash in the
    /// middle can leave both names on the same file.
    fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<Moved>;
}

/// Turns `std` metadata into [`EntryMeta`]. The metadata must come from a
/// call that does not follow links (`symlink_metadata`, or a folder
/// listing).
fn entry_meta(meta: &fs::Metadata) -> EntryMeta {
    let file_type = meta.file_type();
    let kind = if file_type.is_symlink() {
        // On Windows this includes junctions: `std` reports every
        // "name surrogate" reparse point as a link.
        EntryKind::NotAFile
    } else if file_type.is_file() {
        EntryKind::File
    } else if file_type.is_dir() {
        EntryKind::Dir
    } else {
        EntryKind::NotAFile
    };
    EntryMeta {
        kind,
        len: meta.len(),
        mtime_ns: meta.modified().ok().and_then(nanos_since_1970),
    }
}

/// Nanoseconds since 1970, negative before it. `None` past the year 2262,
/// where an `i64` of nanoseconds ends.
fn nanos_since_1970(time: SystemTime) -> Option<i64> {
    match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()).ok(),
        Err(before) => i64::try_from(before.duration().as_nanos()).ok().map(|n| -n),
    }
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

    fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
        let mut items = Vec::new();
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            // `DirEntry::metadata` does not follow links, on any OS. On
            // Linux it looks the entry up again, so a file deleted while
            // the folder is listed (a game's temp file) fails here; it is
            // gone, so it is left out instead of failing the whole folder.
            let meta = match entry.metadata() {
                Ok(meta) => entry_meta(&meta),
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e),
            };
            items.push(SaveDirItem {
                name: entry.file_name(),
                meta,
            });
        }
        items.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(items)
    }

    fn metadata(&self, path: &Path) -> io::Result<EntryMeta> {
        Ok(entry_meta(&fs::symlink_metadata(path)?))
    }

    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        fs::canonicalize(path)
    }

    fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(path)
    }

    /// `hard_link` fails if `to` exists, on every OS, so the new name can
    /// never land on another file. A read-only file is renamed instead:
    /// Windows cannot remove the old name of a read-only file, which would
    /// leave the move half done.
    fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<Moved> {
        if !fs::symlink_metadata(from)?.permissions().readonly() {
            match fs::hard_link(from, to) {
                Ok(()) => return fs::remove_file(from).map(|()| Moved::Linked),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err(e),
                // No hard links on this file system (FAT, exFAT), or not
                // allowed here: fall back below.
                Err(_) => {}
            }
        }
        match fs::symlink_metadata(to) {
            Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                fs::rename(from, to).map(|()| Moved::Renamed)
            }
            Err(e) => Err(e),
        }
    }

    // `is_busy` keeps the default. On Windows a file opened without
    // sharing fails with ERROR_SHARING_VIOLATION, which `std` reports as
    // an uncategorized error; telling it apart needs the Windows error
    // code, which only `asobia-platform` may look at. Until a file system
    // from there is plugged in, such files are recorded as `read_error`.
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
    fn scan_dir_keeps_kinds_and_sizes_and_reports_a_missing_folder() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("b.sav"), b"12345").unwrap();
        std::fs::create_dir(dir.path().join("a")).unwrap();
        let items = StdFs.list_save_dir(dir.path()).unwrap();
        let names: Vec<_> = items.iter().map(|i| i.name.clone()).collect();
        assert_eq!(names, ["a", "b.sav"]);
        assert_eq!(items[0].meta.kind, EntryKind::Dir);
        assert_eq!(items[1].meta.kind, EntryKind::File);
        assert_eq!(items[1].meta.len, 5);
        assert!(items[1].meta.mtime_ns.is_some_and(|t| t > 0));
        assert_eq!(
            StdFs.metadata(&dir.path().join("b.sav")).unwrap(),
            items[1].meta
        );

        let err = StdFs
            .list_save_dir(&dir.path().join("missing"))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn times_before_1970_are_negative() {
        let before = UNIX_EPOCH - std::time::Duration::from_secs(1);
        assert_eq!(nanos_since_1970(before), Some(-1_000_000_000));
        assert_eq!(nanos_since_1970(UNIX_EPOCH), Some(0));
    }

    #[test]
    fn busy_means_only_the_portable_busy_kinds() {
        assert!(StdFs.is_busy(&io::ErrorKind::ResourceBusy.into()));
        assert!(StdFs.is_busy(&io::ErrorKind::WouldBlock.into()));
        assert!(!StdFs.is_busy(&io::ErrorKind::PermissionDenied.into()));
    }

    /// Found by the red team review of garbage collection: the quarantine
    /// must never walk into a link, so a listing must not call one a folder.
    #[test]
    fn a_link_to_a_folder_is_not_listed_as_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("target");
        std::fs::create_dir(&target).unwrap();
        crate::test_support::link_folder(&target, &dir.path().join("link"));
        let items = StdFs.list_dir(dir.path()).unwrap();
        let link = items.iter().find(|i| i.name == "link").unwrap();
        assert!(!link.is_dir);
        assert_eq!(
            StdFs.metadata(&dir.path().join("link")).unwrap().kind,
            EntryKind::NotAFile
        );
    }

    #[test]
    fn only_an_empty_folder_is_removed() {
        let dir = tempfile::tempdir().unwrap();
        let full = dir.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("keep.txt"), b"x").unwrap();
        assert!(StdFs.remove_empty_dir(&full).is_err());
        assert!(full.join("keep.txt").exists());
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        StdFs.remove_empty_dir(&empty).unwrap();
        assert!(!empty.exists());
    }

    #[test]
    fn remove_empty_dir_keeps_a_folder_with_a_save_file() {
        let dir = tempfile::tempdir().unwrap();
        let full = dir.path().join("full");
        std::fs::create_dir(&full).unwrap();
        std::fs::write(full.join("keep.sav"), b"x").unwrap();
        assert!(
            StdFs.remove_empty_dir(&full).is_err(),
            "a folder with a file stays"
        );
        assert!(full.join("keep.sav").exists());
        let empty = dir.path().join("empty");
        std::fs::create_dir(&empty).unwrap();
        StdFs.remove_empty_dir(&empty).unwrap();
        assert!(!empty.exists());
    }

    #[test]
    fn finding_3_move_no_replace_moves_but_never_replaces() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::write(&from, b"mine").unwrap();
        assert_eq!(StdFs.move_no_replace(&from, &to).unwrap(), Moved::Linked);
        assert!(!from.exists());
        assert_eq!(std::fs::read(&to).unwrap(), b"mine");

        std::fs::write(&from, b"new").unwrap();
        let err = StdFs.move_no_replace(&from, &to).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(std::fs::read(&to).unwrap(), b"mine", "never replaced");
        assert_eq!(std::fs::read(&from).unwrap(), b"new", "nothing lost");
    }

    /// Found by review: `exists` follows links, so a dangling link looked
    /// like a free place.
    #[test]
    fn finding_8_a_dangling_link_is_not_a_free_place() {
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("gone");
        std::fs::create_dir(&gone).unwrap();
        let link = dir.path().join("link");
        crate::test_support::link_folder(&gone, &link);
        std::fs::remove_dir(&gone).unwrap();
        let from = dir.path().join("from");
        std::fs::write(&from, b"mine").unwrap();
        let err = StdFs.move_no_replace(&from, &link).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(from.exists());
    }

    /// A hard link the system refuses for another reason than "exists"
    /// falls back to check-then-rename. A folder is the portable way to
    /// get such a refusal: no OS hard-links folders. (Found by mutation
    /// testing: returning every hard link error went unseen.)
    #[test]
    fn a_refused_hard_link_falls_back_to_a_checked_rename() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::create_dir(&from).unwrap();
        std::fs::write(from.join("inside"), b"mine").unwrap();
        assert_eq!(StdFs.move_no_replace(&from, &to).unwrap(), Moved::Renamed);
        assert!(!from.exists());
        assert_eq!(std::fs::read(to.join("inside")).unwrap(), b"mine");

        // The check still holds on that path.
        std::fs::create_dir(&from).unwrap();
        let err = StdFs.move_no_replace(&from, &to).unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::AlreadyExists);
        assert!(from.exists() && to.join("inside").exists());
    }

    #[test]
    fn a_read_only_file_is_renamed() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("from"), dir.path().join("to"));
        std::fs::write(&from, b"mine").unwrap();
        let mut permissions = std::fs::metadata(&from).unwrap().permissions();
        permissions.set_readonly(true);
        std::fs::set_permissions(&from, permissions).unwrap();
        assert_eq!(StdFs.move_no_replace(&from, &to).unwrap(), Moved::Renamed);
        assert!(!from.exists());
        let mut permissions = std::fs::metadata(&to).unwrap().permissions();
        assert!(permissions.readonly());
        #[expect(
            clippy::permissions_set_readonly_false,
            reason = "the test only makes its own file deletable again"
        )]
        permissions.set_readonly(false);
        std::fs::set_permissions(&to, permissions).unwrap();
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
