//! Questions about where things are that only the file system can answer:
//! is this program inside that folder, are these two paths one file.
//!
//! A launch plan from a plugin names a program; the daemon runs it only if
//! the program lies inside the game's folder, or is the store client the
//! daemon found itself (`asobia-launch-host`'s plan gate). Comparing the
//! spelling of paths is not enough (letter case rules, short names, links,
//! junctions), so both sides are opened and the system says where they
//! really are:
//!
//! - Windows: each path is opened by handle (links followed, as a start of
//!   the program would follow them), its final path read with
//!   `GetFinalPathNameByHandleW`, and the two compared name by name; one
//!   file is the same volume serial and file index.
//! - Unix: each path is resolved with `canonicalize` (links followed) and
//!   compared name by name; one file is the same device and inode.
//!
//! Anything that cannot be opened answers "no".

use std::path::Path;

/// Whether `path` lies inside `folder` (below it, at any depth), as the
/// file system resolves both. A folder is not inside itself.
pub fn is_inside(path: &Path, folder: &Path) -> bool {
    match (os::final_path(path), os::final_path(folder)) {
        (Some(path), Some(folder)) => path.starts_with(&folder) && path != folder,
        _ => false,
    }
}

/// Whether `a` and `b` name the very same file.
pub fn same_file(a: &Path, b: &Path) -> bool {
    match (os::identity(a), os::identity(b)) {
        (Some(a), Some(b)) => a == b,
        _ => false,
    }
}

/// The file system's identity of `path` as text (volume and file index on Windows,
/// device and inode on Unix), links followed; `None` when it cannot be opened. Two
/// paths with the same identity are one file or folder. Opaque: only for comparing.
pub fn identity(path: &Path) -> Option<String> {
    os::identity(path).map(|id| format!("{id:?}"))
}

#[cfg(windows)]
mod os {
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::{Path, PathBuf};

    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, FILE_FLAG_BACKUP_SEMANTICS, FILE_NAME_NORMALIZED,
        GetFileInformationByHandle, GetFinalPathNameByHandleW, VOLUME_NAME_DOS,
    };

    fn open(path: &Path) -> Option<std::fs::File> {
        // Attributes only (no read access needed), a folder too.
        OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
            .ok()
    }

    pub(super) fn final_path(path: &Path) -> Option<PathBuf> {
        let file = open(path)?;
        let mut buffer = vec![0u16; 512];
        loop {
            let len = u32::try_from(buffer.len()).ok()?;
            // SAFETY: a valid handle; `buffer` has room for `len` units.
            let n = unsafe {
                GetFinalPathNameByHandleW(
                    file.as_raw_handle(),
                    buffer.as_mut_ptr(),
                    len,
                    VOLUME_NAME_DOS | FILE_NAME_NORMALIZED,
                )
            } as usize;
            if n == 0 {
                return None;
            }
            if n < buffer.len() {
                return Some(PathBuf::from(String::from_utf16(&buffer[..n]).ok()?));
            }
            if buffer.len() >= 1 << 16 {
                return None;
            }
            buffer.resize(n + 1, 0);
        }
    }

    pub(super) fn identity(path: &Path) -> Option<(u32, u32, u32)> {
        let file = open(path)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: a valid handle and a writable structure.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return None;
        }
        Some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    }
}

#[cfg(not(windows))]
mod os {
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    pub(super) fn final_path(path: &Path) -> Option<PathBuf> {
        std::fs::canonicalize(path).ok()
    }

    pub(super) fn identity(path: &Path) -> Option<(u64, u64)> {
        let meta = std::fs::metadata(path).ok()?;
        Some((meta.dev(), meta.ino()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inside_and_same_ask_the_disk() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let game = dir.path().join("Game");
        std::fs::create_dir_all(game.join("bin")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(game.join("bin").join("game.exe"), b"x").unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(dir.path().join("GameTwo")).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(dir.path().join("GameTwo").join("other.exe"), b"y")
            .unwrap_or_else(|e| panic!("{e}"));
        let exe = game.join("bin").join("game.exe");
        assert!(is_inside(&exe, &game));
        assert!(!is_inside(&game, &game), "a folder is not inside itself");
        assert!(!is_inside(
            &dir.path().join("GameTwo").join("other.exe"),
            &game
        ));
        // `..` in the spelling does not fool it: the system resolves it.
        assert!(!is_inside(
            &game.join("..").join("GameTwo").join("other.exe"),
            &game
        ));
        assert!(!is_inside(&dir.path().join("nothing.exe"), &game));
        assert!(same_file(
            &exe,
            &game.join("bin").join(".").join("game.exe")
        ));
        assert!(!same_file(
            &exe,
            &dir.path().join("GameTwo").join("other.exe")
        ));
        assert!(!same_file(&exe, &dir.path().join("nothing.exe")));
    }

    #[cfg(windows)]
    #[test]
    fn letter_case_does_not_matter_on_windows_but_another_folder_does() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let game = dir.path().join("Game");
        std::fs::create_dir_all(&game).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(game.join("game.exe"), b"x").unwrap_or_else(|e| panic!("{e}"));
        let upper = dir.path().join("GAME").join("GAME.EXE");
        assert!(is_inside(&upper, &game));
        assert!(same_file(&upper, &game.join("game.exe")));
    }
}
