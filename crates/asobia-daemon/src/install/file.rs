//! The queue's file, `installs.json` in the data folder: the active jobs and who installed
//! which game (`asobia_install::Saved`). Written whole after every change (a draft,
//! synced, renamed over the old file), read once at the start. A file that cannot be read
//! is put aside as `installs.json.bad` (or `.bad.2`, `.bad.3`... : one put aside earlier is
//! never written over, nor deleted, since it holds the owners), and the queue starts
//! empty. One that can be neither read nor put aside (a disk error, a lock, every name
//! taken), and one a newer Asobia wrote, is never written over this run ([`still_there`]):
//! the owners it holds stay for the next start, and the daemon takes no job meanwhile.

use std::fs;
use std::io;
use std::path::Path;

use asobia_install::Saved;

/// The file's name in the data folder.
pub const FILE: &str = "installs.json";

/// The name a file that cannot be read is put aside under; `.2` and on after it.
const BAD_FILE: &str = "installs.json.bad";

/// How many names a file is put aside under at most.
const BAD_NAMES: u32 = 16;

/// The largest file read (a queue of a few jobs and a few thousand owners is far less).
const MAX_BYTES: u64 = 8 * 1024 * 1024;

/// What the file held.
pub enum Read {
    Saved(Saved),
    /// No file: a first run.
    None,
    /// A newer Asobia's file (after a downgrade): left as it is, for that version.
    Newer,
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
    // The version first: a newer file may not read as this version's at all.
    #[derive(serde::Deserialize)]
    struct Version {
        version: u32,
    }
    match serde_json::from_slice::<Version>(&bytes) {
        Ok(v) if v.version > Saved::VERSION => return Read::Newer,
        Ok(v) if v.version < Saved::VERSION => return put_aside(data_dir, "version"),
        Ok(_) => {}
        Err(_) => return put_aside(data_dir, "json"),
    }
    match serde_json::from_slice::<Saved>(&bytes) {
        Ok(saved) => Read::Saved(saved),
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

/// Renames the file to the first name not taken; on Windows a rename replaces what is
/// there, so a name that exists is never used. None free, or the rename fails: the file
/// stays where it is ([`still_there`]).
fn put_aside(data_dir: &Path, why: &'static str) -> Read {
    let free = (1..=BAD_NAMES)
        .map(|n| match n {
            1 => data_dir.join(BAD_FILE),
            n => data_dir.join(format!("{BAD_FILE}.{n}")),
        })
        .find(|path| matches!(fs::symlink_metadata(path), Err(e) if e.kind() == io::ErrorKind::NotFound));
    if let Some(path) = free {
        let _ = fs::rename(data_dir.join(FILE), path);
    }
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
                folder: Some("Games/X".into()),
            }],
            unfinished: vec!["epic-y".into()],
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
        fs::write(dir.path().join(FILE), br#"{"version":0}"#).unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("version")));
    }

    #[test]
    fn a_second_broken_file_never_takes_the_place_of_the_first() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(FILE), b"first owners").unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("json")));
        fs::write(dir.path().join(FILE), b"second").unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("json")));
        assert_eq!(
            fs::read(dir.path().join(BAD_FILE)).unwrap(),
            b"first owners"
        );
        let second = dir.path().join(format!("{BAD_FILE}.2"));
        assert_eq!(fs::read(second).unwrap(), b"second");
        // Every name taken: the file stays where it is, not written over this run.
        for n in 3..=BAD_NAMES {
            fs::write(dir.path().join(format!("{BAD_FILE}.{n}")), b"x").unwrap();
        }
        fs::write(dir.path().join(FILE), b"third").unwrap();
        assert!(matches!(read(dir.path()), Read::Bad("json")));
        assert!(still_there(dir.path()));
        assert_eq!(fs::read(dir.path().join(FILE)).unwrap(), b"third");
    }

    #[test]
    fn a_newer_asobias_file_is_left_as_it_is() {
        let dir = tempfile::tempdir().unwrap();
        let newer = br#"{"version":2,"jobs":"a shape this version does not know"}"#;
        fs::write(dir.path().join(FILE), newer).unwrap();
        assert!(matches!(read(dir.path()), Read::Newer));
        assert_eq!(fs::read(dir.path().join(FILE)).unwrap(), newer);
        assert!(!dir.path().join(BAD_FILE).exists());
    }
}
