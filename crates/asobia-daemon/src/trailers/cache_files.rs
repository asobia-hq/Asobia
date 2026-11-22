//! The trailer cache seen from outside a download: how much room it takes
//! (`trailers.cache.get`) and emptying it (`trailers.cache.clear`).
//!
//! Only the daemon's own files count and go: in `media/trailers/` the
//! folders `<appid>` (a complete trailer), `<appid>.part-<n>` (a download)
//! and `<appid>.old-<n>` (one being replaced), and in them only the names
//! the media cache writes (`entry.json`, the playlists, `v-init.mp4`,
//! `v-00001.mp4`, ..., `video.mp4`). Anything else is not ours and stays,
//! uncounted. A link or junction (any reparse point) is never followed and
//! never removed. A download running now (a `.part-` folder younger than
//! [`RUNNING_FOR`]) is counted and left alone. A file in use (the window
//! plays it) cannot be removed on Windows; it stays and counts as left.
//! A folder goes only once it is empty (`remove_dir`, never a recursive
//! delete).

use std::fs;

use asobia_platform::links::{is_plain_dir as plain_dir, is_plain_file as plain_file};
use std::path::Path;
use std::time::{Duration, SystemTime};

/// A `.part-` folder this young belongs to a download that may run now.
/// (The media cache drops older ones itself: they did not finish.)
pub const RUNNING_FOR: Duration = Duration::from_secs(3600);

/// What the cache holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Usage {
    pub bytes: u64,
    pub trailers: u32,
}

/// What clearing did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cleared {
    pub freed_bytes: u64,
    pub left_bytes: u64,
}

/// The cache's folders of the daemon and whether each is a download now.
fn entry_folders(root: &Path) -> Vec<(std::path::PathBuf, bool)> {
    let Ok(list) = fs::read_dir(root) else {
        return Vec::new();
    };
    let young = SystemTime::now()
        .checked_sub(RUNNING_FOR)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let mut out = Vec::new();
    for item in list.flatten() {
        let name = item.file_name();
        let Some(name) = name.to_str() else { continue };
        let Some(kind) = folder_kind(name) else {
            continue;
        };
        let path = item.path();
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !plain_dir(&meta) {
            continue;
        }
        let running = kind == Folder::Part && meta.modified().is_ok_and(|t| t >= young);
        out.push((path, running));
    }
    out
}

/// The daemon's files of one folder, with their sizes.
fn daemon_files(dir: &Path) -> Vec<(std::path::PathBuf, u64)> {
    let Ok(list) = fs::read_dir(dir) else {
        return Vec::new();
    };
    list.flatten()
        .filter_map(|item| {
            let name = item.file_name();
            let path = item.path();
            if !name.to_str().is_some_and(is_daemon_file) {
                return None;
            }
            let meta = fs::symlink_metadata(&path).ok()?;
            plain_file(&meta).then_some((path, meta.len()))
        })
        .collect()
}

pub fn usage(root: &Path) -> Usage {
    let mut usage = Usage::default();
    for (dir, _) in entry_folders(root) {
        let files = daemon_files(&dir);
        if files.is_empty() {
            continue;
        }
        usage.trailers = usage.trailers.saturating_add(1);
        for (_, bytes) in files {
            usage.bytes = usage.bytes.saturating_add(bytes);
        }
    }
    usage
}

pub fn clear(root: &Path) -> Cleared {
    let mut cleared = Cleared::default();
    for (dir, running) in entry_folders(root) {
        for (file, bytes) in daemon_files(&dir) {
            if !running && fs::remove_file(&file).is_ok() {
                cleared.freed_bytes = cleared.freed_bytes.saturating_add(bytes);
            } else {
                cleared.left_bytes = cleared.left_bytes.saturating_add(bytes);
            }
        }
        if !running {
            // Only when empty: something that is not ours keeps the folder.
            let _ = fs::remove_dir(&dir);
        }
    }
    cleared
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Folder {
    Entry,
    Part,
    Old,
}

/// `<appid>`, `<appid>.part-<n>` or `<appid>.old-<n>`, digits only.
fn folder_kind(name: &str) -> Option<Folder> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    let (appid, rest) = match name.split_once('.') {
        None => return digits(name).then_some(Folder::Entry),
        Some(split) => split,
    };
    if !digits(appid) {
        return None;
    }
    if let Some(n) = rest.strip_prefix("part-") {
        return digits(n).then_some(Folder::Part);
    }
    rest.strip_prefix("old-")
        .filter(|n| digits(n))
        .map(|_| Folder::Old)
}

/// A name the media cache writes into an entry folder.
pub fn is_daemon_file(name: &str) -> bool {
    if matches!(
        name,
        "entry.json" | "master.m3u8" | "video.m3u8" | "audio.m3u8" | "video.mp4"
    ) {
        return true;
    }
    // v-init.mp4, a-init.mp4, v-00001.mp4 ... (`hls::init_name`, `hls::segment_name`).
    let Some(rest) = name
        .strip_prefix("v-")
        .or_else(|| name.strip_prefix("a-"))
        .and_then(|r| r.strip_suffix(".mp4"))
    else {
        return false;
    };
    rest == "init" || (rest.len() == 5 && rest.bytes().all(|b| b.is_ascii_digit()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(path: &Path, bytes: usize) {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    #[test]
    fn names_of_the_daemon() {
        for ours in [
            "entry.json",
            "master.m3u8",
            "video.m3u8",
            "audio.m3u8",
            "video.mp4",
            "v-init.mp4",
            "a-init.mp4",
            "v-00001.mp4",
            "a-00600.mp4",
        ] {
            assert!(is_daemon_file(ours), "{ours}");
        }
        for other in [
            "notes.txt",
            "v-1.mp4",
            "v-000001.mp4",
            "x-00001.mp4",
            "v-init.mp4.bak",
            "..",
            "",
            "ENTRY.JSON",
        ] {
            assert!(!is_daemon_file(other), "{other}");
        }
        assert_eq!(folder_kind("440"), Some(Folder::Entry));
        assert_eq!(folder_kind("440.part-77"), Some(Folder::Part));
        assert_eq!(folder_kind("440.old-1"), Some(Folder::Old));
        for other in ["steam", "440.part-", "440.zip", "-1", "440.part-x", ""] {
            assert_eq!(folder_kind(other), None, "{other}");
        }
    }

    #[test]
    fn clearing_takes_only_the_daemons_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        put(&root.join("10").join("entry.json"), 10);
        put(&root.join("10").join("v-00001.mp4"), 1000);
        put(&root.join("20").join("video.mp4"), 500);
        // Not ours: stays, and keeps its folder.
        put(&root.join("20").join("notes.txt"), 3);
        put(&root.join("music").join("song.mp4"), 99);
        put(&root.join("readme.txt"), 5);
        // A download under way: counted, never touched.
        put(&root.join("30.part-1").join("v-00001.mp4"), 200);
        assert_eq!(
            usage(&root),
            Usage {
                bytes: 1710,
                trailers: 3
            }
        );
        let cleared = clear(&root);
        assert_eq!(
            cleared,
            Cleared {
                freed_bytes: 1510,
                left_bytes: 200
            }
        );
        assert!(!root.join("10").exists(), "an emptied folder goes");
        assert!(root.join("20").join("notes.txt").exists());
        assert!(!root.join("20").join("video.mp4").exists());
        assert!(root.join("music").join("song.mp4").exists());
        assert!(root.join("readme.txt").exists());
        assert!(root.join("30.part-1").join("v-00001.mp4").exists());
        assert_eq!(
            usage(&root),
            Usage {
                bytes: 200,
                trailers: 1
            }
        );
        // No cache folder at all: nothing, and no error.
        let none = dir.path().join("nothing");
        assert_eq!(usage(&none), Usage::default());
        assert_eq!(clear(&none), Cleared::default());
    }

    /// A link in the cache (a junction on Windows, which any user may make) is neither
    /// followed nor removed.
    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        let outside = dir.path().join("precious");
        put(&outside.join("entry.json"), 42);
        fs::create_dir_all(&root).unwrap();
        asobia_platform::links::make_dir_link(&outside, &root.join("10")).unwrap();
        put(&root.join("20").join("entry.json"), 1);
        assert_eq!(
            usage(&root),
            Usage {
                bytes: 1,
                trailers: 1
            }
        );
        clear(&root);
        assert!(outside.join("entry.json").exists());
        assert!(root.join("10").exists(), "the link itself stays");
        assert!(!root.join("20").exists());
    }
}
