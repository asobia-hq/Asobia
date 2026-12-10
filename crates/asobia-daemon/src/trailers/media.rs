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
//! or `moov`), so a piece can never be a playlist of its own; an init piece
//! may name only H.264 video and AAC audio (`mp4.rs`). The size is known
//! before the first piece (the playlist's length times the variant's
//! bandwidth): a variant too large gives way to a lighter one, and a link
//! that was slow last time starts with a variant it keeps up with. A
//! download goes on as long as it keeps [`Caps::min_rate`] on average, up
//! to [`Caps::max_time`]. The local playlists are written from typed data
//! only (the daemon's names, checked durations), so no URL, absolute path,
//! `..` or other line can be in one.
//!
//! **Complete, partial, gone.** Only a folder with `entry.json` is an entry,
//! and it is checked whenever it is read: every file with its recorded
//! size, the playlists byte for byte what the daemon would write. A folder
//! without one is a download: served only by the run that is downloading it
//! (in memory, [`MediaCache::answer`]), never after a restart, and removed
//! once nothing wrote to it for [`STALE_PARTIAL`].
//!
//! **Only what is watched** (27.11.2026: the cache filled fast, every page
//! opened for a moment downloaded a whole trailer of 25 to 60 MB):
//! - a download nobody follows any more stops and its folder goes
//!   ([`Caps::abandon_after`]: the window asks every second while it
//!   follows a download, and stops when its page closes; asks that stop
//!   after a long follow, past [`Caps::follow_limit`], are the window's own
//!   limit, not a closed page, and never stop a download);
//! - an entry nobody played for [`Caps::unwatched_for`] goes at the next
//!   trim, whatever room is left: a game whose page is never opened again
//!   keeps no trailer;
//! - the cap itself is [`Caps::cache_bytes`], 512 MiB by default (about 10
//!   to 20 trailers), least recently played first.
//!
//! **Housekeeping** ([`MediaCache::trim`], at start and after each
//! download). Nothing is renamed or replaced in place: a new download is a
//! new folder, so a window playing an entry never has it moved away. The
//! cache keeps at most [`Caps::cache_bytes`] counted on disk; the least
//! recently played go first. Protected: the [`PROTECTED_MOST`] entries last
//! handed out to a window, within [`IN_USE`] (the `played` mark, set by
//! each answer: the window asks on every opening), and only while the cache
//! is under twice its cap. An evicted entry loses `entry.json` first, so a
//! file the window still holds open leaves no entry behind, only a folder
//! that a later trim removes. Only names of this layout are touched (and
//! the first layout's leftovers, an hour old, when they hold nothing but
//! the first layout's file names); another daemon's layout is skipped.
//!
//! **Never outside the cache** (red team C1). `media` and `trailers` are
//! made and opened a step at a time and refused when either is a link or
//! junction: then nothing is downloaded, answered or trimmed, and the log
//! says `plain_dir.link`. Every removal goes by handle through
//! `cache_files::remove_folder`: files one by one, then the empty folder,
//! never a recursive delete, never through a link.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use asobia_net::{Fetch, HttpsUrl, NetError};
use serde::{Deserialize, Serialize};

use asobia_platform::plain_dir::{EntryKind, PlainDir, PlainDirError};

use super::cache_files::{self, Rule};
use super::hls::{self, HlsError};
use super::switch::{Bound, Switch, Token};

pub(super) mod mp4;
mod views;

use views::{Live, Shape, TrackShape};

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

/// How long a download a window let go of (`release`) waits for another ask before it
/// stops: a window that follows it asks every second (every quarter second before it plays).
pub const RELEASE_GRACE: Duration = Duration::from_millis(2500);

/// How often a view that lists more than [`VIEW_LEAD`] pieces is written
/// again at most while the download runs.
pub const VIEW_REFRESH: Duration = Duration::from_secs(1);

/// A folder without an entry that nothing wrote to for this long is a
/// download that will not end (a run that stopped): it is removed.
pub const STALE_PARTIAL: Duration = Duration::from_secs(5 * 60);

/// An entry handed out to a window this recently may be playing: it is not
/// removed (only the [`PROTECTED_MOST`] most recent, and only while the cache
/// is under twice its cap).
pub const IN_USE: Duration = Duration::from_secs(10 * 60);

/// The most entries [`IN_USE`] keeps from eviction.
pub const PROTECTED_MOST: usize = 3;

/// Set each time an entry (or a view of it) is handed out to a window: its
/// change time is when it was last played. An entry never handed out has
/// none and is never protected.
const PLAYED_FILE: &str = "played";

/// The first layout's folders (`<appid>`, `<appid>.part-<n>`, `<appid>.old-<n>`)
/// are removed once untouched for this long.
const LEGACY_STALE: Duration = Duration::from_secs(3600);

/// How long a playlist that the window is reading may block its rewrite
/// (Windows refuses to rename over a file another program has open).
const REWRITE_PATIENCE: Duration = Duration::from_millis(250);

/// The file of the bindings in the cache folder.
const BINDINGS_FILE: &str = "bindings.json";
/// The most bindings kept, and the most bytes read back.
const MAX_BINDINGS: usize = 2048;
const MAX_BINDINGS_BYTES: u64 = 1024 * 1024;

/// The key of a binding: game, movie (`own`: the game's own trailer), the store's name of
/// the language the movie was asked in (empty for the own trailer) and quality.
fn binding_key(appid: u32, movie: Option<u32>, lang: &str, quality: hls::Quality) -> String {
    let movie = movie.map_or_else(|| "own".to_owned(), |n| n.to_string());
    format!("{appid}/{movie}/{lang}/{}", quality.tag())
}

/// How long a finished download keeps trying to write the end of its views (while a window
/// holds a playlist open) before it lets go of the folder.
const CLOSING_PATIENCE: Duration = Duration::from_secs(10 * 60);

/// The same for the last write of a download, which must land.
const FINAL_PATIENCE: Duration = Duration::from_secs(3);

/// The limits of the cache.
/// How many times `trailer_bytes` one 1080p trailer may take. Steam's 1080p variant is
/// 5.8 Mbit/s against 2.6 for 720p (2.2 times), and trailers run 2 to 3 minutes: 80 MiB
/// would give 1080p only to trailers under about 110 s. 3 times 80 MiB is 240 MiB, enough
/// for about 5.5 minutes, and under half of the default 512 MiB cache (two such trailers
/// do not fit with anything else, so the trim then evicts the least recently played).
pub const HIGH_QUALITY_CAP_FACTOR: u64 = 3;

#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// All files of one trailer at 480 or 720 lines; 1080 gets
    /// [`HIGH_QUALITY_CAP_FACTOR`] times as much (see [`Caps::trailer_limit`]).
    pub trailer_bytes: u64,
    /// One piece.
    pub segment_bytes: u64,
    /// The whole cache; the least recently played go first.
    pub cache_bytes: u64,
    /// The longest one download may take, however steadily it comes.
    pub max_time: Duration,
    /// The slowest a download may come on average (bytes a second), after
    /// `rate_grace`: a slow link that keeps this up finishes.
    pub min_rate: u64,
    pub rate_grace: Duration,
    /// How long a new view holds back ([`VIEW_HOLD`]; tests make it short).
    pub view_hold: Duration,
    /// A download nobody asked about for this long stops (see the module docs).
    pub abandon_after: Duration,
    /// Asks that went on this long are the window's own limit when they stop, not a
    /// closed page: such a download is never taken as abandoned.
    pub follow_limit: Duration,
    /// A download a window let go of (`game.trailer`'s `release`, 1.12) stops when no ask
    /// came for this long after it (another window may follow the same download).
    pub release_grace: Duration,
    /// An entry not played for this long goes at the next trim.
    pub unwatched_for: Duration,
}

impl Caps {
    /// The most bytes one trailer asked for in `quality` may take.
    pub fn trailer_limit(&self, quality: hls::Quality) -> u64 {
        match quality {
            hls::Quality::P1080 => self.trailer_bytes.saturating_mul(HIGH_QUALITY_CAP_FACTOR),
            _ => self.trailer_bytes,
        }
    }
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            trailer_bytes: 80 * 1024 * 1024,
            segment_bytes: 16 * 1024 * 1024,
            cache_bytes: 512 * 1024 * 1024,
            max_time: Duration::from_secs(30 * 60),
            min_rate: 64 * 1024,
            rate_grace: Duration::from_secs(60),
            view_hold: VIEW_HOLD,
            abandon_after: Duration::from_secs(20),
            follow_limit: Duration::from_secs(120),
            release_grace: RELEASE_GRACE,
            unwatched_for: Duration::from_secs(14 * 24 * 3600),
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
    /// A piece whose last box is cut short (its bytes stop inside a box).
    #[error("media.cut_short")]
    CutShort,
    /// An init piece whose tracks are not H.264 video or AAC audio.
    #[error("media.codec")]
    Codec,
    #[error("media.io")]
    Io,
    /// `media` or `trailers` is a link or junction: nothing goes there.
    #[error("media.root_link")]
    RootLink,
    /// Nobody follows the download any more (its page closed): it stopped.
    #[error("media.abandoned")]
    Abandoned,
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
            Self::CutShort => "media.cut_short",
            Self::Codec => "media.codec",
            Self::Io => "media.io",
            Self::RootLink => "media.root_link",
            Self::Abandoned => "media.abandoned",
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
    /// The whole trailer: the master playlist the window plays, and the height in lines of
    /// its picture.
    Complete { path: PathBuf, height: Option<u32> },
    /// Playable while the rest downloads: a view's master playlist, how
    /// much is there (0 to 1, by play time), the whole trailer's play
    /// time in seconds (the view, without its end, does not say it) and the
    /// height in lines of its picture.
    Partial {
        path: PathBuf,
        progress: f32,
        length: Option<f64>,
        height: Option<u32>,
        /// Where the view starts on the trailer's timeline, in seconds (0: at its start; a
        /// view asked to play from later starts at the piece that holds that time).
        start: f64,
    },
    /// Downloading, not enough there to play yet; how much, once known.
    Pending { progress: Option<f32> },
    /// Neither a download of this run nor a complete entry.
    Missing,
    /// The cache folder is a link or junction: no trailer, nothing is
    /// downloaded (red team C1).
    Refused,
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
    /// The store's number of the movie (`game.trailer`'s `movie`), when it was asked by one;
    /// none for the game's own trailer (the hero's), and in entries written before it. A
    /// newer entry replaces an older one of the same app and movie only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    movie: Option<u32>,
    /// The quality asked for (`game.trailer`'s `quality`, or the setting): entries of one movie
    /// are per quality, so another quality downloads beside this one. Missing (entries before
    /// 1.10, which took at most 720 lines): 720.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    quality: Option<hls::Quality>,
    bandwidth: u64,
    resolution: Option<(u32, u32)>,
    codecs: Option<String>,
    video: Track,
    audio: Option<Track>,
    total_bytes: u64,
}

impl Entry {
    /// The quality it was downloaded for.
    fn asked(&self) -> hls::Quality {
        self.quality.unwrap_or(hls::Quality::P720)
    }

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
            && sum <= caps.trailer_limit(self.asked())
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

/// The cache of one data folder.
pub struct MediaCache {
    data_dir: PathBuf,
    root: PathBuf,
    /// Held by housekeeping and by clearing: one at a time.
    housekeeping: Mutex<()>,
    caps: Caps,
    /// The downloads of this run, by the URL they come from (one per trailer: a game may
    /// download its hero trailer and a movie the viewer opened at once).
    live: Mutex<HashMap<(String, hls::Quality), Arc<Live>>>,
    /// Downloads that ended with a view whose end did not land yet (the
    /// window held the file): tried again on later answers and trims (red
    /// team M2), so no view stays live for ever.
    closing: Mutex<Vec<(Instant, Arc<Live>)>>,
    /// The last download's rate (bytes a second): the next one picks a
    /// variant this link keeps up with.
    rate: Mutex<Option<f64>>,
    /// Entry folders whose pieces were read through to their ends this run (or were checked
    /// while they downloaded): an entry from an earlier run is read once before it is served,
    /// so a piece cut short whose size `entry.json` recorded is not played.
    verified: Mutex<std::collections::HashSet<String>>,
    /// Which file each (game, movie, language, quality) was last asked for: the key
    /// [`binding_key`], the source URL. Kept in `bindings.json` in the cache folder, so with
    /// the store's answer gone a request still finds the file it is bound to, whichever game
    /// or language downloaded it first.
    bindings: Mutex<Option<std::collections::BTreeMap<String, String>>>,
    /// The network switch the fetcher is behind: a whole trailer is committed only when the
    /// switch stayed on and untouched since its download started (`switch.rs`; one token for
    /// every piece, so a turn between two pieces is seen). `None`: no switch (tests).
    switch: Option<Arc<Switch>>,
}

impl MediaCache {
    pub fn new(data_dir: &Path, caps: Caps) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            root: data_dir.join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1]),
            housekeeping: Mutex::new(()),
            caps,
            live: Mutex::new(HashMap::new()),
            closing: Mutex::new(Vec::new()),
            rate: Mutex::new(None),
            verified: Mutex::new(std::collections::HashSet::new()),
            bindings: Mutex::new(None),
            switch: None,
        }
    }

    /// The network switch the fetcher is behind (see the field).
    pub fn with_switch(mut self, switch: Arc<Switch>) -> Self {
        self.switch = Some(switch);
        self
    }

    pub(super) fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub(super) fn root(&self) -> &Path {
        &self.root
    }

    pub(super) fn housekeeping(&self) -> std::sync::MutexGuard<'_, ()> {
        self.housekeeping.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// The folders (names) of this run's downloads and of downloads whose views still wait
    /// for their end: their views are being written.
    pub(super) fn busy_folders(&self) -> Vec<String> {
        let mut dirs: Vec<PathBuf> = self.live().values().map(|l| l.dir.clone()).collect();
        dirs.extend(self.closing().iter().map(|(_, l)| l.dir.clone()));
        dirs.iter()
            .filter_map(|d| d.file_name()?.to_str().map(str::to_owned))
            .collect()
    }

    /// An entry folder of the format's other version (another daemon's): never touched.
    pub(super) fn foreign_version(&self, root: &PlainDir, name: &str) -> bool {
        root.open_child(name)
            .ok()
            .and_then(|dir| entry_version(&dir))
            .is_some_and(|v| v != u64::from(ENTRY_VERSION))
    }

    /// The cache folder is there and no link (`Ok(None)`: not there yet).
    fn open_root(&self) -> Result<Option<PlainDir>, PlainDirError> {
        cache_files::open_root(&self.data_dir)
    }

    fn live(&self) -> std::sync::MutexGuard<'_, HashMap<(String, hls::Quality), Arc<Live>>> {
        self.live.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn closing(&self) -> std::sync::MutexGuard<'_, Vec<(Instant, Arc<Live>)>> {
        self.closing.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Writes the ends that did not land before; forgets those that did.
    fn retry_ends(&self) {
        self.retry_ends_at(Instant::now());
    }

    /// [`MediaCache::retry_ends`] as if it were `now` (tests look ahead in time). A download
    /// whose end still did not land [`CLOSING_PATIENCE`] after it closed is let go: its folder
    /// handle is released and housekeeping looks at the entry like any other (a playlist that
    /// stays locked for that long is not going to be rewritten; the window that holds it
    /// plays what it has).
    fn retry_ends_at(&self, now: Instant) {
        let waiting: Vec<Arc<Live>> = self.closing().iter().map(|(_, l)| Arc::clone(l)).collect();
        for live in &waiting {
            live.refresh(now, REWRITE_PATIENCE);
        }
        self.closing().retain(|(since, live)| {
            !live.settled() && now.saturating_duration_since(*since) < CLOSING_PATIENCE
        });
    }

    /// What there is of `source`, the trailer of `appid`, in `quality`; see [`Answer`].
    /// A complete entry handed out is marked played now. `playing`: the asker already plays
    /// a view of this download and only wants to know how it stands, so no new view is made
    /// (the newest is named; each view costs a rewrite per piece).
    pub fn answer(&self, appid: u32, source: &str, quality: hls::Quality, playing: bool) -> Answer {
        self.answer_from(appid, source, quality, playing, None)
    }

    /// [`MediaCache::answer`] for a window that wants to play from `from` seconds on (1.12,
    /// a quality switch in the viewer, `None`: from the start): a download under way fetches
    /// from there first, and a view of it starts at the piece that holds that time (its
    /// `start` says where). A complete entry is the whole file as ever (the window seeks).
    pub fn answer_from(
        &self,
        appid: u32,
        source: &str,
        quality: hls::Quality,
        playing: bool,
        from: Option<f64>,
    ) -> Answer {
        if matches!(self.open_root(), Err(PlainDirError::Link)) {
            return Answer::Refused;
        }
        self.retry_ends();
        let live = self.live().get(&(source.to_owned(), quality)).cloned();
        if let Some(live) = live
            && !live.lock().ended
        {
            let now = Instant::now();
            live.asked(now, self.caps.abandon_after);
            live.refresh(now, REWRITE_PATIENCE);
            let (progress, length, height) = {
                let state = live.lock();
                let height = state.shape.as_ref().and_then(|s| s.resolution).map(|r| r.1);
                (state.progress(), state.length(), height)
            };
            return match live.view_for_answer(now, playing, from) {
                Some((n, start)) => Answer::Partial {
                    path: live.dir.join(hls::view_master_name(n)),
                    progress: progress.unwrap_or(0.0),
                    length,
                    height,
                    start,
                },
                None => Answer::Pending { progress },
            };
        }
        match self.complete(appid, source, quality) {
            Some((path, height)) => Answer::Complete { path, height },
            None => Answer::Missing,
        }
    }

    /// A window follows the download of `source` in `quality` no more (1.12, `release`): it
    /// stops unless another ask comes within [`Caps::release_grace`] (see `Live::abandoned`).
    /// Nothing happens when no such download runs.
    pub fn release(&self, source: &str, quality: hls::Quality) {
        if let Some(live) = self.live().get(&(source.to_owned(), quality)).cloned() {
            live.release(Instant::now());
        }
    }

    /// The master playlist of a complete entry of `source` in `quality` that passes every
    /// check, and the height of its picture; marks it played now. The game's own entries are
    /// looked at first, then anyone's: the same trailer of another game (a demo, a DLC) is
    /// one file, not two downloads.
    fn complete(
        &self,
        appid: u32,
        source: &str,
        quality: hls::Quality,
    ) -> Option<(PathBuf, Option<u32>)> {
        let wanted = |e: &Entry| e.source == source && e.asked() == quality;
        self.find_complete(Some(appid), &wanted)
            .or_else(|| self.find_complete(None, &wanted))
    }

    /// The complete entry of `source` in `quality`, whichever game downloaded it (what a
    /// request plays offline once its source is known). Marks it played now.
    pub fn complete_by_source(
        &self,
        source: &str,
        quality: hls::Quality,
    ) -> Option<(PathBuf, Option<u32>)> {
        self.find_complete(None, &|e| e.source == source && e.asked() == quality)
    }

    /// Remembers that (`appid`, `movie`, `lang`, `quality`) is the file at `source`.
    /// Written only when it changed.
    pub fn bind(
        &self,
        appid: u32,
        movie: Option<u32>,
        lang: &str,
        quality: hls::Quality,
        source: &str,
    ) {
        let key = binding_key(appid, movie, lang, quality);
        let mut map = self.bindings.lock().unwrap_or_else(|p| p.into_inner());
        let map = map.get_or_insert_with(|| self.read_bindings());
        if map.get(&key).is_some_and(|s| s == source) {
            return;
        }
        if map.len() >= MAX_BINDINGS {
            map.clear();
        }
        map.insert(key, source.to_owned());
        // A binding that cannot be written is only forgotten at the next start.
        let Ok(json) = serde_json::to_vec(&*map) else {
            return;
        };
        if let Ok(root) = cache_files::make_root(&self.data_dir) {
            let _ = write_whole(&root, BINDINGS_FILE, &json, REWRITE_PATIENCE);
        }
    }

    /// The source URL that (`appid`, `movie`, `lang`, `quality`) was last bound to.
    pub fn bound_source(
        &self,
        appid: u32,
        movie: Option<u32>,
        lang: &str,
        quality: hls::Quality,
    ) -> Option<String> {
        let key = binding_key(appid, movie, lang, quality);
        let mut map = self.bindings.lock().unwrap_or_else(|p| p.into_inner());
        map.get_or_insert_with(|| self.read_bindings())
            .get(&key)
            .cloned()
    }

    fn read_bindings(&self) -> std::collections::BTreeMap<String, String> {
        self.open_root()
            .ok()
            .flatten()
            .and_then(|root| read_small(&root, BINDINGS_FILE, MAX_BINDINGS_BYTES))
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    /// The newest complete entry that passes every check and that `wanted` accepts (of the
    /// game `appid`, or of any game with `None`). Looked at by handle: the folder that passed
    /// the checks is the folder marked.
    fn find_complete(
        &self,
        appid: Option<u32>,
        wanted: &dyn Fn(&Entry) -> bool,
    ) -> Option<(PathBuf, Option<u32>)> {
        let root = self.open_root().ok()??;
        let prefix = appid.map(|a| format!("{a}-{LAYOUT}-"));
        let mut best: Option<(SystemTime, String, PlainDir, Option<u32>)> = None;
        for item in root.entries().ok()? {
            if item.kind != EntryKind::Dir
                || prefix.as_ref().is_some_and(|p| !item.name.starts_with(p))
                || !matches!(classify(&item.name), Folder::Entry(_))
            {
                continue;
            }
            let Ok(dir) = root.open_child(&item.name) else {
                continue;
            };
            if let Some((entry, made)) = self.whole(&dir, wanted)
                && best.as_ref().is_none_or(|(t, _, _, _)| made > *t)
                && self.pieces_whole(&item.name, &dir, &entry)
            {
                best = Some((made, item.name, dir, entry.resolution.map(|r| r.1)));
            }
        }
        let (_, name, dir, height) = best?;
        mark_played(&dir);
        Some((self.root.join(name).join(hls::MASTER_NAME), height))
    }

    /// Every piece of the entry ends where its last box ends and has the data of every
    /// fragment (read through once per run per entry; a download of this run was checked
    /// piece by piece as it came).
    fn pieces_whole(&self, name: &str, dir: &PlainDir, entry: &Entry) -> bool {
        let verified = || self.verified.lock().unwrap_or_else(|p| p.into_inner());
        if verified().contains(name) {
            return true;
        }
        let whole = entry.files().iter().all(|(file, _)| {
            let Ok(mut file) = dir.open_file(file) else {
                return false;
            };
            let mut walk = mp4::BoxWalk::default();
            let mut buffer = vec![0u8; 64 * 1024];
            loop {
                match std::io::Read::read(&mut file, &mut buffer) {
                    Ok(0) => break walk.is_whole(),
                    Ok(n) => walk.feed(&buffer[..n]),
                    Err(_) => break false,
                }
            }
        });
        if whole {
            verified().insert(name.to_owned());
        }
        whole
    }

    /// The folder holds a complete entry that `wanted` accepts: every file there with its
    /// recorded size, the playlists exactly what the daemon writes. The entry, and when its
    /// `entry.json` was written.
    fn whole(
        &self,
        dir: &PlainDir,
        wanted: &dyn Fn(&Entry) -> bool,
    ) -> Option<(Entry, SystemTime)> {
        let entry = read_entry(dir)?;
        if !wanted(&entry) || !entry.sane(&self.caps) {
            return None;
        }
        let listed = dir.entries().ok()?;
        let files_ok = entry.files().iter().all(|(name, bytes)| {
            listed
                .iter()
                .any(|e| e.kind == EntryKind::File && e.name == *name && e.len == *bytes)
        });
        let whole = files_ok
            && entry.playlists().iter().all(|(name, text)| {
                read_small(dir, name, hls::MAX_PLAYLIST_BYTES)
                    .is_some_and(|on_disk| on_disk == text.as_bytes())
            });
        let made = listed
            .iter()
            .find(|e| e.name == ENTRY_FILE)
            .and_then(|e| e.modified)
            .unwrap_or(SystemTime::UNIX_EPOCH);
        whole.then_some((entry, made))
    }

    /// Downloads `source` (an HLS master playlist on one of `hosts`) for
    /// `appid` at the default quality (720) into a new entry, under the caps, while [`MediaCache::answer`]
    /// hands it out as it grows; then trims the cache. Returns the complete
    /// entry's master playlist.
    pub fn download(
        &self,
        fetch: &dyn Fetch,
        appid: u32,
        source: &HttpsUrl,
        hosts: &[&str],
    ) -> Result<PathBuf, MediaError> {
        self.download_movie(fetch, appid, None, hls::Quality::DEFAULT, source, hosts)
    }

    /// [`MediaCache::download`] of the store's movie `movie` of `appid` (`None`: the game's
    /// own trailer) for `quality`: the entry remembers both, so it replaces only an older
    /// entry of the same movie in the same quality. With a switch ([`MediaCache::with_switch`])
    /// every request goes through `fetch` bound to the token the download began with, so
    /// `fetch` is the network itself, not a gate that takes the switch's state anew for each
    /// request (`Trailers` passes its ungated fetch).
    pub fn download_movie(
        &self,
        fetch: &dyn Fetch,
        appid: u32,
        movie: Option<u32>,
        quality: hls::Quality,
        source: &HttpsUrl,
        hosts: &[&str],
    ) -> Result<PathBuf, MediaError> {
        let token = match self.switch.as_ref().map(|s| s.token()) {
            Some(None) => return Err(MediaError::Net(NetError::SwitchedOff)),
            Some(Some(token)) => Some(token),
            None => None,
        };
        let root = cache_files::make_root(&self.data_dir).map_err(|e| match e {
            PlainDirError::Link => MediaError::RootLink,
            _ => MediaError::Io,
        })?;
        let name = format!("{appid}-{LAYOUT}-{:016x}", nonce());
        let dir = self.root.join(&name);
        // Made and opened relative to the cache folder that was checked: every file of the
        // download goes through this handle.
        let folder = root.create_child(&name).map_err(|_| MediaError::Io)?;
        let live = Arc::new(Live::new(dir.clone(), folder, self.caps.view_hold));
        let live_key = (source.as_str().to_owned(), quality);
        self.live().insert(live_key.clone(), Arc::clone(&live));
        // A link that was slow last time starts with a variant it keeps up
        // with: at most four fifths of its rate.
        let link_rate = *self.rate.lock().unwrap_or_else(|p| p.into_inner());
        let max_bandwidth =
            link_rate.map_or(hls::bandwidth_ceiling(quality), |r| (r * 8.0 * 0.8) as u64);
        let started = Instant::now();
        let guard = self.switch.as_deref().zip(token);
        // Every request under the download's own token, checked as it goes out: a turn while
        // a piece's draft was made (off and on again) never lets the next request out under
        // the new state (Codex review 3).
        let bound = guard.map(|(switch, token)| Bound::new(fetch, switch, token));
        let fetch: &dyn Fetch = match &bound {
            Some(bound) => bound,
            None => fetch,
        };
        let mut download = Download {
            guard,
            fetch,
            hosts,
            caps: &self.caps,
            live: &live,
            started,
            total: 0,
            max_bandwidth,
            quality,
        };
        // Every file, the pieces live playback sees and the final entry, is put in place only
        // while the switch was not turned since the download began (Codex review).
        let result = download
            .run(source)
            .and_then(|entry| commit(&live.folder, &Entry { movie, ..entry }, guard));
        let fetched = download.total;
        live.lock().ended = true;
        // Every view gets its end: a window playing one plays to the end of
        // what is there instead of waiting.
        live.refresh(Instant::now(), FINAL_PATIENCE);
        self.live().remove(&live_key);
        if !live.settled() {
            self.closing().push((Instant::now(), Arc::clone(&live)));
        }
        if result.is_ok() {
            // Its pieces were checked as they came.
            self.verified
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(name.clone());
        }
        if result.is_ok() && live.handed_out() {
            // A window plays it now.
            mark_played(&live.folder);
        }
        let abandoned = matches!(result, Err(MediaError::Abandoned));
        if result.is_err() && (!live.handed_out() || abandoned) {
            // Nothing was handed out, or nobody follows it any more: nobody plays it. (A
            // file a window still holds open stays, and goes with a later trim.)
            let _housekeeping = self.housekeeping();
            cache_files::remove_folder(&root, &name, &entry_rule());
        }
        let seconds = started.elapsed().as_secs_f64();
        if fetched > 1024 * 1024 && seconds > 0.0 {
            *self.rate.lock().unwrap_or_else(|p| p.into_inner()) = Some(fetched as f64 / seconds);
        }
        // A cache folder that turned into a link is refused there (and logged by the caller).
        let _ = self.trim(Some(&name));
        result.map(|()| dir.join(hls::MASTER_NAME))
    }

    /// Keeps the cache under its size, at start and after each download:
    /// removes downloads that will not end ([`STALE_PARTIAL`]), entries of
    /// a game that a newer entry replaced, the first layout's leftovers,
    /// then the least recently played entries. Never a download of this
    /// run or the entry folder named `keep` (the one that just
    /// finished, not its game's others); an entry a window was handed in the last [`IN_USE`]
    /// only while the cache is under twice its cap, and at most
    /// [`PROTECTED_MOST`] of them. Bytes are counted on disk.
    ///
    /// `Err(PlainDirError::Link)`: the cache folder is a link or junction,
    /// nothing was touched (the caller logs it).
    pub fn trim(&self, keep: Option<&str>) -> Result<(), PlainDirError> {
        self.trim_at(keep, SystemTime::now())
    }

    /// [`MediaCache::trim`] as if it were `now` (tests look ahead in time).
    fn trim_at(&self, keep: Option<&str>, now: SystemTime) -> Result<(), PlainDirError> {
        self.retry_ends();
        let Some(root) = self.open_root()? else {
            return Ok(());
        };
        let _housekeeping = self.housekeeping();
        let Ok(list) = root.entries() else {
            return Ok(());
        };
        let mut running: Vec<PathBuf> = self.live().values().map(|l| l.dir.clone()).collect();
        running.extend(self.closing().iter().map(|(_, l)| l.dir.clone()));
        let older = |t: SystemTime, age: Duration| now.duration_since(t).is_ok_and(|d| d > age);
        let mut entries: Vec<Kept> = Vec::new();
        let mut total = 0u64;
        for item in list {
            if item.kind != asobia_platform::plain_dir::EntryKind::Dir {
                continue;
            }
            let name = item.name;
            let path = self.root.join(&name);
            match classify(&name) {
                Folder::Entry(appid) => {
                    let bytes = folder_bytes(&path);
                    total = total.saturating_add(bytes);
                    // Looked at by handle (a link here is not an entry); sizes and times are
                    // only what the decision is made on, every delete goes by handle too.
                    let handle = root.open_child(&name).ok();
                    if running.contains(&path)
                        || handle
                            .as_ref()
                            .and_then(entry_version)
                            .is_some_and(|v| v != u64::from(ENTRY_VERSION))
                    {
                        // Ours downloading, or another daemon's version: left alone.
                        continue;
                    }
                    // Only a whole entry (every file there as recorded, the playlists as the
                    // daemon writes them) counts: one with a missing piece must not push out
                    // an older one that still plays.
                    match handle
                        .as_ref()
                        .and_then(|h| self.whole(h, &|_| true))
                        .map(|(entry, _)| entry)
                    {
                        Some(entry) => {
                            let played = played_at(&path);
                            let made = modified(&path.join(ENTRY_FILE));
                            entries.push(Kept {
                                appid,
                                movie: entry.movie,
                                quality: entry.asked(),
                                variant: variant_of(&entry.source),
                                name: name.clone(),
                                // The order: when last played, else when made.
                                used: played.unwrap_or(made),
                                made,
                                played,
                                path,
                            });
                        }
                        None => {
                            if older(newest_change(&path), STALE_PARTIAL) {
                                let removal =
                                    cache_files::remove_folder(&root, &name, &entry_rule());
                                total = total.saturating_sub(removal.freed);
                            }
                        }
                    }
                }
                Folder::Legacy => {
                    if older(newest_change(&path), LEGACY_STALE) {
                        cache_files::remove_folder(&root, &name, &legacy_rule());
                    }
                }
                Folder::Other => {}
            }
        }
        // In use: handed out to a window lately, the few most recent only.
        let mut recent: Vec<(SystemTime, PathBuf)> = entries
            .iter()
            .filter_map(|e| {
                e.played
                    .filter(|&t| !older(t, IN_USE))
                    .map(|t| (t, e.path.clone()))
            })
            .collect();
        recent.sort_by_key(|r| std::cmp::Reverse(r.0));
        recent.truncate(PROTECTED_MOST);
        let in_use = |path: &Path, total: u64| {
            total <= self.caps.cache_bytes.saturating_mul(2)
                && recent.iter().any(|(_, p)| p == path)
        };
        // Newest first per game, movie and quality: the older ones were replaced.
        // (By when they were made: a window playing the old one again changes nothing.)
        entries.sort_by(|a, b| {
            (a.appid, a.movie, a.quality.height(), &a.variant)
                .cmp(&(b.appid, b.movie, b.quality.height(), &b.variant))
                .then(b.made.cmp(&a.made))
        });
        let mut kept: Vec<Kept> = Vec::new();
        for entry in entries {
            let replaced = kept.last().is_some_and(|k| {
                (k.appid, k.movie, k.quality, &k.variant)
                    == (entry.appid, entry.movie, entry.quality, &entry.variant)
            });
            if replaced {
                if !in_use(&entry.path, total) {
                    total = total.saturating_sub(evict(&root, &entry.name));
                }
                continue;
            }
            kept.push(entry);
        }
        kept.sort_by_key(|e| e.used);
        for entry in kept {
            let unwatched = older(entry.used, self.caps.unwatched_for);
            if total <= self.caps.cache_bytes && !unwatched {
                // Oldest first: the rest were played more recently.
                break;
            }
            if Some(entry.name.as_str()) == keep || in_use(&entry.path, total) {
                continue;
            }
            total = total.saturating_sub(evict(&root, &entry.name));
        }
        Ok(())
    }
}

/// A complete entry as housekeeping sees it.
struct Kept {
    appid: u32,
    /// The store's movie it is, if it was asked by one.
    movie: Option<u32>,
    /// The quality it was downloaded for.
    quality: hls::Quality,
    /// Which file of the movie it is: the source's URL without its query. A newer download
    /// of the same file replaces the older; another file of the same movie (the store's
    /// version in another language) is a trailer of its own and stays.
    variant: String,
    /// Its folder's name in the cache.
    name: String,
    /// Last played, else made.
    used: SystemTime,
    /// When it was complete.
    made: SystemTime,
    /// Last handed out to a window, if ever.
    played: Option<SystemTime>,
    path: PathBuf,
}

/// The part of a source URL that says which file it is: all but the query (Steam's `?t=`
/// changes when the same file is published again).
fn variant_of(source: &str) -> String {
    source.split('?').next().unwrap_or(source).to_owned()
}

/// Removes an entry: `entry.json` first, so that from then on it is no
/// entry at all, then the rest. A file a window still holds open stays
/// (Windows), and the folder, now without `entry.json`, goes with a later
/// trim once it is stale (red team I2). The bytes it freed.
fn evict(root: &PlainDir, name: &str) -> u64 {
    cache_files::remove_folder(
        root,
        name,
        &Rule {
            first: Some(ENTRY_FILE),
            ..entry_rule()
        },
    )
    .freed
}

/// How an entry folder of this layout is removed: the daemon's names only,
/// anything else in it stays (and keeps the folder).
pub(super) fn entry_rule() -> Rule<'static> {
    Rule {
        ours: &is_entry_file,
        first: None,
        all_or_nothing: false,
    }
}

/// How a folder of the first layout is removed: only when it holds nothing
/// but the first layout's file names (no subfolder, no link, nothing else),
/// file by file; otherwise it is not touched at all.
pub(super) fn legacy_rule() -> Rule<'static> {
    Rule {
        ours: &is_legacy_file,
        first: None,
        all_or_nothing: true,
    }
}

/// `v-init.mp4`, `a-00001.mp4` and the like (`hls::init_name`, `hls::segment_name`).
fn is_piece(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("v-")
        .or_else(|| name.strip_prefix("a-"))
        .and_then(|r| r.strip_suffix(".mp4"))
    else {
        return false;
    };
    rest == "init" || (rest.len() == 5 && rest.bytes().all(|b| b.is_ascii_digit()))
}

/// A name this layout writes into an entry folder: the pieces, the
/// playlists, the views (`view-<n>.m3u8`, `view-<n>-v.m3u8`, `view-<n>-a.m3u8`),
/// `entry.json`, `played`, and the drafts of any of them.
pub(super) fn is_entry_file(name: &str) -> bool {
    let name = name.strip_suffix(".draft").unwrap_or(name);
    if is_piece(name)
        || matches!(
            name,
            ENTRY_FILE | PLAYED_FILE | hls::MASTER_NAME | "video.m3u8" | "audio.m3u8"
        )
    {
        return true;
    }
    let Some(view) = name
        .strip_prefix("view-")
        .and_then(|r| r.strip_suffix(".m3u8"))
    else {
        return false;
    };
    let n = view
        .strip_suffix("-v")
        .or_else(|| view.strip_suffix("-a"))
        .unwrap_or(view);
    !n.is_empty() && n.len() <= 10 && n.bytes().all(|b| b.is_ascii_digit())
}

/// A name the first layout wrote: its pieces, its playlists, `video.mp4`
/// and `entry.json`.
pub(super) fn is_legacy_file(name: &str) -> bool {
    is_piece(name)
        || matches!(
            name,
            ENTRY_FILE | hls::MASTER_NAME | "video.m3u8" | "audio.m3u8" | "video.mp4"
        )
}

/// The entry in `dir` was handed out to a window within [`IN_USE`] of
/// `now` (its `played` mark): it may be playing.
pub(super) fn in_use(dir: &Path, now: SystemTime) -> bool {
    played_at(dir).is_some_and(|t| now.duration_since(t).map_or(true, |age| age <= IN_USE))
}

/// Marks an entry handed out to a window now: a new mark made exclusively next to the old
/// one and renamed over it, inside the folder that was opened (the mark never goes missing
/// for a moment, and is never written through a link).
fn mark_played(dir: &PlainDir) {
    let draft = format!("{PLAYED_FILE}.draft");
    // A mark that cannot be set only makes the entry evictable sooner.
    let _ = dir.remove_file(&draft);
    if dir.create_new_file(&draft).is_ok() && dir.rename_file(&draft, PLAYED_FILE).is_err() {
        let _ = dir.remove_file(&draft);
    }
}

/// When an entry was last handed out to a window, if ever.
fn played_at(dir: &Path) -> Option<SystemTime> {
    std::fs::symlink_metadata(dir.join(PLAYED_FILE))
        .ok()
        .filter(|m| m.is_file())
        .and_then(|m| m.modified().ok())
}

/// What a folder in the cache is, by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Folder {
    /// `<appid>-v2-<16 hex>`: an entry of this layout.
    Entry(u32),
    /// The first layout: `<appid>`, `<appid>.part-<n>`, `<appid>.old-<n>`.
    Legacy,
    /// Anything else (a later layout, the user's own): never touched.
    Other,
}

pub(super) fn classify(name: &str) -> Folder {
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
fn commit(dir: &PlainDir, entry: &Entry, guard: Guard<'_>) -> Result<(), MediaError> {
    for (name, text) in entry.playlists() {
        write_whole_guarded(dir, &name, text.as_bytes(), FINAL_PATIENCE, guard)?;
    }
    let json = serde_json::to_vec(entry).map_err(|_| MediaError::Io)?;
    write_whole_guarded(dir, ENTRY_FILE, &json, FINAL_PATIENCE, guard)
}

/// The network switch and the token a download began with: its requests go out, and its
/// files are put in place, only while the switch was not turned since (`switch.rs`). Each
/// rename takes the switch's lock for itself alone, never the waits between tries.
type Guard<'a> = Option<(&'a Switch, Token)>;

/// `Err(net.switched_off)` once the switch was turned since the guard's token.
fn still_on(guard: Guard<'_>) -> Result<(), MediaError> {
    match guard {
        Some((switch, token)) if !switch.still(token) => {
            Err(MediaError::Net(NetError::SwitchedOff))
        }
        _ => Ok(()),
    }
}

struct Download<'a> {
    guard: Guard<'a>,
    fetch: &'a dyn Fetch,
    hosts: &'a [&'a str],
    caps: &'a Caps,
    live: &'a Live,
    started: Instant,
    /// Bytes of pieces fetched so far.
    total: u64,
    /// The heaviest variant this link is expected to keep up with.
    max_bandwidth: u64,
    /// The quality asked for: the tallest variant taken.
    quality: hls::Quality,
}

/// A track to fetch: its URLs, all checked before the first piece.
struct Plan {
    letter: char,
    target_duration: u32,
    init: Option<HttpsUrl>,
    pieces: Vec<HttpsUrl>,
    durations: Vec<String>,
}

impl Plan {
    fn seconds(&self) -> f64 {
        self.durations
            .iter()
            .map(|d| d.parse::<f64>().unwrap_or(0.0))
            .sum()
    }
}

/// The variants tried at most, each one playlist read (red team I5).
const MAX_VARIANT_TRIES: usize = 3;

impl Download<'_> {
    /// The variant to download and its tracks' plans: the first of
    /// [`hls::ranked`] whose size, from its length and its bandwidth, fits
    /// the trailer's cap, so a trailer too large is known before a piece is
    /// fetched.
    fn choose(
        &mut self,
        source: &HttpsUrl,
        master: &hls::Master,
    ) -> Result<(hls::Choice, Vec<Plan>), MediaError> {
        let ranked = hls::ranked(master, self.max_bandwidth, self.quality);
        if ranked.is_empty() {
            return Err(MediaError::Hls(HlsError::NoVariant));
        }
        for choice in ranked.into_iter().take(MAX_VARIANT_TRIES) {
            let video = self.plan('v', &self.resolve(source, &choice.video.uri)?)?;
            let estimate = video.seconds() * choice.video.bandwidth as f64 / 8.0;
            if estimate > self.caps.trailer_limit(self.quality) as f64 {
                continue;
            }
            let mut plans = vec![video];
            if let Some(a) = &choice.audio {
                let url = self.resolve(source, &a.uri)?;
                plans.push(self.plan('a', &url)?);
            }
            return Ok((choice, plans));
        }
        Err(MediaError::TooLarge)
    }

    fn run(&mut self, source: &HttpsUrl) -> Result<Entry, MediaError> {
        let master = hls::parse_master(&self.text(source)?).map_err(MediaError::Hls)?;
        let (choice, plans) = self.choose(source, &master)?;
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
            state.have = plans.iter().map(|p| vec![false; p.pieces.len()]).collect();
            state.shape = Some(shape.clone());
        }
        let mut inits = Vec::with_capacity(plans.len());
        for plan in &plans {
            let codecs: &[&[u8; 4]] = if plan.letter == 'a' {
                &mp4::AUDIO_CODECS
            } else {
                &mp4::VIDEO_CODECS
            };
            inits.push(match &plan.init {
                Some(url) => Some(self.file(url, &hls::init_name(plan.letter), Some(codecs))?),
                None => None,
            });
        }
        self.live.lock().init_done = true;
        // The pieces in the order they play: always the track that is behind in time (video
        // first when even); from where a window wants to play first, when one said so (1.12).
        let mut sizes: Vec<Vec<Option<u64>>> =
            plans.iter().map(|p| vec![None; p.pieces.len()]).collect();
        loop {
            let next = {
                let state = self.live.lock();
                views::next_piece(&shape, &state.have, state.from)
            };
            let Some((t, i)) = next else { break };
            let (Some(plan), Some(slot)) =
                (plans.get(t), sizes.get_mut(t).and_then(|s| s.get_mut(i)))
            else {
                break;
            };
            let Some(url) = plan.pieces.get(i) else { break };
            let bytes = self.file(url, &hls::segment_name(plan.letter, i), None)?;
            *slot = Some(bytes);
            if let Some(there) = self.live.lock().have.get_mut(t).and_then(|h| h.get_mut(i)) {
                *there = true;
            }
            self.live.refresh(Instant::now(), REWRITE_PATIENCE);
        }
        // Every piece of every track is there (the order above leaves none out).
        let sizes: Vec<Vec<u64>> = sizes
            .into_iter()
            .map(|track| track.into_iter().collect::<Option<Vec<u64>>>())
            .collect::<Option<Vec<_>>>()
            .ok_or(MediaError::Io)?;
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
            movie: None,
            quality: Some(self.quality),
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
        still_on(self.guard)?;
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
    /// into place under `name`. `init`: an init piece, whose tracks must be
    /// of these codecs.
    fn file(
        &mut self,
        url: &HttpsUrl,
        name: &str,
        init: Option<&[&[u8; 4]]>,
    ) -> Result<u64, MediaError> {
        self.in_time()?;
        still_on(self.guard)?;
        let left = self
            .caps
            .trailer_limit(self.quality)
            .saturating_sub(self.total);
        let limit = self.caps.segment_bytes.min(left);
        let folder = &self.live.folder;
        let draft = draft_of(name);
        let file = folder.create_new_file(&draft).map_err(|_| MediaError::Io)?;
        let mut sink = PieceSink {
            file: std::io::BufWriter::new(file),
            head: Vec::with_capacity(8),
            walk: mp4::BoxWalk::default(),
            failed: false,
        };
        let fetched = self.fetch.get_into(url, limit, &mut sink);
        let flushed = sink.file.flush().is_ok();
        let PieceSink {
            head,
            walk,
            failed,
            file,
        } = sink;
        drop(file);
        let outcome = match fetched {
            Err(_) if failed || !flushed => Err(MediaError::Io),
            Err(NetError::TooLarge) => Err(MediaError::TooLarge),
            Err(e) => Err(MediaError::Net(e)),
            Ok(n) if n > limit => Err(MediaError::TooLarge),
            Ok(_) if !flushed => Err(MediaError::Io),
            Ok(n) => {
                let allowed: &[&[u8; 4]] = if init.is_some() {
                    &mp4::INIT_BOXES
                } else {
                    &mp4::PIECE_BOXES
                };
                if !mp4::starts_with_box(&head, allowed) {
                    Err(MediaError::NotAPiece)
                } else if !walk.is_whole() {
                    // Its bytes stop inside a box: cut short, never kept as a whole piece.
                    Err(MediaError::CutShort)
                } else if let Some(codecs) = init
                    && !read_small(folder, &draft, mp4::MAX_INIT_BYTES)
                        .is_some_and(|bytes| mp4::init_plays(&bytes, codecs))
                {
                    Err(MediaError::Codec)
                } else {
                    Ok(n)
                }
            }
        };
        let n = match outcome {
            Ok(n) => n,
            Err(e) => {
                let _ = folder.remove_file(&draft);
                return Err(e);
            }
        };
        replace_guarded(folder, &draft, name, REWRITE_PATIENCE, self.guard)?;
        self.total += n;
        Ok(n)
    }

    /// Still worth going on: someone follows it, under [`Caps::max_time`], and after
    /// [`Caps::rate_grace`] at least [`Caps::min_rate`] on average (red team
    /// I5: a fixed deadline for the whole download failed slow links that
    /// kept up).
    fn in_time(&self) -> Result<(), MediaError> {
        if self.live.abandoned(
            Instant::now(),
            self.caps.abandon_after,
            self.caps.follow_limit,
            self.caps.release_grace,
        ) {
            return Err(MediaError::Abandoned);
        }
        let elapsed = self.started.elapsed();
        let slow = elapsed > self.caps.rate_grace
            && (self.total as f64) < self.caps.min_rate as f64 * elapsed.as_secs_f64();
        if elapsed > self.caps.max_time || slow {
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
    /// Where the boxes of the bytes written so far end.
    walk: mp4::BoxWalk,
    failed: bool,
}

impl Write for PieceSink {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let room = 8usize.saturating_sub(self.head.len());
        self.head.extend(buf.iter().take(room));
        let n = self.file.write(buf).inspect_err(|_| self.failed = true)?;
        self.walk.feed(&buf[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush().inspect_err(|_| self.failed = true)
    }
}

/// The plain file `name` of `dir`, when it is at most `max` bytes.
fn read_small(dir: &PlainDir, name: &str, max: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    dir.open_file(name)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

fn read_entry(dir: &PlainDir) -> Option<Entry> {
    serde_json::from_slice(&read_small(dir, ENTRY_FILE, MAX_ENTRY_BYTES)?).ok()
}

/// The `v` of a folder's `entry.json`, when it has one that says.
fn entry_version(dir: &PlainDir) -> Option<u64> {
    let bytes = read_small(dir, ENTRY_FILE, MAX_ENTRY_BYTES)?;
    serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()?
        .get("v")?
        .as_u64()
}

/// The draft of the file `name`.
fn draft_of(name: &str) -> String {
    format!("{name}.draft")
}

/// Writes a file whole: a draft made new next to it (a leftover one, even a link, is taken
/// away first and never written through), renamed over it, all inside `dir`.
fn write_whole(
    dir: &PlainDir,
    name: &str,
    bytes: &[u8],
    patience: Duration,
) -> Result<(), MediaError> {
    write_whole_guarded(dir, name, bytes, patience, None)
}

/// [`write_whole`], put in place only under `guard` ([`Guard`]).
fn write_whole_guarded(
    dir: &PlainDir,
    name: &str,
    bytes: &[u8],
    patience: Duration,
    guard: Guard<'_>,
) -> Result<(), MediaError> {
    let draft = draft_of(name);
    match dir.remove_file(&draft) {
        Ok(_) | Err(PlainDirError::NotFound) => {}
        Err(_) => return Err(MediaError::Io),
    }
    let written = dir
        .create_new_file(&draft)
        .map_err(|_| MediaError::Io)
        .and_then(|mut file| file.write_all(bytes).map_err(|_| MediaError::Io));
    if let Err(e) = written {
        let _ = dir.remove_file(&draft);
        return Err(e);
    }
    replace_guarded(dir, &draft, name, patience, guard)
}

/// Renames `draft` over `name` in `dir`, trying again for up to `patience` while
/// another program reads `name` (on Windows a file open for reading cannot
/// be renamed over; the window's FFmpeg reads its playlists again and
/// again). The draft is removed when it does not land.
///
/// Under `guard` each try takes the switch's lock for the rename alone and looks at the token
/// again; a turn ends it with `net.switched_off` (the draft removed).
fn replace_guarded(
    dir: &PlainDir,
    draft: &str,
    name: &str,
    patience: Duration,
    guard: Guard<'_>,
) -> Result<(), MediaError> {
    let started = Instant::now();
    loop {
        let renamed = match guard {
            Some((switch, token)) => {
                let Some(renamed) = switch.publish(token, || dir.rename_file(draft, name)) else {
                    let _ = dir.remove_file(draft);
                    return Err(MediaError::Net(NetError::SwitchedOff));
                };
                renamed.is_ok()
            }
            None => dir.rename_file(draft, name).is_ok(),
        };
        if renamed {
            return Ok(());
        }
        if started.elapsed() >= patience {
            let _ = dir.remove_file(draft);
            return Err(MediaError::Io);
        }
        std::thread::sleep(Duration::from_millis(10));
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
mod unix_tests;
#[cfg(test)]
mod windows_tests;

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};

    use super::*;

    /// A cache folder opened by handle, as the code under test sees it.
    pub(super) fn open_dir(path: &Path) -> PlainDir {
        PlainDir::open_beneath(path, &[]).unwrap()
    }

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
        /// The pieces served, in order (their file names).
        pub(crate) served: Mutex<Vec<String>>,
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
                if stream == 0 {
                    // The lighter variant: the same pieces.
                    cdn.put("hls_264_2_video.m3u8", text.clone());
                }
                cdn.put(playlist, text);
                let codec = if stream == 0 { b"avc1" } else { b"mp4a" };
                cdn.put(
                    &format!("dash_h264/init-stream{stream}.m4s"),
                    super::mp4::make::init_of(codec),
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
            if url.as_str().contains("chunk-") {
                let name = url
                    .as_str()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_owned();
                self.served.lock().unwrap().push(name);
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

    /// A leftover draft that is a hard link to another file is taken away and never written
    /// through: the other file is what it was, and the playlist is whole.
    #[test]
    fn a_leftover_playlist_draft_that_is_a_link_is_not_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let victim = dir.path().join("victim.txt");
        std::fs::write(&victim, b"keep me").unwrap();
        std::fs::hard_link(&victim, dir.path().join("view-0-v.m3u8.draft")).unwrap();
        write_whole(
            &open_dir(dir.path()),
            "view-0-v.m3u8",
            b"playlist",
            Duration::from_secs(1),
        )
        .unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep me");
        assert_eq!(
            std::fs::read(dir.path().join("view-0-v.m3u8")).unwrap(),
            b"playlist"
        );
        assert!(!dir.path().join("view-0-v.m3u8.draft").exists());
    }

    /// A folder that is a link where a draft goes (made by a program that watched the cache) is
    /// refused: nothing is written behind it.
    #[test]
    fn a_playlist_draft_that_is_a_folder_link_writes_nothing_behind_it() {
        let dir = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        asobia_platform::links::make_dir_link(
            outside.path(),
            &dir.path().join("master.m3u8.draft"),
        )
        .unwrap();
        let wrote = write_whole(
            &open_dir(dir.path()),
            "master.m3u8",
            b"playlist",
            Duration::from_millis(50),
        );
        assert_eq!(wrote, Err(MediaError::Io));
        assert_eq!(std::fs::read_dir(outside.path()).unwrap().count(), 0);
    }

    pub(super) fn cache(dir: &Path) -> MediaCache {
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
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Complete {
                path: path.clone(),
                height: Some(528)
            }
        );
        assert_eq!(
            cache.answer(
                10,
                "https://video.akamai.steamstatic.com/other.m3u8",
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Missing
        );
        // The same trailer of another game is the same file (a demo, a DLC): not downloaded twice.
        assert_eq!(
            cache.answer(
                11,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Complete {
                path,
                height: Some(528)
            }
        );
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
                cache.answer(
                    10,
                    master().as_str(),
                    crate::trailers::hls::Quality::DEFAULT,
                    false
                ),
                Answer::Complete { .. }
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
            Answer::Partial { path, progress, .. } => Some((path, progress)),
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
                // Wide: "an answer at once hands out the same view" must fit in the hold even on
                // a loaded machine (300 ms could lapse).
                view_hold: Duration::from_millis(1000),
                ..Caps::default()
            },
        ));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        let answer = || {
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false,
            )
        };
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
        // The whole trailer's length comes with the view: 7 pieces of 3 s and one of 1.5 s.
        let length = match answer() {
            Answer::Partial { length, .. } => length,
            _ => None,
        };
        assert!(
            length.is_some_and(|l| (l - 22.5).abs() < 1e-9),
            "{length:?}"
        );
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
        std::thread::sleep(Duration::from_millis(1050));
        // A window that plays it only asks how it stands: no new view.
        let playing = cache.answer(
            10,
            master().as_str(),
            crate::trailers::hls::Quality::DEFAULT,
            true,
        );
        assert_eq!(partial(playing).unwrap().0, view);
        // After the hold, the view lists everything there, and a new answer
        // gets a new view.
        let (newer, _) = partial(answer()).unwrap();
        assert_ne!(newer, view);
        let grown = std::fs::read_to_string(&video).unwrap();
        assert_eq!(pieces_listed(&grown), 5, "{grown}");
        // No entry yet: nothing would take this folder for a complete one.
        assert!(!folder.join(ENTRY_FILE).exists());
        assert_eq!(
            cache.complete(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT
            ),
            None
        );
        // The rest: complete, and every view has its end.
        cdn.allow(usize::MAX);
        let path = thread.join().unwrap().unwrap();
        assert_eq!(
            answer(),
            Answer::Complete {
                path,
                height: Some(528)
            }
        );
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
    fn a_download_asks_nothing_more_after_a_turn_though_the_switch_is_on_again() {
        // Codex review 3: every request of a download is bound to the token it began with.
        struct Turns {
            cdn: FakeCdn,
            switch: Arc<Switch>,
        }
        impl Fetch for Turns {
            fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
                if url.as_str().contains("chunk-stream0-00001") {
                    // Off and on again while the first piece comes.
                    self.switch.set(false);
                    self.switch.set(true);
                }
                self.cdn.get(url, max)
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let switch = Arc::new(Switch::new(true));
        let fetch = Turns {
            cdn: FakeCdn::steam_with(4),
            switch: Arc::clone(&switch),
        };
        let cache = cache(dir.path()).with_switch(Arc::clone(&switch));
        assert_eq!(
            cache.download(&fetch, 10, &master(), HOSTS),
            Err(MediaError::Net(NetError::SwitchedOff))
        );
        assert!(switch.on());
        assert_eq!(
            *fetch.cdn.served.lock().unwrap(),
            ["chunk-stream0-00001.m4s"],
            "no piece asked for after the turn"
        );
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
            handed = partial(cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false,
            ));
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
        assert_eq!(
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Missing
        );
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
            crate::trailers::hls::Quality::DEFAULT,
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
        assert_eq!(
            second.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Missing
        );
        second.trim(None).unwrap();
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
        assert_eq!(
            third.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Missing
        );
        third.trim(None).unwrap();
        assert!(stale.exists(), "fresh: maybe another daemon's download");
        // An hour on.
        third
            .trim_at(None, later(Duration::from_secs(3600)))
            .unwrap();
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
        // Red team M5: an init piece of another codec, or audio where the
        // video is, never reaches the window.
        for (path, codec) in [
            ("dash_h264/init-stream0.m4s", b"hvc1"),
            ("dash_h264/init-stream0.m4s", b"mp4a"),
            ("dash_h264/init-stream3.m4s", b"enca"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cdn = FakeCdn::steam_like();
            cdn.put(path, super::mp4::make::init_of(codec));
            let err = cache(dir.path())
                .download(&cdn, 10, &master(), HOSTS)
                .unwrap_err();
            assert_eq!(err, MediaError::Codec, "{path} {codec:?}");
            assert!(names(&root(dir.path())).is_empty());
        }
    }

    /// An entry from an earlier run whose piece was cut short but whose recorded size was
    /// kept (the size and the file agree) is not served; nor is a piece that stops right
    /// after its `moof`.
    #[test]
    fn an_old_entry_with_a_cut_piece_of_the_recorded_size_is_not_served() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let q = crate::trailers::hls::Quality::DEFAULT;
        let first = cache(dir.path());
        let path = first.download(&cdn, 10, &master(), HOSTS).unwrap();
        let entry_dir = path.parent().unwrap().to_path_buf();
        // A new run: nothing verified yet. The piece is cut inside its box, and
        // `entry.json` is rewritten to the size that is left.
        let piece = entry_dir.join("v-00001.mp4");
        let cut = std::fs::read(&piece).unwrap()[..60].to_vec();
        std::fs::write(&piece, &cut).unwrap();
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(entry_dir.join(ENTRY_FILE)).unwrap()).unwrap();
        json["video"]["segments"][0][1] = serde_json::json!(60);
        json["total_bytes"] = serde_json::json!(json["total_bytes"].as_u64().unwrap() - 40);
        std::fs::write(
            entry_dir.join(ENTRY_FILE),
            serde_json::to_vec(&json).unwrap(),
        )
        .unwrap();
        let second = cache(dir.path());
        assert_eq!(
            second.answer(10, master().as_str(), q, false),
            Answer::Missing
        );
    }

    /// A newer download of the same file whose `entry.json` is whole but one piece is gone
    /// does not push out the older entry that still plays.
    #[test]
    fn a_newer_entry_with_a_missing_piece_does_not_evict_a_working_one() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let first = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let old_dir = first.parent().unwrap().to_path_buf();
        set_time(
            &old_dir.join(ENTRY_FILE),
            SystemTime::now() - Duration::from_secs(3600),
        );
        // A newer copy of it (another folder of the same file) with a piece gone.
        let newer = old_dir.with_file_name("10-v2-fedcba9876543210");
        std::fs::create_dir(&newer).unwrap();
        for item in std::fs::read_dir(&old_dir).unwrap() {
            let item = item.unwrap();
            std::fs::copy(item.path(), newer.join(item.file_name())).unwrap();
        }
        set_time(&newer.join(ENTRY_FILE), SystemTime::now());
        std::fs::remove_file(newer.join("v-00001.mp4")).unwrap();
        cache.trim(None).unwrap();
        assert!(first.exists(), "the working entry was evicted");
        assert!(matches!(
            cache.answer(10, master().as_str(), crate::trailers::hls::Quality::DEFAULT, false),
            Answer::Complete { path, .. } if path == first
        ));
    }

    #[test]
    fn a_finished_download_whose_end_never_lands_is_let_go() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        let root = cache_files::make_root(dir.path()).unwrap();
        let folder = root.create_child("10-v2-0123456789abcdef").unwrap();
        let live = Arc::new(Live::new(
            root_path_of(dir.path()).join("10-v2-0123456789abcdef"),
            folder,
            Duration::from_millis(50),
        ));
        live.stuck_view_for_test();
        let since = Instant::now();
        cache.closing().push((since, live));
        cache.retry_ends_at(since + Duration::from_secs(60));
        assert_eq!(cache.busy_folders().len(), 1);
        cache.retry_ends_at(since + CLOSING_PATIENCE + Duration::from_secs(1));
        assert!(cache.busy_folders().is_empty());
    }

    fn root_path_of(data: &Path) -> PathBuf {
        root(data)
    }

    /// What a request was last bound to follows its game, movie, language and quality, is
    /// found by another game's request for the same file, and survives a restart.
    #[test]
    fn bindings_find_a_shared_file_in_the_language_asked_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let q = crate::trailers::hls::Quality::DEFAULT;
        let german = put_master_as(&cdn, "hls_264_master_de.m3u8?t=1");
        let (english, german_path) = {
            let cache = cache(dir.path());
            let english = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
            let german_path = cache.download(&cdn, 10, &german, HOSTS).unwrap();
            cache.bind(10, Some(1), "english", q, master().as_str());
            cache.bind(10, Some(1), "german", q, german.as_str());
            // A demo and the game's own trailer use the English file.
            cache.bind(11, None, "", q, master().as_str());
            (english, german_path)
        };
        let cache = cache(dir.path());
        let found = |app, movie, lang: &str| {
            let source = cache.bound_source(app, movie, lang, q)?;
            cache.complete_by_source(&source, q).map(|(path, _)| path)
        };
        assert_eq!(found(10, Some(1), "english"), Some(english.clone()));
        assert_eq!(found(10, Some(1), "german"), Some(german_path));
        assert_eq!(found(11, None, ""), Some(english));
        // Nothing is guessed: another language, another game, another quality are unbound.
        assert_eq!(found(10, Some(1), "russian"), None);
        assert_eq!(found(12, None, ""), None);
        assert_eq!(
            cache.bound_source(
                11,
                None,
                "",
                crate::trailers::hls::Quality::from_tag("480").unwrap()
            ),
            None
        );
    }

    #[test]
    fn a_piece_that_stops_right_after_its_moof_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        cdn.put(
            "dash_h264/chunk-stream0-00002.m4s",
            super::mp4::make::mp4_box_of(b"moof", &[1; 30]),
        );
        let err = cache(dir.path())
            .download(&cdn, 10, &master(), HOSTS)
            .unwrap_err();
        assert_eq!(err, MediaError::CutShort);
        assert!(names(&root(dir.path())).is_empty());
    }

    /// A piece whose bytes stop inside a box (the connection closed early, or the server sent
    /// less) is refused and leaves nothing in the cache, also a piece cut inside its header.
    #[test]
    fn a_piece_cut_short_is_refused_and_never_kept() {
        for (path, body) in [
            // A box that says 100 bytes and has 60; the same cut inside the header.
            (
                "dash_h264/chunk-stream0-00002.m4s",
                mp4_box(b"styp", 100)[..60].to_vec(),
            ),
            (
                "dash_h264/chunk-stream3-00001.m4s",
                mp4_box(b"styp", 100)[..11].to_vec(),
            ),
            // An init piece cut inside its `moov`.
            (
                "dash_h264/init-stream0.m4s",
                super::mp4::make::init_of(b"avc1")[..40].to_vec(),
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cdn = FakeCdn::steam_like();
            cdn.put(path, body.clone());
            let err = cache(dir.path())
                .download(&cdn, 10, &master(), HOSTS)
                .unwrap_err();
            assert_eq!(err, MediaError::CutShort, "{path} {}", body.len());
            assert!(names(&root(dir.path())).is_empty());
        }
    }

    /// Red team I5: the size is known from the playlist before a piece is
    /// fetched, and a lighter variant is taken when the best one would not fit.
    #[test]
    fn a_variant_too_large_gives_way_to_a_lighter_one_before_any_piece() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        // 4.5 s: about 1.46 MB at 2.6 Mbit/s, 0.56 MB at 1 Mbit/s.
        let cache = MediaCache::new(
            dir.path(),
            Caps {
                trailer_bytes: 1024 * 1024,
                ..Caps::default()
            },
        );
        cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let entry = read_entry(&open_dir(&the_entry(dir.path()))).unwrap();
        assert_eq!(entry.bandwidth, 1_000_000);
        // Neither fits: refused after the playlists, no piece fetched.
        let cdn = FakeCdn::steam_like();
        let tiny = tempfile::tempdir().unwrap();
        let cache = MediaCache::new(
            tiny.path(),
            Caps {
                trailer_bytes: 100 * 1024,
                ..Caps::default()
            },
        );
        assert_eq!(
            cache.download(&cdn, 10, &master(), HOSTS),
            Err(MediaError::TooLarge)
        );
        assert_eq!(
            cdn.asked.load(Ordering::Acquire),
            3,
            "master and two playlists"
        );
    }

    /// Red team I5: a link slower than the floor gives up (the floor, not a
    /// fixed time for the whole: `asobia-net` checks each body's rate too).
    #[test]
    fn a_download_slower_than_the_floor_stops() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let crawl = MediaCache::new(
            dir.path(),
            Caps {
                min_rate: u64::MAX,
                rate_grace: Duration::ZERO,
                ..Caps::default()
            },
        );
        assert_eq!(
            crawl.download(&cdn, 10, &master(), HOSTS),
            Err(MediaError::TooSlow)
        );
        // Within the grace, any rate goes.
        let early = MediaCache::new(
            dir.path(),
            Caps {
                min_rate: u64::MAX,
                ..Caps::default()
            },
        );
        assert!(early.download(&cdn, 10, &master(), HOSTS).is_ok());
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
        // When an entry was last handed out to a window (or made, never handed out).
        let age = |appid: u32, ago: u64, played: bool| {
            let entry = entry_of(appid).unwrap();
            let time = SystemTime::now() - Duration::from_secs(ago);
            set_time(&entry, time);
            if played {
                mark_played(&open_dir(entry.parent().unwrap()));
                set_time(&entry.parent().unwrap().join(PLAYED_FILE), time);
            }
        };
        cache.download(&cdn, 1, &master(), HOSTS).unwrap();
        cache.download(&cdn, 2, &master(), HOSTS).unwrap();
        age(1, 3 * 3600, false);
        age(2, 2 * 3600, false);
        // 1 played again: 2 is now the oldest.
        assert!(matches!(
            cache.answer(
                1,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Complete { .. }
        ));
        age(1, 3600, true);
        cache.download(&cdn, 3, &master(), HOSTS).unwrap();
        assert!(entry_of(2).is_none(), "the least recently played went");
        assert!(entry_of(1).is_some() && entry_of(3).is_some());
        // Bytes on disk count, not what entry.json says: a stray file pushes
        // the cache over, but an entry handed out in the last minutes stays.
        let folder = entry_of(3).unwrap();
        std::fs::write(
            folder.parent().unwrap().join("stray.bin"),
            vec![0u8; one as usize],
        )
        .unwrap();
        age(1, 60, true);
        age(3, 30, true);
        cache.trim(None).unwrap();
        assert!(
            entry_of(1).is_some() && entry_of(3).is_some(),
            "in use: kept"
        );
        age(1, 3 * 3600, true);
        age(3, 2 * 3600, true);
        cache.trim(None).unwrap();
        assert_eq!(the_entries(dir.path()).len(), 1, "one went to make room");
    }

    /// Red team I1: every fresh entry counted as in use for 10 minutes, so
    /// with 20 downloads none went. Only entries a window was handed are
    /// protected, at most a few, and none above twice the cap.
    #[test]
    fn the_cap_holds_against_fresh_entries_and_protects_only_a_few_played_ones() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let one = {
            let probe = tempfile::tempdir().unwrap();
            cache(probe.path())
                .download(&cdn, 1, &master(), HOSTS)
                .unwrap();
            folder_bytes(&the_entry(probe.path()))
        };
        let tight = MediaCache::new(
            dir.path(),
            Caps {
                cache_bytes: 1,
                ..Caps::default()
            },
        );
        for appid in 1..=20 {
            tight.download(&cdn, appid, &master(), HOSTS).unwrap();
        }
        assert_eq!(
            the_entries(dir.path()).len(),
            1,
            "only the newest, kept for its window"
        );
        // Room for ten; twelve downloaded and handed out to a window (under
        // twice the cap): the three played last stay, the rest go by age.
        let other = tempfile::tempdir().unwrap();
        let roomy = MediaCache::new(
            other.path(),
            Caps {
                cache_bytes: one * 10,
                ..Caps::default()
            },
        );
        for appid in 1..=12 {
            roomy.download(&cdn, appid, &master(), HOSTS).unwrap();
            assert!(matches!(
                roomy.answer(
                    appid,
                    master().as_str(),
                    crate::trailers::hls::Quality::DEFAULT,
                    false
                ),
                Answer::Complete { .. }
            ));
        }
        let left = the_entries(other.path()).len();
        assert!(left <= 10, "{left} entries");
        // Over twice the cap, protection gives way until the cache is back
        // under twice its cap.
        let over = MediaCache::new(
            other.path(),
            Caps {
                cache_bytes: one,
                ..Caps::default()
            },
        );
        over.trim(None).unwrap();
        let left: u64 = the_entries(other.path())
            .iter()
            .map(|p| folder_bytes(p))
            .sum();
        assert!(left <= 2 * one, "{left} bytes left, cap {one}");
    }

    /// Review finding: the trim after a download spared every entry of that game, so many
    /// finished movies of one game stayed above the cap. Only the one that just finished is spared.
    #[test]
    fn many_finished_movies_of_one_game_are_trimmed_to_the_cap() {
        let cdn = FakeCdn::steam_like();
        let one = {
            let probe = tempfile::tempdir().unwrap();
            cache(probe.path())
                .download(&cdn, 1, &master(), HOSTS)
                .unwrap();
            folder_bytes(&the_entry(probe.path()))
        };
        let dir = tempfile::tempdir().unwrap();
        let small = MediaCache::new(
            dir.path(),
            Caps {
                cache_bytes: one * 3,
                ..Caps::default()
            },
        );
        let mut newest = PathBuf::new();
        for movie in 1..=7 {
            newest = small
                .download_movie(
                    &cdn,
                    1,
                    Some(movie),
                    crate::trailers::hls::Quality::DEFAULT,
                    &master(),
                    HOSTS,
                )
                .unwrap();
        }
        let left = the_entries(dir.path());
        let bytes: u64 = left.iter().map(|p| folder_bytes(p)).sum();
        assert!(bytes <= one * 3, "{bytes} bytes left, cap {}", one * 3);
        assert!(newest.exists(), "the one that just finished stays");
    }

    #[test]
    fn an_evicted_entry_is_no_entry_even_when_its_files_stay() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        let master_path = cache
            .download(&FakeCdn::steam_like(), 10, &master(), HOSTS)
            .unwrap();
        let folder = master_path.parent().unwrap();
        let name = folder.file_name().unwrap().to_str().unwrap();
        let root = cache_files::open_root(dir.path()).unwrap().unwrap();
        let freed = evict(&root, name);
        assert!(freed > 0 && !folder.exists());
        assert_eq!(evict(&root, name), 0, "nothing left to remove");
        assert_eq!(
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Missing
        );
    }

    #[test]
    fn a_newer_entry_of_a_game_replaces_the_old_one_once_it_is_not_in_use() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let first = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let old_entry = first.parent().unwrap().join(ENTRY_FILE);
        set_time(&old_entry, SystemTime::now() - Duration::from_secs(60));
        // A window plays it.
        assert!(matches!(
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Complete { .. }
        ));
        // Downloaded again (say the old one broke): a new folder, the old one
        // untouched while it may still play.
        let second = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        assert_ne!(first.parent(), second.parent());
        assert!(first.exists());
        set_time(
            &first.parent().unwrap().join(PLAYED_FILE),
            SystemTime::now() - Duration::from_secs(3 * 3600),
        );
        cache.trim(None).unwrap();
        assert!(!first.exists() && second.exists());
        assert_eq!(
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Complete {
                path: second,
                height: Some(528)
            }
        );
    }

    /// A master playlist of the fake CDN under another name (another file of the same movie).
    fn put_master_as(cdn: &FakeCdn, name: &str) -> HttpsUrl {
        let text = cdn
            .files
            .lock()
            .unwrap()
            .get(master().as_str())
            .cloned()
            .unwrap();
        cdn.put(name, text);
        HttpsUrl::new(&format!("{BASE}/{name}"), HOSTS).unwrap()
    }

    /// Two files of one movie (the store's versions in two languages) are two trailers: one does
    /// not push the other out; a newer download of the same file does replace the older one.
    #[test]
    fn two_files_of_one_movie_do_not_replace_each_other() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let german = put_master_as(&cdn, "hls_264_master_de.m3u8?t=1");
        let cache = cache(dir.path());
        let q = crate::trailers::hls::Quality::DEFAULT;
        let english = cache
            .download_movie(&cdn, 10, Some(1), q, &master(), HOSTS)
            .unwrap();
        let german = cache
            .download_movie(&cdn, 10, Some(1), q, &german, HOSTS)
            .unwrap();
        for path in [&english, &german] {
            set_time(
                &path.parent().unwrap().join(ENTRY_FILE),
                SystemTime::now() - Duration::from_secs(3600),
            );
        }
        cache.trim(None).unwrap();
        assert!(english.exists() && german.exists());
        // The English file published again (a new `t=`): the older English goes, the German stays.
        let again = put_master_as(&cdn, "hls_264_master.m3u8?t=2");
        let newer = cache
            .download_movie(&cdn, 10, Some(1), q, &again, HOSTS)
            .unwrap();
        cache
            .trim(Some(
                newer
                    .parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap(),
            ))
            .unwrap();
        assert!(!english.exists() && german.exists() && newer.exists());
    }

    /// The same HLS of two games is one download: the second game finds the first's entry.
    #[test]
    fn the_same_trailer_of_two_games_is_downloaded_once() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let q = crate::trailers::hls::Quality::DEFAULT;
        let first = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let asked = cdn.asked.load(Ordering::Acquire);
        // A demo of the game that uses the same trailer.
        assert_eq!(
            cache.answer(11, master().as_str(), q, false),
            Answer::Complete {
                path: first,
                height: Some(528)
            }
        );
        // Another quality, or another file, is not it.
        assert_eq!(
            cache.answer(
                11,
                master().as_str(),
                crate::trailers::hls::Quality::from_tag("480").unwrap(),
                false
            ),
            Answer::Missing
        );
        assert_eq!(cdn.asked.load(Ordering::Acquire), asked);
    }

    // ---- quality (protocol 1.10) ----

    /// Steam's four variants (04.12.2026), each with the same pieces; they differ in the master's
    /// bandwidth and resolution only.
    fn steam_with_four_variants() -> FakeCdn {
        let cdn = FakeCdn::steam_like();
        let pieces = {
            let files = cdn.files.lock().unwrap();
            files[&format!("{BASE}/hls_264_0_video.m3u8")].clone()
        };
        for name in ["v1080", "v720", "v480", "v360"] {
            cdn.put(&format!("{name}.m3u8"), pieces.clone());
        }
        cdn.put(
            "hls_264_master.m3u8?t=1",
            "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",DEFAULT=YES,URI=\"hls_264_3_audio.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=5800000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1920x1080,AUDIO=\"audio\"\nv1080.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1280x720,AUDIO=\"audio\"\nv720.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=1400000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=854x480,AUDIO=\"audio\"\nv480.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=1000000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=640x360,AUDIO=\"audio\"\nv360.m3u8\n",
        );
        cdn
    }

    fn at(cache: &MediaCache, quality: hls::Quality) -> Answer {
        cache.answer(10, master().as_str(), quality, false)
    }

    fn height_of(answer: &Answer) -> Option<u32> {
        match answer {
            Answer::Complete { height, .. } | Answer::Partial { height, .. } => *height,
            _ => None,
        }
    }

    #[test]
    fn each_quality_downloads_the_variant_it_asks_for_and_answers_its_height() {
        let cdn = steam_with_four_variants();
        for (quality, height) in [
            (hls::Quality::P1080, 1080),
            (hls::Quality::P720, 720),
            (hls::Quality::P480, 480),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let cache = cache(dir.path());
            assert_eq!(at(&cache, quality), Answer::Missing);
            cache
                .download_movie(&cdn, 10, None, quality, &master(), HOSTS)
                .unwrap();
            let answer = at(&cache, quality);
            assert_eq!(height_of(&answer), Some(height), "{quality:?}");
            assert!(matches!(answer, Answer::Complete { .. }));
        }
    }

    /// A 3-minute trailer is 130 MB at 1080p: over the 80 MiB of the other qualities, so
    /// the cap of 1080 is its own. Sizes here are the playlist's estimate (length times the
    /// variant's bandwidth), the pieces themselves are tiny.
    #[test]
    fn a_three_minute_1080_trailer_stays_1080() {
        let cdn = steam_with_four_variants();
        // 60 pieces of 3 s: 180 s.
        let mut text = String::from(
            "#EXTM3U
#EXT-X-TARGETDURATION:3
#EXT-X-MAP:URI=\"dash_h264/init-stream0.m4s\"
",
        );
        for n in 1..=60 {
            text.push_str(&format!(
                "#EXTINF:3
dash_h264/chunk-stream0-{:05}.m4s
",
                n.min(2)
            ));
        }
        text.push_str(
            "#EXT-X-ENDLIST
",
        );
        for name in ["v1080", "v720", "v480", "v360"] {
            cdn.put(&format!("{name}.m3u8"), text.clone());
        }
        // The audio track is as long, the same pieces.
        let audio = text.replace("stream0", "stream3");
        cdn.put("hls_264_3_audio.m3u8", audio);
        assert!(180.0 * 5_800_000.0 / 8.0 > Caps::default().trailer_bytes as f64);
        assert!(
            180.0 * 5_800_000.0 / 8.0 < Caps::default().trailer_limit(hls::Quality::P1080) as f64
        );
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(1080));
        // 720 keeps the old cap, and a 3-minute 720p (58 MB) fits it.
        let dir = tempfile::tempdir().unwrap();
        let cache = self::cache(dir.path());
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P720)), Some(720));
        // Too long even for 1080's cap (7 minutes: 305 MB): the lighter variant, as before.
        let long = text.replace(
            "#EXT-X-ENDLIST
",
            &"#EXTINF:3
dash_h264/chunk-stream0-00002.m4s
"
            .repeat(80),
        ) + "#EXT-X-ENDLIST
";
        cdn.put("v1080.m3u8", long);
        let dir = tempfile::tempdir().unwrap();
        let cache = self::cache(dir.path());
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(720));
    }

    #[test]
    fn a_missing_top_variant_gives_the_nearest_lower_one_and_says_so() {
        let cdn = steam_with_four_variants();
        // Steam's master as the old shape had it: 528 lines at most (here without a 1080p).
        let master_text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",DEFAULT=YES,URI=\"hls_264_3_audio.m3u8\"\n\
             #EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=1280x720,AUDIO=\"audio\"\nv720.m3u8\n\
             #EXT-X-STREAM-INF:BANDWIDTH=1400000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=854x480,AUDIO=\"audio\"\nv480.m3u8\n";
        cdn.put("hls_264_master.m3u8?t=1", master_text);
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        // Found again under the quality that was asked for, and it is a 720p file.
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(720));
    }

    #[test]
    fn a_slow_link_takes_a_lighter_variant_than_the_quality_asked() {
        let cdn = steam_with_four_variants();
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        // The last download ran at 250 kB/s: four fifths of 2 Mbit/s, so 480p is the most.
        *cache.rate.lock().unwrap() = Some(250_000.0);
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(480));
        // A fast one (1 MB/s: 6.4 Mbit/s, four fifths of it): the quality's own variant.
        let dir = tempfile::tempdir().unwrap();
        let cache = self::cache(dir.path());
        *cache.rate.lock().unwrap() = Some(1_000_000.0);
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(1080));
    }

    #[test]
    fn a_variant_over_the_trailer_cap_gives_way_to_a_lighter_quality() {
        let cdn = steam_with_four_variants();
        let dir = tempfile::tempdir().unwrap();
        // Four and a half seconds at 5.8 Mbit/s is about 3.3 MB, at 2.6 Mbit/s 1.5 MB.
        let cache = MediaCache::new(
            dir.path(),
            Caps {
                // 1080 asked: three times as much, 1.5 MiB.
                trailer_bytes: 512 * 1024,
                ..Caps::default()
            },
        );
        cache
            .download_movie(&cdn, 10, None, hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        assert_eq!(height_of(&at(&cache, hls::Quality::P1080)), Some(720));
    }

    #[test]
    fn a_movie_in_two_qualities_is_two_entries_side_by_side() {
        let cdn = steam_with_four_variants();
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        let high = cache
            .download_movie(&cdn, 10, Some(7), hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        // The viewer plays the 1080p file; it asks for 720 and gets nothing yet.
        assert!(matches!(
            at(&cache, hls::Quality::P1080),
            Answer::Complete { .. }
        ));
        assert_eq!(at(&cache, hls::Quality::P720), Answer::Missing);
        let low = cache
            .download_movie(&cdn, 10, Some(7), hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        assert_ne!(high.parent(), low.parent());
        // The first is not destroyed by the second, and each answers its own file.
        assert!(high.exists() && low.exists());
        assert_eq!(
            at(&cache, hls::Quality::P1080),
            Answer::Complete {
                path: high.clone(),
                height: Some(1080)
            }
        );
        assert_eq!(
            at(&cache, hls::Quality::P720),
            Answer::Complete {
                path: low.clone(),
                height: Some(720)
            }
        );
        assert_eq!(at(&cache, hls::Quality::P480), Answer::Missing);
        cache.trim(None).unwrap();
        assert!(high.exists() && low.exists(), "a trim keeps both");
    }

    #[test]
    fn a_newer_entry_replaces_only_the_older_one_of_its_own_quality() {
        let cdn = steam_with_four_variants();
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        let high = cache
            .download_movie(&cdn, 10, Some(7), hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        let low_old = cache
            .download_movie(&cdn, 10, Some(7), hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        set_time(
            &low_old.parent().unwrap().join(ENTRY_FILE),
            SystemTime::now() - Duration::from_secs(60),
        );
        let low_new = cache
            .download_movie(&cdn, 10, Some(7), hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        assert!(
            high.exists() && low_new.exists(),
            "the 1080p one and the newest 720p one stay"
        );
        assert!(!low_old.exists(), "the older 720p one was replaced");
        // Another movie of the game is not replaced by either.
        let other = cache
            .download_movie(&cdn, 10, Some(8), hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        assert!(high.exists() && low_new.exists() && other.exists());
    }

    #[test]
    fn qualities_of_one_movie_are_trimmed_to_the_cap_sparing_the_one_that_finished() {
        let cdn = steam_with_four_variants();
        let one = {
            let probe = tempfile::tempdir().unwrap();
            cache(probe.path())
                .download_movie(&cdn, 10, Some(7), hls::Quality::P720, &master(), HOSTS)
                .unwrap();
            folder_bytes(&the_entry(probe.path()))
        };
        let dir = tempfile::tempdir().unwrap();
        let small = MediaCache::new(
            dir.path(),
            Caps {
                cache_bytes: one * 2,
                ..Caps::default()
            },
        );
        let first = small
            .download_movie(&cdn, 10, Some(7), hls::Quality::P1080, &master(), HOSTS)
            .unwrap();
        set_time(
            &first.parent().unwrap().join(ENTRY_FILE),
            SystemTime::now() - Duration::from_secs(3600),
        );
        let second = small
            .download_movie(&cdn, 10, Some(7), hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        let third = small
            .download_movie(&cdn, 10, Some(7), hls::Quality::P480, &master(), HOSTS)
            .unwrap();
        let bytes: u64 = the_entries(dir.path())
            .iter()
            .map(|p| folder_bytes(p))
            .sum();
        assert!(bytes <= one * 2, "{bytes} bytes left, cap {}", one * 2);
        assert!(third.exists(), "the one that just finished stays");
        assert!(!first.exists(), "the least recently used goes first");
        assert!(second.exists());
    }

    #[test]
    fn an_entry_from_before_quality_reads_as_720() {
        let cdn = steam_with_four_variants();
        let dir = tempfile::tempdir().unwrap();
        let cache = cache(dir.path());
        let path = cache
            .download_movie(&cdn, 10, None, hls::Quality::P720, &master(), HOSTS)
            .unwrap();
        // Take the field out of entry.json, as an older daemon wrote it.
        let file = path.parent().unwrap().join(ENTRY_FILE);
        let mut json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(json["quality"], "720");
        json.as_object_mut().unwrap().remove("quality");
        std::fs::write(&file, serde_json::to_vec(&json).unwrap()).unwrap();
        assert!(matches!(
            at(&cache, hls::Quality::P720),
            Answer::Complete { .. }
        ));
        assert_eq!(at(&cache, hls::Quality::P1080), Answer::Missing);
    }

    #[test]
    fn a_download_in_progress_is_told_apart_by_quality() {
        let cdn = std::sync::Arc::new(FakeCdn::gated(3));
        // Gated master has two variants; the quality asked for 1080 takes the 528p one.
        let dir = tempfile::tempdir().unwrap();
        let cache = std::sync::Arc::new(cache(dir.path()));
        let worker = {
            let (cache, cdn) = (std::sync::Arc::clone(&cache), std::sync::Arc::clone(&cdn));
            std::thread::spawn(move || {
                cache.download_movie(
                    cdn.as_ref(),
                    10,
                    None,
                    hls::Quality::P1080,
                    &master(),
                    HOSTS,
                )
            })
        };
        cdn.allow(3);
        assert!(until(|| matches!(
            at(&cache, hls::Quality::P1080),
            Answer::Partial { .. } | Answer::Complete { .. } | Answer::Pending { .. }
        )));
        // Another quality of the same movie is not that download.
        assert_eq!(at(&cache, hls::Quality::P480), Answer::Missing);
        cdn.allow(1000);
        worker.join().unwrap().unwrap();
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
        // The first layout's folder with something else in it: never touched (red team C1).
        let legacy_photo = make("2024", None);
        std::fs::write(legacy_photo.join("photo.jpg"), b"jpg").unwrap();
        let legacy_sub = make("14", Some("{\"v\":1}"));
        std::fs::create_dir(legacy_sub.join("sub")).unwrap();
        let cache = cache(dir.path());
        cache.trim(None).unwrap();
        assert!(
            legacy.exists() && legacy_part.exists(),
            "the first layout's leftovers stay for an hour first"
        );
        // Two hours on.
        cache
            .trim_at(None, later(Duration::from_secs(2 * 3600)))
            .unwrap();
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
        assert!(
            legacy_photo.join("photo.jpg").exists() && legacy_sub.join("sub").exists(),
            "but only when they hold nothing but the first layout's names"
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

    /// Caps where a download nobody asked about for 200 ms is given up.
    fn quick_abandon() -> Caps {
        Caps {
            view_hold: Duration::from_millis(50),
            abandon_after: Duration::from_millis(200),
            ..Caps::default()
        }
    }

    /// The page closed a moment after it opened: the download stops at the next piece
    /// and leaves nothing on disk (27.11.2026: every page opened for a moment filled the
    /// cache with a whole trailer).
    #[test]
    fn a_download_nobody_follows_stops_and_leaves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(FakeCdn::gated(8));
        let cache = Arc::new(MediaCache::new(dir.path(), quick_abandon()));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        assert!(until(|| matches!(
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false
            ),
            Answer::Pending { progress: Some(_) }
        )));
        cdn.allow(2);
        assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 2));
        // No more asks: the page is gone.
        std::thread::sleep(Duration::from_millis(300));
        cdn.allow(usize::MAX);
        assert_eq!(thread.join().unwrap(), Err(MediaError::Abandoned));
        assert!(
            cdn.pieces_served.load(Ordering::Acquire) <= 3,
            "it stopped early"
        );
        assert!(names(&root(dir.path())).is_empty(), "nothing is left");
    }

    /// A page that keeps asking keeps its download going, as does one whose asks stop
    /// only after a long follow (the window's own limit, not a closed page).
    ///
    /// The first half used to ask every 50 ms against a 200 ms patience and failed once under
    /// the load of the whole workspace's tests (a sleeping thread woke late). Now no sleep
    /// stands between an ask and the piece that is checked against it: the page asks, and only
    /// then is the next pair of pieces let through, and the download counts its pieces
    /// before it goes on. The patience is seconds, so the one assumption left is that the
    /// download thread takes less than that to wake up and check, with nothing to wait for.
    #[test]
    fn a_followed_download_goes_on() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(FakeCdn::gated(8));
        let cache = Arc::new(MediaCache::new(
            dir.path(),
            Caps {
                abandon_after: Duration::from_secs(5),
                ..quick_abandon()
            },
        ));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        for allowed in (2..=16).step_by(2) {
            let _ = cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false,
            );
            cdn.allow(allowed);
            // Both pieces were taken (the download checked its patience at each): the next ask
            // comes after them, never while they are still in flight.
            assert!(
                until(|| cdn.pieces_served.load(Ordering::Acquire) >= allowed),
                "{allowed} pieces were not served"
            );
        }
        cdn.allow(usize::MAX);
        assert!(thread.join().unwrap().is_ok());

        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(FakeCdn::gated(8));
        let cache = Arc::new(MediaCache::new(
            dir.path(),
            Caps {
                follow_limit: Duration::from_millis(100),
                ..quick_abandon()
            },
        ));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        // The download thread registers its download a moment after it is spawned, and asks
        // before that go nowhere. Under load that moment outlasted the six asks below and
        // the download was taken as abandoned. Ask until it is there: these asks are part
        // of the same run, which only makes the follow longer than the limit.
        assert!(until(|| {
            cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false,
            ) != Answer::Missing
        }));
        for _ in 0..6 {
            let _ = cache.answer(
                10,
                master().as_str(),
                crate::trailers::hls::Quality::DEFAULT,
                false,
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        std::thread::sleep(Duration::from_millis(300));
        cdn.allow(usize::MAX);
        assert!(
            thread.join().unwrap().is_ok(),
            "a long follow that stops still finishes"
        );
    }

    /// The viewer switches quality 13 s into the trailer (1.12, `from_ms`): the download of
    /// the other quality fetches from there first, and long before it is whole a view plays
    /// from the piece that holds that time, numbered from there; it ends as soon as it
    /// reaches the end of every track, while what comes before is still being fetched. The
    /// entry, once whole, is the same as ever.
    #[test]
    fn a_switch_plays_from_where_the_viewer_is_long_before_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        // 8 pieces a track: 7 of 3 s and one of 1.5 s.
        let cdn = Arc::new(FakeCdn::gated(8));
        let cache = Arc::new(MediaCache::new(
            dir.path(),
            Caps {
                view_hold: Duration::from_millis(50),
                ..Caps::default()
            },
        ));
        let thread = {
            let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
            std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
        };
        let q = crate::trailers::hls::Quality::DEFAULT;
        let from = |at: f64| cache.answer_from(10, master().as_str(), q, false, Some(at));
        // The window wants 13 s on: the piece that holds it starts at 12 s (the fifth).
        assert!(until(|| matches!(
            from(13.0),
            Answer::Pending { progress: Some(_) }
        )));
        // The first piece was asked for before the window said so; then the fifth on.
        cdn.allow(5);
        assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 5));
        let mut answer = None;
        assert!(until(|| {
            answer = match from(13.0) {
                Answer::Partial {
                    path,
                    start,
                    progress,
                    ..
                } => Some((path, start, progress)),
                _ => None,
            };
            answer.is_some()
        }));
        let (view, start, progress) = answer.unwrap();
        assert!((start - 12.0).abs() < 1e-9, "{start}");
        assert!(progress < 0.5, "{progress}");
        // (The first piece may have been picked before the window said so.)
        let served: Vec<String> = cdn
            .served
            .lock()
            .unwrap()
            .iter()
            .filter(|n| !n.ends_with("-00001.m4s"))
            .take(4)
            .cloned()
            .collect();
        assert_eq!(
            served,
            [
                "chunk-stream0-00005.m4s",
                "chunk-stream3-00005.m4s",
                "chunk-stream0-00006.m4s",
                "chunk-stream3-00006.m4s",
            ]
        );
        // From the start there is not enough yet: nothing to hand out.
        assert!(matches!(
            cache.answer(10, master().as_str(), q, false),
            Answer::Pending { .. }
        ));
        let folder = view.parent().unwrap().to_path_buf();
        let master_text = std::fs::read_to_string(&view).unwrap();
        let video = folder.join(master_text.lines().last().unwrap());
        let text = std::fs::read_to_string(&video).unwrap();
        assert!(text.contains("#EXT-X-MEDIA-SEQUENCE:4\n"), "{text}");
        assert!(
            text.contains("\nv-00005.mp4\n") && text.contains("\nv-00006.mp4\n"),
            "{text}"
        );
        assert!(
            !text.contains("v-00001.mp4") && !text.contains("ENDLIST"),
            "{text}"
        );
        playlists_name_only_local_files(&folder);
        // The rest from there to the end: the view ends there, the download goes on with
        // what comes before.
        cdn.allow(9);
        assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 9));
        assert!(until(|| {
            let _ = from(13.0);
            std::fs::read_to_string(&video).is_ok_and(|t| t.ends_with("#EXT-X-ENDLIST\n"))
        }));
        let text = std::fs::read_to_string(&video).unwrap();
        assert_eq!(pieces_listed(&text), 4, "{text}");
        assert!(!thread.is_finished(), "the first pieces are still missing");
        cdn.allow(usize::MAX);
        let path = thread.join().unwrap().unwrap();
        assert_eq!(
            cache.answer(10, master().as_str(), q, false),
            Answer::Complete {
                path,
                height: Some(528)
            }
        );
        let whole = std::fs::read_to_string(folder.join("video.m3u8")).unwrap();
        assert_eq!(pieces_listed(&whole), 8, "{whole}");
        assert!(whole.contains("#EXT-X-MEDIA-SEQUENCE:0\n"), "{whole}");
    }

    /// A window that lets a download go (1.12, `release`: the viewer switched to another
    /// quality) stops it soon, and its folder goes; an ask that comes after the release (another
    /// window that follows the same download) keeps it.
    #[test]
    fn a_released_download_stops_soon_unless_someone_asks_again() {
        for asked_again in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let cdn = Arc::new(FakeCdn::gated(8));
            let cache = Arc::new(MediaCache::new(
                dir.path(),
                Caps {
                    abandon_after: Duration::from_secs(30),
                    release_grace: Duration::from_millis(100),
                    ..quick_abandon()
                },
            ));
            let thread = {
                let (cdn, cache) = (Arc::clone(&cdn), Arc::clone(&cache));
                std::thread::spawn(move || cache.download(cdn.as_ref(), 10, &master(), HOSTS))
            };
            let q = crate::trailers::hls::Quality::DEFAULT;
            assert!(until(|| matches!(
                cache.answer(10, master().as_str(), q, false),
                Answer::Pending { progress: Some(_) }
            )));
            cdn.allow(2);
            assert!(until(|| cdn.pieces_served.load(Ordering::Acquire) == 2));
            cache.release(master().as_str(), q);
            if asked_again {
                let _ = cache.answer(10, master().as_str(), q, false);
            }
            std::thread::sleep(Duration::from_millis(250));
            cdn.allow(usize::MAX);
            let result = thread.join().unwrap();
            if asked_again {
                assert!(result.is_ok(), "{result:?}");
            } else {
                assert_eq!(result, Err(MediaError::Abandoned));
                assert!(
                    cdn.pieces_served.load(Ordering::Acquire) <= 3,
                    "it stopped early"
                );
                assert!(names(&root(dir.path())).is_empty(), "nothing is left");
            }
        }
    }

    /// A game whose page is not opened again for two weeks keeps no trailer, whatever
    /// room is left; one played lately stays.
    #[test]
    fn an_entry_nobody_played_for_weeks_goes() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        cache.download(&cdn, 1, &master(), HOSTS).unwrap();
        cache.download(&cdn, 2, &master(), HOSTS).unwrap();
        let entries = the_entries(dir.path());
        assert_eq!(entries.len(), 2);
        let played = |entry: &Path, ago: Duration| {
            mark_played(&open_dir(entry));
            set_time(&entry.join(PLAYED_FILE), SystemTime::now() - ago);
            set_time(&entry.join(ENTRY_FILE), SystemTime::now() - ago);
        };
        played(&entries[0], Duration::from_secs(15 * 24 * 3600));
        played(&entries[1], Duration::from_secs(24 * 3600));
        cache.trim(None).unwrap();
        let left = the_entries(dir.path());
        assert_eq!(
            left,
            [entries[1].clone()],
            "the one not played for 15 days went"
        );
        assert_eq!(Caps::default().cache_bytes, 512 * 1024 * 1024);
    }
}
