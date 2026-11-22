//! The trailer media cache: `media/trailers/` in the data folder, filled by
//! the daemon through `asobia-net` and played by the window as local files
//! (the window itself never opens a network connection).
//!
//! ```text
//! media/trailers/<appid>-v2-<16 hex>/   one entry: one download of one trailer
//!   v-init.mp4, v-00001.mp4, ...        the pieces (names the daemon chose)
//!   a-init.mp4, a-00001.mp4, ...        its audio, when the audio is separate
//!   view-<n>.m3u8, view-<n>-v.m3u8, ... what an answer handed out while it downloaded
//!   master.m3u8, video.m3u8, audio.m3u8 the whole trailer, written at the end
//!   entry.json                          written last: the entry is complete
//! ```
//!
//! **Playing while it downloads.** The pieces are fetched in the order they
//! play (video and audio by time) and each is put into place whole (a
//! draft renamed). Once [`READY_AHEAD_S`] of both tracks are there, an
//! answer hands out a *view*: playlists of the pieces so far without
//! `#EXT-X-ENDLIST`, which Qt's FFmpeg reads as a live stream: it plays,
//! reads the playlist again when it runs out and waits for the next piece
//! (it gives up after 100 reads that bring nothing new, about 150 s with
//! Steam's 3 s pieces). The end of the download writes the end into every
//! view. Why a view of its own per answer: FFmpeg starts a live stream
//! three pieces before its end (`live_start_index`, which Qt 6.12 does not
//! let a player set), so a view lists at most [`VIEW_LEAD`] pieces for
//! [`VIEW_HOLD`] after it was made, while the window opens it, and then
//! everything there is (measured 22.11.2026, `docs/spec/ipc.md`, "Online
//! trailers").
//!
//! **What is checked.** Every playlist and piece URL is resolved against
//! its playlist and checked (`HttpsUrl::join`: https on Steam's video hosts)
//! before the first piece is fetched. Each piece streams to its draft under
//! the caps ([`Caps`]), never whole in memory, and must start with an ISO
//! BMFF box of a piece (`styp`, `moof`, `sidx`, ...; an init piece `ftyp`
//! or `moov`), so a piece can never be a playlist of its own. The local
//! playlists are written from typed data only (the daemon's names, checked
//! durations), so no URL, absolute path, `..` or other line can be in one.
//!
//! **Complete, partial, gone.** Only a folder with `entry.json` is an entry,
//! and it is checked whenever it is read: every file with its recorded
//! size, the playlists byte for byte what the daemon would write. A folder
//! without one is a download: served only by the run that is downloading it
//! (in memory, [`MediaCache::answer`]), never after a restart, and removed
//! once nothing wrote to it for [`STALE_PARTIAL`].
//!
//! **Housekeeping** ([`MediaCache::trim`], at start and after each
//! download). Nothing is renamed or replaced in place: a new download is a
//! new folder, so a window playing an entry never has it moved away. The
//! cache keeps at most [`Caps::cache_bytes`] counted on disk; the least
//! recently played go first, but never one handed out in the last
//! [`IN_USE`]. Only names of this layout are touched (and the first
//! layout's leftovers, an hour old); another daemon's layout is skipped.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use asobia_net::{Fetch, HttpsUrl, NetError};
use serde::{Deserialize, Serialize};

use super::hls::{self, HlsError};

/// The folder of the cache, under the data folder: its parts, joined one by one so the path
/// has one kind of separator.
pub const MEDIA_FOLDER: [&str; 2] = ["media", "trailers"];

const ENTRY_FILE: &str = "entry.json";
const ENTRY_VERSION: u32 = 2;
/// The layout's mark in a folder name: `<appid>-v2-<16 hex>`.
const LAYOUT: &str = "v2";
const MAX_ENTRY_BYTES: u64 = 256 * 1024;

/// Seconds of both tracks there before a download in progress is handed out.
pub const READY_AHEAD_S: f64 = 6.0;

/// The most pieces a new view lists (FFmpeg starts a live stream this many
/// pieces before the end of what it reads first).
pub const VIEW_LEAD: usize = 3;

/// How long a new view lists no more than [`VIEW_LEAD`] pieces: the time a
/// window has to open it.
pub const VIEW_HOLD: Duration = Duration::from_secs(5);

/// The most views of one download; then the newest is handed out again.
/// Each costs a rewrite as the download grows: measured 22.11.2026, 16 views
/// (an asker making a new one every hold) slowed a 49 MB download from 33 s
/// to 107 s.
pub const MAX_VIEWS: u32 = 8;

/// How often a view that lists more than [`VIEW_LEAD`] pieces is written
/// again at most while the download runs.
pub const VIEW_REFRESH: Duration = Duration::from_secs(1);

/// A folder without an entry that nothing wrote to for this long is a
/// download that will not end (a run that stopped): it is removed.
pub const STALE_PARTIAL: Duration = Duration::from_secs(5 * 60);

/// An entry handed out this recently may be playing: it is not removed.
pub const IN_USE: Duration = Duration::from_secs(10 * 60);

/// The first layout's folders (`<appid>`, `<appid>.part-<n>`, `<appid>.old-<n>`)
/// are removed once untouched for this long.
const LEGACY_STALE: Duration = Duration::from_secs(3600);

/// How long a playlist that the window is reading may block its rewrite
/// (Windows refuses to rename over a file another program has open).
const REWRITE_PATIENCE: Duration = Duration::from_millis(250);

/// The same for the last write of a download, which must land.
const FINAL_PATIENCE: Duration = Duration::from_secs(3);

/// The first box an init piece may start with.
const INIT_BOXES: [&[u8; 4]; 2] = [b"ftyp", b"moov"];

/// The first box a media piece may start with.
const PIECE_BOXES: [&[u8; 4]; 5] = [b"styp", b"moof", b"sidx", b"emsg", b"prft"];

/// The limits of the cache.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// All files of one trailer.
    pub trailer_bytes: u64,
    /// One piece.
    pub segment_bytes: u64,
    /// The whole cache; the least recently played go first.
    pub cache_bytes: u64,
    /// One whole download.
    pub deadline: Duration,
    /// How long a new view holds back ([`VIEW_HOLD`]; tests make it short).
    pub view_hold: Duration,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            trailer_bytes: 80 * 1024 * 1024,
            segment_bytes: 16 * 1024 * 1024,
            cache_bytes: 1024 * 1024 * 1024,
            deadline: Duration::from_secs(180),
            view_hold: VIEW_HOLD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum MediaError {
    #[error("{}", .0.key())]
    Net(NetError),
    #[error("{}", .0.key())]
    Hls(HlsError),
    /// A playlist named a file off Steam's video hosts, or not https.
    #[error("media.refused_url")]
    RefusedUrl,
    #[error("media.too_large")]
    TooLarge,
    #[error("media.too_slow")]
    TooSlow,
    /// A piece that does not start like a piece of fragmented MP4.
    #[error("media.not_a_piece")]
    NotAPiece,
    #[error("media.io")]
    Io,
}

impl MediaError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Net(e) => e.key(),
            Self::Hls(e) => e.key(),
            Self::RefusedUrl => "media.refused_url",
            Self::TooLarge => "media.too_large",
            Self::TooSlow => "media.too_slow",
            Self::NotAPiece => "media.not_a_piece",
            Self::Io => "media.io",
        }
    }

    /// A failure of this computer (a disk, a file another program held),
    /// not of the trailer or the network: worth trying again soon.
    pub fn is_local(&self) -> bool {
        matches!(self, Self::Io)
    }
}

/// What the cache has of a game's trailer now.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The whole trailer: the master playlist the window plays.
    Complete(PathBuf),
    /// Playable while the rest downloads: a view's master playlist, and how
    /// much is there (0 to 1, by play time).
    Partial { path: PathBuf, progress: f32 },
    /// Downloading, not enough there to play yet; how much, once known.
    Pending { progress: Option<f32> },
    /// Neither a download of this run nor a complete entry.
    Missing,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Track {
    target_duration: u32,
    /// The size of the init piece, if there is one.
    init: Option<u64>,
    /// (duration as written in the playlist, size).
    segments: Vec<(String, u64)>,
}

/// A complete entry, as `entry.json` keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    v: u32,
    /// The URL it came from: another URL for the game is downloaded anew.
    source: String,
    bandwidth: u64,
    resolution: Option<(u32, u32)>,
    codecs: Option<String>,
    video: Track,
    audio: Option<Track>,
    total_bytes: u64,
}

impl Entry {
    fn tracks(&self) -> impl Iterator<Item = (char, &Track)> {
        [('v', Some(&self.video)), ('a', self.audio.as_ref())]
            .into_iter()
            .filter_map(|(c, t)| t.map(|t| (c, t)))
    }

    /// Every file of the entry with its size (playlists not included).
    fn files(&self) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        for (track, t) in self.tracks() {
            if let Some(bytes) = t.init {
                out.push((hls::init_name(track), bytes));
            }
            for (i, (_, bytes)) in t.segments.iter().enumerate() {
                out.push((hls::segment_name(track, i), *bytes));
            }
        }
        out
    }

    /// The playlists the daemon writes for the whole entry.
    fn playlists(&self) -> Vec<(String, String)> {
        let mut out = vec![(
            hls::MASTER_NAME.to_owned(),
            hls::render_master(
                self.bandwidth,
                self.resolution,
                self.codecs.as_deref(),
                self.audio.is_some(),
                None,
            ),
        )];
        for (track, t) in self.tracks() {
            let durations: Vec<String> = t.segments.iter().map(|(d, _)| d.clone()).collect();
            out.push((
                hls::playlist_name(track, None),
                hls::render_media(track, t.target_duration, t.init.is_some(), &durations, true),
            ));
        }
        out
    }

    /// The entry as the daemon itself would have written it.
    fn sane(&self, caps: &Caps) -> bool {
        let track_ok = |t: &Track| {
            !t.segments.is_empty()
                && t.segments.len() <= hls::MAX_SEGMENTS
                && t.target_duration > 0
                && t.target_duration <= 3600
                && t.segments.iter().all(|(d, _)| duration_ok(d))
        };
        let codecs_ok = self.codecs.as_deref().is_none_or(codecs_ok);
        let sum: u64 = self
            .files()
            .iter()
            .fold(0u64, |s, (_, b)| s.saturating_add(*b));
        self.v == ENTRY_VERSION
            && track_ok(&self.video)
            && self.audio.as_ref().is_none_or(track_ok)
            && codecs_ok
            && sum == self.total_bytes
            && sum <= caps.trailer_bytes
    }
}

/// A duration as the daemon writes one: digits and at most one dot.
fn duration_ok(d: &str) -> bool {
    !d.is_empty()
        && d.len() <= 10
        && d.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        && d.bytes().filter(|&b| b == b'.').count() <= 1
}

fn codecs_ok(c: &str) -> bool {
    c.len() <= 64
        && c.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b',')
}

/// What a download's playlists say, once its source's playlists were read:
/// everything a view needs.
#[derive(Debug, Clone)]
struct Shape {
    bandwidth: u64,
    resolution: Option<(u32, u32)>,
    codecs: Option<String>,
    /// Video first, then the audio when it is separate.
    tracks: Vec<TrackShape>,
}

#[derive(Debug, Clone)]
struct TrackShape {
    letter: char,
    target_duration: u32,
    has_init: bool,
    /// Every piece's duration, as written.
    durations: Vec<String>,
    /// The same in seconds.
    seconds: Vec<f64>,
}

impl TrackShape {
    fn seconds_of(&self, pieces: usize) -> f64 {
        self.seconds.iter().take(pieces).sum()
    }
    fn total(&self) -> f64 {
        self.seconds.iter().sum()
    }
}

/// One view: playlists of a download in progress, handed out by one answer.
#[derive(Debug, Clone)]
struct View {
    n: u32,
    made: Instant,
    /// Pieces per track as last written (none yet: `None`).
    listed: Option<Vec<usize>>,
    ended: bool,
    /// When it was last written.
    written: Instant,
}

#[derive(Debug, Default)]
struct LiveState {
    shape: Option<Shape>,
    /// The init pieces are there.
    init_done: bool,
    /// Pieces there, per track.
    done: Vec<usize>,
    views: Vec<View>,
    next_view: u32,
    /// The download ended (completed or failed): views were closed.
    ended: bool,
    /// [`Caps::view_hold`].
    hold: Duration,
}

/// A download of this run, shared by its thread and the answers.
struct Live {
    dir: PathBuf,
    source: String,
    state: Mutex<LiveState>,
}

impl Live {
    fn lock(&self) -> std::sync::MutexGuard<'_, LiveState> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl LiveState {
    fn progress(&self) -> Option<f32> {
        let shape = self.shape.as_ref()?;
        let total: f64 = shape.tracks.iter().map(TrackShape::total).sum();
        let have: f64 = shape
            .tracks
            .iter()
            .zip(&self.done)
            .map(|(t, &n)| t.seconds_of(n))
            .sum();
        (total > 0.0).then(|| (have / total).clamp(0.0, 1.0) as f32)
    }

    /// Enough of every track to start: [`READY_AHEAD_S`], or all of it.
    fn playable(&self) -> bool {
        let Some(shape) = self.shape.as_ref() else {
            return false;
        };
        self.init_done
            && shape
                .tracks
                .iter()
                .zip(&self.done)
                .all(|(t, &n)| n > 0 && (n == t.seconds.len() || t.seconds_of(n) >= READY_AHEAD_S))
    }

    /// The pieces per track a view lists now.
    fn listing(&self, view: &View, now: Instant) -> Vec<usize> {
        let held = now.saturating_duration_since(view.made) < self.hold;
        self.done
            .iter()
            .map(|&n| {
                if held && !self.ended {
                    n.min(VIEW_LEAD)
                } else {
                    n
                }
            })
            .collect()
    }

    /// Writes what changed in each view. A playlist the window holds open
    /// may refuse its rewrite: that view is written again next time.
    fn refresh(&mut self, dir: &Path, now: Instant, patience: Duration) {
        let Some(shape) = self.shape.clone() else {
            return;
        };
        for i in 0..self.views.len() {
            let listing = self.listing(&self.views[i], now);
            let view = &mut self.views[i];
            if view.listed.as_ref() == Some(&listing) && view.ended == self.ended {
                continue;
            }
            // A view well ahead of its start is written at most every VIEW_REFRESH: each
            // write is a new file, and every view would be written for every piece.
            // (Not before its first full listing after the hold.)
            let early = view.written.saturating_duration_since(view.made) < self.hold
                || view
                    .listed
                    .as_ref()
                    .is_none_or(|l| l.iter().any(|&n| n < VIEW_LEAD));
            let due = now.saturating_duration_since(view.written) >= VIEW_REFRESH;
            if !(self.ended || early || due) {
                continue;
            }
            if write_view(dir, &shape, view.n, &listing, self.ended, patience).is_ok() {
                view.listed = Some(listing);
                view.ended = self.ended;
                view.written = now;
            }
        }
    }

    /// The view an answer hands out: the newest while it still holds back
    /// (any window may open it), else a new one.
    fn view_for_answer(&mut self, dir: &Path, now: Instant) -> Option<u32> {
        if let Some(view) = self.views.last()
            && view.listed.is_some()
            && (now.saturating_duration_since(view.made) < self.hold || self.next_view >= MAX_VIEWS)
        {
            return Some(view.n);
        }
        let shape = self.shape.clone()?;
        let n = self.next_view;
        self.next_view += 1;
        let mut view = View {
            n,
            made: now,
            listed: None,
            ended: false,
            written: now,
        };
        let listing = self.listing(&view, now);
        write_view(dir, &shape, n, &listing, self.ended, REWRITE_PATIENCE).ok()?;
        view.listed = Some(listing);
        view.ended = self.ended;
        self.views.push(view);
        Some(n)
    }
}

/// A view's playlists: its media playlists first, then its master, so a
/// master that exists names playlists that exist. `ended`: the download is
/// over (complete, or failed: then the view ends where the pieces end, and
/// a window playing it reaches its end instead of waiting).
fn write_view(
    dir: &Path,
    shape: &Shape,
    n: u32,
    listing: &[usize],
    ended: bool,
    patience: Duration,
) -> Result<(), MediaError> {
    for (t, &count) in shape.tracks.iter().zip(listing) {
        let listed = t.durations.get(..count).unwrap_or(&t.durations);
        let text = hls::render_media(t.letter, t.target_duration, t.has_init, listed, ended);
        write_whole(
            &dir.join(hls::playlist_name(t.letter, Some(n))),
            text.as_bytes(),
            patience,
        )?;
    }
    let master = dir.join(hls::view_master_name(n));
    if !master.exists() {
        let text = hls::render_master(
            shape.bandwidth,
            shape.resolution,
            shape.codecs.as_deref(),
            shape.tracks.len() > 1,
            Some(n),
        );
        write_whole(&master, text.as_bytes(), patience)?;
    }
    Ok(())
}

/// The cache of one data folder.
pub struct MediaCache {
    root: PathBuf,
    caps: Caps,
    /// The downloads of this run, by app id.
    live: Mutex<HashMap<u32, Arc<Live>>>,
}

impl MediaCache {
    pub fn new(data_dir: &Path, caps: Caps) -> Self {
        Self {
            root: data_dir.join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1]),
            caps,
            live: Mutex::new(HashMap::new()),
        }
    }

    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<u32, Arc<Live>>> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// What there is of `source`, the trailer of `appid`; see [`Answer`].
    /// A complete entry handed out is marked played now. `playing`: the asker already plays
    /// a view of this download and only wants to know how it stands, so no new view is made
    /// (the newest is named; each view costs a rewrite per piece).
    pub fn answer(&self, appid: u32, source: &str, playing: bool) -> Answer {
        let live = self.live().get(&appid).cloned();
        if let Some(live) = live {
            let mut state = live.lock();
            if !state.ended {
                if live.source != source {
                    // Another trailer of the game is downloading; this one comes after.
                    return Answer::Pending { progress: None };
                }
                let now = Instant::now();
                state.refresh(&live.dir, now, REWRITE_PATIENCE);
                let progress = state.progress();
                let view = match (state.playable(), playing) {
                    (false, _) => None,
                    (true, true) => state.views.last().map(|v| v.n),
                    (true, false) => state.view_for_answer(&live.dir, now),
                };
                if let Some(n) = view {
                    return Answer::Partial {
                        path: live.dir.join(hls::view_master_name(n)),
                        progress: progress.unwrap_or(0.0),
                    };
                }
                return Answer::Pending { progress };
            }
        }
        match self.complete(appid, source) {
            Some(path) => Answer::Complete(path),
            None => Answer::Missing,
        }
    }

    /// The master playlist of a complete entry of `source` for `appid`
    /// that passes every check; marks it played now.
    fn complete(&self, appid: u32, source: &str) -> Option<PathBuf> {
        let prefix = format!("{appid}-{LAYOUT}-");
        let mut best: Option<(SystemTime, PathBuf)> = None;
        for item in std::fs::read_dir(&self.root).ok()?.flatten() {
            let name = item.file_name().to_string_lossy().into_owned();
            if !name.starts_with(&prefix) || !matches!(classify(&name), Folder::Entry(_)) {
                continue;
            }
            let dir = item.path();
            if self.whole(&dir, source) {
                let used = modified(&dir.join(ENTRY_FILE));
                if best.as_ref().is_none_or(|(t, _)| used > *t) {
                    best = Some((used, dir));
                }
            }
        }
        let (_, dir) = best?;
        touch(&dir.join(ENTRY_FILE));
        Some(dir.join(hls::MASTER_NAME))
    }

    /// The folder holds a complete entry of `source`: every file there with
    /// its recorded size, the playlists exactly what the daemon writes.
    fn whole(&self, dir: &Path, source: &str) -> bool {
        let Some(entry) = read_entry(dir) else {
            return false;
        };
        if entry.source != source || !entry.sane(&self.caps) {
            return false;
        }
        let files_ok = entry.files().iter().all(|(name, bytes)| {
            std::fs::symlink_metadata(dir.join(name))
                .is_ok_and(|m| m.is_file() && m.len() == *bytes)
        });
        files_ok
            && entry.playlists().iter().all(|(name, text)| {
                read_small(&dir.join(name), hls::MAX_PLAYLIST_BYTES)
                    .is_some_and(|on_disk| on_disk == text.as_bytes())
            })
    }

    /// Downloads `source` (an HLS master playlist on one of `hosts`) for
    /// `appid` into a new entry, under the caps, while [`MediaCache::answer`]
    /// hands it out as it grows; then trims the cache. Returns the complete
    /// entry's master playlist.
    pub fn download(
        &self,
        fetch: &dyn Fetch,
        appid: u32,
        source: &HttpsUrl,
        hosts: &[&str],
    ) -> Result<PathBuf, MediaError> {
        std::fs::create_dir_all(&self.root).map_err(|_| MediaError::Io)?;
        let dir = self.root.join(format!("{appid}-{LAYOUT}-{:016x}", nonce()));
        std::fs::create_dir(&dir).map_err(|_| MediaError::Io)?;
        let live = Arc::new(Live {
            dir: dir.clone(),
            source: source.as_str().to_owned(),
            state: Mutex::new(LiveState {
                hold: self.caps.view_hold,
                ..LiveState::default()
            }),
        });
        self.live().insert(appid, Arc::clone(&live));
        let result = Download {
            fetch,
            hosts,
            caps: &self.caps,
            live: &live,
            started: Instant::now(),
            total: 0,
        }
        .run(source)
        .and_then(|entry| commit(&dir, &entry));
        {
            // Every view gets its end: a window playing one plays to the
            // end of what is there instead of waiting.
            let mut state = live.lock();
            state.ended = true;
            state.refresh(&dir, Instant::now(), FINAL_PATIENCE);
        }
        self.live().remove(&appid);
        if result.is_err() && live.lock().views.is_empty() {
            // Nothing was handed out: nobody plays it.
            let _ = std::fs::remove_dir_all(&dir);
        }
        self.trim(Some(appid));
        result.map(|()| dir.join(hls::MASTER_NAME))
    }

    /// Keeps the cache under its size, at start and after each download:
    /// removes downloads that will not end ([`STALE_PARTIAL`]), entries of
    /// a game that a newer entry replaced, the first layout's leftovers,
    /// then the least recently played entries. Never a download of this
    /// run, an entry handed out in the last [`IN_USE`], or `keep`. Bytes
    /// are counted on disk.
    pub fn trim(&self, keep: Option<u32>) {
        self.trim_at(keep, SystemTime::now());
    }

    /// [`MediaCache::trim`] as if it were `now` (tests look ahead in time).
    fn trim_at(&self, keep: Option<u32>, now: SystemTime) {
        let Ok(list) = std::fs::read_dir(&self.root) else {
            return;
        };
        let running: Vec<PathBuf> = self.live().values().map(|l| l.dir.clone()).collect();
        let older = |t: SystemTime, age: Duration| now.duration_since(t).is_ok_and(|d| d > age);
        // (appid, last played, bytes, folder) of every complete entry.
        let mut entries: Vec<(u32, SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0u64;
        for item in list.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let is_dir = std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_dir());
            if !is_dir {
                continue;
            }
            match classify(&name) {
                Folder::Entry(appid) => {
                    let bytes = folder_bytes(&path);
                    total = total.saturating_add(bytes);
                    if running.contains(&path)
                        || entry_version(&path).is_some_and(|v| v != u64::from(ENTRY_VERSION))
                    {
                        // Ours downloading, or another daemon's version: left alone.
                        continue;
                    }
                    match read_entry(&path).filter(|e| e.sane(&self.caps)) {
                        Some(_) => {
                            entries.push((appid, modified(&path.join(ENTRY_FILE)), bytes, path));
                        }
                        None => {
                            if older(newest_change(&path), STALE_PARTIAL)
                                && std::fs::remove_dir_all(&path).is_ok()
                            {
                                total = total.saturating_sub(bytes);
                            }
                        }
                    }
                }
                Folder::Legacy => {
                    if older(newest_change(&path), LEGACY_STALE) {
                        let _ = std::fs::remove_dir_all(&path);
                    }
                }
                Folder::Other => {}
            }
        }
        // Newest first per game: the older ones were replaced.
        entries.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)));
        let mut kept: Vec<(u32, SystemTime, u64, PathBuf)> = Vec::new();
        for entry in entries {
            let replaced = kept.last().is_some_and(|k| k.0 == entry.0);
            if replaced {
                if older(entry.1, IN_USE) && std::fs::remove_dir_all(&entry.3).is_ok() {
                    total = total.saturating_sub(entry.2);
                }
                continue;
            }
            kept.push(entry);
        }
        kept.sort_by_key(|e| e.1);
        for (appid, used, bytes, path) in kept {
            if total <= self.caps.cache_bytes {
                break;
            }
            if Some(appid) == keep || !older(used, IN_USE) {
                continue;
            }
            if std::fs::remove_dir_all(&path).is_ok() {
                total = total.saturating_sub(bytes);
            }
        }
    }
}

/// What a folder in the cache is, by its name.
#[derive(Debug, PartialEq, Eq)]
enum Folder {
    /// `<appid>-v2-<16 hex>`: an entry of this layout.
    Entry(u32),
    /// The first layout: `<appid>`, `<appid>.part-<n>`, `<appid>.old-<n>`.
    Legacy,
    /// Anything else (a later layout, the user's own): never touched.
    Other,
}

fn classify(name: &str) -> Folder {
    let digits = |s: &str| !s.is_empty() && s.len() <= 10 && s.bytes().all(|b| b.is_ascii_digit());
    if let Some((appid, rest)) = name.split_once('-')
        && digits(appid)
        && let Some(hex) = rest.strip_prefix(LAYOUT).and_then(|r| r.strip_prefix('-'))
        && hex.len() == 16
        && hex
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && let Ok(appid) = appid.parse()
    {
        return Folder::Entry(appid);
    }
    let legacy = digits(name)
        || [".part-", ".old-"].iter().any(|mark| {
            name.split_once(mark)
                .is_some_and(|(a, n)| digits(a) && n.len() <= 20 && digits(n))
        });
    if legacy {
        Folder::Legacy
    } else {
        Folder::Other
    }
}

/// Writes the whole entry's playlists, then `entry.json`: from then on it
/// is complete.
fn commit(dir: &Path, entry: &Entry) -> Result<(), MediaError> {
    for (name, text) in entry.playlists() {
        write_whole(&dir.join(name), text.as_bytes(), FINAL_PATIENCE)?;
    }
    let json = serde_json::to_vec(entry).map_err(|_| MediaError::Io)?;
    write_whole(&dir.join(ENTRY_FILE), &json, FINAL_PATIENCE)
}

struct Download<'a> {
    fetch: &'a dyn Fetch,
    hosts: &'a [&'a str],
    caps: &'a Caps,
    live: &'a Live,
    started: Instant,
    total: u64,
}

/// A track to fetch: its URLs, all checked before the first piece.
struct Plan {
    letter: char,
    target_duration: u32,
    init: Option<HttpsUrl>,
    pieces: Vec<HttpsUrl>,
    durations: Vec<String>,
}

impl Download<'_> {
    fn run(mut self, source: &HttpsUrl) -> Result<Entry, MediaError> {
        let master = hls::parse_master(&self.text(source)?).map_err(MediaError::Hls)?;
        let choice = hls::choose(&master).map_err(MediaError::Hls)?;
        let mut plans = vec![self.plan('v', &self.resolve(source, &choice.video.uri)?)?];
        if let Some(a) = &choice.audio {
            let url = self.resolve(source, &a.uri)?;
            plans.push(self.plan('a', &url)?);
        }
        let shape = Shape {
            bandwidth: choice.video.bandwidth,
            resolution: choice.video.resolution,
            codecs: choice.video.codecs.clone(),
            tracks: plans
                .iter()
                .map(|p| TrackShape {
                    letter: p.letter,
                    target_duration: p.target_duration,
                    has_init: p.init.is_some(),
                    durations: p.durations.clone(),
                    seconds: p
                        .durations
                        .iter()
                        .map(|d| d.parse::<f64>().unwrap_or(0.0))
                        .collect(),
                })
                .collect(),
        };
        {
            let mut state = self.live.lock();
            state.done = vec![0; plans.len()];
            state.shape = Some(shape.clone());
        }
        let mut inits = Vec::with_capacity(plans.len());
        for plan in &plans {
            inits.push(match &plan.init {
                Some(url) => Some(self.file(url, &hls::init_name(plan.letter), true)?),
                None => None,
            });
        }
        self.live.lock().init_done = true;
        // The pieces in the order they play: always the track that is
        // behind in time (video first when even).
        let mut sizes: Vec<Vec<u64>> = plans
            .iter()
            .map(|p| Vec::with_capacity(p.pieces.len()))
            .collect();
        loop {
            let next = (0..plans.len())
                .filter(|&t| sizes[t].len() < plans[t].pieces.len())
                .min_by(|&a, &b| {
                    let at = shape.tracks[a].seconds_of(sizes[a].len());
                    let bt = shape.tracks[b].seconds_of(sizes[b].len());
                    at.total_cmp(&bt).then(a.cmp(&b))
                });
            let Some(t) = next else { break };
            let i = sizes[t].len();
            let bytes = self.file(
                &plans[t].pieces[i],
                &hls::segment_name(plans[t].letter, i),
                false,
            )?;
            sizes[t].push(bytes);
            let mut state = self.live.lock();
            if let Some(done) = state.done.get_mut(t) {
                *done = i + 1;
            }
            state.refresh(&self.live.dir, Instant::now(), REWRITE_PATIENCE);
        }
        let track = |t: usize| Track {
            target_duration: plans[t].target_duration,
            init: inits[t],
            segments: plans[t]
                .durations
                .iter()
                .cloned()
                .zip(sizes[t].iter().copied())
                .collect(),
        };
        Ok(Entry {
            v: ENTRY_VERSION,
            source: source.as_str().to_owned(),
            bandwidth: shape.bandwidth,
            resolution: shape.resolution,
            codecs: shape.codecs.clone(),
            video: track(0),
            audio: (plans.len() > 1).then(|| track(1)),
            total_bytes: self.total,
        })
    }

    fn resolve(&self, base: &HttpsUrl, reference: &str) -> Result<HttpsUrl, MediaError> {
        base.join(reference, self.hosts)
            .ok_or(MediaError::RefusedUrl)
    }

    fn text(&mut self, url: &HttpsUrl) -> Result<Vec<u8>, MediaError> {
        self.in_time()?;
        self.fetch
            .get(url, hls::MAX_PLAYLIST_BYTES)
            .map_err(MediaError::Net)
    }

    /// A track's playlist read and every URL in it checked.
    fn plan(&mut self, letter: char, playlist: &HttpsUrl) -> Result<Plan, MediaError> {
        let media = hls::parse_media(&self.text(playlist)?).map_err(MediaError::Hls)?;
        let init = media
            .init
            .as_deref()
            .map(|u| self.resolve(playlist, u))
            .transpose()?;
        let pieces = media
            .segments
            .iter()
            .map(|(_, u)| self.resolve(playlist, u))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Plan {
            letter,
            target_duration: media.target_duration,
            init,
            pieces,
            durations: media.segments.into_iter().map(|(d, _)| d).collect(),
        })
    }

    /// One piece, streamed into its draft: at most a piece's cap and what
    /// is left of the trailer's, starting with a box of its kind; then put
    /// into place under `name`.
    fn file(&mut self, url: &HttpsUrl, name: &str, init: bool) -> Result<u64, MediaError> {
        self.in_time()?;
        let left = self.caps.trailer_bytes.saturating_sub(self.total);
        let limit = self.caps.segment_bytes.min(left);
        let path = self.live.dir.join(name);
        let draft = draft_of(&path);
        let file = std::fs::File::create_new(&draft).map_err(|_| MediaError::Io)?;
        let mut sink = PieceSink {
            file: std::io::BufWriter::new(file),
            head: Vec::with_capacity(8),
            failed: false,
        };
        let fetched = self.fetch.get_into(url, limit, &mut sink);
        let flushed = sink.file.flush().is_ok();
        let PieceSink { head, failed, file } = sink;
        drop(file);
        let outcome = match fetched {
            Err(_) if failed || !flushed => Err(MediaError::Io),
            Err(NetError::TooLarge) => Err(MediaError::TooLarge),
            Err(e) => Err(MediaError::Net(e)),
            Ok(n) if n > limit => Err(MediaError::TooLarge),
            Ok(_) if !flushed => Err(MediaError::Io),
            Ok(n) => {
                let allowed: &[&[u8; 4]] = if init { &INIT_BOXES } else { &PIECE_BOXES };
                if starts_with_box(&head, allowed) {
                    Ok(n)
                } else {
                    Err(MediaError::NotAPiece)
                }
            }
        };
        let n = match outcome {
            Ok(n) => n,
            Err(e) => {
                let _ = std::fs::remove_file(&draft);
                return Err(e);
            }
        };
        replace(&draft, &path, REWRITE_PATIENCE)?;
        self.total += n;
        Ok(n)
    }

    fn in_time(&self) -> Result<(), MediaError> {
        if self.started.elapsed() > self.caps.deadline {
            return Err(MediaError::TooSlow);
        }
        Ok(())
    }
}

/// Where a piece streams to: its draft file, remembering the first bytes
/// (for the box check) and whether the disk failed.
struct PieceSink {
    file: std::io::BufWriter<std::fs::File>,
    head: Vec<u8>,
    failed: bool,
}

impl Write for PieceSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = 8usize.saturating_sub(self.head.len());
        self.head.extend(buf.iter().take(room));
        self.file.write(buf).inspect_err(|_| self.failed = true)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush().inspect_err(|_| self.failed = true)
    }
}

/// `head` starts with an ISO BMFF box header of one of `types`: a size of
/// at least 8 (or 1: a 64-bit size follows), then the type.
fn starts_with_box(head: &[u8], types: &[&[u8; 4]]) -> bool {
    let (Some(size), Some(kind)) = (head.get(..4), head.get(4..8)) else {
        return false;
    };
    let size = u32::from_be_bytes([size[0], size[1], size[2], size[3]]);
    (size == 1 || size >= 8) && types.iter().any(|t| t.as_slice() == kind)
}

fn read_small(path: &Path, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let meta = std::fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

fn read_entry(dir: &Path) -> Option<Entry> {
    let meta = std::fs::symlink_metadata(dir).ok()?;
    if !meta.is_dir() {
        return None;
    }
    serde_json::from_slice(&read_small(&dir.join(ENTRY_FILE), MAX_ENTRY_BYTES)?).ok()
}

/// The `v` of a folder's `entry.json`, when it has one that says.
fn entry_version(dir: &Path) -> Option<u64> {
    let bytes = read_small(&dir.join(ENTRY_FILE), MAX_ENTRY_BYTES)?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("v")?
        .as_u64()
}

fn draft_of(path: &Path) -> PathBuf {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".draft");
    PathBuf::from(draft)
}

/// Writes a file whole: a draft next to it, renamed over it.
fn write_whole(path: &Path, bytes: &[u8], patience: Duration) -> Result<(), MediaError> {
    let draft = draft_of(path);
    if std::fs::write(&draft, bytes).is_err() {
        let _ = std::fs::remove_file(&draft);
        return Err(MediaError::Io);
    }
    replace(&draft, path, patience)
}

/// Renames `draft` over `path`, trying again for up to `patience` while
/// another program reads `path` (on Windows a file open for reading cannot
/// be renamed over; the window's FFmpeg reads its playlists again and
/// again). The draft is removed when it does not land.
fn replace(draft: &Path, path: &Path, patience: Duration) -> Result<(), MediaError> {
    let started = Instant::now();
    loop {
        if std::fs::rename(draft, path).is_ok() {
            return Ok(());
        }
        if started.elapsed() >= patience {
            let _ = std::fs::remove_file(draft);
            return Err(MediaError::Io);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Marks an entry played now (its change time), for the cache's order.
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn modified(path: &Path) -> SystemTime {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH)
}

/// The latest change of a folder or a file in it.
fn newest_change(dir: &Path) -> SystemTime {
    let mut newest = modified(dir);
    if let Ok(list) = std::fs::read_dir(dir) {
        for item in list.flatten() {
            if let Ok(t) = item.metadata().and_then(|m| m.modified()) {
                newest = newest.max(t);
            }
        }
    }
    newest
}

/// The bytes of the files in a folder (an entry has no subfolders).
fn folder_bytes(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map_or(0, |list| {
        list.flatten()
            .filter_map(|i| i.metadata().ok())
            .filter(|m| m.is_file())
            .fold(0u64, |s, m| s.saturating_add(m.len()))
    })
}

/// A number for new names.
fn nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
mod windows_tests;

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};

    use super::*;

    pub(crate) const HOSTS: &[&str] = &["video.akamai.steamstatic.com"];
    pub(crate) const BASE: &str = "https://video.akamai.steamstatic.com/store_trailers/10/1/abc/1";

    /// An ISO BMFF box of `kind`, `len` bytes in all.
    pub(crate) fn mp4_box(kind: &[u8; 4], len: usize) -> Vec<u8> {
        let mut out = (len as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.resize(len.max(8), 0);
        out
    }

    /// A CDN in memory: URL to body. Counts the requests. With a gate, a
    /// piece (`chunk-`) is served only while fewer than allowed were.
    #[derive(Default)]
    pub(crate) struct FakeCdn {
        pub(crate) files: Mutex<BTreeMap<String, Vec<u8>>>,
        pub(crate) asked: AtomicUsize,
        pub(crate) gate: Option<(Mutex<usize>, Condvar)>,
        pub(crate) pieces_served: AtomicUsize,
    }

    impl FakeCdn {
        pub(crate) fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
            self.files
                .lock()
                .unwrap()
                .insert(format!("{BASE}/{path}"), body.into());
        }

        /// Steam's layout: a master, a video and an audio playlist, an init
        /// piece and `pieces` pieces each, the last 1.5 s, the others 3 s.
        pub(crate) fn steam_with(pieces: usize) -> FakeCdn {
            let cdn = FakeCdn::default();
            cdn.put(
                "hls_264_master.m3u8?t=1",
                "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",DEFAULT=YES,URI=\"hls_264_3_audio.m3u8\"\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=940x528,AUDIO=\"audio\"\nhls_264_0_video.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360,AUDIO=\"audio\"\nhls_264_2_video.m3u8\n",
            );
            for (playlist, stream) in [("hls_264_0_video.m3u8", 0), ("hls_264_3_audio.m3u8", 3)] {
                let mut text = format!(
                    "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"dash_h264/init-stream{stream}.m4s\"\n"
                );
                for n in 1..=pieces {
                    let d = if n == pieces { "1.5" } else { "3" };
                    text.push_str(&format!(
                        "#EXTINF:{d}\ndash_h264/chunk-stream{stream}-{n:05}.m4s\n"
                    ));
                }
                text.push_str("#EXT-X-ENDLIST\n");
                cdn.put(playlist, text);
                cdn.put(
                    &format!("dash_h264/init-stream{stream}.m4s"),
                    mp4_box(b"ftyp", 10),
                );
                for n in 1..=pieces {
                    cdn.put(
                        &format!("dash_h264/chunk-stream{stream}-{n:05}.m4s"),
                        mp4_box(b"styp", 100),
                    );
                }
            }
            cdn
        }

        pub(crate) fn steam_like() -> FakeCdn {
            FakeCdn::steam_with(2)
        }

        /// [`FakeCdn::steam_with`], serving pieces only as [`FakeCdn::allow`] lets it.
        pub(crate) fn gated(pieces: usize) -> FakeCdn {
            FakeCdn {
                gate: Some((Mutex::new(0), Condvar::new())),
                ..FakeCdn::steam_with(pieces)
            }
        }

        pub(crate) fn allow(&self, pieces: usize) {
            if let Some((allowed, cv)) = &self.gate {
                *allowed.lock().unwrap() = pieces;
                cv.notify_all();
            }
        }
    }

    impl Fetch for FakeCdn {
        fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            if url.as_str().contains("chunk-")
                && let Some((allowed, cv)) = &self.gate
            {
                let mut allowed = allowed.lock().unwrap();
                while self.pieces_served.load(Ordering::Acquire) >= *allowed {
                    let (next, timeout) =
                        cv.wait_timeout(allowed, Duration::from_secs(20)).unwrap();
                    allowed = next;
                    if timeout.timed_out() {
                        return Err(NetError::Timeout);
                    }
                }
                self.pieces_served.fetch_add(1, Ordering::AcqRel);
            }
            let body = self
                .files
                .lock()
                .unwrap()
                .get(url.as_str())
                .cloned()
                .ok_or(NetError::Status(404))?;
            if body.len() as u64 > max_bytes {
                return Err(NetError::TooLarge);
            }
            Ok(body)
        }
    }

    pub(crate) fn master() -> HttpsUrl {
        HttpsUrl::new(&format!("{BASE}/hls_264_master.m3u8?t=1"), HOSTS).unwrap()
    }

    fn cache(dir: &Path) -> MediaCache {
        MediaCache::new(dir, Caps::default())
    }

    pub(crate) fn root(dir: &Path) -> PathBuf {
        dir.join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1])
    }

    pub(crate) fn names(folder: &Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .map(|list| {
                list.map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    }

    /// Every reference in every playlist of `folder` is a plain name of one
    /// of the folder's own files.
    pub(crate) fn playlists_name_only_local_files(folder: &Path) {
        let names = names(folder);
        for name in names.iter().filter(|n| n.ends_with(".m3u8")) {
            let text = std::fs::read_to_string(folder.join(name)).unwrap();
            assert!(
                !text.contains("http") && !text.contains("..") && !text.contains('\r'),
                "{text}"
            );
            for line in text.lines() {
                let refs: Vec<&str> = if line.starts_with('#') {
                    line.split("URI=\"")
                        .skip(1)
                        .map(|r| r.split('"').next().unwrap())
                        .collect()
                } else {
                    vec![line]
                };
                for r in refs {
                    assert!(!r.contains(['/', '\\', ':', '\0']), "{r}");
                    assert!(names.contains(&r.to_owned()), "{name} names {r}");
                }
            }
        }
    }

    fn the_entries(dir: &Path) -> Vec<PathBuf> {
        let mut list: Vec<PathBuf> = std::fs::read_dir(root(dir))
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        list.sort();
        list
    }

    /// The only entry folder in the cache.
    fn the_entry(dir: &Path) -> PathBuf {
        let list = the_entries(dir);
        assert_eq!(list.len(), 1, "{list:?}");
        list.into_iter().next().unwrap()
    }

    fn set_time(path: &Path, time: SystemTime) {
        std::fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    /// The time `by` from now: what a later trim sees.
    fn later(by: Duration) -> SystemTime {
        SystemTime::now() + by
    }

    #[test]
    fn a_steam_trailer_becomes_local_files_with_local_playlists() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let path = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let folder = the_entry(dir.path());
        let name = folder.file_name().unwrap().to_string_lossy().into_owned();
        assert_eq!(classify(&name), Folder::Entry(10));
        assert_eq!(path, folder.join("master.m3u8"));
        assert_eq!(
            names(&folder),
            [
                "a-00001.mp4",
                "a-00002.mp4",
                "a-init.mp4",
                "audio.m3u8",
                "entry.json",
                "master.m3u8",
                "v-00001.mp4",
                "v-00002.mp4",
                "v-init.mp4",
                "video.m3u8",
            ]
        );
        // Only the 528p variant and its audio: 1 + 2 + 3 + 3 requests.
        assert_eq!(cdn.asked.load(Ordering::Acquire), 9);
        playlists_name_only_local_files(&folder);
        let video = std::fs::read_to_string(folder.join("video.m3u8")).unwrap();
        assert!(video.ends_with("#EXT-X-ENDLIST\n"), "{video}");
        assert_eq!(
            cache.answer(10, master().as_str(), false),
            Answer::Complete(path)
        );
        assert_eq!(
            cache.answer(10, "https://video.akamai.steamstatic.com/other.m3u8", false),
            Answer::Missing
        );
        assert_eq!(cache.answer(11, master().as_str(), false), Answer::Missing);
    }

    #[test]
    fn a_changed_cache_entry_is_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let folder = the_entry(dir.path());
        let ok = || {
            matches!(
                cache.answer(10, master().as_str(), false),
                Answer::Complete(_)
            )
        };
        // A playlist that points elsewhere.
        let video = folder.join("video.m3u8");
        let good = std::fs::read(&video).unwrap();
        std::fs::write(
            &video,
            b"#EXTM3U\n#EXTINF:3,\nfile:////server/share/x.mp4\n#EXT-X-ENDLIST\n",
        )
        .unwrap();
        assert!(!ok());
        std::fs::write(&video, &good).unwrap();
        assert!(ok());
        // A piece of another size, or gone.
        std::fs::write(folder.join("v-00001.mp4"), b"short").unwrap();
        assert!(!ok());
        std::fs::remove_file(folder.join("v-00001.mp4")).unwrap();
        assert!(!ok());
        // An entry that names far more bytes than the cap.
        std::fs::write(folder.join(ENTRY_FILE), b"{\"v\":2}").unwrap();
        assert!(!ok());
    }

    /// Waits until `f` holds, for up to 10 s.
    pub(crate) fn until(mut f: impl FnMut() -> bool) -> bool {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if f() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        false
    }

    fn pieces_listed(text: &str) -> usize {
        text.lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .count()
    }

    fn partial(answer: Answer) -> Option<(PathBuf, f32)> {
        match answer {
            Answer::Partial { path, progress } => Some((path, progress)),
            _ => None,
        }
    }

    #[test]
    fn a_download_plays_while_it_grows_and_ends_complete() {
        let dir = tempfile::tempdir().unwrap();
        // 8 pieces a track: 22.5 s each.
        let cdn = Arc::new(FakeCdn::gated(8));
        let cache = Arc::new(MediaCache::new(
            dir.path(),
            Caps {
                view_hold: Duration::from_millis(300),
                ..Caps::default()
            },
        ));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        let answer = || cache.answer(10, master().as_str(), false);
        // Nothing to play yet: pending, with the progress once the playlists were read.
        assert!(until(|| matches!(
            answer(),
            Answer::Pending {
                progress: Some(p)
            } if p == 0.0
        )));
        // One piece of each track (3 s): still not enough.
        cdn.allow(2);
        assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 2));
        std::thread::sleep(Duration::from_millis(50));
        assert!(matches!(answer(), Answer::Pending { .. }));
        // Five of each (15 s): a view of at most three pieces, without an end.
        cdn.allow(10);
        assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 10));
        let mut first = None;
        assert!(until(|| {
            first = partial(answer());
            first.is_some()
        }));
        let (view, progress) = first.unwrap();
        assert!(progress > 0.5 && progress < 1.0, "{progress}");
        let folder = view.parent().unwrap().to_path_buf();
        assert!(
            view.file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("view-")
        );
        let master_text = std::fs::read_to_string(&view).unwrap();
        let video = folder.join(master_text.lines().last().unwrap());
        let text = std::fs::read_to_string(&video).unwrap();
        assert_eq!(pieces_listed(&text), VIEW_LEAD, "{text}");
        assert!(
            !text.contains("ENDLIST") && !text.contains("PLAYLIST-TYPE"),
            "{text}"
        );
        playlists_name_only_local_files(&folder);
        // An answer at once hands out the same view.
        assert_eq!(partial(answer()).unwrap().0, view);
        std::thread::sleep(Duration::from_millis(350));
        // A window that plays it only asks how it stands: no new view.
        let playing = cache.answer(10, master().as_str(), true);
        assert_eq!(partial(playing).unwrap().0, view);
        // After the hold, the view lists everything there, and a new answer
        // gets a new view.
        let (newer, _) = partial(answer()).unwrap();
        assert_ne!(newer, view);
        let grown = std::fs::read_to_string(&video).unwrap();
        assert_eq!(pieces_listed(&grown), 5, "{grown}");
        // No entry yet: nothing would take this folder for a complete one.
        assert!(!folder.join(ENTRY_FILE).exists());
        assert_eq!(cache.complete(10, master().as_str()), None);
        // The rest: complete, and every view has its end.
        cdn.allow(usize::MAX);
        let path = thread.join().unwrap().unwrap();
        assert_eq!(answer(), Answer::Complete(path));
        let views: Vec<String> = names(&folder)
            .into_iter()
            .filter(|n| n.ends_with("-v.m3u8") || n.ends_with("-a.m3u8"))
            .collect();
        assert_eq!(views.len(), 4, "two views, two tracks: {views:?}");
        for name in views {
            let text = std::fs::read_to_string(folder.join(&name)).unwrap();
            assert_eq!(pieces_listed(&text), 8, "{name}");
            assert!(text.ends_with("#EXT-X-ENDLIST\n"), "{name}");
        }
        assert!(!names(&folder).iter().any(|n| n.ends_with(".draft")));
        playlists_name_only_local_files(&folder);
    }

    #[test]
    fn a_failed_download_ends_its_views_where_the_pieces_end() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(FakeCdn::gated(8));
        cdn.put("dash_h264/chunk-stream0-00007.m4s", b"<html>".to_vec());
        let cache = Arc::new(MediaCache::new(dir.path(), Caps::default()));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        cdn.allow(10);
        let mut handed = None;
        assert!(until(|| {
            handed = partial(cache.answer(10, master().as_str(), false));
            handed.is_some()
        }));
        cdn.allow(usize::MAX);
        assert_eq!(thread.join().unwrap(), Err(MediaError::NotAPiece));
        let (view, _) = handed.unwrap();
        let folder = view.parent().unwrap();
        let video = std::fs::read_to_string(folder.join("view-0-v.m3u8")).unwrap();
        assert!(video.ends_with("#EXT-X-ENDLIST\n"), "{video}");
        assert_eq!(pieces_listed(&video), 6);
        // Handed out: left for the window (it learns of the failure when it asks again).
        assert!(folder.exists());
        assert_eq!(cache.answer(10, master().as_str(), false), Answer::Missing);
    }

    #[test]
    fn a_download_of_an_earlier_run_is_never_served_and_goes_when_stale() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(FakeCdn::gated(8));
        let first = Arc::new(MediaCache::new(dir.path(), Caps::default()));
        let thread = {
            let (cdn, first) = (Arc::clone(&cdn), Arc::clone(&first));
            std::thread::spawn(move || first.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        cdn.allow(12);
        assert!(until(|| partial(first.answer(
            10,
            master().as_str(),
            false
        ))
        .is_some()));
        let folder = the_entry(dir.path());
        // The daemon stops here; a new run finds the folder as it is: its
        // pieces and playlists there, no entry.json.
        let second = MediaCache::new(dir.path(), Caps::default());
        for name in ["v-00001.mp4", "a-00001.mp4", "v-init.mp4", "view-0.m3u8"] {
            assert!(folder.join(name).exists(), "{name}");
        }
        assert_eq!(second.answer(10, master().as_str(), false), Answer::Missing);
        second.trim(None);
        assert!(
            folder.exists(),
            "kept while something may still write to it"
        );
        cdn.allow(usize::MAX);
        thread.join().unwrap().unwrap();

        // A folder of the right name with pieces and playlists but no
        // entry.json: never an entry, and gone once nothing wrote to it for long.
        let other = tempfile::tempdir().unwrap();
        let stale = root(other.path()).join("10-v2-00000000000000aa");
        std::fs::create_dir_all(&stale).unwrap();
        std::fs::write(stale.join("master.m3u8"), b"#EXTM3U\n").unwrap();
        std::fs::write(stale.join("v-00001.mp4"), mp4_box(b"styp", 100)).unwrap();
        let third = MediaCache::new(other.path(), Caps::default());
        assert_eq!(third.answer(10, master().as_str(), false), Answer::Missing);
        third.trim(None);
        assert!(stale.exists(), "fresh: maybe another daemon's download");
        // An hour on.
        third.trim_at(None, later(Duration::from_secs(3600)));
        assert!(
            !stale.exists(),
            "a download nothing wrote to for long is gone"
        );
    }

    #[test]
    fn pieces_off_the_video_hosts_and_other_tricks_are_refused() {
        let cases: &[(&str, &str, MediaError)] = &[
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3\nhttps://evil.test/a.m4s\n#EXT-X-ENDLIST\n",
                MediaError::RefusedUrl,
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3\nhttp://video.akamai.steamstatic.com/a.m4s\n#EXT-X-ENDLIST\n",
                MediaError::RefusedUrl,
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3\nfile://localhost/C$/Windows/win.ini\n#EXT-X-ENDLIST\n",
                MediaError::RefusedUrl,
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3\n../../../../x.m4s\n#EXT-X-ENDLIST\n",
                MediaError::RefusedUrl,
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"//evil.test/init.mp4\"\n#EXTINF:3\na.m4s\n#EXT-X-ENDLIST\n",
                MediaError::RefusedUrl,
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:3\na.m4s\n#EXT-X-ENDLIST\n",
                MediaError::Hls(HlsError::Encrypted),
            ),
            (
                "hls_264_0_video.m3u8",
                "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3\na.m4s\n",
                MediaError::Hls(HlsError::Live),
            ),
        ];
        for (path, body, want) in cases {
            let dir = tempfile::tempdir().unwrap();
            let cdn = FakeCdn::steam_like();
            cdn.put(path, *body);
            let before = cdn.asked.load(Ordering::Acquire);
            let err = cache(dir.path())
                .download(&cdn, 10, &master(), HOSTS)
                .unwrap_err();
            assert_eq!(&err, want, "{body}");
            // Nothing fetched after the bad playlist, nothing left behind.
            assert!(cdn.asked.load(Ordering::Acquire) - before <= 2, "{body}");
            assert!(names(&root(dir.path())).is_empty(), "{body}");
        }
    }

    #[test]
    fn a_piece_must_be_a_piece_of_fragmented_mp4() {
        let playlist = "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXTINF:3,\nx.mp4\n#EXT-X-ENDLIST\n";
        let sized = |size: u8| {
            let mut b = mp4_box(b"moof", 20);
            b[3] = size;
            b
        };
        for (path, body) in [
            // A piece that is a playlist (FFmpeg would follow it).
            (
                "dash_h264/chunk-stream0-00001.m4s",
                playlist.as_bytes().to_vec(),
            ),
            // An init piece that is a media piece, a piece that is an init piece.
            ("dash_h264/init-stream0.m4s", mp4_box(b"styp", 20)),
            ("dash_h264/chunk-stream3-00002.m4s", mp4_box(b"ftyp", 20)),
            // A box of size 0 or 4, a short piece, nothing.
            ("dash_h264/chunk-stream0-00002.m4s", sized(0)),
            ("dash_h264/chunk-stream0-00002.m4s", sized(4)),
            ("dash_h264/chunk-stream0-00002.m4s", b"styp".to_vec()),
            ("dash_h264/chunk-stream0-00002.m4s", Vec::new()),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cdn = FakeCdn::steam_like();
            cdn.put(path, body.clone());
            let err = cache(dir.path())
                .download(&cdn, 10, &master(), HOSTS)
                .unwrap_err();
            assert_eq!(err, MediaError::NotAPiece, "{path} {body:?}");
            assert!(names(&root(dir.path())).is_empty());
        }
        assert!(starts_with_box(&mp4_box(b"moof", 8), &PIECE_BOXES));
        assert!(starts_with_box(
            &[0, 0, 0, 1, b's', b'i', b'd', b'x'],
            &PIECE_BOXES
        ));
    }

    #[test]
    fn a_trailer_over_its_cap_is_dropped_and_the_cache_keeps_its_size_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let small = MediaCache::new(
            dir.path(),
            Caps {
                trailer_bytes: 300,
                ..Caps::default()
            },
        );
        assert_eq!(
            small.download(&cdn, 10, &master(), HOSTS).unwrap_err(),
            MediaError::TooLarge
        );
        assert!(names(&root(dir.path())).is_empty());
        let one = {
            let probe = tempfile::tempdir().unwrap();
            cache(probe.path())
                .download(&cdn, 1, &master(), HOSTS)
                .unwrap();
            folder_bytes(&the_entry(probe.path()))
        };
        // Room for two and a half trailers, counted on disk.
        let cache = MediaCache::new(
            dir.path(),
            Caps {
                cache_bytes: one * 5 / 2,
                ..Caps::default()
            },
        );
        let entry_of = |appid: u32| {
            the_entries(dir.path())
                .into_iter()
                .find(|p| {
                    p.file_name()
                        .unwrap()
                        .to_string_lossy()
                        .starts_with(&format!("{appid}-"))
                })
                .map(|p| p.join(ENTRY_FILE))
        };
        let age = |appid: u32, ago: u64| {
            set_time(
                &entry_of(appid).unwrap(),
                SystemTime::now() - Duration::from_secs(ago),
            );
        };
        cache.download(&cdn, 1, &master(), HOSTS).unwrap();
        cache.download(&cdn, 2, &master(), HOSTS).unwrap();
        age(1, 3 * 3600);
        age(2, 2 * 3600);
        // 1 played again: 2 is now the oldest.
        assert!(matches!(
            cache.answer(1, master().as_str(), false),
            Answer::Complete(_)
        ));
        age(1, 3600);
        cache.download(&cdn, 3, &master(), HOSTS).unwrap();
        assert!(entry_of(2).is_none(), "the least recently played went");
        assert!(entry_of(1).is_some() && entry_of(3).is_some());
        // Bytes on disk count, not what entry.json says: a stray file pushes
        // the cache over, but entries handed out in the last minutes stay.
        let folder = entry_of(3).unwrap();
        std::fs::write(
            folder.parent().unwrap().join("stray.bin"),
            vec![0u8; one as usize],
        )
        .unwrap();
        age(1, 60);
        cache.trim(None);
        assert!(
            entry_of(1).is_some() && entry_of(3).is_some(),
            "in use: kept"
        );
        age(1, 3 * 3600);
        age(3, 2 * 3600);
        cache.trim(None);
        assert_eq!(the_entries(dir.path()).len(), 1, "one went to make room");
    }

    #[test]
    fn a_newer_entry_of_a_game_replaces_the_old_one_once_it_is_not_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let first = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let old_entry = first.parent().unwrap().join(ENTRY_FILE);
        set_time(&old_entry, SystemTime::now() - Duration::from_secs(60));
        // Downloaded again (say the old one broke): a new folder, the old one
        // untouched while it may still play.
        let second = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        assert_ne!(first.parent(), second.parent());
        assert!(first.exists());
        set_time(
            &old_entry,
            SystemTime::now() - Duration::from_secs(3 * 3600),
        );
        cache.trim(None);
        assert!(!first.exists() && second.exists());
        assert_eq!(
            cache.answer(10, master().as_str(), false),
            Answer::Complete(second)
        );
    }

    #[test]
    fn housekeeping_touches_only_its_own_layout() {
        let dir = tempfile::tempdir().unwrap();
        let root = root(dir.path());
        let make = |name: &str, entry: Option<&str>| {
            let folder = root.join(name);
            std::fs::create_dir_all(&folder).unwrap();
            if let Some(entry) = entry {
                std::fs::write(folder.join(ENTRY_FILE), entry).unwrap();
            }
            folder
        };
        let later_layout = make("10-v3-00000000000000ab", Some("{\"v\":3}"));
        let later_version = make("11-v2-00000000000000ab", Some("{\"v\":3,\"x\":true}"));
        let users = make("notes", None);
        let legacy = make("12", Some("{\"v\":1}"));
        let legacy_part = make("13.part-123", None);
        let cache = cache(dir.path());
        cache.trim(None);
        assert!(
            legacy.exists() && legacy_part.exists(),
            "the first layout's leftovers stay for an hour first"
        );
        // Two hours on.
        cache.trim_at(None, later(Duration::from_secs(2 * 3600)));
        assert!(later_layout.exists(), "a later layout is not ours");
        assert!(
            later_version.exists(),
            "another version's entry is left alone"
        );
        assert!(users.exists());
        assert!(
            !legacy.exists() && !legacy_part.exists(),
            "then the first layout's leftovers go"
        );
        assert_eq!(classify("10-v2-0123456789abcdef"), Folder::Entry(10));
        for other in [
            "10-v2-0123456789ABCDEF",
            "10-v2-0123",
            "x-v2-0123456789abcdef",
            "10-v2-0123456789abcdef.draft",
            "-v2-0123456789abcdef",
            "10-v1-0123456789abcdef",
        ] {
            assert_eq!(classify(other), Folder::Other, "{other}");
        }
    }
}
