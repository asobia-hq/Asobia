//! Removing things from the trailer cache, and the cache seen from outside
//! a download: how much room it takes (`trailers.cache.get`) and emptying
//! it (`trailers.cache.clear`). The layout and its rules (which folder is
//! what, which names are the daemon's, when an entry is in use) belong to
//! `media.rs`; everything that deletes in the cache goes through here.
//!
//! **No way out of the cache.** [`open_root`] opens `media` and then
//! `trailers` one by one beneath the data folder and refuses either when it
//! is a link or junction. Every folder of the cache is opened by name
//! relative to that open folder, refused when it is a link, and its files
//! are deleted relative to it ([`asobia_platform::plain_dir::PlainDir`]). A
//! folder swapped for a link between a look and a delete is refused at the
//! open; one swapped after it was opened is still the folder that was
//! opened. A link is never followed and never removed. A folder goes only
//! once it is empty, never by a recursive delete ([`remove_folder`]).
//!
//! **What clearing leaves**, and counts in `left_bytes`:
//! - a download of this run (its views are being written) or one whose
//!   views wait for their end (`MediaCache::busy_folders`);
//! - an app whose download runs (the caller's `busy`; the caller holds the
//!   downloads' lock, so none starts meanwhile);
//! - an entry handed out to a window lately (`media::in_use`, the `played`
//!   mark the answers set, the same rule housekeeping keeps);
//! - a file another program holds open without allowing deletes.
//!
//! Folders that are not the daemon's (another layout, another version of
//! the entry format, the user's own) are neither counted nor touched; a
//! folder of the first layout goes only when it holds nothing but the
//! first layout's file names (`media::is_legacy_file`) and no subfolder.

use std::path::Path;
use std::time::SystemTime;

use asobia_platform::plain_dir::{EntryKind, PlainDir, PlainDirError};

use super::media::{self, Folder, MEDIA_FOLDER, MediaCache};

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
/// following a link on the way: `Ok(None)` when it is not there,
/// `Err(PlainDirError::Link)` when `media` or `trailers` is a link or
/// junction. The one way into the cache for code that deletes there.
pub fn open_root(data_dir: &Path) -> Result<Option<PlainDir>, PlainDirError> {
    match PlainDir::open_beneath(data_dir, &MEDIA_FOLDER) {
        Ok(root) => Ok(Some(root)),
        Err(PlainDirError::NotFound) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Makes the cache folder, a step at a time and never through a link, and
/// opens it. `Err(PlainDirError::Link)` when `media` or `trailers` is a link
/// or junction: then nothing is made or written there.
pub fn make_root(data_dir: &Path) -> Result<PlainDir, PlainDirError> {
    let mut path = data_dir.to_path_buf();
    for part in MEDIA_FOLDER {
        path.push(part);
        match std::fs::symlink_metadata(&path) {
            Ok(meta) if asobia_platform::links::is_link(&meta) => return Err(PlainDirError::Link),
            Ok(_) => {}
            // Not followed if a link appears meanwhile: create_dir fails on any name there.
            Err(_) => {
                if std::fs::create_dir(&path).is_err() && std::fs::symlink_metadata(&path).is_err()
                {
                    return Err(PlainDirError::Io);
                }
            }
        }
    }
    open_root(data_dir)?.ok_or(PlainDirError::NotFound)
}

/// What [`remove_folder`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Removal {
    pub freed: u64,
    /// The daemon's files that stayed (in use, or not deletable now).
    pub left: u64,
    /// The folder is gone.
    pub gone: bool,
}

/// How [`remove_folder`] treats what it finds.
pub struct Rule<'a> {
    /// The daemon's own file names in this kind of folder.
    pub ours: &'a dyn Fn(&str) -> bool,
    /// Removed first; when it cannot go, nothing else is touched (an entry
    /// loses `entry.json` first, so it is no entry from then on).
    pub first: Option<&'a str>,
    /// Anything else in the folder (a foreign name, a subfolder, a link)
    /// leaves the whole folder untouched (the first layout's leftovers);
    /// otherwise only the foreign things stay.
    pub all_or_nothing: bool,
}

/// Removes the daemon's files of the folder `name` in the open cache folder
/// by handle (see the module docs), then the folder when it is empty. A
/// link at `name` is refused and left.
pub fn remove_folder(root: &PlainDir, name: &str, rule: &Rule<'_>) -> Removal {
    let mut removal = Removal::default();
    let Ok(dir) = root.open_child(name) else {
        return removal;
    };
    let entries = dir.entries().unwrap_or_default();
    let ours: Vec<(String, u64)> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && (rule.ours)(&e.name))
        .map(|e| (e.name.clone(), e.len))
        .collect();
    let foreign = entries.len() > ours.len();
    if rule.all_or_nothing && foreign {
        return removal;
    }
    let left_all = |removal: &mut Removal| {
        removal.left = ours.iter().fold(0u64, |s, (_, b)| s.saturating_add(*b));
    };
    if let Some(first) = rule.first
        && ours.iter().any(|(n, _)| n == first)
    {
        match dir.remove_file(first) {
            Ok(freed) => removal.freed = freed,
            Err(PlainDirError::NotFound) => {}
            Err(_) => {
                left_all(&mut removal);
                return removal;
            }
        }
    }
    for (file, bytes) in &ours {
        if Some(file.as_str()) == rule.first {
            continue;
        }
        match dir.remove_file(file) {
            Ok(freed) => removal.freed = removal.freed.saturating_add(freed),
            // Gone meanwhile (another clean-up): neither.
            Err(PlainDirError::NotFound) => {}
            Err(_) => removal.left = removal.left.saturating_add(*bytes),
        }
    }
    drop(dir);
    removal.gone = root.remove_empty_dir(name).is_ok();
    removal
}

/// The bytes of the daemon's files in a cache folder, as `rule` sees them
/// (`None`: none, or a folder the rule leaves whole).
fn daemon_bytes(root: &PlainDir, name: &str, rule: &Rule<'_>) -> Option<u64> {
    let dir = root.open_child(name).ok()?;
    let entries = dir.entries().ok()?;
    let files: Vec<u64> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File && (rule.ours)(&e.name))
        .map(|e| e.len)
        .collect();
    if files.is_empty() || (rule.all_or_nothing && files.len() < entries.len()) {
        return None;
    }
    Some(files.iter().fold(0u64, |s, b| s.saturating_add(*b)))
}

/// The daemon's folders of the cache (plain folders only), with what each is.
fn folders(root: &PlainDir) -> Vec<(String, Folder)> {
    root.entries()
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.kind == EntryKind::Dir)
        .map(|e| {
            let kind = media::classify(&e.name);
            (e.name, kind)
        })
        .filter(|(_, kind)| *kind != Folder::Other)
        .collect()
}

pub fn usage(cache: &MediaCache) -> Usage {
    let mut usage = Usage::default();
    let Ok(Some(root)) = open_root(cache.data_dir()) else {
        return usage;
    };
    for (name, kind) in folders(&root) {
        let bytes = match kind {
            Folder::Entry(_) if cache.foreign_version(&name) => None,
            Folder::Entry(_) => daemon_bytes(&root, &name, &media::entry_rule()),
            Folder::Legacy => daemon_bytes(&root, &name, &media::legacy_rule()),
            Folder::Other => None,
        };
        if let Some(bytes) = bytes {
            usage.trailers = usage.trailers.saturating_add(1);
            usage.bytes = usage.bytes.saturating_add(bytes);
        }
    }
    usage
}

/// Deletes the daemon's files of the cache, but what the module docs keep.
/// `busy` says which apps have a download running.
pub fn clear(cache: &MediaCache, busy: &dyn Fn(u32) -> bool) -> Cleared {
    let mut cleared = Cleared::default();
    let Ok(Some(root)) = open_root(cache.data_dir()) else {
        return cleared;
    };
    let _housekeeping = cache.housekeeping();
    let running = cache.busy_folders();
    let now = SystemTime::now();
    for (name, kind) in folders(&root) {
        let path = cache.root().join(&name);
        let removal = match kind {
            Folder::Entry(appid) => {
                if cache.foreign_version(&name) {
                    continue;
                }
                let keep = busy(appid) || running.contains(&name) || media::in_use(&path, now);
                if keep {
                    cleared.left_bytes = cleared.left_bytes.saturating_add(
                        daemon_bytes(&root, &name, &media::entry_rule()).unwrap_or(0),
                    );
                    continue;
                }
                remove_folder(&root, &name, &media::entry_rule())
            }
            Folder::Legacy => remove_folder(&root, &name, &media::legacy_rule()),
            Folder::Other => continue,
        };
        cleared.freed_bytes = cleared.freed_bytes.saturating_add(removal.freed);
        cleared.left_bytes = cleared.left_bytes.saturating_add(removal.left);
    }
    cleared
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::trailers::media::{Answer, Caps, IN_USE, MediaError};
    use asobia_net::{Fetch, HttpsUrl, NetError};
    use asobia_platform::links::make_dir_link;
    use std::fs;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};

    const ENTRY: &str = "10-v2-0123456789abcdef";
    const IDLE: &dyn Fn(u32) -> bool = &|_| false;

    fn put(path: &Path, bytes: usize) {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).unwrap();
        }
        fs::write(path, vec![7u8; bytes]).unwrap();
    }

    fn set_time(path: &Path, time: SystemTime) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    fn long_ago() -> SystemTime {
        SystemTime::now() - IN_USE - Duration::from_secs(3600)
    }

    /// A complete entry of the second layout (its files; `entry.json` need not parse here).
    fn entry(root: &Path, name: &str, played: Option<SystemTime>) -> u64 {
        put(&root.join(name).join("entry.json"), 10);
        put(&root.join(name).join("v-init.mp4"), 20);
        put(&root.join(name).join("v-00001.mp4"), 300);
        put(&root.join(name).join("master.m3u8"), 5);
        if let Some(t) = played {
            put(&root.join(name).join("played"), 0);
            set_time(&root.join(name).join("played"), t);
        }
        335
    }

    struct NoNet;
    impl Fetch for NoNet {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Unreachable)
        }
    }

    #[test]
    fn names_of_the_two_layouts() {
        for ours in [
            "entry.json",
            "played",
            "master.m3u8",
            "video.m3u8",
            "audio.m3u8",
            "v-init.mp4",
            "a-00600.mp4",
            "view-0.m3u8",
            "view-12-v.m3u8",
            "view-3-a.m3u8",
            "v-00001.mp4.draft",
            "view-1.m3u8.draft",
        ] {
            assert!(media::is_entry_file(ours), "{ours}");
        }
        for other in [
            "notes.txt",
            "video.mp4",
            "view-.m3u8",
            "view-x.m3u8",
            "view-1-b.m3u8",
            "x.draft",
            "..",
            "",
            "photo.jpg",
        ] {
            assert!(!media::is_entry_file(other), "{other}");
        }
        assert!(media::is_legacy_file("video.mp4") && media::is_legacy_file("entry.json"));
        assert!(!media::is_legacy_file("played") && !media::is_legacy_file("photo.jpg"));
    }

    /// Clear: an entry played lately stays, an older one goes, a download of an earlier
    /// run goes, a busy app stays, foreign files and folders are neither counted nor touched.
    #[test]
    fn clearing_keeps_what_plays_and_what_is_not_ours() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        let playing = entry(&root, "20-v2-0123456789abcdef", Some(SystemTime::now()));
        let old = entry(&root, ENTRY, Some(long_ago()));
        let busy = entry(&root, "30-v2-0123456789abcdef", None);
        // A download an earlier run left (no entry.json).
        put(&root.join("40-v2-0123456789abcdef").join("v-00001.mp4"), 50);
        // Foreign: a file in an entry folder, a later layout, the user's own folder.
        put(&root.join(ENTRY).join("notes.txt"), 3);
        put(&root.join("50-v3-0123456789abcdef").join("v-00001.mp4"), 9);
        put(&root.join("music").join("song.mp4"), 99);
        let cache = MediaCache::new(dir.path(), Caps::default());
        let usage = usage(&cache);
        assert_eq!(usage.trailers, 4);
        assert_eq!(usage.bytes, playing + old + busy + 50);
        let cleared = clear(&cache, &|appid| appid == 30);
        assert_eq!(
            cleared,
            Cleared {
                freed_bytes: old + 50,
                left_bytes: playing + busy
            }
        );
        assert!(
            root.join("20-v2-0123456789abcdef")
                .join("v-00001.mp4")
                .exists()
        );
        assert!(
            root.join("30-v2-0123456789abcdef")
                .join("v-00001.mp4")
                .exists()
        );
        assert!(!root.join("40-v2-0123456789abcdef").exists());
        assert!(!root.join(ENTRY).join("v-00001.mp4").exists());
        assert!(
            root.join(ENTRY).join("notes.txt").exists(),
            "foreign content stays, with its folder"
        );
        assert!(
            root.join("50-v3-0123456789abcdef")
                .join("v-00001.mp4")
                .exists()
        );
        assert!(root.join("music").join("song.mp4").exists());
    }

    /// Red team C1: `media` or `media/trailers` a junction, with the user's things behind it.
    /// Nothing is trimmed, cleared, downloaded or answered there, and nothing behind it goes.
    #[test]
    fn a_link_at_the_root_touches_nothing_behind_it() {
        for at_media in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let outside = dir.path().join("Pictures");
            let behind = if at_media {
                outside.join("trailers")
            } else {
                outside.clone()
            };
            put(&behind.join("2024").join("photo.jpg"), 11);
            fs::create_dir_all(behind.join("7.old-1")).unwrap();
            put(&behind.join("notes").join("todo.txt"), 4);
            put(&behind.join(ENTRY).join("v-00001.mp4"), 5);
            let data = dir.path().join("data");
            fs::create_dir_all(&data).unwrap();
            if at_media {
                make_dir_link(&outside, &data.join("media")).unwrap();
            } else {
                fs::create_dir_all(data.join("media")).unwrap();
                make_dir_link(&outside, &data.join("media").join("trailers")).unwrap();
            }
            let cache = MediaCache::new(&data, Caps::default());
            assert_eq!(cache.trim(None), Err(PlainDirError::Link));
            assert_eq!(usage(&cache), Usage::default());
            assert_eq!(clear(&cache, IDLE), Cleared::default());
            assert_eq!(
                cache.answer(
                    10,
                    "https://x",
                    crate::trailers::hls::Quality::DEFAULT,
                    false
                ),
                Answer::Refused
            );
            let hosts = ["video.akamai.steamstatic.com"];
            let url = HttpsUrl::new("https://video.akamai.steamstatic.com/x/master.m3u8", &hosts)
                .unwrap();
            assert_eq!(
                cache.download(&NoNet, 10, &url, &hosts).err(),
                Some(MediaError::RootLink)
            );
            for kept in [
                behind.join("2024").join("photo.jpg"),
                behind.join("7.old-1"),
                behind.join("notes").join("todo.txt"),
                behind.join(ENTRY).join("v-00001.mp4"),
            ] {
                assert!(
                    kept.exists(),
                    "{} went (media a link: {at_media})",
                    kept.display()
                );
            }
            let made = fs::read_dir(&behind).unwrap().count();
            assert_eq!(made, 4, "nothing new behind the link");
        }
    }

    /// The first layout's folders go only when they hold nothing but its file names.
    #[test]
    fn the_first_layout_goes_only_when_it_is_only_ours() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        put(&root.join("2024").join("photo.jpg"), 11);
        fs::create_dir_all(root.join("7.old-1")).unwrap();
        put(&root.join("notes").join("todo.txt"), 4);
        put(&root.join("12").join("entry.json"), 3);
        put(&root.join("12").join("video.mp4"), 30);
        put(&root.join("13").join("video.mp4"), 30);
        put(&root.join("13").join("sub").join("x.bin"), 1);
        put(&root.join("14.part-9").join("v-00001.mp4"), 6);
        let cache = MediaCache::new(dir.path(), Caps::default());
        let cleared = clear(&cache, IDLE);
        assert_eq!(cleared.freed_bytes, 39);
        assert!(root.join("2024").join("photo.jpg").exists());
        assert!(!root.join("7.old-1").exists());
        assert!(root.join("notes").join("todo.txt").exists());
        assert!(!root.join("12").exists() && !root.join("14.part-9").exists());
        assert!(root.join("13").join("video.mp4").exists() && root.join("13").join("sub").exists());
        // Housekeeping keeps the same rule (`media.rs` tests it with time moved on).
        put(&root.join("15").join("video.mp4"), 8);
        put(&root.join("15").join("photo.jpg"), 8);
        cache.trim(None).unwrap();
        assert!(root.join("15").join("video.mp4").exists());
        assert!(root.join("2024").join("photo.jpg").exists());
        assert!(root.join("13").join("sub").join("x.bin").exists());
    }

    /// A link in the cache is neither followed nor removed, by clearing or housekeeping.
    #[test]
    fn a_link_in_the_cache_is_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        let outside = dir.path().join("precious");
        put(&outside.join("entry.json"), 42);
        set_time(
            &outside.join("entry.json"),
            SystemTime::now() - Duration::from_secs(7200),
        );
        fs::create_dir_all(&root).unwrap();
        make_dir_link(&outside, &root.join(ENTRY)).unwrap();
        make_dir_link(&outside, &root.join("12")).unwrap();
        let cache = MediaCache::new(dir.path(), Caps::default());
        assert_eq!(usage(&cache), Usage::default());
        clear(&cache, IDLE);
        cache.trim(None).unwrap();
        assert!(outside.join("entry.json").exists());
        assert!(root.join(ENTRY).exists() && root.join("12").exists());
    }

    /// Red team 2: a cache folder swapped for a junction to outside between the look and
    /// the delete, over and over while clearing runs. Nothing outside may ever go.
    /// `ASOBIA_RACE_SECONDS` runs it longer.
    #[test]
    fn a_folder_swapped_for_a_link_while_clearing_loses_nothing_outside() {
        let seconds: u64 = std::env::var("ASOBIA_RACE_SECONDS")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(8);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("media").join("trailers");
        let outside = dir.path().join("precious");
        put(&outside.join("entry.json"), 5);
        fs::create_dir_all(&root).unwrap();
        let parked = root.join("parked");
        make_dir_link(&outside, &parked).unwrap();
        let (real, aside) = (root.join(ENTRY), root.join("aside"));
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
        let cache = MediaCache::new(dir.path(), Caps::default());
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut rounds = 0u64;
        while Instant::now() < deadline {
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
            }
            clear(&cache, IDLE);
            assert!(
                outside.join("entry.json").exists(),
                "a file outside the cache was deleted after {rounds} rounds"
            );
        }
        stop.store(true, Ordering::Relaxed);
        racer.join().unwrap();
        eprintln!("folder swap race: {rounds} rounds, nothing outside lost");
        assert!(rounds > 100, "too few rounds to mean anything: {rounds}");
    }
}
