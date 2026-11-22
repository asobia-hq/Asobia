//! The trailer cache seen from outside a download: how much room it takes
//! (`trailers.cache.get`) and emptying it (`trailers.cache.clear`).
//!
//! Only the daemon's own files count and go: in `media/trailers/` the
//! folders `<appid>` (a complete trailer), `<appid>.part-<n>` (a download)
//! and `<appid>.old-<n>` (one being replaced), and in them only the names
//! the media cache writes (`entry.json`, the playlists, `v-init.mp4`,
//! `v-00001.mp4`, ..., `video.mp4`). Anything else is not ours and stays,
//! uncounted.
//!
//! **No way out of the cache.** Everything goes through
//! [`asobia_platform::plain_dir::PlainDir`]: `media` and `trailers` are
//! opened one by one beneath the data folder and refused when either is a
//! link or junction ([`open_root`]); every entry folder is opened by name
//! relative to the open cache folder, refused when it is a link, and its
//! files are deleted relative to that open folder. A folder swapped for a
//! link between a look and a delete is refused at the open; one swapped
//! after it was opened is still the folder that was opened. A link is never
//! followed and never removed.
//!
//! **What stays:**
//! - a download running now: a `.part-` folder younger than
//!   [`RUNNING_FOR`], and every folder of an app the caller says is busy
//!   (its download may be putting the result into place);
//! - a trailer handed out lately (`entry.json` touched in the last
//!   [`PLAYED_WITHIN`]: the window may be playing it, and an HLS trailer
//!   reads its pieces one by one);
//! - a file another program holds open without allowing deletes.
//!
//! What stays of the daemon's files counts as `left_bytes`. A folder goes
//! only once it is empty, never by a recursive delete.

use std::path::Path;
use std::time::{Duration, SystemTime};

use asobia_platform::plain_dir::{EntryKind, PlainDir, PlainDirError};

use super::media::MEDIA_FOLDER;

/// A `.part-` folder this young belongs to a download that may run now.
/// (The media cache drops older ones itself: they did not finish.)
pub const RUNNING_FOR: Duration = Duration::from_secs(3600);

/// A trailer handed out this lately may be playing: clearing leaves it.
pub const PLAYED_WITHIN: Duration = Duration::from_secs(10 * 60);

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

/// The cache folder (`media/trailers` beneath `data_dir`), opened without
/// following a link on the way; `None` when it is missing, a link, or not a
/// folder. The one way into the cache for code that deletes there.
pub fn open_root(data_dir: &Path) -> Option<PlainDir> {
    PlainDir::open_beneath(data_dir, &MEDIA_FOLDER).ok()
}

/// One of the daemon's folders in the cache.
struct Folder {
    name: String,
    appid: u32,
    kind: FolderKind,
    modified: Option<SystemTime>,
}

fn folders(root: &PlainDir) -> Vec<Folder> {
    root.entries()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == EntryKind::Dir)
        .filter_map(|e| {
            let (appid, kind) = folder_kind(&e.name)?;
            Some(Folder {
                name: e.name,
                appid,
                kind,
                modified: e.modified,
            })
        })
        .collect()
}

/// The daemon's files of an open folder, with their sizes and times.
fn daemon_files(dir: &PlainDir) -> Vec<(String, u64, Option<SystemTime>)> {
    dir.entries()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == EntryKind::File && is_daemon_file(&e.name))
        .map(|e| (e.name, e.len, e.modified))
        .collect()
}

pub fn usage(data_dir: &Path) -> Usage {
    let mut usage = Usage::default();
    let Some(root) = open_root(data_dir) else {
        return usage;
    };
    for folder in folders(&root) {
        let Ok(dir) = root.open_child(&folder.name) else {
            continue;
        };
        let files = daemon_files(&dir);
        if files.is_empty() {
            continue;
        }
        usage.trailers = usage.trailers.saturating_add(1);
        for (_, bytes, _) in files {
            usage.bytes = usage.bytes.saturating_add(bytes);
        }
    }
    usage
}

/// Deletes the daemon's files of the cache, but what the module docs keep;
/// `busy` says which apps have a download running.
pub fn clear(data_dir: &Path, busy: &dyn Fn(u32) -> bool) -> Cleared {
    let mut cleared = Cleared::default();
    let Some(root) = open_root(data_dir) else {
        return cleared;
    };
    let now = SystemTime::now();
    let within = |t: Option<SystemTime>, span: Duration| {
        t.is_some_and(|t| now.duration_since(t).map_or(true, |age| age < span))
    };
    for folder in folders(&root) {
        let Ok(dir) = root.open_child(&folder.name) else {
            continue;
        };
        let files = daemon_files(&dir);
        let played = files
            .iter()
            .any(|(name, _, modified)| name == "entry.json" && within(*modified, PLAYED_WITHIN));
        let keep = busy(folder.appid)
            || (folder.kind == FolderKind::Part && within(folder.modified, RUNNING_FOR))
            || (folder.kind == FolderKind::Entry && played);
        for (name, bytes, _) in files {
            if keep {
                cleared.left_bytes = cleared.left_bytes.saturating_add(bytes);
                continue;
            }
            match dir.remove_file(&name) {
                Ok(freed) => cleared.freed_bytes = cleared.freed_bytes.saturating_add(freed),
                // Gone meanwhile (another clear, a download's own clean-up): neither.
                Err(PlainDirError::NotFound) => {}
                Err(_) => cleared.left_bytes = cleared.left_bytes.saturating_add(bytes),
            }
        }
        drop(dir);
        if !keep {
            // Only when empty: something that is not ours keeps the folder.
            let _ = root.remove_empty_dir(&folder.name);
        }
    }
    cleared
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderKind {
    Entry,
    Part,
    Old,
}

/// `<appid>`, `<appid>.part-<n>` or `<appid>.old-<n>`, digits only.
fn folder_kind(name: &str) -> Option<(u32, FolderKind)> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 20 && s.bytes().all(|b| b.is_ascii_digit());
    let (appid, rest) = match name.split_once('.') {
        None => (name, None),
        Some((appid, rest)) => (appid, Some(rest)),
    };
    if !digits(appid) {
        return None;
    }
    let appid = appid.parse::<u32>().ok()?;
    let kind = match rest {
        None => FolderKind::Entry,
        Some(rest) => {
            if let Some(n) = rest.strip_prefix("part-") {
                digits(n).then_some(FolderKind::Part)?
            } else {
                rest.strip_prefix("old-")
                    .filter(|n| digits(n))
                    .map(|_| FolderKind::Old)?
            }
        }
    };
    Some((appid, kind))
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
    use asobia_platform::links::make_dir_link;
    use std::fs;

    fn put(path: &Path, bytes: usize) {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    /// Ages a file past the "handed out lately" window.
    fn age(path: &Path) {
        let old = SystemTime::now() - PLAYED_WITHIN - Duration::from_secs(60);
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(old)
            .unwrap();
    }

    fn cache(dir: &Path) -> std::path::PathBuf {
        dir.join("media").join("trailers")
    }

    const IDLE: &dyn Fn(u32) -> bool = &|_| false;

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
        assert_eq!(folder_kind("440"), Some((440, FolderKind::Entry)));
        assert_eq!(folder_kind("440.part-77"), Some((440, FolderKind::Part)));
        assert_eq!(folder_kind("440.old-1"), Some((440, FolderKind::Old)));
        for other in ["steam", "440.part-", "440.zip", "-1", "440.part-x", ""] {
            assert_eq!(folder_kind(other), None, "{other}");
        }
    }

    #[test]
    fn clearing_takes_only_the_daemons_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = cache(dir.path());
        put(&root.join("10").join("entry.json"), 10);
        put(&root.join("10").join("v-00001.mp4"), 1000);
        age(&root.join("10").join("entry.json"));
        put(&root.join("20").join("video.mp4"), 500);
        // Not ours: stays, and keeps its folder.
        put(&root.join("20").join("notes.txt"), 3);
        put(&root.join("music").join("song.mp4"), 99);
        put(&root.join("readme.txt"), 5);
        // A download under way: counted, never touched.
        put(&root.join("30.part-1").join("v-00001.mp4"), 200);
        assert_eq!(
            usage(dir.path()),
            Usage {
                bytes: 1710,
                trailers: 3
            }
        );
        let cleared = clear(dir.path(), IDLE);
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
            usage(dir.path()),
            Usage {
                bytes: 200,
                trailers: 1
            }
        );
        // No cache folder at all: nothing, and no error.
        let none = dir.path().join("nothing");
        assert_eq!(usage(&none), Usage::default());
        assert_eq!(clear(&none, IDLE), Cleared::default());
    }

    /// A trailer handed out lately may be playing (an HLS trailer reads its pieces one by
    /// one), and an app with a running download may be putting it into place: both stay.
    #[test]
    fn a_trailer_played_lately_and_a_busy_app_stay() {
        let dir = tempfile::tempdir().unwrap();
        let root = cache(dir.path());
        put(&root.join("10").join("entry.json"), 10);
        put(&root.join("10").join("v-00002.mp4"), 90);
        put(&root.join("20").join("entry.json"), 10);
        age(&root.join("20").join("entry.json"));
        put(&root.join("20").join("v-00001.mp4"), 40);
        let cleared = clear(dir.path(), &|appid| appid == 20);
        assert_eq!(
            cleared,
            Cleared {
                freed_bytes: 0,
                left_bytes: 150
            }
        );
        assert!(root.join("10").join("v-00002.mp4").exists());
        assert!(root.join("20").join("v-00001.mp4").exists());
        // Once nobody plays it and nothing downloads it, it goes.
        age(&root.join("10").join("entry.json"));
        assert_eq!(clear(dir.path(), IDLE).freed_bytes, 150);
    }

    /// A link in the cache (a junction on Windows, which any user may make) is neither
    /// followed nor removed.
    #[test]
    fn a_link_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = cache(dir.path());
        let outside = dir.path().join("precious");
        put(&outside.join("entry.json"), 42);
        fs::create_dir_all(&root).unwrap();
        make_dir_link(&outside, &root.join("10")).unwrap();
        put(&root.join("20").join("entry.json"), 1);
        age(&root.join("20").join("entry.json"));
        assert_eq!(
            usage(dir.path()),
            Usage {
                bytes: 1,
                trailers: 1
            }
        );
        clear(dir.path(), IDLE);
        assert!(outside.join("entry.json").exists());
        assert!(root.join("10").exists(), "the link itself stays");
        assert!(!root.join("20").exists());
    }

    /// Red team 1: `media` or `media/trailers` itself a link is refused, not followed.
    #[test]
    fn a_link_at_the_root_is_refused() {
        for at_media in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let outside = dir.path().join("Videos");
            let data = dir.path().join("data");
            fs::create_dir_all(&data).unwrap();
            if at_media {
                put(&outside.join("trailers").join("2019").join("video.mp4"), 11);
                make_dir_link(&outside, &data.join("media")).unwrap();
            } else {
                put(&outside.join("2019").join("video.mp4"), 11);
                fs::create_dir_all(data.join("media")).unwrap();
                make_dir_link(&outside, &data.join("media").join("trailers")).unwrap();
            }
            assert_eq!(usage(&data), Usage::default());
            assert_eq!(clear(&data, IDLE), Cleared::default());
            let file = if at_media {
                outside.join("trailers").join("2019").join("video.mp4")
            } else {
                outside.join("2019").join("video.mp4")
            };
            assert!(
                file.exists(),
                "followed a link at the root (media: {at_media})"
            );
        }
    }

    /// Red team 2: a folder swapped for a link to outside between the look and the delete,
    /// over and over while clearing runs. Nothing outside may ever go.
    #[test]
    fn a_folder_swapped_for_a_link_while_clearing_loses_nothing_outside() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicBool, Ordering};
        let dir = tempfile::tempdir().unwrap();
        let root = cache(dir.path());
        let outside = dir.path().join("precious");
        put(&outside.join("entry.json"), 5);
        fs::create_dir_all(&root).unwrap();
        let parked = root.join("parked");
        make_dir_link(&outside, &parked).unwrap();
        let (real, aside) = (root.join("10"), root.join("aside"));
        let stop = Arc::new(AtomicBool::new(false));
        let racer = {
            let stop = Arc::clone(&stop);
            let (real, aside, parked) = (real.clone(), aside.clone(), parked.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    if fs::rename(&real, &aside).is_ok() {
                        if fs::rename(&parked, &real).is_ok() {
                            std::thread::yield_now();
                            let _ = fs::rename(&real, &parked);
                        }
                        let _ = fs::rename(&aside, &real);
                    }
                }
            })
        };
        let deadline = std::time::Instant::now() + Duration::from_secs(8);
        let mut rounds = 0u32;
        while std::time::Instant::now() < deadline {
            rounds += 1;
            if fs::symlink_metadata(&real).is_err() && fs::symlink_metadata(&aside).is_err() {
                let _ = fs::create_dir(&real);
            }
            if let Ok(m) = fs::symlink_metadata(&real)
                && !asobia_platform::links::is_link(&m)
            {
                for n in ["entry.json", "v-00001.mp4", "v-00002.mp4"] {
                    let _ = fs::write(real.join(n), b"x");
                }
                let _ = fs::File::options()
                    .write(true)
                    .open(real.join("entry.json"))
                    .and_then(|f| f.set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(1)));
            }
            clear(dir.path(), IDLE);
            assert!(
                outside.join("entry.json").exists(),
                "a file outside the cache was deleted after {rounds} rounds"
            );
        }
        stop.store(true, Ordering::Relaxed);
        racer.join().unwrap();
        assert!(rounds > 100, "too few rounds to mean anything: {rounds}");
    }
}
