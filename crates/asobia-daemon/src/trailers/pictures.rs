//! `game.media`: a store picture (a screenshot or a movie's still) downloaded
//! by the daemon and handed to the window as a local file. The window opens
//! no connection and sends no URL: it names a picture by id, the daemon finds
//! the URL in the game's stored `appdetails` answer (`store/media_list.rs`).
//!
//! ```text
//! cache/steam-media/<appid>-<16 hex of the URL's BLAKE3>.<jpg|png>
//!   the URL comes from the stored answer by id (https, Steam's picture
//!   hosts: PICTURE_HOSTS), so a picture the store changed under the same id
//!   is another file, and one URL is one file whatever size was asked for
//!   hit  -> the path, no network
//!   miss -> streamed into <name>.draft (at most 300 KB for a thumb URL, 8 MB
//!           for a full one), never through a link
//!        -> the first bytes must be JPEG or PNG and the last ones the
//!           format's own ending (a cut picture is thrown away): the
//!           extension comes from the bytes, not from the URL. A WebP is
//!           refused too: the window's Qt has no WebP plugin, so it could
//!           not draw one (`packaging/qt-allowlist.txt`)
//!        -> renamed into place, the oldest files go past 256 MiB
//! ```
//!
//! **Limits.** At most [`MAX_ACTIVE`] downloads at once, the rest wait (a
//! page asks for a dozen thumbnails together). Every ask that misses the
//! cache counts as waiting from the start, also one that only waits for
//! another ask of the same picture: past [`MAX_WAITING`] the answer is
//! `net.rate_limited`, so a slow download cannot take all of a connection's
//! request slots. Two asks for one picture make one download. A failure of the
//! source (the network, a status, not a picture, cut short, too large) is
//! remembered for [`FAILED_FOR`] (or the steps of `with_failure_steps`, growing with each
//! failure in a row), so a broken picture is not asked again at
//! once, also by asks that were already waiting. A failure of this computer
//! (the cache folder, the disk) is not: nothing was asked of the store, and the
//! next ask tries again. A user's own "try again" (`game.media`'s `retry`,
//! protocol 1.9) forgets the failure of that picture, under the picture's own lock, so
//! asks that come together make one try; and only once per [`RETRY_EVERY`] for a picture
//! (a click at human speed always passes, a loop of them does not reach the CDN).
//!
//! **The folders are made by whoever comes first** (the author's run of
//! 04.12.2026: four downloads at once into a cache folder not there yet, and the
//! three that lost the race to make it failed). A folder another ask made
//! meanwhile is looked at again and taken when it is a plain folder.
//!
//! **No way out of the folder.** `cache` and `steam-media` are opened one by one by handle
//! ([`PlainDir`]), each refused when it is a link or junction, and every read, write, rename
//! and delete goes relative to that open folder: a folder swapped for a link after it was
//! opened is still the folder that was checked. A draft is made exclusively (a leftover one,
//! even a hard link, is taken away first) and renamed within the folder. Files are deleted
//! only with the daemon's own names; anything else in the folder is left alone and not
//! counted. A file in the cache is trusted only when it is a plain file of a sane size that
//! begins and ends as its format does.

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_platform::plain_dir::{EntryKind, PlainDir, PlainDirError};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::MediaSize;

use super::switch::Switch;
use crate::log::Log;

/// The folder of the pictures, under the data folder.
pub const FOLDER: [&str; 2] = ["cache", "steam-media"];

/// Downloads at once: as many as the window asks at once (six), so the mosaic's five
/// thumbnails come together (measured 04.12.2026: with four the fifth waited for one of the
/// others, some 300 ms more).
pub const MAX_ACTIVE: usize = 6;
/// Asks that wait (for a place or for another ask of the same picture)
/// before the answer is `net.rate_limited`. Under the 64 requests a
/// connection may run at once, so an ordinary call still gets a slot.
pub const MAX_WAITING: usize = 32;
/// How long a failed picture is not asked again.
pub const FAILED_FOR: Duration = Duration::from_secs(60);
/// The least time between two "try again"s that go to the network, per picture.
pub const RETRY_EVERY: Duration = Duration::from_secs(5);
/// A draft this old is a leftover of a download that died.
const STALE_DRAFT: Duration = Duration::from_secs(10 * 60);
/// The most failures remembered.
const MAX_FAILED: usize = 1024;
/// Less than this is no picture.
const MIN_BYTES: u64 = 24;
/// The hex digits of the URL's hash in a file name.
const HASH_CHARS: usize = 16;

/// Why a download did not keep its picture: a machine word for the log, and
/// whether the fault was this computer's (not remembered as the picture's).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct NotKept {
    key: &'static str,
    local: bool,
}

impl NotKept {
    const LINK: Self = Self {
        key: "media.root_link",
        local: true,
    };
    const IO: Self = Self {
        key: "media.io",
        local: true,
    };
    /// The caller's gate said no right before the request: nothing was asked, nothing failed.
    const GATE: Self = Self {
        key: "media.gated",
        local: true,
    };

    fn source(key: &'static str) -> Self {
        Self { key, local: false }
    }
}

/// The sizes of the pictures and of their cache.
#[derive(Debug, Clone, Copy)]
pub struct PictureCaps {
    pub thumb_bytes: u64,
    pub full_bytes: u64,
    pub cache_bytes: u64,
    /// The most pixels along either side, and in all, a picture may have once decoded, read
    /// from the file's own header (never from what a store says of it). 0: not checked
    /// (the pictures of `game.media`, which Steam's CDN sizes).
    pub max_side: u32,
    pub max_pixels: u64,
}

impl Default for PictureCaps {
    fn default() -> Self {
        Self {
            thumb_bytes: 300 * 1024,
            full_bytes: 8 * 1024 * 1024,
            cache_bytes: 256 * 1024 * 1024,
            max_side: 0,
            max_pixels: 0,
        }
    }
}

/// The width and height a picture's own header gives: JPEG's first start-of-frame
/// segment (found by walking the segments; its declared length must fit its components),
/// PNG's `IHDR` (length 13 and its CRC).
/// `None` when the header does not say, or says something that does not hold together:
/// such a picture is not taken where a size is checked.
fn image_size<R: Read + Seek>(kind: Kind, file: &mut R, len: u64) -> Option<(u32, u32)> {
    match kind {
        Kind::Png => png_size(file, len),
        Kind::Jpeg => jpeg_size(file, len),
    }
}

fn jpeg_size<R: Read + Seek>(file: &mut R, len: u64) -> Option<(u32, u32)> {
    let mut at = 2u64;
    // The frame's size and component count, once its segment is read.
    let mut frame: Option<((u32, u32), u64)> = None;
    for _ in 0..MAX_JPEG_SEGMENTS {
        let mut head = [0u8; 4];
        if at + 4 > len
            || file.seek(SeekFrom::Start(at)).is_err()
            || file.read_exact(&mut head).is_err()
            || head[0] != 0xFF
        {
            return None;
        }
        let marker = head[1];
        let size = u64::from(u16::from_be_bytes([head[2], head[3]]));
        if size < 2 || at + 2 + size > len {
            return None;
        }
        // A start of frame: C0..CF but the tables (C4, C8, CC).
        if (0xC0..=0xCF).contains(&marker) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
            if frame.is_some() {
                return None;
            }
            // precision, height, width, component count, then 3 bytes a component.
            let mut data = [0u8; 6];
            if size < 8 || file.read_exact(&mut data).is_err() {
                return None;
            }
            let components = u64::from(data[5]);
            if !(1..=4).contains(&components)
                || size != 8 + 3 * components
                || !(2..=16).contains(&data[0])
            {
                return None;
            }
            let h = u32::from(u16::from_be_bytes([data[1], data[2]]));
            let w = u32::from(u16::from_be_bytes([data[3], data[4]]));
            frame = Some(((w, h), components));
        } else if marker == 0xDA {
            // The scan: after the frame, with a length that fits the components it names
            // (2 for the length, 1 for their count, 2 for each, 3 for the spectrum).
            let ((w, h), components) = frame?;
            let mut count = [0u8; 1];
            file.read_exact(&mut count).ok()?;
            let named = u64::from(count[0]);
            return ((1..=components).contains(&named) && size == 6 + 2 * named).then_some((w, h));
        }
        at += 2 + size;
    }
    None
}

fn png_size<R: Read + Seek>(file: &mut R, len: u64) -> Option<(u32, u32)> {
    let mut head = [0u8; 33];
    if len < 33 {
        return None;
    }
    file.seek(SeekFrom::Start(0)).ok()?;
    file.read_exact(&mut head).ok()?;
    let declared = u32::from_be_bytes(head[8..12].try_into().ok()?);
    let crc = u32::from_be_bytes(head[29..33].try_into().ok()?);
    // The header chunk is 13 bytes, named `IHDR`, and its CRC (over the name and the data)
    // holds: a file that was cut and glued, or made up, does not say its size by luck.
    if declared != 13 || &head[12..16] != b"IHDR" || crc32(&head[12..29]) != crc {
        return None;
    }
    // And there is image data: a chunk `IDAT` before the end (chunk headers only, a few).
    let mut at = 33u64;
    let mut has_data = false;
    for _ in 0..MAX_PNG_CHUNKS {
        let mut chunk = [0u8; 8];
        if at + 8 > len
            || file.seek(SeekFrom::Start(at)).is_err()
            || file.read_exact(&mut chunk).is_err()
        {
            break;
        }
        let size = u64::from(u32::from_be_bytes(chunk[..4].try_into().ok()?));
        // The chunk, its CRC and the next header all lie inside the file.
        if at + 12 + size > len {
            return None;
        }
        match &chunk[4..8] {
            b"IDAT" => {
                has_data = true;
                break;
            }
            b"IEND" => break,
            _ => {}
        }
        at += 12 + size;
    }
    if !has_data {
        return None;
    }
    let w = u32::from_be_bytes(head[16..20].try_into().ok()?);
    let h = u32::from_be_bytes(head[20..24].try_into().ok()?);
    Some((w, h))
}

/// The most PNG chunks walked looking for the first image data.
const MAX_PNG_CHUNKS: usize = 64;

/// CRC-32 as PNG uses it (the reflected polynomial `EDB88320`).
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Whether a size is within the caps (0 caps: anything goes; a size of 0: never).
fn size_ok(caps: &PictureCaps, size: Option<(u32, u32)>) -> bool {
    if caps.max_side == 0 && caps.max_pixels == 0 {
        return true;
    }
    let Some((w, h)) = size else {
        return false;
    };
    w > 0
        && h > 0
        && w <= caps.max_side
        && h <= caps.max_side
        && u64::from(w) * u64::from(h) <= caps.max_pixels
}

/// What one file of the cache is, when it is a whole picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    Good,
    /// Whole, but over the size rule (`PictureCaps::max_side`, `max_pixels`).
    TooBig,
}

/// What a picture's first bytes say it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Png,
}

/// The formats kept: the ones the window's Qt draws (its image plugins are `qjpeg`, PNG
/// built in, `qgif`, `qico` and `qsvg`; there is no WebP plugin).
const KINDS: [Kind; 2] = [Kind::Jpeg, Kind::Png];

/// The extension a WebP had in the cache of an older daemon, which kept them: such a file
/// is never served (the window cannot draw it) and the trim takes it away.
const OLD_WEBP: &str = "webp";

/// Whether the first bytes are a WebP's: `RIFF` .. `WEBP`.
fn is_webp(head: &[u8]) -> bool {
    head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP"
}

/// PNG's last chunk: length 0, `IEND`, its CRC.
const PNG_END: [u8; 12] = [0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82];

impl Kind {
    fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::Png => "png",
        }
    }

    /// By magic bytes: JPEG `FF D8 FF`, PNG's eight bytes. Anything else (a WebP
    /// too, see [`is_webp`]) is no picture the window can draw.
    fn of(head: &[u8]) -> Option<Self> {
        if head.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some(Self::Jpeg)
        } else if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            Some(Self::Png)
        } else {
            None
        }
    }

    /// Whether the picture ends the way its format does: JPEG with `FF D9`
    /// (zero padding after it allowed), PNG with its `IEND` chunk.
    fn complete(self, tail: &[u8], written: u64) -> bool {
        if written < MIN_BYTES {
            return false;
        }
        match self {
            Self::Jpeg => {
                let end = tail.iter().rposition(|b| *b != 0).map_or(0, |i| i + 1);
                tail[..end].ends_with(&[0xFF, 0xD9])
            }
            Self::Png => tail.ends_with(&PNG_END),
        }
    }
}

/// Whether a JPEG's outer structure is sound: after the start marker come marker segments
/// (each `FF xx` and a length that covers itself) until the first start of scan, and every
/// segment ends inside the file. A cut right after the end of an EXIF thumbnail (which is a
/// JPEG of its own inside an APP1 segment, with its own `FF D9`) stops inside that
/// segment, or before any scan, and fails here; the last two bytes alone could not tell.
/// At most [`MAX_JPEG_SEGMENTS`] segments are walked.
fn jpeg_structure_ok<R: Read + Seek>(file: &mut R, len: u64) -> bool {
    let mut at = 2u64;
    for _ in 0..MAX_JPEG_SEGMENTS {
        let mut marker = [0u8; 2];
        if at + 2 > len
            || file.seek(SeekFrom::Start(at)).is_err()
            || file.read_exact(&mut marker).is_err()
            || marker[0] != 0xFF
        {
            return false;
        }
        match marker[1] {
            // The start of the scan: the picture's data follows (its end is the tail's).
            0xDA => return at + 2 < len,
            // The end before any scan, a stray start or a marker without a length.
            0xD8 | 0xD9 | 0x01 | 0xD0..=0xD7 | 0xFF | 0x00 => return false,
            _ => {}
        }
        let mut size = [0u8; 2];
        if file.read_exact(&mut size).is_err() {
            return false;
        }
        let size = u64::from(u16::from_be_bytes(size));
        if size < 2 {
            return false;
        }
        at += 2 + size;
        if at > len {
            return false;
        }
    }
    false
}

/// The most marker segments walked before a picture's first scan.
const MAX_JPEG_SEGMENTS: usize = 256;

/// The first and the last bytes written through it are kept to look at. Once the first
/// [`Sniff::DECIDE`] bytes are known and are no picture the window can draw (a WebP, a page
/// of text), it takes nothing more: the download ends at its first piece instead of running
/// to its end only to be thrown away (review: a WebP of up to 8 MiB came again and again).
struct Sniff<W: Write> {
    inner: W,
    head: Vec<u8>,
    tail: Vec<u8>,
    /// Why it stopped taking bytes: the machine word of the source's failure.
    refused: Option<&'static str>,
}

impl<W: Write> Sniff<W> {
    const HEAD: usize = 16;
    const TAIL: usize = 32;
    /// Enough to tell a JPEG (3 bytes), a PNG (8) and a WebP (12) apart.
    const DECIDE: usize = 12;

    fn new(inner: W) -> Self {
        Self {
            inner,
            head: Vec::new(),
            tail: Vec::new(),
            refused: None,
        }
    }
}

/// Why the first bytes of a body are no picture the window draws, once there are at least
/// [`Sniff::DECIDE`] of them (or the body is over): `None` while they could still be one.
fn undrawable(head: &[u8], whole: bool) -> Option<&'static str> {
    if (head.len() < Sniff::<Vec<u8>>::DECIDE && !whole) || Kind::of(head).is_some() {
        return None;
    }
    Some(if is_webp(head) {
        // A picture, but none the window can draw: the same address would give the same
        // again, so it is remembered as the source's failure.
        "media.not_drawable"
    } else {
        "media.not_a_picture"
    })
}

impl<W: Write> Write for Sniff<W> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.refused.is_none() && self.head.len() < Self::HEAD {
            let mut first = self.head.clone();
            first.extend_from_slice(&buf[..buf.len().min(Self::HEAD - self.head.len())]);
            self.refused = undrawable(&first, false);
        }
        if self.refused.is_some() {
            return Err(std::io::Error::other("no picture the window draws"));
        }
        let n = self.inner.write(buf)?;
        let seen = &buf[..n];
        let room = Self::HEAD.saturating_sub(self.head.len());
        self.head.extend_from_slice(&seen[..n.min(room)]);
        self.tail.extend_from_slice(seen);
        if self.tail.len() > Self::TAIL {
            self.tail.drain(..self.tail.len() - Self::TAIL);
        }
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
    /// The cache folder's names under the data folder: [`FOLDER`] for Steam's
    /// pictures, `cache/store-media/<provider>` for a provider's.
    folder_parts: Vec<String>,
    fetch: Arc<dyn Fetch>,
    caps: PictureCaps,
    log: Arc<Log>,
    /// One lock per picture being downloaded.
    asking: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// (downloading now, waiting).
    load: Mutex<(usize, usize)>,
    /// Pictures that failed: when, and how many times in a row (the wait grows with it).
    failed: Mutex<HashMap<String, (Instant, usize)>>,
    /// How long a failed picture is not asked again: one entry per strike, the last one
    /// repeats. `[FAILED_FOR]` for the pictures of `game.media`.
    fail_steps: Vec<Duration>,
    /// File stems the trim must keep (the pictures a pass is working on).
    pinned: Mutex<std::collections::HashSet<String>>,
    /// Files the trim has taken away.
    evicted: std::sync::atomic::AtomicU64,
    /// When each picture's last "try again" went out.
    retried: Mutex<HashMap<String, Instant>>,
    /// See [`RETRY_EVERY`] (tests shorten it).
    retry_every: Duration,
    /// Two trims at once would both count the same overage.
    trimming: Mutex<()>,
    /// The network switch the fetcher is behind: a picture is put in place only under the
    /// token its download started with (`switch.rs`). `None`: no switch (tests).
    switch: Option<Arc<Switch>>,
}

impl Pictures {
    pub fn new(fetch: Arc<dyn Fetch>, data_dir: &Path, caps: PictureCaps, log: Arc<Log>) -> Self {
        Self::in_folder(fetch, data_dir, &FOLDER, caps, log)
    }

    /// The same cache in another folder under the data folder (`parts`: plain folder names,
    /// the caller's to check). The store media of a provider (`store_media.rs`) uses one.
    pub fn in_folder(
        fetch: Arc<dyn Fetch>,
        data_dir: &Path,
        parts: &[&str],
        caps: PictureCaps,
        log: Arc<Log>,
    ) -> Self {
        let mut dir = data_dir.to_path_buf();
        dir.extend(parts);
        Self {
            dir,
            data_dir: data_dir.to_path_buf(),
            folder_parts: parts.iter().map(|p| (*p).to_owned()).collect(),
            fetch,
            caps,
            log,
            asking: Mutex::new(HashMap::new()),
            load: Mutex::new((0, 0)),
            failed: Mutex::new(HashMap::new()),
            fail_steps: vec![FAILED_FOR],
            pinned: Mutex::new(std::collections::HashSet::new()),
            evicted: std::sync::atomic::AtomicU64::new(0),
            retried: Mutex::new(HashMap::new()),
            retry_every: RETRY_EVERY,
            trimming: Mutex::new(()),
            switch: None,
        }
    }

    fn cap_of(&self, role: MediaSize) -> u64 {
        match role {
            MediaSize::Thumb => self.caps.thumb_bytes,
            MediaSize::Full => self.caps.full_bytes,
        }
    }

    /// The network switch the fetcher is behind: what a download brings is put in place only
    /// when the switch stayed on and untouched since it started.
    pub fn with_switch(mut self, switch: Arc<Switch>) -> Self {
        self.switch = Some(switch);
        self
    }

    /// How long a failed picture waits before it is asked again: `steps[n]` after the
    /// n+1st failure in a row, the last step for every one after. At least one step.
    pub fn with_failure_steps(mut self, steps: &[Duration]) -> Self {
        if !steps.is_empty() {
            self.fail_steps = steps.to_vec();
        }
        self
    }

    /// How many files the trim has taken away since this loader began: a caller that sees it
    /// move knows what it showed may be gone.
    pub fn evicted(&self) -> u64 {
        self.evicted.load(std::sync::atomic::Ordering::Acquire)
    }

    /// The pictures (by [`Pictures::stem`]) the trim keeps whatever the cache's size says:
    /// the set a pass is working on. Replaces the last set; an empty one frees them.
    pub fn pin(&self, stems: std::collections::HashSet<String>) {
        *self.pinned.lock().unwrap_or_else(|p| p.into_inner()) = stems;
    }

    /// Whether the trim keeps the file named by `stem` (tests).
    #[cfg(test)]
    pub fn is_pinned(&self, stem: &str) -> bool {
        self.pinned
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(stem)
    }

    /// Keeps one more picture from the trim (a hero a pass has just taken in).
    pub fn pin_add(&self, stem: String) {
        self.pinned
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .insert(stem);
    }

    /// The size on disk of the picture at `url` when it is in the cache.
    pub fn cached_len(&self, appid: u32, url: &HttpsUrl, role: MediaSize) -> Option<u64> {
        self.cached(appid, url, role)
            .and_then(|p| std::fs::metadata(p).ok())
            .map(|m| m.len())
    }

    /// `<appid>-<16 hex of the URL's hash>`: the same URL is the same file.
    pub fn stem(appid: u32, url: &HttpsUrl) -> String {
        let hash = blake3::hash(url.as_str().as_bytes()).to_hex();
        format!("{appid}-{}", &hash.as_str()[..HASH_CHARS])
    }

    /// `cache` and `steam-media` as plain folders (made when `create`), opened a step at a
    /// time by handle and never through a link. Everything that reads or writes in the cache
    /// goes through the handle returned, so the files are in the folder that was checked, also
    /// when its path is swapped for a link meanwhile. A folder that another ask made between
    /// the look and the make (they race the first time) is taken when it is plain.
    fn folder(&self, create: bool) -> Result<PlainDir, NotKept> {
        let parts: Vec<&str> = self.folder_parts.iter().map(String::as_str).collect();
        let opened = if create {
            PlainDir::create_beneath(&self.data_dir, &parts)
        } else {
            PlainDir::open_beneath(&self.data_dir, &parts)
        };
        opened.map_err(|e| match e {
            PlainDirError::Link | PlainDirError::WrongKind => NotKept::LINK,
            _ => NotKept::IO,
        })
    }

    /// Whether a "try again" of the picture `key` may go to the network now: the first one,
    /// or one [`Pictures::retry_every`] after the last that did. Called under the picture's lock.
    fn retry_allowed(&self, key: &str) -> bool {
        let mut retried = self.retried.lock().unwrap_or_else(|p| p.into_inner());
        if retried
            .get(key)
            .is_some_and(|at| at.elapsed() < self.retry_every)
        {
            return false;
        }
        if retried.len() >= MAX_FAILED {
            retried.clear();
        }
        retried.insert(key.to_owned(), Instant::now());
        true
    }

    /// The file of the picture at `url` when it is in the cache, looked at
    /// again: a plain file (looked at without following, and opened only
    /// then) of a sane size whose first bytes are what its extension says.
    /// `role` is the size the URL is for (it sets the size cap).
    pub fn cached(&self, appid: u32, url: &HttpsUrl, role: MediaSize) -> Option<PathBuf> {
        let dir = self.folder(false).ok()?;
        let stem = Self::stem(appid, url);
        KINDS.iter().find_map(|kind| {
            let name = format!("{stem}.{}", kind.extension());
            match self.look(&dir, &name, *kind, role) {
                Some(Look::Good) => Some(self.dir.join(&name)),
                _ => None,
            }
        })
    }

    /// The width and height the picture of `url` in the cache has by its own header (the
    /// store page's logo, which must not be about square: `epic/page.rs`); `None` when it is
    /// not in the cache whole, or its header does not say. Never touches the network.
    pub fn cached_size(&self, appid: u32, url: &HttpsUrl, role: MediaSize) -> Option<(u32, u32)> {
        let dir = self.folder(false).ok()?;
        let stem = Self::stem(appid, url);
        KINDS.iter().find_map(|kind| {
            let name = format!("{stem}.{}", kind.extension());
            if self.look(&dir, &name, *kind, role) != Some(Look::Good) {
                return None;
            }
            let mut file = dir.open_file(&name).ok()?;
            let len = file.metadata().ok()?.len();
            image_size(*kind, &mut file, len)
        })
    }

    /// What one file of the cache is, looked at through a handle opened for the purpose:
    /// `None` when it is not there, not a plain file, or not a whole picture of its name's
    /// format; [`Look::TooBig`] when it is a whole picture over the size rule.
    fn look(&self, dir: &PlainDir, name: &str, kind: Kind, role: MediaSize) -> Option<Look> {
        // Opened by handle, and only when it is a plain file: a link would reach
        // outside, a pipe would block.
        let mut file = dir.open_file(name).ok()?;
        let len = file.metadata().ok()?.len();
        if len < MIN_BYTES || len > self.cap_of(role) {
            return None;
        }
        let mut head = [0u8; Sniff::<Vec<u8>>::HEAD];
        let read = file.read(&mut head).ok()?;
        if Kind::of(&head[..read]) != Some(kind) {
            return None;
        }
        // The end too: a file cut short (a crash, a full disk, a copy) is not a picture.
        let tail_len = len.min(Sniff::<Vec<u8>>::TAIL as u64);
        file.seek(SeekFrom::End(-(tail_len as i64))).ok()?;
        let mut tail = vec![0u8; tail_len as usize];
        file.read_exact(&mut tail).ok()?;
        if !kind.complete(&tail, len) {
            return None;
        }
        if kind == Kind::Jpeg && !jpeg_structure_ok(&mut file, len) {
            return None;
        }
        // The same size rule as at the download, by the handle already open: a file that came
        // into the cache another way (an older run, a copy) is judged the same.
        if !size_ok(&self.caps, image_size(kind, &mut file, len)) {
            return Some(Look::TooBig);
        }
        Some(Look::Good)
    }

    /// Takes away the file of `url` that the size rule refuses, if there is one, so its place
    /// is free. Only under the URL's own lock and after a second look (a reader that found
    /// it refused a moment ago may meet the fresh replacement another ask has put there
    /// since): never from [`Pictures::cached`], which only looks.
    fn discard_too_big(&self, appid: u32, url: &HttpsUrl, role: MediaSize) {
        let Ok(dir) = self.folder(false) else {
            return;
        };
        let stem = Self::stem(appid, url);
        for kind in KINDS {
            let name = format!("{stem}.{}", kind.extension());
            if self.look(&dir, &name, kind, role) == Some(Look::TooBig) {
                let _ = dir.remove_file(&name);
            }
        }
    }

    /// The picture at `url`, downloaded when it is not in the cache. `retry`: the user's own
    /// "try again", which forgets a remembered failure once per [`RETRY_EVERY`]. `online`
    /// is asked after a failure: a failure while the switch is off is the
    /// switch's, not the picture's, and is not remembered.
    pub fn get(
        &self,
        appid: u32,
        url: &HttpsUrl,
        role: MediaSize,
        retry: bool,
        online: &dyn Fn() -> bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PathBuf, RpcError> {
        self.get_with(appid, url, role, retry, online, cancelled, &|| true)
    }

    /// [`Pictures::get`], asking `gate` right before the request goes out: after the cache,
    /// the failures and the wait for a place are all behind it, so what `gate` counts (a
    /// pass's budget) is only ever a real request. A `false` is `net.unavailable`, and no
    /// failure is remembered of the picture.
    #[expect(
        clippy::too_many_arguments,
        reason = "`get`'s own list and one gate; a struct would only move it"
    )]
    pub fn get_with(
        &self,
        appid: u32,
        url: &HttpsUrl,
        role: MediaSize,
        retry: bool,
        online: &dyn Fn() -> bool,
        cancelled: &dyn Fn() -> bool,
        gate: &dyn Fn() -> bool,
    ) -> Result<PathBuf, RpcError> {
        if let Some(path) = self.cached(appid, url, role) {
            return Ok(path);
        }
        let key = Self::stem(appid, url);
        // A size failure is about the limit asked with: the same URL asked for in the
        // other size (a thumbnail's, a full one's) is another matter.
        let size_key = format!("{key}@{}", self.cap_of(role));
        let blocked = || self.recently_failed(&key) || self.recently_failed(&size_key);
        // A retry is decided under the lock below, where asks that came together are in line.
        if !retry && blocked() {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        let asked = Instant::now();
        // Waiting counts from here, also while another ask holds this picture.
        let mut ticket = self.queue()?;
        let lock = {
            let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
            Arc::clone(asking.entry(key.clone()).or_default())
        };
        let result = hold(&lock, cancelled).and_then(|_this_one| {
            // Another ask may have downloaded it, or failed to, meanwhile.
            if let Some(path) = self.cached(appid, url, role) {
                return Ok(path);
            }
            if retry && online() && self.retry_allowed(&key) {
                let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
                failed.remove(&key);
                failed.remove(&size_key);
            }
            if blocked() {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            self.discard_too_big(appid, url, role);
            ticket.start(cancelled)?;
            let waited = asked.elapsed();
            let started = Instant::now();
            let result = self.download(&key, role, url, gate);
            if let Ok((path, _)) = &result {
                // A success ends a run of failures: the next one starts the waits over, and
                // the "too large" of every limit the file fits (it was no larger than that).
                let size = std::fs::metadata(path).map_or(0, |m| m.len());
                let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
                failed.remove(&key);
                for cap in [self.caps.thumb_bytes, self.caps.full_bytes] {
                    if size <= cap {
                        failed.remove(&format!("{key}@{cap}"));
                    }
                }
            }
            match &result {
                // One line per picture, in numbers only: how long it took, and how long it
                // waited for a place first (the author's "why are the screenshots slow?").
                Ok((_, bytes)) => self.log.line(&format!(
                    "picture: kept, {}, {} KB in {} ms, waited {} ms",
                    role.as_str(),
                    bytes.div_ceil(1024),
                    started.elapsed().as_millis(),
                    waited.as_millis()
                )),
                Err(why) => {
                    if why.key != NotKept::GATE.key {
                        self.log.line(&format!("picture: not kept: {}", why.key));
                    }
                    // The switch's refusal and this computer's own trouble are not the picture's.
                    if online() && !why.local {
                        // Too large for this limit: a fact about the limit, not the URL.
                        let at = if why.key == "media.too_large" {
                            &size_key
                        } else {
                            &key
                        };
                        self.remember_failure(at);
                    }
                }
            }
            result
                .map(|(path, _)| path)
                .map_err(|_| RpcError::new(codes::NET_UNAVAILABLE))
        });
        drop(ticket);
        // The last one out takes the lock away (the map stays small).
        drop(lock);
        let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
        if asking.get(&key).is_some_and(|l| Arc::strong_count(l) == 1) {
            asking.remove(&key);
        }
        result
    }

    /// Whether the picture waits out a failure now (of the URL, or of its size at `role`'s
    /// limit): asked for now without a retry, it would not go out.
    pub fn is_failing(&self, appid: u32, url: &HttpsUrl, role: MediaSize) -> bool {
        let key = Self::stem(appid, url);
        self.recently_failed(&key) || self.recently_failed(&format!("{key}@{}", self.cap_of(role)))
    }

    fn recently_failed(&self, key: &str) -> bool {
        let failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
        failed
            .get(key)
            .is_some_and(|(at, strikes)| at.elapsed() < self.wait_after(*strikes))
    }

    /// The wait after `strikes` failures in a row.
    fn wait_after(&self, strikes: usize) -> Duration {
        let at = strikes.saturating_sub(1).min(self.fail_steps.len() - 1);
        self.fail_steps[at]
    }

    /// Notes a failure. The table keeps at most [`MAX_FAILED`] pictures: a new one past
    /// that takes the place of the one that failed longest ago, only that one.
    fn remember_failure(&self, key: &str) {
        let mut failed = self.failed.lock().unwrap_or_else(|p| p.into_inner());
        let strikes = failed.get(key).map_or(0, |(_, n)| *n);
        if strikes == 0 && failed.len() >= MAX_FAILED {
            let oldest = failed
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                failed.remove(&oldest);
            }
        }
        failed.insert(key.to_owned(), (Instant::now(), strikes.saturating_add(1)));
    }

    /// Counts an ask as waiting; `net.rate_limited` when [`MAX_WAITING`]
    /// already wait.
    fn queue(&self) -> Result<Ticket<'_>, RpcError> {
        let mut load = self.load.lock().unwrap_or_else(|p| p.into_inner());
        if load.1 >= MAX_WAITING {
            return Err(RpcError::new(codes::NET_RATE_LIMITED));
        }
        load.1 += 1;
        Ok(Ticket {
            load: &self.load,
            state: Waiting::Yes,
        })
    }

    /// Streams `url` into a draft, checks it and renames it into place.
    /// The error is a machine word for the log.
    /// The file and its size in bytes.
    fn download(
        &self,
        key: &str,
        role: MediaSize,
        url: &HttpsUrl,
        gate: &dyn Fn() -> bool,
    ) -> Result<(PathBuf, u64), NotKept> {
        // The switch's state the download starts in: what it brings is put in place under it.
        let token = match self.switch.as_ref().map(|s| s.token()) {
            Some(None) => return Err(NotKept::GATE),
            Some(Some(token)) => Some(token),
            None => None,
        };
        let dir = self.folder(true)?;
        let draft = format!("{key}.draft");
        // A leftover draft, even a hard link to another file, is taken away first, and the
        // new one is made exclusively, relative to the folder that was checked: never written
        // through a link, never into another folder than this one.
        match dir.remove_file(&draft) {
            Ok(_) | Err(PlainDirError::NotFound) => {}
            Err(_) => return Err(NotKept::IO),
        }
        let file = dir.create_new_file(&draft).map_err(|_| NotKept::IO)?;
        // The draft is ready: the last look before the request, for whoever counts requests
        // (a pass's budget). A fault of this computer before here cost nobody a request.
        if !gate() {
            drop(file);
            let _ = dir.remove_file(&draft);
            return Err(NotKept::GATE);
        }
        let mut sink = Sniff::new(file);
        let fetched = self.fetch.get_into(url, self.cap_of(role), &mut sink);
        let refused = sink.refused;
        let finished = fetched
            .map_err(|e| match e {
                NetError::TooLarge => NotKept::source("media.too_large"),
                // The first bytes were no picture the window draws (the source's), else the
                // disk said no: this computer's trouble, not the source's.
                NetError::Sink => refused.map_or(NotKept::IO, NotKept::source),
                // The network switch refused it or was turned under it: nothing failed.
                NetError::SwitchedOff => NotKept::GATE,
                other => NotKept::source(other.key()),
            })
            .and_then(|written| {
                // A body shorter than `Sniff::DECIDE` was never judged on the way.
                let kind = Kind::of(&sink.head).ok_or(NotKept::source(
                    undrawable(&sink.head, true).unwrap_or("media.not_a_picture"),
                ))?;
                if !kind.complete(&sink.tail, written) {
                    return Err(NotKept::source("media.cut_short"));
                }
                sink.inner
                    .sync_all()
                    .map(|()| (kind, written))
                    .map_err(|_| NotKept::IO)
            });
        drop(sink);
        let (kind, written) = match finished {
            Ok(done) => done,
            Err(why) => {
                let _ = dir.remove_file(&draft);
                return Err(why);
            }
        };
        // A JPEG's segments must add up too (see `jpeg_structure_ok`).
        if kind == Kind::Jpeg
            && !dir
                .open_file(&draft)
                .is_ok_and(|mut f| jpeg_structure_ok(&mut f, written))
        {
            let _ = dir.remove_file(&draft);
            return Err(NotKept::source("media.cut_short"));
        }
        // The size the file's own header gives, where a size is asked for.
        if !size_ok(
            &self.caps,
            dir.open_file(&draft)
                .ok()
                .and_then(|mut f| image_size(kind, &mut f, written)),
        ) {
            let _ = dir.remove_file(&draft);
            return Err(NotKept::source("media.too_many_pixels"));
        }
        let name = format!("{key}.{}", kind.extension());
        // Put in place only when the switch stayed on and untouched (a turn waits for the
        // rename; one that came first refuses it: Codex review).
        let renamed = match (self.switch.as_ref(), token) {
            (Some(switch), Some(token)) => switch
                .publish(token, || dir.rename_file(&draft, &name))
                .ok_or(NotKept::GATE),
            _ => Ok(dir.rename_file(&draft, &name)),
        };
        match renamed {
            Ok(Ok(())) => {}
            Ok(Err(_)) => {
                let _ = dir.remove_file(&draft);
                return Err(NotKept::IO);
            }
            Err(why) => {
                let _ = dir.remove_file(&draft);
                return Err(why);
            }
        }
        let path = self.dir.join(&name);
        self.trim(Some(&path));
        Ok((path, written))
    }

    /// Takes away the WebP files an older daemon kept here (never served: the window cannot
    /// draw them) without waiting for a download's trim, so a folder no download fills again
    /// (the network off, a store not served this run) is cleaned too. Nothing is touched when
    /// the folder is a link; a file another program holds stays until the next time.
    pub fn drop_old_webp(&self) {
        let _alone = self.trimming.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(dir) = self.folder(false) else {
            return;
        };
        let Ok(entries) = dir.entries() else {
            return;
        };
        for entry in entries
            .iter()
            .filter(|e| e.kind == EntryKind::File && is_old_webp_name(&e.name))
        {
            let _ = dir.remove_file(&entry.name);
        }
    }

    /// Takes the oldest of the daemon's picture files away until the folder
    /// holds at most the cap (never `keep`), and the drafts of downloads
    /// that died. One trim at a time. Nothing is touched when the folder is a
    /// link.
    pub fn trim(&self, keep: Option<&Path>) {
        let _alone = self.trimming.lock().unwrap_or_else(|p| p.into_inner());
        let Ok(dir) = self.folder(false) else {
            return;
        };
        let Ok(entries) = dir.entries() else {
            return;
        };
        let keep_name = keep.and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let pinned = self
            .pinned
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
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
            } else if is_old_webp_name(&entry.name) {
                // Kept by an older daemon, never served now: it only takes room.
                let _ = dir.remove_file(&entry.name);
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
            if Some(entry.name.as_str()) == keep_name
                || entry
                    .name
                    .rsplit_once('.')
                    .is_some_and(|(stem, _)| pinned.contains(stem))
            {
                continue;
            }
            // In use by another program: stays, and still counts.
            if let Ok(freed) = dir.remove_file(&entry.name) {
                total = total.saturating_sub(freed);
                self.evicted
                    .fetch_add(1, std::sync::atomic::Ordering::AcqRel);
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Yes,
    Active,
    Done,
}

/// An ask's place in the line: waiting from the start, one of the
/// [`MAX_ACTIVE`] once it downloads; given back when dropped.
struct Ticket<'a> {
    load: &'a Mutex<(usize, usize)>,
    state: Waiting,
}

impl Ticket<'_> {
    /// Waits for a free place and takes it; `rpc.cancelled` when `cancelled`
    /// says so while it waits.
    fn start(&mut self, cancelled: &dyn Fn() -> bool) -> Result<(), RpcError> {
        loop {
            {
                let mut load = self.load.lock().unwrap_or_else(|p| p.into_inner());
                if load.0 < MAX_ACTIVE {
                    load.0 += 1;
                    load.1 = load.1.saturating_sub(1);
                    self.state = Waiting::Active;
                    return Ok(());
                }
            }
            if cancelled() {
                return Err(RpcError::cancelled());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Ticket<'_> {
    fn drop(&mut self) {
        let mut load = self.load.lock().unwrap_or_else(|p| p.into_inner());
        match self.state {
            Waiting::Yes => load.1 = load.1.saturating_sub(1),
            Waiting::Active => load.0 = load.0.saturating_sub(1),
            Waiting::Done => {}
        }
        self.state = Waiting::Done;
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

fn is_old_webp_name(name: &str) -> bool {
    name.strip_suffix(OLD_WEBP)
        .and_then(|rest| rest.strip_suffix('.'))
        .is_some_and(is_stem)
}

fn is_picture_name(name: &str) -> bool {
    name.rsplit_once('.')
        .is_some_and(|(stem, ext)| KINDS.iter().any(|k| k.extension() == ext) && is_stem(stem))
}

/// Exactly what [`Pictures::stem`] writes: an app id as `u32` text (no sign,
/// no leading zero), a dash, [`HASH_CHARS`] lowercase hex digits.
fn is_stem(stem: &str) -> bool {
    let Some((app, hash)) = stem.split_once('-') else {
        return false;
    };
    let app_ok = app
        .parse::<u32>()
        .is_ok_and(|n| n > 0 && n.to_string() == app);
    app_ok
        && hash.len() == HASH_CHARS
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    /// A JPEG that is long enough and ends as one.
    pub(super) fn jpeg(len: usize) -> Vec<u8> {
        let mut v = vec![
            0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10, b'J', b'F', b'I', b'F', 0, 1, 1, 0, 0, 1, 0, 1, 0, 0,
            0xFF, 0xDA, 0, 4, 0, 0,
        ];
        v.resize(len.max(32) - 2, 7);
        v.extend_from_slice(&[0xFF, 0xD9]);
        v
    }

    fn png() -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4];
        v.extend_from_slice(&PNG_END);
        v
    }

    fn webp() -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"WEBPVP8 ");
        v.extend_from_slice(&[0; 16]);
        let size = (v.len() - 8) as u32;
        v[4..8].copy_from_slice(&size.to_le_bytes());
        v
    }

    /// Answers by URL; counts the asks; holds an answer back while `block` is set.
    #[derive(Default)]
    struct Cdn {
        files: Mutex<HashMap<String, Vec<u8>>>,
        asked: AtomicUsize,
        block: AtomicBool,
    }

    impl Fetch for Cdn {
        fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            while self.block.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            let body = self.files.lock().unwrap().get(url.as_str()).cloned();
            match body {
                Some(b) if b.len() as u64 > max => Err(NetError::TooLarge),
                Some(b) => Ok(b),
                None => Err(NetError::Status(404)),
            }
        }
    }

    pub(super) const U1: &str = "https://shared.akamai.steamstatic.com/a/1.jpg";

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

    pub(super) fn get(p: &Pictures, role: MediaSize, raw: &str) -> Result<PathBuf, RpcError> {
        p.get(7, &url(raw), role, false, &|| true, &|| false)
    }

    pub(super) fn numbered(n: u32) -> String {
        format!("https://shared.akamai.steamstatic.com/a/{n}.jpg")
    }

    fn put(cdn: &Cdn, raw: &str, body: &[u8]) {
        cdn.files
            .lock()
            .unwrap()
            .insert(raw.to_owned(), body.to_vec());
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = std::fs::read_dir(dir.join("cache/steam-media"))
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        v.sort();
        v
    }

    #[test]
    fn a_picture_is_downloaded_once_and_then_served_from_the_cache() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let path = get(&p, MediaSize::Thumb, U1).unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), jpeg(40));
        let name = path.file_name().unwrap().to_str().unwrap();
        assert!(is_picture_name(name), "{name}");
        assert!(name.starts_with("7-") && name.ends_with(".jpg"), "{name}");
        assert_eq!(get(&p, MediaSize::Thumb, U1).unwrap(), path);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // Same URL, the other size asked: the same file, no new download.
        assert_eq!(get(&p, MediaSize::Full, U1).unwrap(), path);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // Another URL is another file; none is a draft.
        put(&cdn, &numbered(2), &png());
        let other = get(&p, MediaSize::Full, &numbered(2)).unwrap();
        assert!(other.to_str().unwrap().ends_with(".png"), "{other:?}");
        assert!(names(dir.path()).iter().all(|n| !n.ends_with(".draft")));
    }

    #[test]
    fn the_same_id_with_a_new_url_is_a_new_picture() {
        // Codex review: the store may change what an id shows; the file follows the URL.
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let (old, new) = (
            "https://shared.akamai.steamstatic.com/a/s0.jpg?t=1",
            "https://shared.akamai.steamstatic.com/a/s0.jpg?t=2",
        );
        put(&cdn, old, &jpeg(40));
        put(&cdn, new, &jpeg(50));
        let first = get(&p, MediaSize::Thumb, old).unwrap();
        let second = get(&p, MediaSize::Thumb, new).unwrap();
        assert_ne!(first, second);
        assert_eq!(std::fs::read(&second).unwrap().len(), 50);
    }

    #[test]
    fn a_jpeg_is_known_by_its_bytes_not_the_url() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let raw = "https://shared.akamai.steamstatic.com/a/1.png";
        put(&cdn, raw, &jpeg(40));
        let path = get(&p, MediaSize::Thumb, raw).unwrap();
        assert!(path.to_str().unwrap().ends_with(".jpg"), "{path:?}");
    }

    #[test]
    fn a_png_is_known_by_its_bytes_not_the_url() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let raw = "https://shared.akamai.steamstatic.com/a/2.jpg";
        put(&cdn, raw, &png());
        let path = get(&p, MediaSize::Thumb, raw).unwrap();
        assert!(path.to_str().unwrap().ends_with(".png"), "{path:?}");
    }

    /// The window's Qt has no WebP plugin (`packaging/qt-allowlist.txt`): a WebP, however
    /// whole, would be a blank where a picture should be. It is not kept, the log says why,
    /// and the address is remembered as failing (it would send the same again).
    #[test]
    fn a_webp_is_not_kept_because_the_window_cannot_draw_it() {
        let (dir, cdn, p) = setup(sized_caps());
        for (n, body) in [
            (1, webp()),
            (2, webp_sized("vp8", 1200, 800)),
            (3, webp_sized("vp8l", 1200, 800)),
            (4, webp_sized("vp8x", 1200, 800)),
        ] {
            let raw = format!("https://shared.akamai.steamstatic.com/a/{n}.webp");
            put(&cdn, &raw, &body);
            let err = get(&p, MediaSize::Full, &raw).unwrap_err();
            assert_eq!(err.kind, codes::NET_UNAVAILABLE.kind, "{n}");
        }
        assert_eq!(names(dir.path()), Vec::<String>::new(), "not even a draft");
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("picture: not kept: media.not_drawable"),
            "{log}"
        );
        assert_eq!(cdn.asked.load(Ordering::Acquire), 4);
        assert!(
            get(
                &p,
                MediaSize::Full,
                "https://shared.akamai.steamstatic.com/a/1.webp"
            )
            .is_err()
        );
        assert_eq!(
            cdn.asked.load(Ordering::Acquire),
            4,
            "remembered as failing"
        );
    }

    /// Streams its body in pieces of `piece` bytes and counts the bytes the sink took.
    struct Pieces {
        body: Vec<u8>,
        piece: usize,
        taken: AtomicUsize,
        asked: AtomicUsize,
    }

    impl Fetch for Pieces {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Status(404))
        }

        fn get_into(&self, _: &HttpsUrl, _: u64, sink: &mut dyn Write) -> Result<u64, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            for piece in self.body.chunks(self.piece) {
                sink.write_all(piece).map_err(|_| NetError::Sink)?;
                self.taken.fetch_add(piece.len(), Ordering::AcqRel);
            }
            Ok(self.body.len() as u64)
        }
    }

    fn pieces(body: Vec<u8>, piece: usize) -> (tempfile::TempDir, Arc<Pieces>, Pictures) {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Pieces {
            body,
            piece,
            taken: AtomicUsize::new(0),
            asked: AtomicUsize::new(0),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let pictures = Pictures::new(fake.clone(), dir.path(), PictureCaps::default(), log);
        (dir, fake, pictures)
    }

    /// A body whose first bytes are no picture the window draws (a WebP, a page of text) is
    /// cut at its first piece, not downloaded whole only to be thrown away (review: a WebP of
    /// up to 8 MiB came again after every restart and every wait). It is the source's
    /// failure, remembered as before, and leaves no draft.
    #[test]
    fn a_body_the_window_cannot_draw_is_cut_at_its_first_piece() {
        let mut big_webp = webp();
        big_webp.resize(4 * 1024 * 1024, 0);
        let mut page = b"<!doctype html><html>busy</html>".to_vec();
        page.resize(4 * 1024 * 1024, b' ');
        for (body, why) in [
            (big_webp, "media.not_drawable"),
            (page, "media.not_a_picture"),
        ] {
            let (dir, fake, p) = pieces(body, 64 * 1024);
            let err = get(&p, MediaSize::Full, U1).unwrap_err();
            assert_eq!(err.kind, codes::NET_UNAVAILABLE.kind, "{why}");
            assert_eq!(fake.taken.load(Ordering::Acquire), 0, "{why}");
            assert_eq!(names(dir.path()), Vec::<String>::new(), "{why}: no draft");
            let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
            assert!(log.contains(&format!("picture: not kept: {why}")), "{log}");
            assert!(get(&p, MediaSize::Full, U1).is_err());
            assert_eq!(fake.asked.load(Ordering::Acquire), 1, "{why}: remembered");
        }
    }

    /// The first bytes are judged only once there are enough of them: a JPEG and a PNG that
    /// come a few bytes at a time are kept whole.
    #[test]
    fn a_picture_in_tiny_pieces_is_judged_once_its_first_bytes_are_there() {
        for body in [jpeg(4000), png()] {
            let (_dir, fake, p) = pieces(body.clone(), 3);
            let path = get(&p, MediaSize::Full, U1).unwrap();
            assert_eq!(std::fs::read(path).unwrap(), body);
            assert_eq!(fake.taken.load(Ordering::Acquire), body.len());
        }
    }

    /// A WebP an older daemon kept in the cache is not served (the window would show
    /// nothing): the picture is asked again and kept as what the store sends now, and the
    /// trim takes the old file away. A file of another name is left alone.
    #[test]
    fn an_old_webp_in_the_cache_is_not_served_and_the_trim_takes_it_away() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let stem = Pictures::stem(7, &url(U1));
        let old = folder.join(format!("{stem}.webp"));
        std::fs::write(&old, webp()).unwrap();
        std::fs::write(folder.join("notes.webp"), webp()).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        assert_eq!(p.cached_size(7, &url(U1), MediaSize::Thumb), None);
        put(&cdn, U1, &jpeg(40));
        let path = get(&p, MediaSize::Thumb, U1).unwrap();
        assert!(path.to_str().unwrap().ends_with(".jpg"), "{path:?}");
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        assert!(!old.exists(), "the download's trim took the old WebP away");
        assert_eq!(
            names(dir.path()),
            [format!("{stem}.jpg"), "notes.webp".to_owned()]
        );
        assert_eq!(
            p.evicted(),
            0,
            "it was never shown, so nothing shown is gone"
        );
    }

    #[test]
    fn something_that_is_no_picture_is_not_kept_and_says_so() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, b"GIF89a.....................................");
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(names(dir.path()), Vec::<String>::new());
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("picture: not kept: media.not_a_picture"),
            "{log}"
        );
    }

    #[test]
    fn html_a_cut_picture_and_scraps_are_thrown_away() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        let mut cut_png = png();
        cut_png.truncate(cut_png.len() - 3);
        let mut cut_webp = webp();
        cut_webp.truncate(cut_webp.len() - 1);
        let mut cut_jpeg = jpeg(60);
        cut_jpeg.truncate(50);
        let mut webp_wrong_size = webp();
        webp_wrong_size.push(0);
        for (n, body) in [
            (
                1,
                b"<html><script>x()</script> and some more text</html>".to_vec(),
            ),
            (2, b"GIF89a.....................................".to_vec()),
            (3, b"RIFF\0\0\0\0WAVEfmt ................".to_vec()),
            (4, vec![0xFF, 0xD8, 0xFF]),
            (5, Vec::new()),
            (6, cut_png),
            (7, cut_webp),
            (8, cut_jpeg),
            (9, webp_wrong_size),
            // Three bytes of a JPEG and its ending: too small to be a picture.
            (10, vec![0xFF, 0xD8, 0xFF, 0xD9]),
        ] {
            let raw = numbered(n);
            put(&cdn, &raw, &body);
            let err = get(&p, MediaSize::Thumb, &raw).unwrap_err();
            assert_eq!(err.kind, codes::NET_UNAVAILABLE.kind, "{n}");
        }
        assert_eq!(names(dir.path()), Vec::<String>::new());
        // A JPEG with zero padding after its ending is still a JPEG.
        let mut padded = jpeg(40);
        padded.extend_from_slice(&[0; 4]);
        let raw = numbered(99);
        put(&cdn, &raw, &padded);
        assert!(get(&p, MediaSize::Thumb, &raw).is_ok());
    }

    #[test]
    fn the_size_cap_is_the_one_of_the_url_asked() {
        let caps = PictureCaps {
            thumb_bytes: 100,
            full_bytes: 1000,
            cache_bytes: u64::MAX,
            ..PictureCaps::default()
        };
        let (dir, cdn, p) = setup(caps);
        put(&cdn, U1, &jpeg(101));
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        // The same bytes at a URL that is for the full size.
        let big = numbered(2);
        put(&cdn, &big, &jpeg(101));
        assert!(get(&p, MediaSize::Full, &big).is_ok());
        let huge = numbered(3);
        put(&cdn, &huge, &jpeg(1001));
        assert!(get(&p, MediaSize::Full, &huge).is_err());
        assert_eq!(names(dir.path()).len(), 1);
        // A file that grew past its cap is not served.
        let path = get(&p, MediaSize::Full, &big).unwrap();
        std::fs::write(&path, jpeg(1001)).unwrap();
        assert_eq!(p.cached(7, &url(&big), MediaSize::Full), None);
    }

    #[test]
    fn a_cached_file_that_changed_is_not_trusted() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let path = get(&p, MediaSize::Thumb, U1).unwrap();
        std::fs::write(&path, b"<html>................................").unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        std::fs::write(&path, vec![0xFF; 400 * 1024]).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
    }

    #[test]
    fn a_failure_is_remembered_but_not_while_the_network_is_off() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let ask = |raw: &str, online: bool| {
            p.get(
                7,
                &url(raw),
                MediaSize::Thumb,
                false,
                &move || online,
                &|| false,
            )
        };
        // Nothing is planted: 404.
        assert!(ask(U1, true).is_err());
        assert!(ask(U1, true).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // Failing with the switch off: asked again later.
        let other = numbered(2);
        assert!(ask(&other, false).is_err());
        assert!(ask(&other, false).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 3);
    }

    /// The author's run of 04.12.2026: the first four thumbnails of a page
    /// raced to make the cache folder; the three that lost failed as
    /// `media.root_link` and were remembered as broken pictures.
    #[test]
    fn asks_that_race_to_make_the_cache_folder_all_keep_their_pictures() {
        for round in 0..20 {
            let (dir, cdn, p) = setup(PictureCaps::default());
            let p = Arc::new(p);
            for n in 0..8 {
                put(&cdn, &numbered(n), &jpeg(40 + n as usize));
            }
            let start = Arc::new(std::sync::Barrier::new(8));
            let handles: Vec<_> = (0..8)
                .map(|n| {
                    let (p, start) = (Arc::clone(&p), Arc::clone(&start));
                    std::thread::spawn(move || {
                        start.wait();
                        // The folders straight away, as many downloads do at once.
                        let made = p.folder(true).map(|_| ());
                        (made, get(&p, MediaSize::Thumb, &numbered(n)))
                    })
                })
                .collect();
            for h in handles {
                let (made, got) = h.join().unwrap();
                assert_eq!(made, Ok(()), "round {round}");
                assert!(got.is_ok(), "round {round}: {got:?}");
            }
            assert_eq!(names(dir.path()).len(), 8, "round {round}");
        }
    }

    #[test]
    fn a_failure_of_this_computer_is_not_remembered_as_the_pictures() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        // A file where the cache folder goes: this computer's trouble, nothing is fetched.
        std::fs::write(dir.path().join("cache"), b"in the way").unwrap();
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
        // Out of the way: the very next ask downloads it, no minute's wait.
        std::fs::remove_file(dir.path().join("cache")).unwrap();
        assert!(get(&p, MediaSize::Thumb, U1).is_ok());
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        // Not a plain folder: refused as a link would be, and not the picture's fault.
        assert!(log.contains("picture: not kept: media.root_link"), "{log}");
    }

    #[test]
    fn a_users_try_again_forgets_the_failure() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        // 404 first: remembered, so a plain ask does not go out again.
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        put(&cdn, U1, &jpeg(40));
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // The user pressed the tile: forgotten, asked, kept.
        assert!(retry(&p, U1).is_ok());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 2);
    }

    fn retry(p: &Pictures, raw: &str) -> Result<PathBuf, RpcError> {
        p.get(7, &url(raw), MediaSize::Thumb, true, &|| true, &|| false)
    }

    #[test]
    fn rapid_retries_of_a_missing_picture_reach_the_cdn_once_per_interval() {
        let (_dir, cdn, mut p) = setup(PictureCaps::default());
        // Wide, so a slow machine cannot let the 20 retries below spill over the interval
        // (with 300 ms a third fetch could come early under load). The interval is then cut
        // short by hand instead of waiting for a long one.
        p.retry_every = Duration::from_secs(30);
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // The first retry goes out (and fails again); the loop after it does not.
        for _ in 0..20 {
            assert!(retry(&p, U1).is_err());
        }
        assert_eq!(cdn.asked.load(Ordering::Acquire), 2);
        // After the interval a click fetches again.
        p.retry_every = Duration::from_millis(1);
        std::thread::sleep(Duration::from_millis(20));
        assert!(retry(&p, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 3);
    }

    #[test]
    fn retries_that_come_together_make_one_fetch() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        let p = Arc::new(p);
        cdn.block.store(true, Ordering::Release);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || retry(&p, U1).is_err())
            })
            .collect();
        loop {
            let (active, waiting) = *p.load.lock().unwrap();
            if active + waiting >= 6 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cdn.block.store(false, Ordering::Release);
        for h in handles {
            assert!(h.join().unwrap());
        }
        assert_eq!(cdn.asked.load(Ordering::Acquire), 2);
    }

    #[test]
    fn a_retry_with_the_network_off_forgets_nothing_and_fetches_nothing() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        let off = p.get(7, &url(U1), MediaSize::Thumb, true, &|| false, &|| false);
        assert!(off.is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        // The retry slot was not spent: the first retry online still goes out.
        assert!(retry(&p, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 2);
    }

    #[test]
    fn asks_that_waited_for_a_failing_download_do_not_download_again() {
        // Codex review: six asks passed the failure check before the first 404.
        let (_dir, cdn, p) = setup(PictureCaps::default());
        let p = Arc::new(p);
        cdn.block.store(true, Ordering::Release);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || get(&p, MediaSize::Thumb, U1).is_err())
            })
            .collect();
        // All of them are in the line before the one that downloads is let go.
        loop {
            let (active, waiting) = *p.load.lock().unwrap();
            if active + waiting >= 6 {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        cdn.block.store(false, Ordering::Release);
        assert!(handles.into_iter().all(|h| h.join().unwrap()));
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
    }

    #[test]
    fn asks_waiting_for_one_slow_picture_are_counted_and_limited() {
        // Codex review: duplicates of a slow download took every request slot.
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let p = Arc::new(p);
        cdn.block.store(true, Ordering::Release);
        // One ask downloads (held back inside the fetch) ...
        let first = {
            let p = Arc::clone(&p);
            std::thread::spawn(move || get(&p, MediaSize::Thumb, U1))
        };
        while p.load.lock().unwrap().0 == 0 {
            std::thread::sleep(Duration::from_millis(5));
        }
        // ... and more duplicates of it come than may wait.
        let handles: Vec<_> = (0..MAX_WAITING + 6)
            .map(|_| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || get(&p, MediaSize::Thumb, U1))
            })
            .collect();
        // The ones over the limit answer at once, while the download is held.
        let limited = |h: &std::thread::JoinHandle<_>| h.is_finished();
        let started = Instant::now();
        while handles.iter().filter(|h| limited(h)).count() < 6 && started.elapsed().as_secs() < 10
        {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(handles.iter().filter(|h| limited(h)).count(), 6);
        cdn.block.store(false, Ordering::Release);
        assert!(first.join().unwrap().is_ok());
        let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        let rate_limited = results
            .iter()
            .filter(|r| matches!(r, Err(e) if e.kind == codes::NET_RATE_LIMITED.kind))
            .count();
        assert_eq!(rate_limited, 6);
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), MAX_WAITING);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
        assert_eq!(*p.load.lock().unwrap(), (0, 0), "every place is given back");
    }

    #[test]
    fn the_oldest_files_go_past_the_cache_cap() {
        let caps = PictureCaps {
            thumb_bytes: 1000,
            full_bytes: 1000,
            cache_bytes: 250,
            ..PictureCaps::default()
        };
        let (dir, cdn, p) = setup(caps);
        let mut paths = Vec::new();
        for n in 1..=4u32 {
            let raw = numbered(n);
            put(&cdn, &raw, &jpeg(100));
            paths.push(get(&p, MediaSize::Thumb, &raw).unwrap());
            // Older mtimes for the earlier ones, whatever the clock's grain.
            let age = Duration::from_secs(1000 - u64::from(n) * 100);
            let file = std::fs::File::options()
                .write(true)
                .open(&paths[n as usize - 1])
                .unwrap();
            file.set_modified(SystemTime::now() - age).unwrap();
        }
        assert!(paths[3].is_file());
        assert!(!paths[0].exists(), "the oldest stays");
        let total: u64 = std::fs::read_dir(dir.path().join("cache/steam-media"))
            .unwrap()
            .map(|e| e.unwrap().metadata().unwrap().len())
            .sum();
        assert!(total <= 250, "{total}");
    }

    const H1: &str = "0123456789abcdef";

    #[test]
    fn trim_leaves_foreign_files_and_removes_only_stale_drafts() {
        let caps = PictureCaps {
            cache_bytes: 10,
            ..PictureCaps::default()
        };
        let (dir, _cdn, p) = setup(caps);
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let name = |app: u32, ext: &str| format!("{app}-{H1}.{ext}");
        std::fs::write(folder.join("notes.txt"), vec![0u8; 100]).unwrap();
        std::fs::write(folder.join(name(7, "jpg.bak")), vec![0u8; 100]).unwrap();
        std::fs::write(folder.join(name(7, "draft")), b"fresh").unwrap();
        std::fs::write(folder.join(name(8, "draft")), b"stale").unwrap();
        std::fs::File::options()
            .write(true)
            .open(folder.join(name(8, "draft")))
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(3600))
            .unwrap();
        std::fs::write(folder.join(name(9, "jpg")), vec![0u8; 100]).unwrap();
        p.trim(None);
        assert!(folder.join("notes.txt").exists());
        assert!(folder.join(name(7, "jpg.bak")).exists());
        assert!(folder.join(name(7, "draft")).exists());
        assert!(!folder.join(name(8, "draft")).exists());
        assert!(!folder.join(name(9, "jpg")).exists());
    }

    #[test]
    fn trims_at_once_delete_no_more_than_the_overage() {
        // Codex review: both saw the same overage and the second removed one more.
        for _ in 0..30 {
            let caps = PictureCaps {
                cache_bytes: 250,
                ..PictureCaps::default()
            };
            let (dir, _cdn, p) = setup(caps);
            let folder = dir.path().join("cache/steam-media");
            std::fs::create_dir_all(&folder).unwrap();
            for app in 1..=3u32 {
                let path = folder.join(format!("{app}-{H1}.jpg"));
                std::fs::write(&path, vec![0u8; 100]).unwrap();
                let age = Duration::from_secs(1000 - u64::from(app));
                std::fs::File::options()
                    .write(true)
                    .open(&path)
                    .unwrap()
                    .set_modified(SystemTime::now() - age)
                    .unwrap();
            }
            let p = Arc::new(p);
            let handles: Vec<_> = (0..2)
                .map(|_| {
                    let p = Arc::clone(&p);
                    std::thread::spawn(move || p.trim(None))
                })
                .collect();
            handles.into_iter().for_each(|h| h.join().unwrap());
            assert_eq!(names(dir.path()).len(), 2);
        }
    }

    #[test]
    fn a_leftover_draft_linked_to_another_file_is_not_written_through() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let other = dir.path().join("someone-elses.txt");
        std::fs::write(&other, "keep me").unwrap();
        let stem = Pictures::stem(7, &url(U1));
        std::fs::hard_link(&other, folder.join(format!("{stem}.draft"))).unwrap();
        assert!(get(&p, MediaSize::Thumb, U1).is_ok());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
    }

    /// A junction on Windows, a symlink elsewhere (`make_dir_link`), so the
    /// test needs no OS `cfg` of its own (check-deps).
    #[test]
    fn a_cache_folder_that_is_a_link_is_not_written_into_or_read() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        asobia_platform::links::make_dir_link(
            elsewhere.path(),
            &dir.path().join("cache").join("steam-media"),
        )
        .unwrap();
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
        // A picture planted behind the link is not served either.
        let stem = Pictures::stem(7, &url(U1));
        let planted = elsewhere.path().join(format!("{stem}.jpg"));
        std::fs::write(&planted, jpeg(40)).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        // And trimming does not delete through it.
        p.trim(None);
        assert!(planted.exists());
    }

    #[test]
    fn the_parent_folder_being_a_link_is_refused_too() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let elsewhere = tempfile::tempdir().unwrap();
        asobia_platform::links::make_dir_link(elsewhere.path(), &dir.path().join("cache")).unwrap();
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn a_name_that_is_not_a_plain_file_is_not_served_or_opened() {
        // Codex review: the file was opened before it was known to be plain. A
        // link or a pipe named like a picture must not be opened (a pipe would
        // block the request); here a folder and a link to a folder stand in.
        let (dir, _cdn, p) = setup(PictureCaps::default());
        let folder = dir.path().join("cache").join("steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let stem = Pictures::stem(7, &url(U1));
        std::fs::create_dir(folder.join(format!("{stem}.jpg"))).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        let target = tempfile::tempdir().unwrap();
        std::fs::write(target.path().join("x.jpg"), jpeg(40)).unwrap();
        let other = url(&numbered(5));
        asobia_platform::links::make_dir_link(
            target.path(),
            &folder.join(format!("{}.png", Pictures::stem(7, &other))),
        )
        .unwrap();
        assert_eq!(p.cached(7, &other, MediaSize::Thumb), None);
    }

    /// A fake whose streamed answer runs `on_stream` first (it may swap things on disk) and
    /// then fails or writes `body`.
    pub(super) struct Streaming {
        pub(super) body: Vec<u8>,
        pub(super) fail: Option<NetError>,
        pub(super) on_stream: Box<dyn Fn() + Send + Sync>,
        pub(super) asked: AtomicUsize,
    }

    impl Fetch for Streaming {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Status(404))
        }

        fn get_into(&self, _: &HttpsUrl, _: u64, sink: &mut dyn Write) -> Result<u64, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            (self.on_stream)();
            if let Some(e) = self.fail {
                return Err(e);
            }
            sink.write_all(&self.body).map_err(|_| NetError::Sink)?;
            Ok(self.body.len() as u64)
        }
    }

    pub(super) fn streaming(data: &Path, fake: Arc<Streaming>) -> Pictures {
        let log = Arc::new(Log::open(data, false));
        Pictures::new(fake, data, PictureCaps::default(), log)
    }

    /// A file cut short in the cache (a crash, a full disk, a copy) is not served, and the
    /// next ask puts a whole one in its place.
    /// A JPEG with an EXIF thumbnail (a JPEG inside the APP1 segment, with its own `FF D8` and
    /// `FF D9`) that is cut right after the thumbnail: its last bytes look like an end, but the
    /// segment is not over and no scan came. Neither a download nor the cache takes it.
    #[test]
    fn a_jpeg_cut_after_its_embedded_thumbnail_is_not_a_picture() {
        let mut cut = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x01, 0x00];
        cut.extend_from_slice(b"Exif\0\0");
        cut.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0, 0, 4, 0, 0, 9, 9, 9, 9, 9, 9, 9, 9]);
        cut.extend_from_slice(&[0xFF, 0xD9]);
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &cut);
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        // The same planted in the cache is not served either.
        let stem = Pictures::stem(7, &url(U1));
        let folder = p.dir.clone();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join(format!("{stem}.jpg")), &cut).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        // A whole one with the same thumbnail inside is fine.
        let mut whole = vec![0xFF, 0xD8, 0xFF, 0xE1, 0x00, 0x18];
        whole.extend_from_slice(b"Exif\0\0");
        whole.extend_from_slice(&[0xFF, 0xD8, 0xFF, 0xD9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9, 9]);
        whole.extend_from_slice(&[0xFF, 0xDA, 0, 4, 0, 0, 7, 7, 0xFF, 0xD9]);
        std::fs::write(folder.join(format!("{stem}.jpg")), &whole).unwrap();
        assert!(p.cached(7, &url(U1), MediaSize::Thumb).is_some());
    }

    #[test]
    fn a_cached_picture_that_is_cut_short_is_not_served() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(60));
        let path = get(&p, MediaSize::Thumb, U1).unwrap();
        let whole = std::fs::read(&path).unwrap();
        std::fs::write(&path, &whole[..whole.len() - 10]).unwrap();
        assert_eq!(p.cached(7, &url(U1), MediaSize::Thumb), None);
        assert_eq!(get(&p, MediaSize::Thumb, U1).unwrap(), path);
        assert_eq!(std::fs::read(&path).unwrap(), whole);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 2);
        // A PNG too: without its end it is not served, whole it is.
        let other = url(&numbered(4));
        let stem = Pictures::stem(7, &other);
        let folder = path.parent().unwrap().to_path_buf();
        let cut_png = folder.join(format!("{stem}.png"));
        std::fs::write(&cut_png, &png()[..20]).unwrap();
        assert_eq!(p.cached(7, &other, MediaSize::Thumb), None);
        std::fs::write(&cut_png, png()).unwrap();
        assert!(p.cached(7, &other, MediaSize::Thumb).is_some());
    }

    /// A full disk is this computer's trouble: the next ask goes out again at once instead of
    /// the picture being remembered as a bad source for a minute.
    #[test]
    fn a_full_disk_is_not_remembered_as_a_bad_picture() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Streaming {
            body: jpeg(60),
            fail: Some(NetError::Sink),
            on_stream: Box::new(|| {}),
            asked: AtomicUsize::new(0),
        });
        let p = streaming(dir.path(), Arc::clone(&fake));
        for _ in 0..2 {
            assert!(get(&p, MediaSize::Thumb, U1).is_err());
        }
        assert_eq!(fake.asked.load(Ordering::Acquire), 2);
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("picture: not kept: media.io"), "{log}");
        // The draft did not stay behind.
        let folder = dir.path().join("cache").join("steam-media");
        assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
    }

    #[test]
    fn two_asks_for_one_picture_make_one_download() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let p = Arc::new(p);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let p = Arc::clone(&p);
                std::thread::spawn(move || get(&p, MediaSize::Thumb, U1).is_ok())
            })
            .collect();
        assert!(handles.into_iter().all(|h| h.join().unwrap()));
        assert_eq!(cdn.asked.load(Ordering::Acquire), 1);
    }

    #[test]
    fn a_cancelled_ask_stops_waiting_and_gives_its_place_back() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        // Every place taken, then an ask that is cancelled while it waits.
        p.load.lock().unwrap().0 = MAX_ACTIVE;
        let err = p
            .get(7, &url(U1), MediaSize::Thumb, false, &|| true, &|| true)
            .unwrap_err();
        assert_eq!(err.kind, codes::CANCELLED.kind);
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
        assert_eq!(*p.load.lock().unwrap(), (MAX_ACTIVE, 0));
        // Too many waiting: rate limited.
        p.load.lock().unwrap().1 = MAX_WAITING;
        let err = get(&p, MediaSize::Thumb, &numbered(2)).unwrap_err();
        assert_eq!(err.kind, codes::NET_RATE_LIMITED.kind);
    }

    /// A JPEG of the given size (a start of frame, then a scan).
    fn jpeg_sized(w: u16, h: u16) -> Vec<u8> {
        let mut v = vec![0xFF, 0xD8];
        // A start of frame: length 11, precision 8, height, width, one component.
        v.extend_from_slice(&[0xFF, 0xC0, 0, 11, 8]);
        v.extend_from_slice(&h.to_be_bytes());
        v.extend_from_slice(&w.to_be_bytes());
        v.extend_from_slice(&[1, 1, 0x11, 0]);
        v.extend_from_slice(&[0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0x3F, 0]);
        v.extend_from_slice(&[7; 20]);
        v.extend_from_slice(&[0xFF, 0xD9]);
        v
    }

    fn png_sized(w: u32, h: u32) -> Vec<u8> {
        let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 13];
        let mut ihdr = b"IHDR".to_vec();
        ihdr.extend_from_slice(&w.to_be_bytes());
        ihdr.extend_from_slice(&h.to_be_bytes());
        ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
        v.extend_from_slice(&ihdr);
        v.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        // One chunk of image data (its CRC is not looked at), then the end.
        v.extend_from_slice(&[0, 0, 0, 4, b'I', b'D', b'A', b'T', 1, 2, 3, 4, 0, 0, 0, 0]);
        v.extend_from_slice(&PNG_END);
        v
    }

    fn webp_chunk(chunk: &[u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&0u32.to_le_bytes());
        v.extend_from_slice(b"WEBP");
        v.extend_from_slice(chunk);
        v.extend_from_slice(&(payload.len() as u32).to_le_bytes());
        v.extend_from_slice(payload);
        let size = (v.len() - 8) as u32;
        v[4..8].copy_from_slice(&size.to_le_bytes());
        v
    }

    /// A `VP8X` canvas, and a frame after it when `frame`.
    fn webp_x(w: u32, h: u32, frame: bool) -> Vec<u8> {
        webp_x_with(w, h, frame.then_some((1, 1)))
    }

    /// A `VP8X` canvas, and a lossless frame of the given size after it.
    fn webp_x_with(w: u32, h: u32, frame: Option<(u32, u32)>) -> Vec<u8> {
        let mut p = vec![0, 0, 0, 0];
        p.extend_from_slice(&(w - 1).to_le_bytes()[..3]);
        p.extend_from_slice(&(h - 1).to_le_bytes()[..3]);
        let mut v = webp_chunk(b"VP8X", &p);
        if let Some((fw, fh)) = frame {
            let mut l = vec![0x2F];
            l.extend_from_slice(&((fw - 1) | ((fh - 1) << 14)).to_le_bytes());
            l.extend_from_slice(&[0; 4]);
            let tail = webp_chunk(b"VP8L", &l);
            v.extend_from_slice(&tail[12..]);
        }
        let size = (v.len() - 8) as u32;
        v[4..8].copy_from_slice(&size.to_le_bytes());
        v
    }

    fn webp_sized(kind: &str, w: u32, h: u32) -> Vec<u8> {
        match kind {
            "vp8" => {
                let mut p = vec![0, 0, 0, 0x9D, 0x01, 0x2A];
                p.extend_from_slice(&(w as u16).to_le_bytes());
                p.extend_from_slice(&(h as u16).to_le_bytes());
                p.extend_from_slice(&[0; 8]);
                webp_chunk(b"VP8 ", &p)
            }
            "vp8l" => {
                let bits = (w - 1) | ((h - 1) << 14);
                let mut p = vec![0x2F];
                p.extend_from_slice(&bits.to_le_bytes());
                p.extend_from_slice(&[0; 8]);
                webp_chunk(b"VP8L", &p)
            }
            "vp8x" => webp_x(w, h, true),
            _ => webp_x(w, h, false),
        }
    }

    fn sized_caps() -> PictureCaps {
        PictureCaps {
            max_side: 4096,
            max_pixels: 16_000_000,
            ..PictureCaps::default()
        }
    }

    #[test]
    fn the_size_comes_from_the_files_own_header_and_a_big_one_is_refused() {
        let (dir, cdn, p) = setup(sized_caps());
        let cases: Vec<(&str, Vec<u8>, bool)> = vec![
            ("a", jpeg_sized(1920, 1080), true),
            ("b", jpeg_sized(4096, 3900), true),
            ("c", jpeg_sized(4097, 100), false),
            ("d", jpeg_sized(4000, 4000), true),
            ("e", jpeg_sized(60000, 60000), false),
            ("f", jpeg_sized(0, 100), false),
            ("g", png_sized(1200, 1600), true),
            ("h", png_sized(5000, 10), false),
            ("i", png_sized(u32::MAX, u32::MAX), false),
            // No header that says: the old test JPEG has no frame, so it is not taken.
            ("o", jpeg(80), false),
        ];
        for (name, body, ok) in &cases {
            let raw = format!("https://shared.akamai.steamstatic.com/a/{name}.img");
            put(&cdn, &raw, body);
            let got = get(&p, MediaSize::Full, &raw);
            assert_eq!(got.is_ok(), *ok, "{name}");
        }
        // Nothing refused is left behind, not even a draft.
        let left = names(dir.path());
        assert_eq!(left.len(), cases.iter().filter(|c| c.2).count(), "{left:?}");
    }

    #[test]
    fn a_picture_over_sixteen_million_pixels_is_refused_inside_the_side_limit() {
        let caps = PictureCaps {
            max_side: 4096,
            max_pixels: 8_000_000,
            ..PictureCaps::default()
        };
        let (_dir, cdn, p) = setup(caps);
        put(&cdn, U1, &jpeg_sized(4000, 3000));
        assert!(get(&p, MediaSize::Full, U1).is_err());
        put(&cdn, &numbered(2), &jpeg_sized(3000, 2000));
        assert!(get(&p, MediaSize::Full, &numbered(2)).is_ok());
    }

    #[test]
    fn a_failure_waits_longer_each_time_and_the_table_gives_up_one_place_at_a_time() {
        let steps = [
            Duration::from_millis(30),
            Duration::from_millis(90),
            Duration::from_secs(3600),
        ];
        let (_dir, _cdn, p) = setup(PictureCaps::default());
        let p = p.with_failure_steps(&steps);
        assert!(!p.recently_failed("a"));
        p.remember_failure("a");
        assert!(p.recently_failed("a"));
        std::thread::sleep(Duration::from_millis(40));
        assert!(!p.recently_failed("a"), "the first wait is over");
        p.remember_failure("a");
        std::thread::sleep(Duration::from_millis(40));
        assert!(p.recently_failed("a"), "the second wait is longer");
        std::thread::sleep(Duration::from_millis(70));
        assert!(!p.recently_failed("a"));
        p.remember_failure("a");
        std::thread::sleep(Duration::from_millis(100));
        assert!(p.recently_failed("a"), "the third is an hour");
        // A full table: a new picture takes the place of the oldest one only.
        let (_dir, _cdn, q) = setup(PictureCaps::default());
        let q = q.with_failure_steps(&[Duration::from_secs(3600)]);
        for n in 0..MAX_FAILED {
            q.remember_failure(&format!("k{n}"));
        }
        q.remember_failure("new");
        assert!(q.recently_failed("new"));
        assert!(!q.recently_failed("k0"), "the oldest went");
        assert!(q.recently_failed("k1") && q.recently_failed(&format!("k{}", MAX_FAILED - 1)));
        assert_eq!(q.failed.lock().unwrap().len(), MAX_FAILED);
    }

    #[test]
    fn the_trim_never_takes_a_picture_that_is_pinned() {
        let caps = PictureCaps {
            cache_bytes: 100,
            ..PictureCaps::default()
        };
        let (dir, cdn, p) = setup(caps);
        let mut urls = Vec::new();
        for n in 1..=4u32 {
            let raw = numbered(n);
            put(&cdn, &raw, &jpeg(80));
            urls.push(url(&raw));
        }
        let first = get(&p, MediaSize::Full, &numbered(1)).unwrap();
        // The cache can read mtimes at whole-second precision.
        std::fs::File::options()
            .write(true)
            .open(&first)
            .unwrap()
            .set_modified(SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        p.pin(std::iter::once(Pictures::stem(7, &urls[0])).collect());
        for n in 2..=4u32 {
            get(&p, MediaSize::Full, &numbered(n)).unwrap();
        }
        assert!(first.exists(), "pinned: kept past the cap");
        p.pin(std::collections::HashSet::new());
        p.trim(None);
        assert!(!first.exists(), "unpinned: the oldest goes");
        let _ = dir;
    }

    #[test]
    fn headers_that_do_not_hold_together_are_not_believed() {
        let size = |kind: Kind, bytes: &[u8]| {
            image_size(
                kind,
                &mut std::io::Cursor::new(bytes.to_vec()),
                bytes.len() as u64,
            )
        };
        assert_eq!(size(Kind::Jpeg, &jpeg_sized(100, 50)), Some((100, 50)));
        // A frame whose declared length does not fit its components, or runs past the file.
        let mut bad = jpeg_sized(100, 50);
        bad[5] = 20;
        assert_eq!(size(Kind::Jpeg, &bad), None);
        let mut bad = jpeg_sized(100, 50);
        bad[11] = 0; // no components
        assert_eq!(size(Kind::Jpeg, &bad), None);
        assert_eq!(
            size(Kind::Jpeg, &jpeg_sized(100, 50)[..12]),
            None,
            "cut inside the frame"
        );
        // A PNG whose header is not 13 bytes long, or whose CRC is wrong.
        assert_eq!(size(Kind::Png, &png_sized(10, 20)), Some((10, 20)));
        let mut bad = png_sized(10, 20);
        bad[11] = 12;
        assert_eq!(size(Kind::Png, &bad), None);
        let mut bad = png_sized(10, 20);
        bad[20] ^= 1;
        assert_eq!(
            size(Kind::Png, &bad),
            None,
            "the CRC says the size was changed"
        );
        assert_eq!(size(Kind::Png, &png_sized(10, 20)[..30]), None);
    }

    #[test]
    fn a_file_in_the_cache_over_the_size_rule_is_refused_by_a_look_and_taken_away_by_an_ask() {
        let (dir, cdn, p) = setup(sized_caps());
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        let u = url(U1);
        let stem = Pictures::stem(7, &u);
        let big = folder.join(format!("{stem}.jpg"));
        std::fs::write(&big, jpeg_sized(60000, 60000)).unwrap();
        // A look only looks: two readers that meet the file must not delete a fresh
        // replacement another ask put there between the look and the delete.
        assert_eq!(p.cached(7, &u, MediaSize::Full), None);
        assert!(big.exists(), "a look never deletes");
        // An ask takes it away under the URL's lock, and puts the right one there.
        put(&cdn, U1, &jpeg_sized(1000, 1000));
        assert!(get(&p, MediaSize::Full, U1).is_ok());
        assert_eq!(std::fs::read(&big).unwrap(), jpeg_sized(1000, 1000));
    }

    #[test]
    fn a_local_fault_before_the_request_costs_the_gate_nothing() {
        let (dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let folder = dir.path().join("cache/steam-media");
        std::fs::create_dir_all(&folder).unwrap();
        // A folder where the draft's file should be: the draft cannot be made.
        let stem = Pictures::stem(7, &url(U1));
        std::fs::create_dir(folder.join(format!("{stem}.draft"))).unwrap();
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let got = p.get_with(
            7,
            &url(U1),
            MediaSize::Full,
            false,
            &|| true,
            &|| false,
            &|| {
                asked.fetch_add(1, Ordering::AcqRel);
                true
            },
        );
        assert!(got.is_err());
        assert_eq!(
            asked.load(Ordering::Acquire),
            0,
            "the gate is asked after the draft"
        );
        assert_eq!(cdn.asked.load(Ordering::Acquire), 0);
    }

    #[test]
    fn a_success_clears_the_wait_of_every_limit_the_file_fits() {
        let (_dir, cdn, p) = setup(PictureCaps {
            thumb_bytes: 100,
            full_bytes: 1000,
            ..PictureCaps::default()
        });
        put(&cdn, U1, &jpeg(60));
        let key = Pictures::stem(7, &url(U1));
        p.remember_failure(&format!("{key}@100"));
        p.remember_failure(&format!("{key}@1000"));
        p.remember_failure(&key);
        p.failed
            .lock()
            .unwrap()
            .iter_mut()
            .for_each(|(_, v)| v.0 -= Duration::from_secs(7200));
        // Retry past the waits (they ran out above): the file is 60 bytes, it fits both.
        assert!(get(&p, MediaSize::Full, U1).is_ok());
        assert!(p.failed.lock().unwrap().is_empty());
        // A file larger than the small limit does not clear the small limit's wait.
        let big = numbered(2);
        put(&cdn, &big, &jpeg(500));
        let key = Pictures::stem(7, &url(&big));
        p.remember_failure(&format!("{key}@100"));
        p.failed
            .lock()
            .unwrap()
            .iter_mut()
            .for_each(|(_, v)| v.0 -= Duration::from_secs(7200));
        assert!(get(&p, MediaSize::Full, &big).is_ok());
        assert!(p.failed.lock().unwrap().contains_key(&format!("{key}@100")));
    }

    #[test]
    fn cheap_header_checks_find_a_png_without_data_a_scan_that_lies_and_a_frame_over_its_canvas() {
        let size = |kind: Kind, bytes: &[u8]| {
            image_size(
                kind,
                &mut std::io::Cursor::new(bytes.to_vec()),
                bytes.len() as u64,
            )
        };
        // PNG: no image data before the end.
        let mut no_data = png_sized(10, 20);
        no_data.drain(33..49); // the IDAT chunk
        assert_eq!(size(Kind::Png, &no_data), None);
        assert_eq!(size(Kind::Png, &png_sized(10, 20)), Some((10, 20)));
        // JPEG: a scan whose length does not fit the components it names.
        let mut bad_scan = jpeg_sized(100, 50);
        let at = bad_scan.windows(2).position(|w| w == [0xFF, 0xDA]).unwrap();
        bad_scan[at + 3] = 9;
        assert_eq!(size(Kind::Jpeg, &bad_scan), None);
        let mut too_many = jpeg_sized(100, 50);
        too_many[at + 4] = 3;
        assert_eq!(
            size(Kind::Jpeg, &too_many),
            None,
            "three components named, one in the frame"
        );
    }

    #[test]
    fn the_gate_is_asked_only_before_a_real_request() {
        let (_dir, cdn, p) = setup(PictureCaps::default());
        put(&cdn, U1, &jpeg(40));
        let asked = std::sync::atomic::AtomicUsize::new(0);
        let gate_no = || {
            asked.fetch_add(1, Ordering::AcqRel);
            false
        };
        let go = |gate: &dyn Fn() -> bool| {
            p.get_with(
                7,
                &url(U1),
                MediaSize::Full,
                false,
                &|| true,
                &|| false,
                gate,
            )
        };
        assert!(go(&gate_no).is_err());
        assert_eq!(
            (
                asked.load(Ordering::Acquire),
                cdn.asked.load(Ordering::Acquire)
            ),
            (1, 0)
        );
        // The refusal is not the picture's failure: the next go succeeds at once.
        assert!(go(&|| true).is_ok());
        // A hit in the cache never asks.
        assert!(go(&gate_no).is_ok());
        assert_eq!(asked.load(Ordering::Acquire), 1);
        // A picture in its wait is not asked either (the gate counts requests, not tries).
        put(
            &cdn,
            &numbered(2),
            b"not a picture, not a picture, not a picture",
        );
        assert!(
            p.get_with(
                7,
                &url(&numbered(2)),
                MediaSize::Full,
                false,
                &|| true,
                &|| false,
                &|| true
            )
            .is_err()
        );
        let before = asked.load(Ordering::Acquire);
        assert!(
            p.get_with(
                7,
                &url(&numbered(2)),
                MediaSize::Full,
                false,
                &|| true,
                &|| false,
                &|| {
                    asked.fetch_add(1, Ordering::AcqRel);
                    true
                }
            )
            .is_err()
        );
        assert_eq!(
            asked.load(Ordering::Acquire),
            before,
            "waiting: no request, no count"
        );
    }

    #[test]
    fn a_success_ends_the_run_of_failures_and_a_size_failure_is_about_its_limit() {
        let (_dir, cdn, p) = setup(PictureCaps {
            thumb_bytes: 100,
            full_bytes: 1000,
            ..PictureCaps::default()
        });
        let p = p.with_failure_steps(&[Duration::from_secs(3600)]);
        put(&cdn, U1, &jpeg(500));
        // Too large for a thumbnail: the full size of the same URL is still asked.
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert!(get(&p, MediaSize::Thumb, U1).is_err());
        assert_eq!(
            cdn.asked.load(Ordering::Acquire),
            1,
            "the thumb limit's failure waits"
        );
        assert!(
            get(&p, MediaSize::Full, U1).is_ok(),
            "the other limit is another matter"
        );
        // A success clears the strikes: the next failure starts the waits over.
        let key = Pictures::stem(7, &url(&numbered(3)));
        p.remember_failure(&key);
        p.remember_failure(&key);
        assert_eq!(p.failed.lock().unwrap()[&key].1, 2);
        put(&cdn, &numbered(3), &jpeg(40));
        p.failed.lock().unwrap().get_mut(&key).unwrap().0 -= Duration::from_secs(7200);
        assert!(get(&p, MediaSize::Full, &numbered(3)).is_ok());
        assert!(!p.failed.lock().unwrap().contains_key(&key));
    }

    #[test]
    fn names_are_exactly_the_daemons_own() {
        for ok in [
            format!("7-{H1}.jpg"),
            format!("4294967295-{H1}.jpg"),
            format!("1-{H1}.png"),
        ] {
            assert!(is_picture_name(&ok), "{ok}");
        }
        // A WebP of an older daemon is its own name too, but no picture it keeps.
        assert!(!is_picture_name(&format!("7-{H1}.webp")));
        assert!(is_old_webp_name(&format!("4294967295-{H1}.webp")));
        for bad in [
            format!("07-{H1}.webp"),
            format!("7-{H1}webp"),
            format!("7-{H1}.jpg"),
            "notes.webp".to_owned(),
        ] {
            assert!(!is_old_webp_name(&bad), "{bad}");
        }
        for bad in [
            format!("07-{H1}.jpg"),
            format!("0-{H1}.jpg"),
            format!("+7-{H1}.jpg"),
            format!("4294967296-{H1}.jpg"),
            format!("7-{}.jpg", H1.to_uppercase()),
            "7-0123456789abcde.jpg".to_owned(),
            "7-0123456789abcdef0.jpg".to_owned(),
            "7-0123456789abcdeg.jpg".to_owned(),
            format!("7-{H1}.gif"),
            format!("7-{H1}"),
            format!("7-{H1}.jpg.bak"),
            format!("../7-{H1}.jpg"),
            "7-s1-thumb.jpg".to_owned(),
            ".jpg".to_owned(),
        ] {
            assert!(!is_picture_name(&bad), "{bad}");
        }
        assert!(is_draft_name(&format!("7-{H1}.draft")));
        assert!(!is_draft_name("notes.draft"));
        assert!(!is_draft_name(&format!("007-{H1}.draft")));
    }
}

#[cfg(test)]
mod unix_tests;
