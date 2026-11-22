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
//!       every URL https on Steam's video hosts, 80 MB per trailer, 1 GB in all)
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
//! **Logs** say what happened in machine words (`fetched`, `net.timeout`,
//! `hls.encrypted`), never which game or which address.

pub mod hls;
pub mod media;
pub mod store;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_net::{Fetch, HttpsUrl};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;

use crate::log::Log;
use media::{Answer, Caps, MediaCache};
use store::{StoreData, VIDEO_HOSTS};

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
    fetch: Arc<dyn Fetch>,
    jobs: Arc<Mutex<HashMap<u32, Job>>>,
    log: Arc<Log>,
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
        let media = data_dir.map(|d| Arc::new(MediaCache::new(d, caps)));
        // At start: downloads an earlier run left unfinished go (once stale), the cache keeps its size.
        if let Some(media) = &media {
            media.trim(None);
        }
        Self {
            store: StoreData::new(Arc::clone(&fetch), data_dir, Arc::clone(&log)),
            media,
            fetch,
            jobs: Arc::new(Mutex::new(HashMap::new())),
            log,
        }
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
        let Some(source) = self.store.lookup(appid, cancelled)? else {
            return Ok(TrailerAnswer::None);
        };
        let (Some(media), Ok(appid)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return Ok(TrailerAnswer::None);
        };
        // A data folder whose path is not text: no trailer.
        let text = |path: &Path| path.to_str().map(str::to_owned);
        match media.answer(appid, &source, playing) {
            Answer::Complete(path) => {
                return Ok(
                    text(&path).map_or(TrailerAnswer::None, |path| TrailerAnswer::Ready {
                        path,
                        complete: true,
                        progress: None,
                    }),
                );
            }
            Answer::Partial { path, progress } => {
                return Ok(
                    text(&path).map_or(TrailerAnswer::None, |path| TrailerAnswer::Ready {
                        path,
                        complete: false,
                        progress: Some(percent(progress)),
                    }),
                );
            }
            Answer::Pending { progress } => {
                return Ok(TrailerAnswer::Pending {
                    progress: progress.map(percent),
                });
            }
            Answer::Missing => {}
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
