//! Making one file unreadable for a while, so a test can show what a
//! snapshot does with a file the scan found but reading failed (the game
//! holds it open). This needs the OS: a lock without sharing on Windows,
//! no read permission on Linux. The only test file of the command line
//! allowed OS `cfg` (see `xtask/src/deps.rs`).

use std::fs::File;
use std::path::{Path, PathBuf};

/// While this lives, the file cannot be read.
pub struct Unreadable {
    path: PathBuf,
    _held: Option<File>,
}

/// `None` where this user can read the file anyway (root on Linux): the
/// test then has nothing to show.
pub fn make_unreadable(path: &Path) -> Option<Unreadable> {
    os::lock(path).map(|held| Unreadable {
        path: path.to_path_buf(),
        _held: held,
    })
}

impl Drop for Unreadable {
    fn drop(&mut self) {
        os::unlock(&self.path);
    }
}

#[cfg(windows)]
mod os {
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::Path;

    /// Opens the file without sharing it: no one else can open it.
    pub fn lock(path: &Path) -> Option<Option<File>> {
        OpenOptions::new()
            .read(true)
            .share_mode(0)
            .open(path)
            .ok()
            .map(Some)
    }

    pub fn unlock(_path: &Path) {}
}

#[cfg(unix)]
mod os {
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    pub fn lock(path: &Path) -> Option<Option<File>> {
        fs::set_permissions(path, fs::Permissions::from_mode(0o000)).ok()?;
        if File::open(path).is_ok() {
            unlock(path);
            return None;
        }
        Some(None)
    }

    pub fn unlock(path: &Path) {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o644));
    }
}
