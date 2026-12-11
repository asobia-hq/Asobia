//! The queue's file, `installs.json` in the data folder: the active jobs and who installed
//! which game (`asobia_install::Saved`). Written whole after every change (a draft,
//! synced, renamed over the old file), read once at the start. A file that cannot be read
//! is put aside as `installs.json.bad` (never deleted: it holds the owners), and the queue
//! starts empty. One that can be neither read nor put aside (a disk error, a lock) is never
//! written over this run ([`still_there`]): the owners it holds stay for the next start.

use std::fs;
use std::io;
use std::path::Path;

use asobia_install::Saved;

/// The file's name in the data folder.
pub const FILE: &str = "installs.json";

/// The name a file that cannot be read is put aside under.
const BAD_FILE: &str = "installs.json.bad";

/// The largest file read (a queue of a few jobs and a few thousand owners is far less).
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What the file held.
pub enum Read {
    Saved(Saved),
    /// No file: a first run.
    None,
    /// A file that could not be read, put aside; why, as a short word (never its text).
    Bad(&'static str),
}

pub fn read(data_dir: &Path) -> Read {
    let path = data_dir.join(FILE);
    let bytes = match fs::metadata(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Read::None,
        Err(_) => return put_aside(data_dir, "metadata"),
        Ok(meta) if !meta.is_file() => return put_aside(data_dir, "not_a_file"),
        Ok(meta) if meta.len() > MAX_BYTES => return put_aside(data_dir, "too_large"),
        Ok(_) => match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => return put_aside(data_dir, "read"),
        },
    };
    match serde_json::from_slice::<Saved>(&bytes) {
        Ok(saved) if saved.version == Saved::VERSION => Read::Saved(saved),
        Ok(_) => put_aside(data_dir, "version"),
        Err(_) => put_aside(data_dir, "json"),
    }
}

/// Writes the file whole.
pub fn write(data_dir: &Path, saved: &Saved) -> Result<(), io::ErrorKind> {
    let bytes = serde_json::to_vec_pretty(saved).map_err(|_| io::ErrorKind::InvalidData)?;
    crate::manual::replace(data_dir, FILE, &bytes).map_err(|e| e.kind())
}

/// After [`Read::Bad`]: the file could not be put aside, so it must not be written over.
pub fn still_there(data_dir: &Path) -> bool {
    fs::symlink_metadata(data_dir.join(FILE)).is_ok()
}

fn put_aside(data_dir: &Path, why: &'static str) -> Read {
    let _ = fs::rename(data_dir.join(FILE), data_dir.join(BAD_FILE));
    Read::Bad(why)
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_install::{Installation, Target};

    #[test]
    fn the_file_comes_back_as_written_and_a_broken_one_is_put_aside() {
        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(read(dir.path()), Read::None));
        let saved = Saved {
            version: Saved::VERSION,
            jobs: Vec::new(),
            owners: vec![Installation {
                game: "epic-x".into(),
                target: Target {
                    provider: "epic".into(),
                    external_id: "X".into(),
                },
                engine: "fake".into(),
            }],
        };
        write(dir.path(), &saved).unwrap();
        match read(dir.path()) {
            Read::Saved(again) => assert_eq!(again, saved),
            _ => panic!("not read back"),
        }
        fs::write(dir.path().join(FILE), b"{not json").unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("json")));
        assert!(dir.path().join(BAD_FILE).is_file(), "kept, not deleted");
        assert!(matches!(read(dir.path()), Read::None));
        assert!(!still_there(dir.path()));
        fs::write(dir.path().join(FILE), br#"{"version":99}"#).unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("version")));
    }
}
