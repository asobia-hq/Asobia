//! The small JSON files of the data folder (`games.json`, `device.json`,
//! `restores.json`): read whole, written whole through a draft.
//!
//! A draft has its own unique name and is made with `create_new`, so two
//! commands writing at once never write into one draft. It is synced
//! before it gets its final name, so a crash leaves the old file or the
//! new one, never an empty or half one.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::outcome::{Fail, describe};

/// Reads `name` in `dir`; `None` if there is no such file.
pub fn read<T: DeserializeOwned>(dir: &Path, name: &str) -> Result<Option<T>, Fail> {
    let bytes = match fs::read(dir.join(name)) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => {
            return Err(Fail::error(format!(
                "reading {name} failed: {}",
                describe(&e)
            )));
        }
    };
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|e| Fail::error(format!("{name} in the data folder is damaged: {e}")))
}

/// Writes `name` in `dir`, replacing the file that is there.
pub fn replace<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<(), Fail> {
    let failed = |e: io::Error| Fail::error(format!("writing {name} failed: {}", describe(&e)));
    let draft = write_draft(dir, name, value).map_err(failed)?;
    let renamed = fs::rename(&draft, dir.join(name));
    if renamed.is_err() {
        let _ = fs::remove_file(&draft);
    }
    renamed.map_err(failed)
}

/// Writes `name` in `dir` only if there is no such file yet. `Ok(false)`
/// if there was one: the caller reads that one instead.
pub fn create<T: Serialize>(dir: &Path, name: &str, value: &T) -> Result<bool, Fail> {
    let failed = |e: io::Error| Fail::error(format!("writing {name} failed: {}", describe(&e)));
    let draft = write_draft(dir, name, value).map_err(failed)?;
    // A hard link fails if the name is taken, unlike a rename on Windows.
    let linked = fs::hard_link(&draft, dir.join(name));
    let _ = fs::remove_file(&draft);
    match linked {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(e) => Err(failed(e)),
    }
}

/// Writes the value into a new draft next to `name` and syncs it.
fn write_draft<T: Serialize>(dir: &Path, name: &str, value: &T) -> io::Result<PathBuf> {
    let text = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    fs::create_dir_all(dir)?;
    let draft = dir.join(format!("{name}.{}.part", Uuid::now_v7()));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)?;
    let written = file.write_all(&text).and_then(|()| file.sync_all());
    drop(file);
    if let Err(e) = written {
        let _ = fs::remove_file(&draft);
        return Err(e);
    }
    Ok(draft)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_never_replaces_and_replace_does() {
        let dir = tempfile::tempdir().unwrap();
        assert!(create(dir.path(), "x.json", &1).unwrap());
        assert!(!create(dir.path(), "x.json", &2).unwrap());
        assert_eq!(read::<i32>(dir.path(), "x.json").unwrap(), Some(1));
        replace(dir.path(), "x.json", &3).unwrap();
        assert_eq!(read::<i32>(dir.path(), "x.json").unwrap(), Some(3));
        // No drafts are left behind.
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_missing_file_is_none_and_a_damaged_one_an_error() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read::<i32>(dir.path(), "x.json").unwrap(), None);
        fs::write(dir.path().join("x.json"), "").unwrap();
        let err = read::<i32>(dir.path(), "x.json").unwrap_err();
        assert!(err.message().contains("x.json"), "{err:?}");
    }
}
