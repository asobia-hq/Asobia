//! `game.trailer`: a game's trailer from the Steam store, downloaded by the
//! daemon and played by the window as local files. The window opens no
//! network connection of its own (red team H1: its FFmpeg checks no
//! certificate and would follow a playlist anywhere).
//!
//! ```text
//! game.trailer {game}
//!   -> the game's Steam app id (strict digits), else no trailer
//!   -> store: the movie list (store.rs: cached, rate-limited, one lookup per app)
//!   -> no movie: {}                                   (no trailer)
//!   -> a complete entry, checked:                     {trailer, complete: true}
//!   -> downloading, a few seconds there:              {trailer: <a view>, complete: false, progress}
//!   -> downloading, not yet:                          {pending: true, progress?}
//!   -> else a download starts in the background:      {pending: true}
//!      (media.rs: one variant of at most about 2.5 Mbit/s and its audio,
//!       every URL https on Steam's video hosts, 80 MB per trailer, 512 MiB in all;
//!       it stops when nobody asks for 20 s: the page closed)
//!   -> a download that failed in the last 10 minutes: net.unavailable
//!      (30 s when this computer failed, not the network: media.io)
//! ```
//!
//! The window asks again while the answer is pending or not complete
//! (`docs/spec/ipc.md`, "Online trailers"). At most [`MAX_DOWNLOADS`]
//! downloads run at once; a game asked for meanwhile stays pending until a
//! place is free.
//!
//! **The format.** Steam's `appdetails` gives each movie as `dash_av1`,
//! `dash_h264` and `hls_h264` (checked 22.11.2026; the `mp4` and `webm`
//! fields are gone). Qt Multimedia's FFmpeg reads HLS but no DASH (that
//! needs libxml2), so the daemon takes `hls_h264`: H.264 video and AAC
//! audio in fragmented MP4 pieces, written back as a local HLS playlist.
//!
//! **The network switch.** The setting `trailers.download` (off: the user
//! wants no network for trailers) reaches [`Trailers::set_downloads`]:
//! while it is off, `game.trailer` answers only from the cache (a trailer
//! downloaded before still plays; anything else is no trailer), every
//! request of a download under way is refused, so it stops, and nothing new
//! is asked. Turning it on again forgets the downloads that failed
//! meanwhile.
//!
//! **The cache from outside** (`trailers.cache.get`, `trailers.cache.clear`):
//! [`Trailers::cache_usage`] and [`Trailers::clear_cache`], in `cache_files.rs`.
//!
//! **Logs** say what happened in machine words (`fetched`, `net.timeout`,
//! `hls.encrypted`), never which game or which address.

pub mod cache_files;
pub mod hls;
pub mod media;
pub mod pictures;
pub mod store;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::MediaSize;

use crate::log::Log;
use media::{Answer, Caps, MediaCache, MediaError};
use pictures::{PictureCaps, Pictures};
use store::media_list::PictureId;
use store::{AboutAnswer, StoreData, VIDEO_HOSTS};

/// Downloads at once.
pub const MAX_DOWNLOADS: usize = 2;

/// How long a failed download is not tried again.
pub const DOWNLOAD_RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

/// The same when the failure was this computer's (a disk, a file another
/// program held: `media.io`), not the network's or the trailer's.
pub const LOCAL_RETRY_AFTER: Duration = Duration::from_secs(30);

/// What `game.trailer` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrailerAnswer {
    /// The game has no trailer.
    None,
    /// The local file the window plays (an absolute path in the media
    /// cache). `complete: false`: it plays while the rest downloads, and the
    /// window asks again until it is complete; `progress` in percent.
    Ready {
        path: String,
        complete: bool,
        progress: Option<u8>,
    },
    /// Being downloaded (or waiting for a place): ask again. `progress` in
    /// percent, once the daemon knows the trailer's length.
    Pending { progress: Option<u8> },
}

#[derive(Debug, Clone, Copy)]
enum Job {
    Running,
    /// When, and how long it waits.
    Failed(Instant, Duration),
}

fn percent(progress: f32) -> u8 {
    (progress.clamp(0.0, 1.0) * 100.0).floor() as u8
}

/// The trailers of one daemon run.
pub struct Trailers {
    store: StoreData,
    /// `None`: no data folder, so no trailers.
    media: Option<Arc<MediaCache>>,
    /// The store pictures of `game.media`; `None`: no data folder.
    pictures: Option<Pictures>,
    fetch: Arc<dyn Fetch>,
    jobs: Arc<Mutex<HashMap<u32, Job>>>,
    log: Arc<Log>,
    /// `trailers.download`: false, nothing goes out (see [`Gate`]).
    online: Arc<AtomicBool>,
    cache_limit: u64,
}

/// The network switch on the way out: while `online` is false every
/// request is refused before it leaves.
struct Gate {
    inner: Arc<dyn Fetch>,
    online: Arc<AtomicBool>,
}

impl Fetch for Gate {
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        if !self.online.load(Ordering::Acquire) {
            return Err(NetError::Unreachable);
        }
        self.inner.get(url, max_bytes)
    }

    // Streamed too, or the default would hold a whole body in memory.
    fn get_into(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        if !self.online.load(Ordering::Acquire) {
            return Err(NetError::Unreachable);
        }
        self.inner.get_into(url, max_bytes, sink)
    }

    fn get_into_if_changed(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        known: &asobia_net::Validators,
        sink: &mut dyn std::io::Write,
    ) -> Result<asobia_net::Freshness, NetError> {
        if !self.online.load(Ordering::Acquire) {
            return Err(NetError::Unreachable);
        }
        self.inner.get_into_if_changed(url, max_bytes, known, sink)
    }
}

impl Trailers {
    pub fn new(fetch: Arc<dyn Fetch>, data_dir: Option<&Path>, log: Arc<Log>) -> Self {
        Self::with_caps(fetch, data_dir, log, Caps::default())
    }

    pub fn with_caps(
        fetch: Arc<dyn Fetch>,
        data_dir: Option<&Path>,
        log: Arc<Log>,
        caps: Caps,
    ) -> Self {
        let online = Arc::new(AtomicBool::new(true));
        let fetch: Arc<dyn Fetch> = Arc::new(Gate {
            inner: fetch,
            online: Arc::clone(&online),
        });
        let media = data_dir.map(|d| Arc::new(MediaCache::new(d, caps)));
        let pictures = data_dir.map(|d| {
            let pictures = Pictures::new(
                Arc::clone(&fetch),
                d,
                PictureCaps::default(),
                Arc::clone(&log),
            );
            // At start: the cache keeps its size, drafts of a dead run go.
            pictures.trim(None);
            pictures
        });
        // At start: downloads an earlier run left unfinished go (once stale), the cache keeps its
        // size. A cache folder that is a link or junction is not touched (red team C1).
        if let Some(media) = &media
            && let Err(e) = media.trim(None)
        {
            log.line(&format!("trailer cache: not touched: {}", e.key()));
        }
        Self {
            store: StoreData::new(Arc::clone(&fetch), data_dir, Arc::clone(&log))
                .with_switch(Arc::clone(&online)),
            media,
            pictures,
            fetch,
            jobs: Arc::new(Mutex::new(HashMap::new())),
            log,
            online,
            cache_limit: caps.cache_bytes,
        }
    }

    /// Sets the sizes of the store pictures' cache (tests).
    pub fn with_picture_caps(mut self, data_dir: &Path, caps: PictureCaps) -> Self {
        self.pictures = Some(Pictures::new(
            Arc::clone(&self.fetch),
            data_dir,
            caps,
            Arc::clone(&self.log),
        ));
        self
    }

    /// The network switch (`trailers.download`); see the module docs.
    pub fn set_downloads(&self, on: bool) {
        let was = self.online.swap(on, Ordering::AcqRel);
        if on && !was {
            let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
            jobs.retain(|_, job| matches!(job, Job::Running));
        }
    }

    pub fn downloads_on(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }

    /// The daemon's files in the media cache (`trailers.cache.get`).
    pub fn cache_usage(&self) -> cache_files::Usage {
        self.media
            .as_deref()
            .map(cache_files::usage)
            .unwrap_or_default()
    }

    /// The most the media cache keeps.
    pub fn cache_limit(&self) -> u64 {
        self.cache_limit
    }

    /// Deletes the daemon's files of the media cache, nothing else
    /// (`trailers.cache.clear`, see `cache_files.rs`). Holds the downloads'
    /// lock meanwhile: no download starts, two clears run one after the
    /// other, and an app whose download runs is left alone.
    pub fn clear_cache(&self) -> cache_files::Cleared {
        let jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        let busy = |appid: u32| matches!(jobs.get(&appid), Some(Job::Running));
        let cleared = self
            .media
            .as_deref()
            .map(|m| cache_files::clear(m, &busy))
            .unwrap_or_default();
        drop(jobs);
        self.log.line(&format!(
            "trailer cache cleared: {} bytes freed, {} left",
            cleared.freed_bytes, cleared.left_bytes
        ));
        cleared
    }

    /// The store's text of a Steam app (`game.about`): from the cache, else
    /// asked of the store under the same rate limit and network switch as
    /// the movie list (switched off, only a text already in the cache is
    /// given).
    pub fn about_of_steam_app(
        &self,
        appid: &str,
        lang: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AboutAnswer, RpcError> {
        if !self.downloads_on() {
            return Ok(self
                .store
                .about_cached_only(appid, lang)
                .unwrap_or_default());
        }
        self.store.about_of_steam_app(appid, lang, cancelled)
    }

    /// A store picture of a Steam app as a local file (`game.media`): from the
    /// picture cache, else downloaded (see `pictures.rs`). `id` is
    /// looked up in the app's stored `appdetails` answer, never taken as a
    /// URL: `rpc.invalid_params` for an id that is not one of its pictures.
    /// With the network switched off only a picture already in the cache
    /// is given; anything else is `net.unavailable`.
    pub fn media_of_steam_app(
        &self,
        appid: &str,
        lang: Option<&str>,
        id: &str,
        size: MediaSize,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<std::path::PathBuf, RpcError> {
        let invalid = || RpcError::new(codes::INVALID_PARAMS);
        let (Some(id), Ok(app)) = (PictureId::parse(id), appid.parse::<u32>()) else {
            return Err(invalid());
        };
        let Some(pictures) = self.pictures.as_ref() else {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        };
        let online = self.downloads_on();
        let urls = self
            .store
            .picture_urls(appid, lang, id, online, cancelled)?
            .ok_or_else(invalid)?;
        // The URL, and the size it is for (which sets the cap): the one asked
        // for, else the other the store lists. One URL is one file.
        let (url, role) = urls.pick(size).ok_or_else(invalid)?;
        if let Some(path) = pictures.cached(app, &url, role) {
            return Ok(path);
        }
        if !online {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        pictures.get(app, &url, role, &|| self.downloads_on(), cancelled)
    }

    /// The trailer of a Steam app; see the module docs. `playing`: the window
    /// already plays a file of it and only asks how the download stands
    /// (`game.trailer`'s `playing`). `cancelled` stops a wait for another
    /// lookup of the same app.
    pub fn of_steam_app(
        &self,
        appid: &str,
        playing: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TrailerAnswer, RpcError> {
        if !self.downloads_on() {
            // No network: a trailer already in the cache still plays.
            return Ok(self.cached_trailer(appid));
        }
        let Some(source) = self.store.lookup(appid, cancelled)? else {
            return Ok(TrailerAnswer::None);
        };
        let (Some(media), Ok(appid)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return Ok(TrailerAnswer::None);
        };
        if let Some(answer) = self.shown(media.answer(appid, &source, playing)) {
            return Ok(answer);
        }
        let Some(url) = HttpsUrl::new(&source, VIDEO_HOSTS) else {
            return Ok(TrailerAnswer::None);
        };
        let pending = TrailerAnswer::Pending { progress: None };
        let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        match jobs.get(&appid) {
            Some(Job::Running) => return Ok(pending),
            Some(Job::Failed(at, wait)) if at.elapsed() < *wait => {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            _ => {}
        }
        let running = jobs.values().filter(|j| matches!(j, Job::Running)).count();
        if running >= MAX_DOWNLOADS {
            return Ok(pending);
        }
        jobs.insert(appid, Job::Running);
        drop(jobs);
        self.start(appid, url, Arc::clone(media));
        Ok(pending)
    }

    /// What the cache's answer tells the window; `None` when there is
    /// nothing yet and a download may start.
    fn shown(&self, answer: Answer) -> Option<TrailerAnswer> {
        // A data folder whose path is not text: no trailer.
        let ready = |path: &Path, complete: bool, progress: Option<u8>| {
            path.to_str()
                .map_or(TrailerAnswer::None, |path| TrailerAnswer::Ready {
                    path: path.to_owned(),
                    complete,
                    progress,
                })
        };
        match answer {
            Answer::Complete(path) => Some(ready(&path, true, None)),
            Answer::Partial { path, progress } => {
                Some(ready(&path, false, Some(percent(progress))))
            }
            Answer::Pending { progress } => Some(TrailerAnswer::Pending {
                progress: progress.map(percent),
            }),
            Answer::Refused => {
                self.log
                    .line("trailer: no trailer: the cache folder is a link (media.root_link)");
                Some(TrailerAnswer::None)
            }
            Answer::Missing => None,
        }
    }

    /// The trailer of `appid` from the cache only (the network switch is
    /// off): a complete entry, or a download of this run that still has its
    /// views; nothing goes out, nothing starts.
    fn cached_trailer(&self, appid: &str) -> TrailerAnswer {
        let Some(Some(source)) = self.store.cached_only(appid) else {
            return TrailerAnswer::None;
        };
        let (Some(media), Ok(appid)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return TrailerAnswer::None;
        };
        self.shown(media.answer(appid, &source, false))
            .unwrap_or(TrailerAnswer::None)
    }

    fn start(&self, appid: u32, url: HttpsUrl, media: Arc<MediaCache>) {
        let fetch = Arc::clone(&self.fetch);
        let jobs = Arc::clone(&self.jobs);
        let log = Arc::clone(&self.log);
        let done = Arc::clone(&self.jobs);
        let spawned = std::thread::Builder::new()
            .name("trailer download".into())
            .spawn(move || {
                let started = Instant::now();
                let result = media.download(fetch.as_ref(), appid, &url, VIDEO_HOSTS);
                let mut jobs = jobs.lock().unwrap_or_else(|p| p.into_inner());
                match result {
                    Ok(_) => {
                        jobs.remove(&appid);
                        log.line(&format!(
                            "trailer: downloaded in {} ms",
                            started.elapsed().as_millis()
                        ));
                    }
                    // Its page closed: nothing failed, the next opening starts afresh.
                    Err(MediaError::Abandoned) => {
                        jobs.remove(&appid);
                        log.line("trailer: download stopped: nobody follows it (media.abandoned)");
                    }
                    Err(e) => {
                        let wait = if e.is_local() {
                            LOCAL_RETRY_AFTER
                        } else {
                            DOWNLOAD_RETRY_AFTER
                        };
                        jobs.insert(appid, Job::Failed(Instant::now(), wait));
                        log.line(&format!("trailer: download failed: {}", e.key()));
                    }
                }
            });
        if spawned.is_err() {
            let mut jobs = done.lock().unwrap_or_else(|p| p.into_inner());
            jobs.insert(appid, Job::Failed(Instant::now(), LOCAL_RETRY_AFTER));
            self.log
                .line("trailer: the download thread could not start");
        }
    }
}

#[cfg(test)]
mod hostile_tests;

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::media::MediaError;
    use super::media::tests::{BASE, FakeCdn, until};
    use super::*;
    use asobia_net::NetError;

    /// Only `get_into` is overridden: the gate must pass a streamed body on as a stream.
    #[derive(Default)]
    struct Streams {
        streamed: std::sync::atomic::AtomicUsize,
    }

    impl Fetch for Streams {
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            Err(NetError::Failed)
        }

        fn get_into(
            &self,
            _: &HttpsUrl,
            _: u64,
            sink: &mut dyn std::io::Write,
        ) -> Result<u64, NetError> {
            self.streamed.fetch_add(1, Ordering::AcqRel);
            sink.write_all(b"abc").map_err(|_| NetError::Failed)?;
            Ok(3)
        }
    }

    #[test]
    fn the_gate_streams_and_refuses_streams_while_the_network_is_off() {
        // Codex review: without `get_into` on the gate every body was held whole in memory.
        let inner = Arc::new(Streams::default());
        let online = Arc::new(AtomicBool::new(true));
        let gate = Gate {
            inner: inner.clone(),
            online: Arc::clone(&online),
        };
        let url = HttpsUrl::new(
            "https://shared.akamai.steamstatic.com/a.jpg",
            store::media_list::PICTURE_HOSTS,
        )
        .unwrap();
        let mut out = Vec::new();
        assert_eq!(gate.get_into(&url, 10, &mut out), Ok(3));
        assert_eq!(out, b"abc");
        assert_eq!(inner.streamed.load(Ordering::Acquire), 1);
        online.store(false, Ordering::Release);
        assert_eq!(
            gate.get_into(&url, 10, &mut Vec::new()),
            Err(NetError::Unreachable)
        );
        assert_eq!(inner.streamed.load(Ordering::Acquire), 1);
    }

    /// The store and the CDN in one fake: app 10's movie is the CDN's master.
    struct FakeSteam {
        cdn: FakeCdn,
    }

    impl Fetch for FakeSteam {
        fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
            if url.as_str().contains("appdetails?appids=10&") {
                return Ok(format!(
                    r#"{{"10":{{"success":true,"data":{{"movies":[{{"hls_h264":"{BASE}/hls_264_master.m3u8?t=1","highlight":true}}]}}}}}}"#
                )
                .into_bytes());
            }
            if url.as_str().contains("appdetails?appids=11&") {
                return Ok(br#"{"11":{"success":true,"data":[]}}"#.to_vec());
            }
            self.cdn.get(url, max)
        }
    }

    fn complete_path(answer: &TrailerAnswer) -> Option<String> {
        match answer {
            TrailerAnswer::Ready {
                path,
                complete: true,
                ..
            } => Some(path.clone()),
            _ => None,
        }
    }

    fn wait_complete(trailers: &Trailers, appid: &str) -> Option<String> {
        let mut path = None;
        until(|| {
            path = trailers
                .of_steam_app(appid, false, &|| false)
                .ok()
                .as_ref()
                .and_then(complete_path);
            path.is_some()
        });
        path
    }

    #[test]
    fn pending_then_a_local_path_then_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::steam_like(),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        assert_eq!(
            trailers.of_steam_app("10", false, &|| false).unwrap(),
            TrailerAnswer::Pending { progress: None }
        );
        let path = wait_complete(&trailers, "10").expect("no trailer");
        assert!(Path::new(&path).is_absolute() && path.ends_with("master.m3u8"));
        assert!(Path::new(&path).starts_with(dir.path()));
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(wait_complete(&trailers, "10"), Some(path));
        assert_eq!(
            fake.cdn.asked.load(Ordering::Acquire),
            asked,
            "from the cache"
        );
        assert_eq!(
            trailers.of_steam_app("11", false, &|| false).unwrap(),
            TrailerAnswer::None
        );
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("trailer: downloaded"), "{log}");
        for secret in ["steamstatic", "m3u8", "appids"] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn with_downloads_off_nothing_goes_out() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::steam_like(),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        trailers.set_downloads(false);
        assert_eq!(
            trailers.of_steam_app("10", false, &|| false).unwrap(),
            TrailerAnswer::None
        );
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), 0);
        trailers.set_downloads(true);
        let path = wait_complete(&trailers, "10").expect("no trailer once downloads are on again");
        // Off again: the trailer in the cache still plays, nothing goes out.
        trailers.set_downloads(false);
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(
            complete_path(&trailers.of_steam_app("10", false, &|| false).unwrap()),
            Some(path.clone())
        );
        assert_eq!(
            trailers.of_steam_app("11", false, &|| false).unwrap(),
            TrailerAnswer::None
        );
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), asked);
        // Handed out just now: it may be playing, so clearing leaves it until later.
        let usage = trailers.cache_usage();
        assert!(usage.bytes > 0 && usage.trailers == 1, "{usage:?}");
        let kept = trailers.clear_cache();
        assert_eq!((kept.freed_bytes, kept.left_bytes), (0, usage.bytes));
        let entry = Path::new(&path).parent().unwrap();
        let old = std::time::SystemTime::now() - media::IN_USE - Duration::from_secs(60);
        std::fs::File::options()
            .write(true)
            .open(entry.join("played"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let cleared = trailers.clear_cache();
        assert_eq!((cleared.freed_bytes, cleared.left_bytes), (usage.bytes, 0));
        assert!(!entry.exists());
        assert_eq!(trailers.cache_usage(), cache_files::Usage::default());
    }

    #[test]
    fn a_trailer_plays_while_it_downloads() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::gated(8),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        let ask = || trailers.of_steam_app("10", false, &|| false).unwrap();
        assert_eq!(ask(), TrailerAnswer::Pending { progress: None });
        // The playlists are read: pending at 0 %.
        assert!(until(
            || ask() == TrailerAnswer::Pending { progress: Some(0) }
        ));
        fake.cdn.allow(6);
        let mut partial = None;
        assert!(until(|| {
            if let TrailerAnswer::Ready {
                path,
                complete: false,
                progress: Some(p),
            } = ask()
            {
                partial = Some((path, p));
            }
            partial.is_some()
        }));
        let (path, progress) = partial.unwrap();
        assert!(path.contains("view-") && Path::new(&path).is_absolute());
        assert!(progress > 0 && progress < 100, "{progress}");
        fake.cdn.allow(usize::MAX);
        let whole = wait_complete(&trailers, "10").unwrap();
        assert!(whole.ends_with("master.m3u8"));
    }

    #[test]
    fn a_failed_download_is_unavailable_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let cdn = FakeCdn::steam_like();
        cdn.put(
            "hls_264_0_video.m3u8",
            "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128\n",
        );
        let fake = Arc::new(FakeSteam { cdn });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake, Some(dir.path()), log);
        let mut err = None;
        assert!(until(|| {
            err = trailers.of_steam_app("10", false, &|| false).err();
            err.is_some()
        }));
        assert_eq!(err.unwrap().kind, "net.unavailable");
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("trailer: download failed: hls.encrypted"),
            "{log}"
        );
    }

    #[test]
    fn a_failure_of_this_computer_waits_less_than_one_of_the_network() {
        assert!(MediaError::Io.is_local());
        assert!(!MediaError::Net(NetError::Timeout).is_local());
        assert!(!MediaError::NotAPiece.is_local());
        assert!(LOCAL_RETRY_AFTER < DOWNLOAD_RETRY_AFTER);
        // The cache folder cannot be made (a file is in its way): media.io.
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("media")).unwrap();
        std::fs::write(dir.path().join("media").join("trailers"), b"in the way").unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::steam_like(),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake, Some(dir.path()), log);
        assert!(until(|| trailers
            .of_steam_app("10", false, &|| false)
            .is_err()));
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("trailer: download failed: media.io"), "{log}");
        let jobs = trailers.jobs.lock().unwrap();
        assert!(matches!(jobs.get(&10), Some(Job::Failed(_, wait)) if *wait == LOCAL_RETRY_AFTER));
    }
}
