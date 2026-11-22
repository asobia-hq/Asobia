//! Links in the file system, for code that must never follow one (the
//! daemon's own cache folders, say): whether an entry is a link of any
//! kind, and making a folder link (tests).
//!
//! On Windows every reparse point counts: symbolic links, junctions (which
//! any user may make), mount points and the rest. Rust's `is_symlink`
//! leaves some of them out, so the file attribute is read instead.

use std::fs::Metadata;
use std::io;
use std::path::Path;

/// The entry (read with `symlink_metadata`, so without following it) is a
/// link or another reparse point.
pub fn is_link(meta: &Metadata) -> bool {
    imp::is_link(meta)
}

/// A real folder: no link of any kind.
pub fn is_plain_dir(meta: &Metadata) -> bool {
    meta.is_dir() && !is_link(meta)
}

/// A real file: no link of any kind.
pub fn is_plain_file(meta: &Metadata) -> bool {
    meta.is_file() && !is_link(meta)
}

/// Makes `link` a link to the folder `target`: a junction on Windows (no
/// rights needed), a symbolic link elsewhere. For tests of code that must
/// not follow links.
pub fn make_dir_link(target: &Path, link: &Path) -> io::Result<()> {
    imp::make_dir_link(target, link)
}

#[cfg(windows)]
mod imp {
    use std::fs::Metadata;
    use std::io;
    use std::os::windows::fs::MetadataExt;
    use std::path::Path;

    use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;

    pub fn is_link(meta: &Metadata) -> bool {
        meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    pub fn make_dir_link(target: &Path, link: &Path) -> io::Result<()> {
        // `cmd` reads its own syntax: a path with `&`, `|` and the like would run more
        // than mklink (red team). Such paths are refused.
        let unsafe_for_cmd = |p: &Path| {
            p.to_str()
                .is_none_or(|s| s.contains(['&', '|', '<', '>', '^', '"', '%', '!', '(', ')']))
        };
        if unsafe_for_cmd(target) || unsafe_for_cmd(link) {
            return Err(io::Error::from(io::ErrorKind::InvalidInput));
        }
        let made = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()?;
        if made.status.success() {
            Ok(())
        } else {
            Err(io::Error::other("mklink /J failed"))
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use std::fs::Metadata;
    use std::io;
    use std::path::Path;

    pub fn is_link(meta: &Metadata) -> bool {
        meta.file_type().is_symlink()
    }

    #[cfg(unix)]
    pub fn make_dir_link(target: &Path, link: &Path) -> io::Result<()> {
        std::os::unix::fs::symlink(target, link)
    }

    #[cfg(not(unix))]
    pub fn make_dir_link(_target: &Path, _link: &Path) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red team: a path with `cmd` syntax in it must not run a command.
    #[test]
    fn a_link_path_with_shell_syntax_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join("inj.txt");
        let target = dir.path().join(format!("t&echo x>{}", marker.display()));
        assert!(make_dir_link(&target, &dir.path().join("link")).is_err() || cfg!(unix));
        assert!(!marker.exists());
    }

    #[test]
    fn a_folder_link_is_a_link_and_its_target_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("real");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("f"), b"x").unwrap();
        let link = dir.path().join("link");
        make_dir_link(&target, &link).unwrap();
        let link_meta = std::fs::symlink_metadata(&link).unwrap();
        assert!(is_link(&link_meta) && !is_plain_dir(&link_meta));
        let real = std::fs::symlink_metadata(&target).unwrap();
        assert!(!is_link(&real) && is_plain_dir(&real));
        let file = std::fs::symlink_metadata(target.join("f")).unwrap();
        assert!(is_plain_file(&file));
    }
}
