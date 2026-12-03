//! `game.media`: a store picture (a screenshot or a movie's still) downloaded
//! by the daemon and handed to the window as a local file. The window opens
//! no connection and sends no URL: it names a picture by id, the daemon finds
//! the URL in the game's stored `appdetails` answer (`store/media_list.rs`).
//!
//! ```text
//! cache/steam-media/<appid>-<id>-<size>.<jpg|png|webp>   (id: s<n> or t<n>)
//!   hit  -> the path, no network (also while the network is switched off)
//!   miss -> the URL by id (https, Steam's picture hosts: PICTURE_HOSTS)
//!        -> streamed into <name>.draft (at most 300 KB for a thumb, 8 MB
//!           for a full picture), never through a link
//!        -> the first bytes must be JPEG, PNG or WebP, else it is thrown
//!           away: the extension comes from them, not from the URL
//!        -> renamed into place, the oldest files go past 256 MiB
//! ```
//!
//! **Limits.** At most [`MAX_ACTIVE`] downloads at once, the rest wait (a
//! page asks for a dozen thumbnails together); past [`MAX_WAITING`] waiting
//! the answer is `net.rate_limited`. Two asks for one picture make one
//! download. A failure is remembered for [`FAILED_FOR`], so a broken picture
//! is not asked again at once.
//!
//! **No way out of the folder.** `cache` and `steam-media` are looked at as
//! themselves, and nothing is read, written or deleted when either is a
//! link or junction. Files are deleted by handle ([`PlainDir`]), only those
//! with the daemon's own names; anything else in the folder is left alone
//! and not counted.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::plain_dir::{EntryKind, PlainDir};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::MediaSize;

use super::store::media_list::PictureId;
use crate::log::Log;

/// The folder of the pictures, under the data folder.
pub const FOLDER: [&str; 2] = ["cache", "steam-media"];

/// Downloads at once.
pub const MAX_ACTIVE: usize = 4;
/// Asks waiting for a place before the answer is `net.rate_limited`.
pub const MAX_WAITING: usize = 64;
/// How long a failed picture is not asked again.
pub const FAILED_FOR: Duration = Duration::from_secs(60);
/// A draft this old is a leftover of a download that died.
const STALE_DRAFT: Duration = Duration::from_secs(10 * 60);
/// The most failures remembered.
const MAX_FAILED: usize = 1024;

/// The sizes of the pictures and of their cache.
#[derive(Debug, Clone, Copy)]
pub struct PictureCaps {
    pub thumb_bytes: u64,
    pub full_bytes: u64,
    pub cache_bytes: u64,
}

impl Default for PictureCaps {
    fn default() -> Self {
        Self {
            thumb_bytes: 300 * 1024,
            full_bytes: 8 * 1024 * 1024,
            cache_bytes: 256 * 1024 * 1024,
        }
    }
}

/// What a picture's first bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Png,
    Webp,
}

const KINDS: [Kind; 3] = [Kind::Jpeg, Kind::Png, Kind::Webp];

impl Kind {
    fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
            Self::Webp => "webp",
        }
    }

    /// By magic bytes: JPEG `FF D8 FF`, PNG's eight bytes, WebP `RIFF` ..
    /// `WEBP`.
    fn of(head: &[u8]) -> Option<Self> {
        if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
            Some(Self::Webp)
        } else {
            None
        }
    }
}

/// The first bytes written through it are kept to look at.
struct Sniff<W: Write> {
    inner: W,
    head: Vec<u8>,
}

impl<W: Write> Write for Sniff<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let n = self.inner.write(buf)?;
        let room = 16usize.saturating_sub(self.head.len());
        self.head.extend_from_slice(&buf[..n.min(room)]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// The picture cache of one daemon run.
pub struct Pictures {
    dir: PathBuf,
    /// The data folder, for the handle-based opens.
    data_dir: PathBuf,
    fetch: Arc<dyn Fetch>,
    caps: PictureCaps,
    log: Arc<Log>,
    /// One lock per picture being downloaded.
    asking: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// (downloading now, waiting for a place).
    load: Mutex<(usize, usize)>,
    failed: Mutex<HashMap<String, Instant>>,
}

impl Pictures {
    pub fn new(fetch: Arc<dyn Fetch>, data_dir: &Path, caps: PictureCaps, log: Arc<Log>) -> Self {
        Self {
            dir: data_dir.join(FOLDER[0]).join(FOLDER[1]),
            data_dir: data_dir.to_path_buf(),
            fetch,
            caps,
            log,
            asking: Mutex::new(HashMap::new()),
            load: Mutex::new((0, 0)),
            failed: Mutex::new(HashMap::new()),
        }
    }

    fn cap_of(&self, size: MediaSize) -> u64 {
        match size {
            MediaSize::Thumb => self.caps.thumb_bytes,
            MediaSize::Full => self.caps.full_bytes,
        }
    }

    fn stem(appid: u32, id: PictureId, size: MediaSize) -> String {
        format!("{appid}-{}-{}", id.key(), size.as_str())
    }

    /// `cache` and `steam-media` as plain folders (made when `create`), a
    /// step at a time and never through a link.
    fn plain_folder(&self, create: bool) -> std::io::Result<()> {
        let mut path = self.data_dir.clone();
        for part in FOLDER {
            path.push(part);
            match std::fs::symlink_metadata(&path) {
                Ok(meta) if asobia_platform::links::is_plain_dir(&meta) => {}
                Ok(_) => return Err(std::io::Error::other("the cache folder is not plain")),
                Err(e) if create && e.kind() == std::io::ErrorKind::NotFound => {
                    // Not followed if a link appears meanwhile: create_dir fails on any name there.
                    std::fs::create_dir(&path)?;
                }
                Err(e) => return Err(e),
            }
        }
        Ok(())
    }

    /// The file of a picture already in the cache, looked at again (a plain
    /// file of a sane size whose first bytes are what its extension says).
    pub fn cached(&self, appid: u32, id: PictureId, size: MediaSize) -> Option<PathBuf> {
        self.plain_folder(false).ok()?;
        let stem = Self::stem(appid, id, size);
        KINDS.iter().find_map(|kind| {
            let path = self.dir.join(format!("{stem}.{}", kind.extension()));
            let meta = std::fs::symlink_metadata(&path).ok()?;
            let sane = asobia_platform::links::is_plain_file(&meta)
                && meta.len() > 0
                && meta.len() <= self.cap_of(size);
            let mut head = [0u8; 16];
            let read =
                std::io::Read::read(&mut std::fs::File::open(&path).ok()?, &mut head).ok()?;
            (sane && Kind::of(&head[..read]) == Some(*kind)).then_some(path)
        })
    }

    /// The picture, downloaded when it is not in the cache. `online` is asked
    /// after a failure: a failure while the switch is off is the switch's,
    /// not the picture's, and is not remembered.
    pub fn get(
        &self,
        appid: u32,
        id: PictureId,
        size: MediaSize,
        url: &HttpsUrl,
        online: &dyn Fn() -> bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PathBuf, RpcError> {
        if let Some(path) = self.cached(appid, id, size) {
            return Ok(path);
        }
        let key = Self::stem(appid, id, size);
        if self.recently_failed(&key) {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        let lock = {
            let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
            Arc::clone(asking.entry(key.clone()).or_default())
        };
        let result = hold(&lock, cancelled).and_then(|_this_one| {
            // Another ask may have downloaded it meanwhile.
            if let Some(path) = self.cached(appid, id, size) {
                return Ok(path);
            }
            let _place = self.place(cancelled)?;
            let result = self.download(&key, size, url);
            if let Err(why) = &result {
                self.log.line(&format!("picture: not kept: {why}"));
                if online() {
                    self.remember_failure(&key);
                }
            }
            result.map_err(|_| RpcError::new(codes::NET_UNAVAILABLE))
        });
        // The last one out takes the lock away (the map stays small).
        let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
        if asking.get(&key).is_some_and(|l| Arc::strong_count(l) == 2) {
            asking.remove(&key);
        }
        result
    }

    fn recently_failed(&self, key: &str) -> bool {
        let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
        match failed.get(key) {
            Some(at) if at.elapsed() < FAILED_FOR => true,
            Some(_) => {
                failed.remove(key);
                false
            }
            None => false,
        }
    }

    fn remember_failure(&self, key: &str) {
        let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
        if failed.len() >= MAX_FAILED {
            failed.clear();
        }
        failed.insert(key.to_owned(), Instant::now());
    }

    /// Waits for one of the [`MAX_ACTIVE`] places; `net.rate_limited` when
    /// too many wait already, `rpc.cancelled` when `cancelled` says so.
    fn place(&self, cancelled: &dyn Fn() -> bool) -> Result<Place<'_>, RpcError> {
        {
            let mut load = self.load.lock().unwrap_or_else(|p| p.into_inner());
            if load.0 < MAX_ACTIVE {
                load.0 += 1;
                return Ok(Place(&self.load));
            }
            if load.1 >= MAX_WAITING {
                return Err(RpcError::new(codes::NET_RATE_LIMITED));
            }
            load.1 += 1;
        }
        loop {
            let mut load = self.load.lock().unwrap_or_else(|p| p.into_inner());
            if load.0 < MAX_ACTIVE {
                load.0 += 1;
                load.1 -= 1;
                return Ok(Place(&self.load));
            }
            if cancelled() {
                load.1 -= 1;
                return Err(RpcError::cancelled());
            }
            drop(load);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Streams `url` into a draft, checks it and renames it into place.
    /// The error is a machine word for the log.
    fn download(
        &self,
        key: &str,
        size: MediaSize,
        url: &HttpsUrl,
    ) -> Result<PathBuf, &'static str> {
        self.plain_folder(true).map_err(|_| "media.root_link")?;
        let draft = self.dir.join(format!("{key}.draft"));
        // A leftover draft, even a hard link to another file, is taken away
        // first and never written through.
        match std::fs::remove_file(&draft) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err("media.io"),
            _ => {}
        }
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&draft)
            .map_err(|_| "media.io")?;
        let mut sink = Sniff {
            inner: file,
            head: Vec::new(),
        };
        let fetched = self.fetch.get_into(url, self.cap_of(size), &mut sink);
        let finished = fetched
            .map_err(|e| match e {
                NetError::TooLarge => "media.too_large",
                other => other.key(),
            })
            .and_then(|written| {
                let kind = Kind::of(&sink.head).ok_or("media.not_a_picture")?;
                (written > 0 && sink.inner.sync_all().is_ok())
                    .then_some(kind)
                    .ok_or("media.io")
            });
        drop(sink);
        let kind = match finished {
            Ok(kind) => kind,
            Err(why) => {
                let _ = std::fs::remove_file(&draft);
                return Err(why);
            }
        };
        let path = self.dir.join(format!("{key}.{}", kind.extension()));
        if std::fs::rename(&draft, &path).is_err() {
            let _ = std::fs::remove_file(&draft);
            return Err("media.io");
        }
        self.trim(Some(&path));
        Ok(path)
    }

    /// Takes the oldest of the daemon's picture files away until the folder
    /// holds at most the cap (never `keep`), and the drafts of downloads
    /// that died. Nothing is touched when the folder is a link.
    pub fn trim(&self, keep: Option<&Path>) {
        if self.plain_folder(false).is_err() {
            return;
        }
        let Ok(dir) = PlainDir::open_beneath(&self.data_dir, &FOLDER) else {
            return;
        };
        let Ok(entries) = dir.entries() else {
            return;
        };
        let keep_name = keep.and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let now = SystemTime::now();
        let mut files = Vec::new();
        for entry in entries.iter().filter(|e| e.kind == EntryKind::File) {
            if is_draft_name(&entry.name) {
                let old = entry
                    .modified
                    .and_then(|m| now.duration_since(m).ok())
                    .is_some_and(|age| age > STALE_DRAFT);
                if old {
                    let _ = dir.remove_file(&entry.name);
                }
            } else if is_picture_name(&entry.name) {
                files.push(entry);
            }
        }
        let mut total: u64 = files.iter().fold(0, |s, e| s.saturating_add(e.len));
        // Oldest first; a file with no time reads as the oldest.
        files.sort_by_key(|e| e.modified.unwrap_or(SystemTime::UNIX_EPOCH));
        for entry in files {
            if total <= self.caps.cache_bytes {
                break;
            }
            if Some(entry.name.as_str()) == keep_name {
                continue;
            }
            // In use by another program: stays, and still counts.
            if let Ok(freed) = dir.remove_file(&entry.name) {
                total = total.saturating_sub(freed);
            }
        }
    }
}

/// A place among the [`MAX_ACTIVE`], given back when dropped.
struct Place<'a>(&'a Mutex<(usize, usize)>);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        let mut load = self.0.lock().unwrap_or_else(|p| p.into_inner());
        load.0 = load.0.saturating_sub(1);
    }
}

fn hold<'a>(
    lock: &'a Mutex<()>,
    cancelled: &dyn Fn() -> bool,
) -> Result<std::sync::MutexGuard<'a, ()>, RpcError> {
    loop {
        match lock.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(std::sync::TryLockError::Poisoned(p)) => return Ok(p.into_inner()),
            Err(std::sync::TryLockError::WouldBlock) => {
                if cancelled() {
                    return Err(RpcError::cancelled());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }
}

fn is_draft_name(name: &str) -> bool {
    name.strip_suffix(".draft").is_some_and(is_stem)
}

fn is_picture_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| KINDS.iter().any(|k| k.extension() == ext) && is_stem(stem))
}

/// `<appid>-<s|t><n>-<thumb|full>`, the daemon's own file names.
fn is_stem(stem: &str) -> bool {
    let mut parts = stem.split('-');
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let id = parts
        .next()
        .zip(parts.next())
        .zip(parts.next())
        .filter(|_| parts.next().is_none());
    id.is_some_and(|((app, id), size)| {
        digits(app)
            && matches!(size, "thumb" | "full")
            && id.len() > 1
            && matches!(id.as_bytes()[0], b's' | b't')
            && digits(&id[1..])
    })
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    const JPEG: &[u8] = &[
        0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1, 2, 3,
    ];
    const PNG: &[u8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];

    fn webp() -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&[10, 0, 0, 0]);
        v.extend_from_slice(b"WEBPVP8 ");
        v
    }

    /// Answers by URL; counts the asks.
    #[derive(Default)]
    struct Cdn {
        files: Mutex<HashMap<String, Vec<u8>>>,
        asked: AtomicUsize,
        urls: Mutex<Vec<String>>,
    }

    impl Fetch for Cdn {
        fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            self.urls.lock().unwrap().push(url.as_str().to_owned());
            let body = self.files.lock().unwrap().get(url.as_str()).cloned();
            match body {
                Some(b) if b.len() as u64 > max => Err(NetError::TooLarge),
                Some(b) => Ok(b),
                None => Err(NetError::Status(404)),
            }
        }
    }

    const U1: &str = "https://shared.akamai.steamstatic.com/a/1.jpg";

    fn setup(caps: PictureCaps) -> (tempfile::TempDir, Arc<Cdn>, Pictures) {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(Cdn::default());
        let log = Arc::new(Log::open(dir.path(), false));
        let pictures = Pictures::new(cdn.clone(), dir.path(), caps, log);
        (dir, cdn, pictures)
    }

    fn url(raw: &str) -> HttpsUrl {
        HttpsUrl::new(raw, &["shared.akamai.steamstatic.com"]).unwrap()
    }

    fn get(p: &Pictures, n: u32, size: MediaSize, raw: &str) -> Result<PathBuf, RpcError> {
        p.get(
            7,
            PictureId::Screenshot(n),
            size,
            &url(raw),
            &|| true,
            &|| false,
        )
    }

    fn put(cdn: &Cdn, raw: &str, body: &[u8]) {
        cdn.files
            .lock()
            .unwrap()
            .insert(raw.to_owned(), body.to_vec());
    }

    #[test]
    fn a_picture_is_downloaded_once_and_then_served_from_the_cache() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let path = get(&p, 1, MediaSize::Thumb, U1).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), JPEG);
        assert_eq!(path, dir.path().join("cache/steam-media/7-s1-thumb.jpg"));
        assert_eq!(get(&p, 1, MediaSize::Thumb, U1).unwrap(), path);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // The other size is another file.
        put(&cdn, U1, PNG);
        let full = get(&p, 1, MediaSize::Full, U1).unwrap();
        assert!(
            full.to_str().unwrap().ends_with("7-s1-full.png"),
            "{full:?}"
        );
        // No draft is left, and the log names neither a game nor an address.
        let names: Vec<_> = std::fs::read_dir(dir.path().join("cache/steam-media"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert!(names.iter().all(|n| !n.ends_with(".draft")), "{names:?}");
    }

    #[test]
    fn jpeg_png_and_webp_are_known_by_their_first_bytes() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        for (n, body, ext) in [
            (1, JPEG.to_vec(), "jpg"),
            (2, PNG.to_vec(), "png"),
            (3, webp(), "webp"),
        ] {
            let raw = format!("https://shared.akamai.steamstatic.com/a/{n}.bin");
            put(&cdn, &raw, &body);
            // The URL says nothing: the bytes decide the extension.
            let path = get(&p, n, MediaSize::Thumb, &raw).unwrap();
            assert!(path.to_str().unwrap().ends_with(ext), "{path:?}");
        }
    }

    #[test]
    fn html_pretending_to_be_a_jpeg_is_thrown_away() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        for (n, body) in [
            (1, b"<html><script>x()</script></html>".to_vec()),
            (2, b"GIF89a....".to_vec()),
            (3, b"RIFF\0\0\0\0WAVEfmt ".to_vec()),
            (4, vec![0xFF, 0xD8]),
            (5, Vec::new()),
        ] {
            put(&cdn, U1, &body);
            let err = get(&p, n, MediaSize::Thumb, U1).unwrap_err();
            assert_eq!(err.kind, codes::NET_UNAVAILABLE.kind, "{n}");
        }
        let left: Vec<_> = std::fs::read_dir(dir.path().join("cache/steam-media"))
            .unwrap()
            .collect();
        assert!(left.is_empty(), "{left:?}");
    }

    #[test]
    fn a_picture_over_its_size_cap_is_not_kept() {
        let caps = PictureCaps {
            thumb_bytes: 100,
            full_bytes: 1000,
            cache_bytes: u64::MAX,
        };
        let (dir, cdn, p) = setup(caps);
        let mut big = JPEG.to_vec();
        big.resize(101, 0);
        put(&cdn, U1, &big);
        assert!(get(&p, 1, MediaSize::Thumb, U1).is_err());
        // The same bytes fit the full size.
        assert!(get(&p, 1, MediaSize::Full, U1).is_ok());
        big.resize(1001, 0);
        put(&cdn, U1, &big);
        assert!(get(&p, 2, MediaSize::Full, U1).is_err());
        let names: Vec<_> = std::fs::read_dir(dir.path().join("cache/steam-media"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["7-s1-full.jpg"]);
    }

    #[test]
    fn a_cached_file_that_grew_or_changed_is_not_trusted() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let path = get(&p, 1, MediaSize::Thumb, U1).unwrap();
        // Replaced by HTML: asked again, and the good file is back.
        std::fs::write(&path, b"<html>").unwrap();
        assert_eq!(
            p.cached(7, PictureId::Screenshot(1), MediaSize::Thumb),
            None
        );
        // A failure is remembered, but a good file would have been served.
        std::fs::remove_file(&path).unwrap();
        std::fs::write(&path, vec![0xFF; 400 * 1024]).unwrap();
        assert_eq!(
            p.cached(7, PictureId::Screenshot(1), MediaSize::Thumb),
            None
        );
        drop(dir);
    }

    #[test]
    fn a_failure_is_remembered_but_not_while_the_network_is_off() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let id = PictureId::Screenshot(1);
        let ask = |online: bool| {
            p.get(7, id, MediaSize::Thumb, &url(U1), &move || online, &|| {
                false
            })
        };
        // Nothing is planted: 404.
        assert!(ask(true).is_err());
        assert!(ask(true).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // Another picture, failing with the switch off: asked again later.
        let other = |n: u32, online: bool| {
            p.get(
                7,
                PictureId::Screenshot(n),
                MediaSize::Thumb,
                &url(U1),
                &move || online,
                &|| false,
            )
        };
        assert!(other(2, false).is_err());
        assert!(other(2, false).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 3);
    }

    #[test]
    fn the_oldest_files_go_past_the_cache_cap() {
        let caps = PictureCaps {
            thumb_bytes: 1000,
            full_bytes: 1000,
            cache_bytes: 250,
        };
        let (dir, cdn, p) = setup(caps);
        let mut body = JPEG.to_vec();
        body.resize(100, 0);
        put(&cdn, U1, &body);
        let folder = dir.path().join("cache/steam-media");
        let mut paths = Vec::new();
        for n in 1..=4 {
            paths.push(get(&p, n, MediaSize::Thumb, U1).unwrap());
            // Older mtimes for the earlier ones, whatever the clock's grain.
            let age = Duration::from_secs(1000 - u64::from(n) * 100);
            let file = std::fs::File::options()
                .write(true)
                .open(&paths[n as usize - 1])
                .unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        }
        // Folder ends within the cap, the newest is there, the oldest gone.
        assert!(paths[3].is_file());
        assert!(!paths[0].exists(), "the oldest stays");
        let total: u64 = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert!(total <= 250, "{total}");
    }

    #[test]
    fn trim_leaves_foreign_files_and_removes_only_stale_drafts() {
        let caps = PictureCaps {
            cache_bytes: 10,
            ..PictureCaps::default()
        };
        let (dir, _cdn, p) = setup(caps);
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("notes.txt"), vec![0u8; 100]).unwrap();
        std::fs::write(folder.join("7-s1-thumb.jpg.bak"), vec![0u8; 100]).unwrap();
        std::fs::write(folder.join("7-s1-thumb.draft"), b"fresh").unwrap();
        std::fs::write(folder.join("7-s2-thumb.draft"), b"stale").unwrap();
        std::fs::File::options()
            .write(true)
            .open(folder.join("7-s2-thumb.draft"))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        std::fs::write(folder.join("7-s3-thumb.jpg"), vec![0u8; 100]).unwrap();
        p.trim(None);
        assert!(folder.join("notes.txt").exists());
        assert!(folder.join("7-s1-thumb.jpg.bak").exists());
        assert!(folder.join("7-s1-thumb.draft").exists());
        assert!(!folder.join("7-s2-thumb.draft").exists());
        assert!(!folder.join("7-s3-thumb.jpg").exists());
    }

    #[test]
    fn a_leftover_draft_linked_to_another_file_is_not_written_through() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let other = dir.path().join("someone-elses.txt");
        std::fs::write(&other, "keep me").unwrap();
        std::fs::hard_link(&other, folder.join("7-s1-thumb.draft")).unwrap();
        assert!(get(&p, 1, MediaSize::Thumb, U1).is_ok());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
    }

    /// A junction on Windows, a symlink elsewhere (`make_dir_link`), so the
    /// test needs no OS `cfg` of its own (check-deps).
    #[test]
    fn a_cache_folder_that_is_a_link_is_not_written_into_or_read() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        asobia_platform::links::make_dir_link(
            elsewhere.path(),
            &dir.path().join("cache").join("steam-media"),
        )
        .unwrap();
        assert!(get(&p, 1, MediaSize::Thumb, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // A picture planted behind the link is not served either.
        std::fs::write(elsewhere.path().join("7-s1-thumb.jpg"), JPEG).unwrap();
        assert_eq!(
            p.cached(7, PictureId::Screenshot(1), MediaSize::Thumb),
            None
        );
        // And trimming does not delete through it.
        p.trim(None);
        assert!(elsewhere.path().join("7-s1-thumb.jpg").exists());
    }

    #[test]
    fn the_parent_folder_being_a_link_is_refused_too() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let elsewhere = tempfile::tempdir().unwrap();
        asobia_platform::links::make_dir_link(elsewhere.path(), &dir.path().join("cache")).unwrap();
        assert!(get(&p, 1, MediaSize::Thumb, U1).is_err());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_picture_file_that_is_a_link_is_not_served() {
        let (dir, _cdn, p) = setup(PictureCaps::default());
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let target = tempfile::tempdir().unwrap();
        std::fs::write(target.path().join("x.jpg"), JPEG).unwrap();
        // A folder named like a picture: not a plain file.
        std::fs::create_dir(folder.join("7-s1-thumb.jpg")).unwrap();
        assert_eq!(
            p.cached(7, PictureId::Screenshot(1), MediaSize::Thumb),
            None
        );
    }

    #[test]
    fn two_asks_for_one_picture_make_one_download() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        let p = Arc::new(p);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || get(&p, 1, MediaSize::Thumb, U1).is_ok())
            })
            .collect();
        assert!(handles.into_iter().all(|h| h.join().unwrap()));
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
    }

    #[test]
    fn a_cancelled_ask_stops_waiting() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, JPEG);
        // Every place taken, then an ask that is cancelled while it waits.
        p.load.lock().unwrap().0 = MAX_ACTIVE;
        let err = p
            .get(
                7,
                PictureId::Screenshot(1),
                MediaSize::Thumb,
                &url(U1),
                &|| true,
                &|| true,
            )
            .unwrap_err();
        assert_eq!(err.kind, codes::CANCELLED.kind);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
        // Too many waiting: rate limited.
        p.load.lock().unwrap().1 = MAX_WAITING;
        let err = p
            .get(
                7,
                PictureId::Screenshot(2),
                MediaSize::Thumb,
                &url(U1),
                &|| true,
                &|| false,
            )
            .unwrap_err();
        assert_eq!(err.kind, codes::NET_RATE_LIMITED.kind);
    }

    #[test]
    fn names_are_only_the_daemons_own() {
        for ok in ["7-s1-thumb.jpg", "10-t256-full.webp", "1-s0-full.png"] {
            assert!(is_picture_name(ok), "{ok}");
        }
        for bad in [
            "7-s1-thumb.gif",
            "7-s1-thumb",
            "x-s1-thumb.jpg",
            "7-m1-thumb.jpg",
            "7-s-thumb.jpg",
            "7-s1-big.jpg",
            "7-s1-thumb.jpg.bak",
            "../7-s1-thumb.jpg",
            "7-s1-thumb-x.jpg",
            ".jpg",
        ] {
            assert!(!is_picture_name(bad), "{bad}");
        }
        assert!(is_draft_name("7-s1-thumb.draft"));
        assert!(!is_draft_name("notes.draft"));
    }
}
