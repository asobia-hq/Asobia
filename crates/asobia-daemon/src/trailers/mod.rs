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
//!   -> media/trailers/<appid> complete and checked:   {trailer: <local path>}
//!   -> else a download starts in the background:      {pending: true}
//!      (media.rs: one variant of at most about 2.5 Mbit/s and its audio,
//!       every URL https on Steam's video hosts, 80 MB per trailer, 1 GB in all)
//!   -> a download that failed in the last 10 minutes: net.unavailable
//! ```
//!
//! The window asks again while the answer is pending (`docs/spec/ipc.md`,
//! "Online trailers"). At most [`MAX_DOWNLOADS`] downloads run at once; a
//! game asked for meanwhile stays pending until a place is free.
//!
//! **The format.** Steam's `appdetails` gives each movie as `dash_av1`,
//! `dash_h264` and `hls_h264` (checked 22.11.2026; the `mp4` and `webm`
//! fields are gone). Qt Multimedia's FFmpeg reads HLS but no DASH (that
//! needs libxml2), so the daemon takes `hls_h264`: H.264 video and AAC
//! audio in fragmented MP4 pieces, written back as a local HLS playlist.
//!
//! **The network switch.** The setting `trailers.download` (off: the user
//! wants no network for trailers) reaches [`Trailers::set_downloads`]:
//! while it is off, `game.trailer` answers no trailer without a lookup, and
//! every request of a download under way is refused, so it stops. Turning it
//! on again forgets the downloads that failed meanwhile.
//!
//! **The cache from outside** (`trailers.cache.get`, `trailers.cache.clear`):
//! [`Trailers::cache_usage`] and [`Trailers::clear_cache`], in `cache_files.rs`.
//!
//! **Logs** say what happened in machine words (`fetched`, `net.timeout`,
//! `hls.encrypted`), never which game or which address.

pub mod cache_files;
pub mod hls;
pub mod media;
pub mod store;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;

use crate::log::Log;
use media::{Caps, MediaCache};
use store::{StoreData, VIDEO_HOSTS};

/// Downloads at once.
pub const MAX_DOWNLOADS: usize = 2;

/// How long a failed download is not tried again.
pub const DOWNLOAD_RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

/// What `game.trailer` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrailerAnswer {
    /// The game has no trailer.
    None,
    /// The local file the window plays (an absolute path in the media cache).
    Ready(String),
    /// Being downloaded (or waiting for a place): ask again.
    Pending,
}

#[derive(Debug, Clone, Copy)]
enum Job {
    Running,
    Failed(Instant),
}

/// The trailers of one daemon run.
pub struct Trailers {
    store: StoreData,
    /// `None`: no data folder, so no trailers.
    media: Option<Arc<MediaCache>>,
    fetch: Arc<dyn Fetch>,
    jobs: Arc<Mutex<HashMap<u32, Job>>>,
    log: Arc<Log>,
    /// `trailers.download`: false, nothing goes out (see [`Gate`]).
    online: Arc<AtomicBool>,
    /// `media/trailers` of the data folder.
    media_root: Option<PathBuf>,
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
        Self {
            store: StoreData::new(Arc::clone(&fetch), data_dir, Arc::clone(&log)),
            media: data_dir.map(|d| Arc::new(MediaCache::new(d, caps))),
            fetch,
            jobs: Arc::new(Mutex::new(HashMap::new())),
            log,
            online,
            media_root: data_dir
                .map(|d| d.join(media::MEDIA_FOLDER[0]).join(media::MEDIA_FOLDER[1])),
            cache_limit: caps.cache_bytes,
        }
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
        self.media_root
            .as_deref()
            .map(cache_files::usage)
            .unwrap_or_default()
    }

    /// The most the media cache keeps.
    pub fn cache_limit(&self) -> u64 {
        self.cache_limit
    }

    /// Deletes the daemon's files of the media cache, nothing else
    /// (`trailers.cache.clear`, see `cache_files.rs`).
    pub fn clear_cache(&self) -> cache_files::Cleared {
        let cleared = self
            .media_root
            .as_deref()
            .map(cache_files::clear)
            .unwrap_or_default();
        self.log.line(&format!(
            "trailer cache cleared: {} bytes freed, {} left",
            cleared.freed_bytes, cleared.left_bytes
        ));
        cleared
    }

    /// The trailer of a Steam app; see the module docs. `cancelled` stops a
    /// wait for another lookup of the same app.
    pub fn of_steam_app(
        &self,
        appid: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TrailerAnswer, RpcError> {
        if !self.downloads_on() {
            return Ok(TrailerAnswer::None);
        }
        let Some(source) = self.store.lookup(appid, cancelled)? else {
            return Ok(TrailerAnswer::None);
        };
        let (Some(media), Ok(appid)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return Ok(TrailerAnswer::None);
        };
        if let Some(path) = media.ready(appid, &source) {
            return Ok(match path.to_str() {
                Some(path) => TrailerAnswer::Ready(path.to_owned()),
                // A data folder whose path is not text: no trailer.
                None => TrailerAnswer::None,
            });
        }
        let Some(url) = HttpsUrl::new(&source, VIDEO_HOSTS) else {
            return Ok(TrailerAnswer::None);
        };
        let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        match jobs.get(&appid) {
            Some(Job::Running) => return Ok(TrailerAnswer::Pending),
            Some(Job::Failed(at)) if at.elapsed() < DOWNLOAD_RETRY_AFTER => {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            _ => {}
        }
        let running = jobs.values().filter(|j| matches!(j, Job::Running)).count();
        if running >= MAX_DOWNLOADS {
            return Ok(TrailerAnswer::Pending);
        }
        jobs.insert(appid, Job::Running);
        drop(jobs);
        self.start(appid, url, Arc::clone(media));
        Ok(TrailerAnswer::Pending)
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
                    Err(e) => {
                        jobs.insert(appid, Job::Failed(Instant::now()));
                        log.line(&format!("trailer: download failed: {}", e.key()));
                    }
                }
            });
        if spawned.is_err() {
            let mut jobs = done.lock().unwrap_or_else(|p| p.into_inner());
            jobs.insert(appid, Job::Failed(Instant::now()));
            self.log
                .line("trailer: the download thread could not start");
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::media::tests::{BASE, FakeCdn};
    use super::*;
    use asobia_net::NetError;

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

    fn wait_ready(trailers: &Trailers, appid: &str) -> TrailerAnswer {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let answer = trailers.of_steam_app(appid, &|| false).unwrap();
            if answer != TrailerAnswer::Pending || Instant::now() > deadline {
                return answer;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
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
            trailers.of_steam_app("10", &|| false).unwrap(),
            TrailerAnswer::Pending
        );
        let TrailerAnswer::Ready(path) = wait_ready(&trailers, "10") else {
            panic!("no trailer");
        };
        assert!(Path::new(&path).is_absolute() && path.ends_with("master.m3u8"));
        assert!(Path::new(&path).starts_with(dir.path()));
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(wait_ready(&trailers, "10"), TrailerAnswer::Ready(path));
        assert_eq!(
            fake.cdn.asked.load(Ordering::Acquire),
            asked,
            "from the cache"
        );
        assert_eq!(wait_ready(&trailers, "11"), TrailerAnswer::None);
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
            trailers.of_steam_app("10", &|| false).unwrap(),
            TrailerAnswer::None
        );
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), 0);
        trailers.set_downloads(true);
        let TrailerAnswer::Ready(path) = wait_ready(&trailers, "10") else {
            panic!("no trailer once downloads are on again");
        };
        let usage = trailers.cache_usage();
        assert!(usage.bytes > 0 && usage.trailers == 1, "{usage:?}");
        let cleared = trailers.clear_cache();
        assert_eq!(cleared.freed_bytes, usage.bytes);
        assert!(!Path::new(&path).exists());
        assert_eq!(trailers.cache_usage(), cache_files::Usage::default());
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
        let deadline = Instant::now() + Duration::from_secs(10);
        let err = loop {
            match trailers.of_steam_app("10", &|| false) {
                Ok(TrailerAnswer::Pending) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                other => break other.unwrap_err(),
            }
        };
        assert_eq!(err.kind, "net.unavailable");
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("trailer: download failed: hls.encrypted"),
            "{log}"
        );
    }
}
