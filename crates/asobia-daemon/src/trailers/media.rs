//! The trailer media cache: `media/trailers/<appid>/` in the data folder,
//! filled by the daemon through `asobia-net` and played by the window as
//! local files (the window itself never opens a network connection).
//!
//! ```text
//! media/trailers/<appid>/
//!   entry.json        what was downloaded: the source, the sizes, the durations
//!   master.m3u8       the one variant (and its audio), written by the daemon
//!   video.m3u8        v-init.mp4, v-00001.mp4, ... (names the daemon chose)
//!   audio.m3u8        a-init.mp4, a-00001.mp4, ... (when the audio is separate)
//! ```
//!
//! An MP4 movie (Steam's old field) is one file, `video.mp4`.
//!
//! A download goes into `<appid>.part-<n>` and is renamed into place only
//! when complete, so the window never sees half a trailer. Every playlist
//! and piece URL is resolved against its playlist and checked again: https
//! on Steam's video hosts only (`HttpsUrl::join`). Limits: [`Caps`].
//!
//! An entry is checked whenever it is read: every file there with its
//! recorded size, the playlists exactly what the daemon would write from
//! `entry.json`. Anything else is no entry (it is downloaded again). The
//! cache keeps at most [`Caps::cache_bytes`]; the least recently played go
//! first (`entry.json`'s change time is set when a trailer is handed out).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

use asobia_net::{Fetch, HttpsUrl, NetError};
use serde::{Deserialize, Serialize};

use super::hls::{self, HlsError};

/// The folder of the cache, under the data folder: its parts, joined one by one so the path
/// has one kind of separator.
pub const MEDIA_FOLDER: [&str; 2] = ["media", "trailers"];

const ENTRY_FILE: &str = "entry.json";
const MP4_NAME: &str = "video.mp4";
const ENTRY_VERSION: u32 = 1;
const MAX_ENTRY_BYTES: u64 = 256 * 1024;

/// The limits of the cache.
#[derive(Debug, Clone, Copy)]
pub struct Caps {
    /// All files of one trailer.
    pub trailer_bytes: u64,
    /// One piece (or the one MP4 file, up to `trailer_bytes`).
    pub segment_bytes: u64,
    /// The whole cache; the least recently played go first.
    pub cache_bytes: u64,
    /// One whole download.
    pub deadline: Duration,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            trailer_bytes: 80 * 1024 * 1024,
            segment_bytes: 16 * 1024 * 1024,
            cache_bytes: 1024 * 1024 * 1024,
            deadline: Duration::from_secs(180),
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
            Self::Io => "media.io",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Hls,
    Mp4,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Track {
    target_duration: u32,
    /// The size of the init piece, if there is one.
    init: Option<u64>,
    /// (duration as written in the playlist, size).
    segments: Vec<(String, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    v: u32,
    /// The URL it came from: another URL for the game is downloaded anew.
    source: String,
    kind: Kind,
    bandwidth: u64,
    resolution: Option<(u32, u32)>,
    codecs: Option<String>,
    video: Track,
    audio: Option<Track>,
    total_bytes: u64,
}

impl Entry {
    /// Every file of the entry with its size (playlists not included).
    fn files(&self) -> Vec<(String, u64)> {
        if self.kind == Kind::Mp4 {
            return self
                .video
                .segments
                .first()
                .map(|(_, bytes)| vec![(MP4_NAME.to_owned(), *bytes)])
                .unwrap_or_default();
        }
        let mut out = Vec::new();
        for (track, t) in [('v', Some(&self.video)), ('a', self.audio.as_ref())] {
            let Some(t) = t else { continue };
            if let Some(bytes) = t.init {
                out.push((hls::init_name(track), bytes));
            }
            for (i, (_, bytes)) in t.segments.iter().enumerate() {
                out.push((hls::segment_name(track, i), *bytes));
            }
        }
        out
    }

    /// The playlists the daemon writes for this entry.
    fn playlists(&self) -> Vec<(String, String)> {
        if self.kind == Kind::Mp4 {
            return Vec::new();
        }
        let durations = |t: &Track| {
            t.segments
                .iter()
                .map(|(d, _)| d.clone())
                .collect::<Vec<_>>()
        };
        let mut out = vec![(
            hls::MASTER_NAME.to_owned(),
            hls::render_master(
                self.bandwidth,
                self.resolution,
                self.codecs.as_deref(),
                self.audio.is_some(),
            ),
        )];
        for (track, t) in [('v', Some(&self.video)), ('a', self.audio.as_ref())] {
            let Some(t) = t else { continue };
            out.push((
                hls::playlist_name(track).to_owned(),
                hls::render_media(track, t.target_duration, t.init.is_some(), &durations(t)),
            ));
        }
        out
    }

    /// What the window opens.
    fn played_file(&self) -> &'static str {
        match self.kind {
            Kind::Hls => hls::MASTER_NAME,
            Kind::Mp4 => MP4_NAME,
        }
    }

    /// The entry as the daemon itself would have written it.
    fn sane(&self, caps: &Caps) -> bool {
        let durations_ok = |t: &Track| {
            t.segments.len() <= hls::MAX_SEGMENTS
                && t.segments.iter().all(|(d, _)| {
                    !d.is_empty()
                        && d.len() <= 10
                        && d.bytes().all(|b| b.is_ascii_digit() || b == b'.')
                })
        };
        let codecs_ok = self.codecs.as_deref().is_none_or(|c| {
            c.len() <= 64
                && c.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b',')
        });
        let sum: u64 = self
            .files()
            .iter()
            .fold(0u64, |s, (_, b)| s.saturating_add(*b));
        self.v == ENTRY_VERSION
            && durations_ok(&self.video)
            && self.audio.as_ref().is_none_or(durations_ok)
            && (self.kind != Kind::Mp4 || self.audio.is_none())
            && codecs_ok
            && sum == self.total_bytes
            && sum <= caps.trailer_bytes
    }
}

/// The cache of one data folder.
pub struct MediaCache {
    root: PathBuf,
    caps: Caps,
}

impl MediaCache {
    pub fn new(data_dir: &Path, caps: Caps) -> Self {
        Self {
            root: data_dir.join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1]),
            caps,
        }
    }

    fn dir(&self, appid: u32) -> PathBuf {
        self.root.join(appid.to_string())
    }

    /// The local file the window plays for `appid`, if a complete download
    /// of `source` is there and passes every check. Marks it played now.
    pub fn ready(&self, appid: u32, source: &str) -> Option<PathBuf> {
        let dir = self.dir(appid);
        let entry = read_entry(&dir)?;
        if entry.source != source || !entry.sane(&self.caps) {
            return None;
        }
        for (name, bytes) in entry.files() {
            let meta = std::fs::symlink_metadata(dir.join(&name)).ok()?;
            if !meta.is_file() || meta.len() != bytes {
                return None;
            }
        }
        for (name, text) in entry.playlists() {
            let on_disk = read_small(&dir.join(&name), hls::MAX_PLAYLIST_BYTES)?;
            if on_disk != text.as_bytes() {
                return None;
            }
        }
        touch(&dir.join(ENTRY_FILE));
        Some(dir.join(entry.played_file()))
    }

    /// Downloads `source` (an HLS master playlist or an MP4 file on one of
    /// `hosts`) for `appid`, under the caps, and puts it into place. Then
    /// trims the cache.
    pub fn download(
        &self,
        fetch: &dyn Fetch,
        appid: u32,
        source: &HttpsUrl,
        hosts: &[&str],
    ) -> Result<PathBuf, MediaError> {
        std::fs::create_dir_all(&self.root).map_err(|_| MediaError::Io)?;
        let part = self.root.join(format!("{appid}.part-{}", nonce()));
        std::fs::create_dir(&part).map_err(|_| MediaError::Io)?;
        let result = Download {
            fetch,
            hosts,
            caps: &self.caps,
            dir: &part,
            started: Instant::now(),
            total: 0,
        }
        .run(source)
        .and_then(|entry| self.put_in_place(appid, &part, &entry));
        if result.is_err() {
            let _ = std::fs::remove_dir_all(&part);
        }
        let path = result?;
        self.trim(appid);
        Ok(path)
    }

    fn put_in_place(&self, appid: u32, part: &Path, entry: &Entry) -> Result<PathBuf, MediaError> {
        for (name, text) in entry.playlists() {
            write_whole(&part.join(name), text.as_bytes())?;
        }
        let json = serde_json::to_vec(entry).map_err(|_| MediaError::Io)?;
        write_whole(&part.join(ENTRY_FILE), &json)?;
        let dir = self.dir(appid);
        if dir.exists() {
            let old = self.root.join(format!("{appid}.old-{}", nonce()));
            std::fs::rename(&dir, &old).map_err(|_| MediaError::Io)?;
            let _ = std::fs::remove_dir_all(&old);
        }
        std::fs::rename(part, &dir).map_err(|_| MediaError::Io)?;
        Ok(dir.join(entry.played_file()))
    }

    /// Keeps the cache under its size: drops broken entries and leftovers
    /// of downloads that did not finish (an hour old), then the least
    /// recently played entries, never `keep`.
    fn trim(&self, keep: u32) {
        let Ok(list) = std::fs::read_dir(&self.root) else {
            return;
        };
        let mut entries: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0u64;
        let hour_ago = SystemTime::now()
            .checked_sub(Duration::from_secs(3600))
            .unwrap_or(SystemTime::UNIX_EPOCH);
        for item in list.flatten() {
            let path = item.path();
            let name = item.file_name().to_string_lossy().into_owned();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            if name.contains(".part-") || name.contains(".old-") {
                if meta.modified().is_ok_and(|t| t < hour_ago) {
                    let _ = std::fs::remove_dir_all(&path);
                }
                continue;
            }
            let Some(entry) = read_entry(&path).filter(|e| e.sane(&self.caps)) else {
                let _ = std::fs::remove_dir_all(&path);
                continue;
            };
            total = total.saturating_add(entry.total_bytes);
            if name == keep.to_string() {
                continue;
            }
            let used = std::fs::metadata(path.join(ENTRY_FILE))
                .and_then(|m| m.modified())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            entries.push((used, entry.total_bytes, path));
        }
        entries.sort_by_key(|(used, _, _)| *used);
        for (_, bytes, path) in entries {
            if total <= self.caps.cache_bytes {
                break;
            }
            if std::fs::remove_dir_all(&path).is_ok() {
                total = total.saturating_sub(bytes);
            }
        }
    }
}

struct Download<'a> {
    fetch: &'a dyn Fetch,
    hosts: &'a [&'a str],
    caps: &'a Caps,
    dir: &'a Path,
    started: Instant,
    total: u64,
}

impl Download<'_> {
    fn run(mut self, source: &HttpsUrl) -> Result<Entry, MediaError> {
        if source.path().to_ascii_lowercase().ends_with(".mp4") {
            let bytes = self.file(source, MP4_NAME, self.caps.trailer_bytes)?;
            return Ok(Entry {
                v: ENTRY_VERSION,
                source: source.as_str().to_owned(),
                kind: Kind::Mp4,
                bandwidth: 0,
                resolution: None,
                codecs: None,
                video: Track {
                    target_duration: 0,
                    init: None,
                    segments: vec![("0".into(), bytes)],
                },
                audio: None,
                total_bytes: self.total,
            });
        }
        let master = hls::parse_master(&self.text(source)?).map_err(MediaError::Hls)?;
        let choice = hls::choose(&master).map_err(MediaError::Hls)?;
        let video = self.track('v', &self.resolve(source, &choice.video.uri)?)?;
        let audio = match &choice.audio {
            Some(a) => Some(self.track('a', &self.resolve(source, &a.uri)?)?),
            None => None,
        };
        Ok(Entry {
            v: ENTRY_VERSION,
            source: source.as_str().to_owned(),
            kind: Kind::Hls,
            bandwidth: choice.video.bandwidth,
            resolution: choice.video.resolution,
            codecs: choice.video.codecs.clone(),
            video,
            audio,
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

    fn track(&mut self, track: char, playlist: &HttpsUrl) -> Result<Track, MediaError> {
        let media = hls::parse_media(&self.text(playlist)?).map_err(MediaError::Hls)?;
        // Every URL is checked before the first piece is fetched.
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
        let init = match init {
            Some(url) => Some(self.file(&url, &hls::init_name(track), self.caps.segment_bytes)?),
            None => None,
        };
        let mut segments = Vec::with_capacity(pieces.len());
        for (i, url) in pieces.iter().enumerate() {
            let bytes = self.file(url, &hls::segment_name(track, i), self.caps.segment_bytes)?;
            segments.push((media.segments[i].0.clone(), bytes));
        }
        Ok(Track {
            target_duration: media.target_duration,
            init,
            segments,
        })
    }

    /// One file, at most `max` bytes and what is left of the trailer's cap.
    fn file(&mut self, url: &HttpsUrl, name: &str, max: u64) -> Result<u64, MediaError> {
        self.in_time()?;
        let left = self.caps.trailer_bytes.saturating_sub(self.total);
        let limit = max.min(left);
        let body = self.fetch.get(url, limit).map_err(|e| match e {
            NetError::TooLarge => MediaError::TooLarge,
            e => MediaError::Net(e),
        })?;
        if body.len() as u64 > limit {
            return Err(MediaError::TooLarge);
        }
        write_whole(&self.dir.join(name), &body)?;
        self.total += body.len() as u64;
        Ok(body.len() as u64)
    }

    fn in_time(&self) -> Result<(), MediaError> {
        if self.started.elapsed() > self.caps.deadline {
            return Err(MediaError::TooSlow);
        }
        Ok(())
    }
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

/// Writes a file whole: a draft next to it, renamed over it.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), MediaError> {
    let mut draft = path.as_os_str().to_owned();
    draft.push(".draft");
    let draft = PathBuf::from(draft);
    std::fs::write(&draft, bytes)
        .and_then(|()| std::fs::rename(&draft, path))
        .map_err(|_| {
            let _ = std::fs::remove_file(&draft);
            MediaError::Io
        })
}

/// Marks an entry played now (its change time), for the cache's order.
fn touch(path: &Path) {
    if let Ok(file) = std::fs::File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

/// A number for temporary names.
fn nonce() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
}

#[cfg(test)]
pub(crate) mod tests {
    use std::collections::BTreeMap;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    pub(crate) const HOSTS: &[&str] = &["video.akamai.steamstatic.com"];
    pub(crate) const BASE: &str = "https://video.akamai.steamstatic.com/store_trailers/10/1/abc/1";

    /// A CDN in memory: URL to body. Counts the requests.
    #[derive(Default)]
    pub(crate) struct FakeCdn {
        pub(crate) files: Mutex<BTreeMap<String, Vec<u8>>>,
        pub(crate) asked: AtomicUsize,
    }

    impl FakeCdn {
        pub(crate) fn put(&self, path: &str, body: impl Into<Vec<u8>>) {
            self.files
                .lock()
                .unwrap()
                .insert(format!("{BASE}/{path}"), body.into());
        }

        /// Steam's layout: a master, a video and an audio playlist, an init
        /// piece and two pieces each.
        pub(crate) fn steam_like() -> FakeCdn {
            let cdn = FakeCdn::default();
            cdn.put(
                "hls_264_master.m3u8?t=1",
                "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",NAME=\"Default\",DEFAULT=YES,URI=\"hls_264_3_audio.m3u8\"\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=2600000,CODECS=\"avc1.640029,mp4a.40.2\",RESOLUTION=940x528,AUDIO=\"audio\"\nhls_264_0_video.m3u8\n\
                 #EXT-X-STREAM-INF:BANDWIDTH=1000000,RESOLUTION=640x360,AUDIO=\"audio\"\nhls_264_2_video.m3u8\n",
            );
            for (playlist, stream) in [("hls_264_0_video.m3u8", 0), ("hls_264_3_audio.m3u8", 3)] {
                cdn.put(
                    playlist,
                    format!(
                        "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-MAP:URI=\"dash_h264/init-stream{stream}.m4s\"\n\
                         #EXTINF:3\ndash_h264/chunk-stream{stream}-00001.m4s\n\
                         #EXTINF:1.5\ndash_h264/chunk-stream{stream}-00002.m4s\n#EXT-X-ENDLIST\n"
                    ),
                );
                cdn.put(
                    &format!("dash_h264/init-stream{stream}.m4s"),
                    vec![stream as u8; 10],
                );
                for n in 1..=2 {
                    cdn.put(
                        &format!("dash_h264/chunk-stream{stream}-0000{n}.m4s"),
                        vec![n as u8; 100],
                    );
                }
            }
            cdn
        }
    }

    impl Fetch for FakeCdn {
        fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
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

    #[test]
    fn a_steam_trailer_becomes_local_files_with_local_playlists() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        let path = cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let folder = dir
            .path()
            .join(MEDIA_FOLDER[0])
            .join(MEDIA_FOLDER[1])
            .join("10");
        assert_eq!(path, folder.join("master.m3u8"));
        let mut names: Vec<String> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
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
        for playlist in ["master.m3u8", "video.m3u8", "audio.m3u8"] {
            let text = std::fs::read_to_string(folder.join(playlist)).unwrap();
            assert!(!text.contains("http") && !text.contains(".."), "{text}");
            for line in text.lines().filter(|l| !l.starts_with('#')) {
                assert!(names.contains(&line.to_owned()), "{line}");
            }
        }
        assert_eq!(cache.ready(10, master().as_str()), Some(path));
        assert_eq!(
            cache.ready(10, "https://video.akamai.steamstatic.com/other.m3u8"),
            None
        );
        assert_eq!(cache.ready(11, master().as_str()), None);
    }

    #[test]
    fn a_changed_cache_entry_is_no_entry() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        let cache = cache(dir.path());
        cache.download(&cdn, 10, &master(), HOSTS).unwrap();
        let folder = dir
            .path()
            .join(MEDIA_FOLDER[0])
            .join(MEDIA_FOLDER[1])
            .join("10");
        // A playlist that points elsewhere.
        let video = folder.join("video.m3u8");
        let good = std::fs::read(&video).unwrap();
        std::fs::write(
            &video,
            b"#EXTM3U\n#EXTINF:3,\nfile:////server/share/x.mp4\n#EXT-X-ENDLIST\n",
        )
        .unwrap();
        assert_eq!(cache.ready(10, master().as_str()), None);
        std::fs::write(&video, &good).unwrap();
        assert!(cache.ready(10, master().as_str()).is_some());
        // A piece of another size, or gone.
        std::fs::write(folder.join("v-00001.mp4"), b"short").unwrap();
        assert_eq!(cache.ready(10, master().as_str()), None);
        std::fs::remove_file(folder.join("v-00001.mp4")).unwrap();
        assert_eq!(cache.ready(10, master().as_str()), None);
        // An entry that names far more bytes than the cap.
        std::fs::write(folder.join(ENTRY_FILE), b"{\"v\":1}").unwrap();
        assert_eq!(cache.ready(10, master().as_str()), None);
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
            let left: Vec<_> =
                std::fs::read_dir(dir.path().join(MEDIA_FOLDER[0]).join(MEDIA_FOLDER[1]))
                    .unwrap()
                    .collect();
            assert!(left.is_empty(), "{body}");
        }
    }

    #[test]
    fn a_trailer_over_its_cap_is_dropped_and_the_cache_keeps_its_size() {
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
        // A cache of room for two trailers (420 bytes each) keeps the two last played.
        let cache = MediaCache::new(
            dir.path(),
            Caps {
                cache_bytes: 900,
                ..Caps::default()
            },
        );
        for appid in [1, 2] {
            cache.download(&cdn, appid, &master(), HOSTS).unwrap();
            std::thread::sleep(Duration::from_millis(30));
        }
        // 1 played again: 2 is now the oldest.
        assert!(cache.ready(1, master().as_str()).is_some());
        std::thread::sleep(Duration::from_millis(30));
        cache.download(&cdn, 3, &master(), HOSTS).unwrap();
        assert!(cache.ready(1, master().as_str()).is_some());
        assert!(
            cache.ready(2, master().as_str()).is_none(),
            "the least recently played went"
        );
        assert!(cache.ready(3, master().as_str()).is_some());
    }

    #[test]
    fn an_mp4_movie_is_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::default();
        cdn.put("movie_max.mp4", vec![7u8; 50]);
        let url = HttpsUrl::new(&format!("{BASE}/movie_max.mp4"), HOSTS).unwrap();
        let cache = cache(dir.path());
        let path = cache.download(&cdn, 20, &url, HOSTS).unwrap();
        assert!(path.ends_with("video.mp4"));
        assert_eq!(cache.ready(20, url.as_str()), Some(path));
    }
}
