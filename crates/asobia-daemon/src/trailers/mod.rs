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
//! downloads run at once; a trailer asked for meanwhile stays pending until a
//! place is free.
//!
//! **A movie by id** (protocol 1.9, `game.trailer`'s `movie`): the About tab's
//! trailers, `m<n>` from `game.about`'s list. The id is looked up in the game's
//! stored `appdetails` answer (`store/media_list.rs`, the same one `game.media`
//! looks in), never taken as a URL; an id the answer does not list is
//! `rpc.invalid_params`. From there it goes the same way as the game's own
//! trailer: `hls_h264` on Steam's video hosts, the same caps, cache, network
//! switch and limits. With the network switched off a movie not in the cache
//! is `net.unavailable` (the window asked for this one, so it is told why
//! there is nothing).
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
pub mod epic;
pub mod hls;
pub mod media;
pub mod pictures;
pub mod store;
pub mod switch;

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::MediaSize;

use crate::log::Log;
use hls::Quality;
use media::{Answer, Caps, MediaCache, MediaError};
use pictures::{PictureCaps, Pictures};
use store::media_list::PictureId;
use store::{AboutAnswer, StoreData, VIDEO_HOSTS};
use switch::Switch;

/// Downloads at once.
pub const MAX_DOWNLOADS: usize = 2;

/// How long a failed download is not tried again.
pub const DOWNLOAD_RETRY_AFTER: Duration = Duration::from_secs(10 * 60);

/// The same when the failure was this computer's (a disk, a file another
/// program held: `media.io`), not the network's or the trailer's.
pub const LOCAL_RETRY_AFTER: Duration = Duration::from_secs(30);

/// How `game.trailer` asks for a store movie: its quality (`None`: the setting's), whether
/// the window plays a growing file of it already, where it wants to play from (1.12) and
/// whether it lets the download go (1.12).
#[derive(Debug, Clone, Copy, Default)]
pub struct MovieAsk {
    pub quality: Option<Quality>,
    pub playing: bool,
    pub from_ms: Option<u32>,
    pub release: bool,
}

/// What `game.trailer` answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrailerAnswer {
    /// The game has no trailer.
    None,
    /// The local file the window plays (an absolute path in the media
    /// cache). `complete: false`: it plays while the rest downloads, and the
    /// window asks again until it is complete; `progress` in percent, and
    /// `length_ms` the whole trailer's play time (the growing file does not
    /// say it).
    Ready {
        path: String,
        complete: bool,
        progress: Option<u8>,
        length_ms: Option<u32>,
        /// The height in lines of the picture, as text, when known.
        quality: Option<String>,
        /// A growing file that starts later in the trailer (1.12, asked with `from_ms`):
        /// where it starts, in ms. `None`: at the start.
        start_ms: Option<u32>,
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

/// The downloads of this run and the failures remembered, by the URL of the
/// trailer (a game may have several) and the quality, each with its app.
type Jobs = HashMap<String, (u32, Job)>;

/// The most failed downloads remembered; past it the oldest is forgotten.
const MAX_FAILED_JOBS: usize = 256;

/// Remembers a failed download, forgetting the oldest failure past [`MAX_FAILED_JOBS`].
fn remember_failure(jobs: &mut Jobs, key: String, appid: u32, wait: Duration) {
    let failed = || {
        jobs.iter()
            .filter_map(|(k, (_, job))| match job {
                Job::Failed(at, _) => Some((*at, k.clone())),
                Job::Running => None,
            })
            .collect::<Vec<_>>()
    };
    let mut known = failed();
    // A new failure (no entry yet, or one that replaces a running download) adds one.
    let adds = !matches!(jobs.get(&key), Some((_, Job::Failed(..))));
    if known.len() >= MAX_FAILED_JOBS && adds {
        known.sort();
        let over = known.len() + 1 - MAX_FAILED_JOBS;
        for (_, old) in known.into_iter().take(over) {
            jobs.remove(&old);
        }
    }
    jobs.insert(key, (appid, Job::Failed(Instant::now(), wait)));
}

/// Seconds of play time in whole milliseconds (at most `u32::MAX`, about 49 days).
fn millis(seconds: f64) -> u32 {
    (seconds.max(0.0) * 1000.0).round().min(f64::from(u32::MAX)) as u32
}

/// The key of a download: the same movie in two qualities is two downloads.
fn job_key(source: &str, quality: Quality) -> String {
    format!("{} {source}", quality.tag())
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
    /// Behind the network switch ([`Gate`]): each request under the switch's state as it
    /// goes out.
    fetch: Arc<dyn Fetch>,
    /// The network itself, only for the trailer downloads: every request of one is bound to
    /// the token the download began with (`switch::Bound`, in `MediaCache::download_movie`),
    /// never to a state the switch came to later (Codex review 3).
    network: Arc<dyn Fetch>,
    jobs: Arc<Mutex<Jobs>>,
    log: Arc<Log>,
    /// `trailers.download`: off, nothing goes out (see [`Gate`], `switch.rs`).
    switch: Arc<Switch>,
    /// `trailers.quality`: what a request without its own quality gets (the tag's index in
    /// [`Quality::TAGS`]).
    quality: AtomicU8,
    cache_limit: u64,
    /// The Epic store's pages of games without a Steam copy (`epic.rs`), behind the same
    /// switch.
    epic: Arc<epic::EpicStore>,
}

/// The network switch on the way out ([`Switch`]): while it is off every request is refused
/// before it leaves. Each request takes the switch's state as it goes out and is a
/// [`switch::Bound`] request under it: a streamed body that keeps coming after the switch was
/// turned (off, or off and on again) is cut at its next piece, and every request that ran
/// across a turn ends as [`NetError::SwitchedOff`], which no caller remembers as a failure of
/// the source. A buffered request (`get`, the stores' JSON) keeps its whole-request deadline
/// of 10 s: it is not cut, its result is thrown away. What an operation keeps is published
/// under its own token (`Switch::publish`), not here; an operation with work of its own
/// between requests binds them to its token itself (`switch::Bound`).
struct Gate {
    inner: Arc<dyn Fetch>,
    switch: Arc<Switch>,
}

impl Gate {
    /// This request, under the switch's state now.
    fn bound(&self) -> Result<switch::Bound<'_>, NetError> {
        let token = self.switch.token().ok_or(NetError::SwitchedOff)?;
        Ok(switch::Bound::new(self.inner.as_ref(), &self.switch, token))
    }
}

impl Fetch for Gate {
    // Buffered, with the inner fetcher's whole-request deadline (Codex review: through
    // `get_into` it took the streaming one, two minutes, for a JSON answer).
    fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
        self.bound()?.get(url, max_bytes)
    }

    // Streamed too, or the default would hold a whole body in memory.
    fn get_into(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        self.bound()?.get_into(url, max_bytes, sink)
    }

    fn get_into_if_changed(
        &self,
        url: &HttpsUrl,
        max_bytes: u64,
        known: &asobia_net::Validators,
        sink: &mut dyn std::io::Write,
    ) -> Result<asobia_net::Freshness, NetError> {
        self.bound()?
            .get_into_if_changed(url, max_bytes, known, sink)
    }

    // The one redirect of a release download (legendary, `epic/tool.rs`), cut as the rest.
    fn get_into_redirected(
        &self,
        url: &HttpsUrl,
        redirect_hosts: &[&str],
        max_bytes: u64,
        sink: &mut dyn std::io::Write,
    ) -> Result<u64, NetError> {
        self.bound()?
            .get_into_redirected(url, redirect_hosts, max_bytes, sink)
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
        let switch = Arc::new(Switch::new(true));
        let network = fetch;
        let fetch: Arc<dyn Fetch> = Arc::new(Gate {
            inner: Arc::clone(&network),
            switch: Arc::clone(&switch),
        });
        let media =
            data_dir.map(|d| Arc::new(MediaCache::new(d, caps).with_switch(Arc::clone(&switch))));
        let pictures = data_dir.map(|d| {
            let pictures = Pictures::new(
                Arc::clone(&fetch),
                d,
                PictureCaps::default(),
                Arc::clone(&log),
            )
            .with_switch(Arc::clone(&switch));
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
        let epic = Arc::new(epic::EpicStore::new(
            Arc::clone(&fetch),
            Arc::clone(&switch),
            data_dir,
            Arc::clone(&log),
        ));
        Self {
            store: StoreData::new(Arc::clone(&fetch), data_dir, Arc::clone(&log))
                .with_switch(Arc::clone(&switch)),
            media,
            pictures,
            fetch,
            network,
            jobs: Arc::new(Mutex::new(HashMap::new())),
            log,
            switch,
            quality: AtomicU8::new(Self::quality_index(Quality::DEFAULT)),
            cache_limit: caps.cache_bytes,
            epic,
        }
    }

    /// Sets the sizes of the store pictures' cache (tests).
    pub fn with_picture_caps(mut self, data_dir: &Path, caps: PictureCaps) -> Self {
        self.pictures = Some(
            Pictures::new(
                Arc::clone(&self.fetch),
                data_dir,
                caps,
                Arc::clone(&self.log),
            )
            .with_switch(Arc::clone(&self.switch)),
        );
        self
    }

    /// The network switch (`trailers.download`); see the module docs.
    pub fn set_downloads(&self, on: bool) {
        let changed = self.switch.set(on);
        if on && changed {
            let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
            jobs.retain(|_, (_, job)| matches!(job, Job::Running));
        }
    }

    fn quality_index(quality: Quality) -> u8 {
        Quality::TAGS
            .iter()
            .position(|t| *t == quality.tag())
            .map_or(1, |i| i as u8)
    }

    /// The quality setting (`trailers.quality`): the quality of every request that names none.
    pub fn set_quality(&self, quality: Quality) {
        self.quality
            .store(Self::quality_index(quality), Ordering::Release);
    }

    /// The quality setting now.
    pub fn quality(&self) -> Quality {
        Quality::TAGS
            .get(usize::from(self.quality.load(Ordering::Acquire)))
            .and_then(|t| Quality::from_tag(t))
            .unwrap_or(Quality::DEFAULT)
    }

    /// The fetcher behind the network switch (`trailers.download`): what every download of
    /// pictures goes through, so a switch that is off stops them all (`store_media.rs`).
    pub fn gated_fetch(&self) -> Arc<dyn Fetch> {
        Arc::clone(&self.fetch)
    }

    /// The Epic store's pages (`game.about`, `game.media` and the logo of `game.get` for a
    /// game with an Epic copy and no Steam copy).
    pub fn epic(&self) -> &Arc<epic::EpicStore> {
        &self.epic
    }

    pub fn downloads_on(&self) -> bool {
        self.switch.on()
    }

    /// The switch itself, for whoever publishes what it downloaded (`store_media.rs`).
    pub fn switch(&self) -> &Arc<Switch> {
        &self.switch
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
        let busy = |appid: u32| {
            jobs.values()
                .any(|(app, job)| *app == appid && matches!(job, Job::Running))
        };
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
        let state = self.switch.state();
        if !self.downloads_on() {
            return Ok(self
                .store
                .about_cached_only(appid, lang)
                .unwrap_or_default());
        }
        match self.store.about_of_steam_app(appid, lang, cancelled) {
            // Turned (off, or off and on again) while the store was asked: what the cache
            // has, as when it was off.
            Err(_) if self.switch.moved_since(state) => Ok(self
                .store
                .about_cached_only(appid, lang)
                .unwrap_or_default()),
            other => other,
        }
    }

    /// A store picture of a Steam app as a local file (`game.media`): from the
    /// picture cache, else downloaded (see `pictures.rs`). `id` is
    /// looked up in the app's stored `appdetails` answer, never taken as a
    /// URL: `rpc.invalid_params` for an id that is not one of its pictures.
    /// With the network switched off only a picture already in the cache
    /// is given; anything else is `net.unavailable`. `retry`: the user asked
    /// for this picture again (protocol 1.9), so a failure remembered of it is
    /// forgotten first.
    pub fn media_of_steam_app(
        &self,
        appid: &str,
        lang: Option<&str>,
        id: &str,
        size: MediaSize,
        retry: bool,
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
        pictures.get(app, &url, role, retry, &|| self.downloads_on(), cancelled)
    }

    /// The store's movie `movie` (`m<n>`, from `game.about`'s list) of a Steam
    /// app, answered as [`Trailers::of_steam_app`] answers the game's own
    /// trailer; see the module docs. `lang` picks the stored answer it is
    /// looked up in, as for `game.media`.
    pub fn movie_of_steam_app(
        &self,
        appid: &str,
        lang: Option<&str>,
        movie: &str,
        ask: MovieAsk,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TrailerAnswer, RpcError> {
        let MovieAsk {
            quality,
            playing,
            from_ms,
            release,
        } = ask;
        let quality = quality.unwrap_or_else(|| self.quality());
        let invalid = || RpcError::new(codes::INVALID_PARAMS);
        let (Some(n), Ok(app)) = (store::media_list::movie_number(movie), appid.parse::<u32>())
        else {
            return Err(invalid());
        };
        let state = self.switch.state();
        let online = self.downloads_on();
        let language = store::steam_language(lang);
        // With the network off, only what is whole in the cache plays (see `offline`); the
        // window asked for this one, so it hears why not. The same when the switch was turned
        // while the store was asked (Codex review: the state from before the ask said "on").
        let unavailable = || RpcError::new(codes::NET_UNAVAILABLE);
        let source = match self.store.movie_url(appid, lang, n, online, cancelled) {
            Ok(source) => source.ok_or_else(invalid)?,
            Err(e) if self.switch.moved_since(state) => {
                let Some(media) = self.media.as_ref() else {
                    return Err(e);
                };
                return self
                    .offline(media, app, Some(n), language, quality, None)
                    .ok_or_else(unavailable);
            }
            Err(e) => return Err(e),
        };
        let Some(media) = self.media.as_ref() else {
            return Ok(TrailerAnswer::None);
        };
        if release {
            // The window follows this download no more: nothing is looked up or started.
            media.release(&source, quality);
            return Ok(TrailerAnswer::None);
        }
        let from = from_ms.map(|ms| f64::from(ms) / 1000.0);
        self.serve(
            app,
            Some(n),
            language,
            &source,
            quality,
            playing,
            from,
            media,
        )
    }

    /// The trailer of a Steam app; see the module docs. `playing`: the window
    /// already plays a file of it and only asks how the download stands
    /// (`game.trailer`'s `playing`). `cancelled` stops a wait for another
    /// lookup of the same app.
    pub fn of_steam_app(
        &self,
        appid: &str,
        quality: Option<Quality>,
        playing: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<TrailerAnswer, RpcError> {
        let quality = quality.unwrap_or_else(|| self.quality());
        let state = self.switch.state();
        if !self.downloads_on() {
            // No network: a trailer already in the cache still plays.
            return Ok(self.cached_trailer(appid, quality));
        }
        let source = match self.store.lookup(appid, cancelled) {
            Ok(Some(source)) => source,
            Ok(None) => return Ok(TrailerAnswer::None),
            // Turned while the store was asked: what the cache has, as when it was off.
            Err(_) if self.switch.moved_since(state) => {
                return Ok(self.cached_trailer(appid, quality));
            }
            Err(e) => return Err(e),
        };
        let (Some(media), Ok(appid)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return Ok(TrailerAnswer::None);
        };
        self.serve(appid, None, "", &source, quality, playing, None, media)
    }

    /// The answer for the trailer at `source` (the game's own, or its store
    /// movie `movie`) in `quality`: what the cache has, else a download started (at most
    /// [`MAX_DOWNLOADS`] at once), or a failure remembered. `from` (seconds): the window wants
    /// to play from there (1.12, see `MediaCache::answer_from`).
    #[expect(clippy::too_many_arguments, reason = "one request, as it came")]
    fn serve(
        &self,
        appid: u32,
        movie: Option<u32>,
        lang: &str,
        source: &str,
        quality: Quality,
        playing: bool,
        from: Option<f64>,
        media: &Arc<MediaCache>,
    ) -> Result<TrailerAnswer, RpcError> {
        media.bind(appid, movie, lang, quality, source);
        let answer = media.answer_from(appid, source, quality, playing, from);
        // The switch is looked at when the answer is chosen, not only when the request came: a
        // wait for the store may have been long, and with downloads off nothing that is still
        // coming is handed out (no partial file, no `pending`).
        if !self.downloads_on() {
            return self.offline_result(media, appid, movie, lang, quality, Some(source));
        }
        if let Some(answer) = self.shown(answer) {
            return Ok(answer);
        }
        let Some(url) = HttpsUrl::new(source, VIDEO_HOSTS) else {
            return Ok(TrailerAnswer::None);
        };
        let pending = TrailerAnswer::Pending { progress: None };
        let key = job_key(source, quality);
        let mut jobs = self.jobs.lock().unwrap_or_else(|p| p.into_inner());
        // Failures whose wait is over are no use any more (Codex review: they piled up).
        jobs.retain(|_, (_, job)| !matches!(job, Job::Failed(at, wait) if at.elapsed() >= *wait));
        match jobs.get(&key) {
            Some((_, Job::Running)) => return Ok(pending),
            Some((_, Job::Failed(at, wait))) if at.elapsed() < *wait => {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            _ => {}
        }
        let running = jobs
            .values()
            .filter(|(_, j)| matches!(j, Job::Running))
            .count();
        if running >= MAX_DOWNLOADS {
            return Ok(pending);
        }
        // And again where the download is registered, under the lock `set_downloads` clears.
        if !self.downloads_on() {
            drop(jobs);
            return self.offline_result(media, appid, movie, lang, quality, Some(source));
        }
        jobs.insert(key.clone(), (appid, Job::Running));
        drop(jobs);
        self.start(appid, movie, quality, key, url, Arc::clone(media));
        Ok(pending)
    }

    /// What the cache's answer tells the window; `None` when there is
    /// nothing yet and a download may start.
    fn shown(&self, answer: Answer) -> Option<TrailerAnswer> {
        // A data folder whose path is not text: no trailer.
        let ready = |path: &Path,
                     complete: bool,
                     progress: Option<u8>,
                     length_ms: Option<u32>,
                     height: Option<u32>,
                     start_ms: Option<u32>| {
            path.to_str()
                .map_or(TrailerAnswer::None, |path| TrailerAnswer::Ready {
                    path: path.to_owned(),
                    complete,
                    progress,
                    length_ms,
                    quality: height.map(|h| h.to_string()),
                    start_ms,
                })
        };
        match answer {
            Answer::Complete { path, height } => Some(ready(&path, true, None, None, height, None)),
            Answer::Partial {
                path,
                progress,
                length,
                height,
                start,
            } => Some(ready(
                &path,
                false,
                Some(percent(progress)),
                length.map(millis),
                height,
                Some(millis(start)).filter(|&ms| ms > 0),
            )),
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

    /// What plays with the network off: a complete entry of the file the request is for,
    /// found by its URL when a fresh store answer names it (`known`), else by the file the
    /// request (game, movie, language, quality) was last bound to, which is what still
    /// works once the answer has expired, in the language it was asked in and whichever game
    /// downloaded the file. Never a download under way (no partial file, no `pending`).
    fn offline(
        &self,
        media: &Arc<MediaCache>,
        appid: u32,
        movie: Option<u32>,
        lang: &str,
        quality: Quality,
        known: Option<&str>,
    ) -> Option<TrailerAnswer> {
        let source = match known {
            Some(source) => source.to_owned(),
            None => media.bound_source(appid, movie, lang, quality)?,
        };
        let (path, height) = media.complete_by_source(&source, quality)?;
        self.shown(Answer::Complete { path, height })
    }

    /// [`Trailers::offline`] as the answer of a request: nothing for the game's own trailer,
    /// `net.unavailable` for a movie the window asked for by id.
    fn offline_result(
        &self,
        media: &Arc<MediaCache>,
        appid: u32,
        movie: Option<u32>,
        lang: &str,
        quality: Quality,
        known: Option<&str>,
    ) -> Result<TrailerAnswer, RpcError> {
        match self.offline(media, appid, movie, lang, quality, known) {
            Some(answer) => Ok(answer),
            None if movie.is_some() => Err(RpcError::new(codes::NET_UNAVAILABLE)),
            None => Ok(TrailerAnswer::None),
        }
    }

    /// The trailer of `appid` from the cache only (the network switch is off); nothing goes
    /// out, nothing starts.
    fn cached_trailer(&self, appid: &str, quality: Quality) -> TrailerAnswer {
        let known = self.store.cached_only(appid).flatten();
        let (Some(media), Ok(app)) = (self.media.as_ref(), appid.parse::<u32>()) else {
            return TrailerAnswer::None;
        };
        self.offline(media, app, None, "", quality, known.as_deref())
            .unwrap_or(TrailerAnswer::None)
    }

    fn start(
        &self,
        appid: u32,
        movie: Option<u32>,
        quality: Quality,
        key: String,
        url: HttpsUrl,
        media: Arc<MediaCache>,
    ) {
        // Bound to the download's own token there (the media cache has the switch).
        let fetch = Arc::clone(&self.network);
        let jobs = Arc::clone(&self.jobs);
        let log = Arc::clone(&self.log);
        let done = Arc::clone(&self.jobs);
        let failed_key = key.clone();
        let spawned = std::thread::Builder::new()
            .name("trailer download".into())
            .spawn(move || {
                let started = Instant::now();
                let result =
                    media.download_movie(fetch.as_ref(), appid, movie, quality, &url, VIDEO_HOSTS);
                let mut jobs = jobs.lock().unwrap_or_else(|p| p.into_inner());
                match result {
                    Ok(_) => {
                        jobs.remove(&key);
                        log.line(&format!(
                            "trailer: downloaded in {} ms",
                            started.elapsed().as_millis()
                        ));
                    }
                    // The switch was turned off under it: nothing failed at the source.
                    Err(MediaError::Net(NetError::SwitchedOff)) => {
                        jobs.remove(&key);
                        log.line(
                            "trailer: download stopped: the network switch (net.switched_off)",
                        );
                    }
                    // Its page closed: nothing failed, the next opening starts afresh.
                    Err(MediaError::Abandoned) => {
                        jobs.remove(&key);
                        log.line("trailer: download stopped: nobody follows it (media.abandoned)");
                    }
                    Err(e) => {
                        let wait = if e.is_local() {
                            LOCAL_RETRY_AFTER
                        } else {
                            DOWNLOAD_RETRY_AFTER
                        };
                        remember_failure(&mut jobs, key, appid, wait);
                        log.line(&format!("trailer: download failed: {}", e.key()));
                    }
                }
            });
        if spawned.is_err() {
            let mut jobs = done.lock().unwrap_or_else(|p| p.into_inner());
            remember_failure(&mut jobs, failed_key, appid, LOCAL_RETRY_AFTER);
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
    use media::Caps;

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
        let online = Arc::new(Switch::new(true));
        let gate = Gate {
            inner: inner.clone(),
            switch: Arc::clone(&online),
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
        online.set(false);
        assert_eq!(
            gate.get_into(&url, 10, &mut Vec::new()),
            Err(NetError::SwitchedOff)
        );
        assert_eq!(inner.streamed.load(Ordering::Acquire), 1);
    }

    /// A fetch that turns the switch off and on again while its body comes: the body is cut,
    /// and the request is refused as switched off, never as a failure of the source (Codex
    /// review 2, red team L4).
    struct Flips {
        trailers: Mutex<Option<Arc<Trailers>>>,
        written: std::sync::atomic::AtomicUsize,
    }

    impl Fetch for Flips {
        // A buffered answer that came while the switch went off and on: thrown away.
        fn get(&self, _: &HttpsUrl, _: u64) -> Result<Vec<u8>, NetError> {
            if let Some(t) = self.trailers.lock().unwrap().clone() {
                t.set_downloads(false);
                t.set_downloads(true);
            }
            Ok(b"whole".to_vec())
        }

        fn get_into(
            &self,
            _: &HttpsUrl,
            _: u64,
            sink: &mut dyn std::io::Write,
        ) -> Result<u64, NetError> {
            sink.write_all(b"first").map_err(|_| NetError::Sink)?;
            self.written.fetch_add(1, Ordering::AcqRel);
            if let Some(t) = self.trailers.lock().unwrap().clone() {
                t.set_downloads(false);
                t.set_downloads(true);
            }
            sink.write_all(b"second").map_err(|_| NetError::Sink)?;
            self.written.fetch_add(1, Ordering::AcqRel);
            Ok(11)
        }
    }

    #[test]
    fn a_request_the_switch_turned_under_is_cut_and_refused_as_switched_off() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Flips {
            trailers: Mutex::new(None),
            written: std::sync::atomic::AtomicUsize::new(0),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Arc::new(Trailers::new(fake.clone(), Some(dir.path()), log));
        *fake.trailers.lock().unwrap() = Some(Arc::clone(&trailers));
        let url = HttpsUrl::new(
            "https://shared.akamai.steamstatic.com/a.jpg",
            store::media_list::PICTURE_HOSTS,
        )
        .unwrap();
        let fetch = trailers.gated_fetch();
        assert_eq!(fetch.get(&url, 100), Err(NetError::SwitchedOff));
        let mut out = Vec::new();
        assert_eq!(
            fetch.get_into(&url, 100, &mut out),
            Err(NetError::SwitchedOff)
        );
        assert_eq!(out, b"first");
        *fake.trailers.lock().unwrap() = None;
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
                .of_steam_app(appid, None, false, &|| false)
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
            trailers.of_steam_app("10", None, false, &|| false).unwrap(),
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
            trailers.of_steam_app("11", None, false, &|| false).unwrap(),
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
            trailers.of_steam_app("10", None, false, &|| false).unwrap(),
            TrailerAnswer::None
        );
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), 0);
        trailers.set_downloads(true);
        let path = wait_complete(&trailers, "10").expect("no trailer once downloads are on again");
        // Off again: the trailer in the cache still plays, nothing goes out.
        trailers.set_downloads(false);
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(
            complete_path(&trailers.of_steam_app("10", None, false, &|| false).unwrap()),
            Some(path.clone())
        );
        assert_eq!(
            trailers.of_steam_app("11", None, false, &|| false).unwrap(),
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
        let ask = || trailers.of_steam_app("10", None, false, &|| false).unwrap();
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
                length_ms,
                ..
            } = ask()
            {
                partial = Some((path, p, length_ms));
            }
            partial.is_some()
        }));
        let (path, progress, length_ms) = partial.unwrap();
        assert!(path.contains("view-") && Path::new(&path).is_absolute());
        assert!(progress > 0 && progress < 100, "{progress}");
        // The whole trailer's play time: 7 pieces of 3 s and one of 1.5 s.
        assert_eq!(length_ms, Some(22_500));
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
            err = trailers.of_steam_app("10", None, false, &|| false).err();
            err.is_some()
        }));
        assert_eq!(err.unwrap().kind, "net.unavailable");
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("trailer: download failed: hls.encrypted"),
            "{log}"
        );
    }

    /// App 20's store answer: movies as `game.about` lists them, good and hostile, and a
    /// CDN with two trailers (the second one a copy under `two/`). Every URL asked is kept.
    struct FakeMovies {
        cdn: FakeCdn,
        urls: Mutex<Vec<String>>,
    }

    impl FakeMovies {
        fn new() -> Arc<Self> {
            Self::with(FakeCdn::steam_like())
        }

        /// The same, with its pieces served only as [`FakeCdn::allow`] lets them.
        fn with(cdn: FakeCdn) -> Arc<Self> {
            let copies: Vec<(String, Vec<u8>)> = cdn
                .files
                .lock()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.replacen(BASE, &format!("{BASE}/two"), 1), v.clone()))
                .collect();
            cdn.files.lock().unwrap().extend(copies);
            // A playlist whose variant is off Steam's video hosts.
            cdn.put(
                "off/hls_264_master.m3u8?t=1",
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=1000\nhttps://evil.test/v.m3u8\n",
            );
            Arc::new(Self {
                cdn,
                urls: Mutex::new(Vec::new()),
            })
        }

        fn asked_off_steam(&self) -> Vec<String> {
            self.urls
                .lock()
                .unwrap()
                .iter()
                .filter(|u| !u.contains("steamstatic.com/") && !u.contains("steampowered.com/"))
                .cloned()
                .collect()
        }
    }

    impl Fetch for FakeMovies {
        fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
            self.urls.lock().unwrap().push(url.as_str().to_owned());
            if url.as_str().contains("appdetails?appids=20&") {
                return Ok(format!(
                    r#"{{"20":{{"success":true,"data":{{"movies":[
                        {{"id":1,"name":"One","hls_h264":"{BASE}/hls_264_master.m3u8?t=1"}},
                        {{"id":2,"name":"Two","hls_h264":"{BASE}/two/hls_264_master.m3u8?t=1"}},
                        {{"id":3,"name":"Evil","hls_h264":"https://evil.test/hls_264_master.m3u8"}},
                        {{"id":4,"name":"Off","hls_h264":"{BASE}/off/hls_264_master.m3u8?t=1"}},
                        {{"id":"../5","hls_h264":"{BASE}/hls_264_master.m3u8?t=1"}},
                        {{"id":6,"hls_h264":"http://video.akamai.steamstatic.com/x/hls_264_master.m3u8"}},
                        {{"id":7,"hls_h264":"{BASE}/x/dash_h264.mpd"}}]}}}}}}"#
                )
                .into_bytes());
            }
            self.cdn.get(url, max)
        }
    }

    fn movie(trailers: &Trailers, id: &str) -> Result<TrailerAnswer, RpcError> {
        trailers.movie_of_steam_app("20", None, id, MovieAsk::default(), &|| false)
    }

    fn movie_complete(trailers: &Trailers, id: &str) -> Option<String> {
        let mut path = None;
        until(|| {
            path = movie(trailers, id).ok().as_ref().and_then(complete_path);
            path.is_some()
        });
        path
    }

    /// The viewer's quality switched back and forth (1.12): each switch lets the last
    /// download go (`release`) and asks for the next. The downloads let go stop within the
    /// grace, their folders go, and the last one gets a place (only two run at once) and is
    /// the one entry left.
    #[test]
    fn quick_switches_between_qualities_leave_only_the_last_download() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::with(FakeCdn::gated(8));
        let log = Arc::new(Log::open(dir.path(), false));
        let caps = Caps {
            view_hold: Duration::from_millis(50),
            abandon_after: Duration::from_secs(30),
            // Hold released downloads at the CDN instead of waiting out the grace.
            release_grace: Duration::ZERO,
            ..Caps::default()
        };
        let trailers = Trailers::with_caps(fake.clone(), Some(dir.path()), log, caps);
        let ask = |quality: Quality, release: bool| {
            trailers.movie_of_steam_app(
                "20",
                None,
                "m1",
                MovieAsk {
                    quality: Some(quality),
                    release,
                    ..MovieAsk::default()
                },
                &|| false,
            )
        };
        let under_way = |quality| {
            until(|| {
                matches!(
                    ask(quality, false),
                    Ok(TrailerAnswer::Pending { progress: Some(_) })
                )
            })
        };
        // Wait until each download has asked the closed CDN gate for its first piece.
        // It has passed its check for release and cannot reach the next one yet.
        let waiting_at_gate = |count| {
            until(|| {
                fake.urls
                    .lock()
                    .unwrap()
                    .iter()
                    .filter(|url| url.contains("/chunk-"))
                    .count()
                    == count
            })
        };
        assert!(under_way(Quality::P720));
        assert!(waiting_at_gate(1));
        assert_eq!(ask(Quality::P720, true).unwrap(), TrailerAnswer::None);
        assert!(under_way(Quality::P1080));
        assert!(waiting_at_gate(2));
        assert_eq!(ask(Quality::P1080, true).unwrap(), TrailerAnswer::None);
        let last = job_key(&format!("{BASE}/hls_264_master.m3u8?t=1"), Quality::P480);
        assert_eq!(
            ask(Quality::P480, false).unwrap(),
            TrailerAnswer::Pending { progress: None }
        );
        {
            let jobs = trailers.jobs.lock().unwrap();
            assert_eq!(jobs.len(), 2);
            assert!(jobs.values().all(|(_, job)| matches!(job, Job::Running)));
            assert!(!jobs.contains_key(&last));
        }
        // Serve only the two requests already in flight, then let the released downloads
        // stop. The third gets a slot but stays at the closed gate until the assertion.
        fake.cdn.allow(2);
        assert!(until(|| trailers.jobs.lock().unwrap().is_empty()));
        assert!(under_way(Quality::P480));
        assert!(waiting_at_gate(3));
        {
            let jobs = trailers.jobs.lock().unwrap();
            assert_eq!(jobs.len(), 1);
            assert!(matches!(jobs.get(&last), Some((20, Job::Running))));
        }
        fake.cdn.allow(usize::MAX);
        assert!(movie_complete_in(&trailers, Quality::P480).is_some());
        // The finished file shows up a moment before the download thread logs "downloaded",
        // and only that next line makes the log write the folded "came 1 more times" note
        // for the two stops. Reading the log earlier is a race (it failed under load), so
        // wait for the line that closes the fold.
        assert!(until(|| {
            std::fs::read_to_string(dir.path().join("logs/daemon.log"))
                .is_ok_and(|log| log.contains("trailer: downloaded in"))
        }));
        let left: Vec<String> = media::tests::names(&media::tests::root(dir.path()))
            .into_iter()
            .filter(|n| n.starts_with("20-"))
            .collect();
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert_eq!(
            left.len(),
            1,
            "only the last quality is kept: {left:?} {log}"
        );
        // Both stopped (the log folds a repeated line).
        assert!(
            log.contains(
                "media.abandoned)
"
            ) && log.contains("(the line before came 1 more times)"),
            "{log}"
        );
    }

    fn movie_complete_in(trailers: &Trailers, quality: Quality) -> Option<String> {
        let mut path = None;
        until(|| {
            path = trailers
                .movie_of_steam_app(
                    "20",
                    None,
                    "m1",
                    MovieAsk {
                        quality: Some(quality),
                        ..MovieAsk::default()
                    },
                    &|| false,
                )
                .ok()
                .as_ref()
                .and_then(complete_path);
            path.is_some()
        });
        path
    }

    #[test]
    fn a_movie_by_id_downloads_beside_another_of_the_same_game() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        // Both start at once: two downloads of one game.
        assert_eq!(
            movie(&trailers, "m1").unwrap(),
            TrailerAnswer::Pending { progress: None }
        );
        assert_eq!(
            movie(&trailers, "m2").unwrap(),
            TrailerAnswer::Pending { progress: None }
        );
        let one = movie_complete(&trailers, "m1").expect("movie 1");
        let two = movie_complete(&trailers, "m2").expect("movie 2");
        assert_ne!(one, two);
        for path in [&one, &two] {
            assert!(Path::new(path).is_absolute() && Path::new(path).starts_with(dir.path()));
            assert!(path.ends_with("master.m3u8"));
        }
        // Neither replaced the other: both stay after the trims of both downloads.
        assert!(Path::new(&one).is_file() && Path::new(&two).is_file());
        assert_eq!(trailers.cache_usage().trailers, 2);
        // The game's own trailer is movie 1's: the same entry, nothing downloaded again.
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(wait_complete(&trailers, "20"), Some(one));
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), asked);
        assert!(
            fake.asked_off_steam().is_empty(),
            "{:?}",
            fake.asked_off_steam()
        );
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        for secret in ["steamstatic", "m3u8", "appids", "evil"] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn hostile_movies_and_unknown_ids_are_invalid_and_never_fetched() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        // Listed with a URL off Steam's video hosts, not https, not HLS, or no plain id:
        // the daemon dropped them, so they are no movie of the game.
        for id in [
            "m3",
            "m5",
            "m6",
            "m7",
            "m99",
            "m01",
            "m",
            "m-1",
            "m1/..",
            "s1",
            "t1",
            "1",
            "https://evil.test/hls_264_master.m3u8",
            "",
        ] {
            assert_eq!(
                movie(&trailers, id).unwrap_err().kind,
                "rpc.invalid_params",
                "{id:?}"
            );
        }
        // An app id that is not a number is no app.
        assert_eq!(
            trailers
                .movie_of_steam_app("x", None, "m1", MovieAsk::default(), &|| false)
                .unwrap_err()
                .kind,
            "rpc.invalid_params"
        );
        // A playlist that leads off Steam's video hosts: refused before anything is fetched
        // there, and the movie is unavailable for a while.
        let mut err = None;
        assert!(until(|| {
            err = movie(&trailers, "m4").err();
            err.is_some()
        }));
        assert_eq!(err.unwrap().kind, "net.unavailable");
        assert!(
            fake.asked_off_steam().is_empty(),
            "{:?}",
            fake.asked_off_steam()
        );
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("trailer: download failed: media.refused_url"),
            "{log}"
        );
        // The other movies of the game are not held up by it.
        assert!(movie_complete(&trailers, "m1").is_some());
    }

    #[test]
    fn a_movie_over_the_cap_is_not_kept() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let caps = Caps {
            trailer_bytes: 64,
            ..Caps::default()
        };
        let trailers = Trailers::with_caps(fake, Some(dir.path()), log, caps);
        let mut err = None;
        assert!(until(|| {
            err = movie(&trailers, "m1").err();
            err.is_some()
        }));
        assert_eq!(err.unwrap().kind, "net.unavailable");
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(
            log.contains("trailer: download failed: media.too_large"),
            "{log}"
        );
        assert_eq!(trailers.cache_usage().trailers, 0);
    }

    #[test]
    fn with_the_network_off_a_movie_comes_only_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        trailers.set_downloads(false);
        // Nothing stored yet: unavailable, and nothing went out.
        assert_eq!(movie(&trailers, "m1").unwrap_err().kind, "net.unavailable");
        assert!(fake.urls.lock().unwrap().is_empty());
        trailers.set_downloads(true);
        let one = movie_complete(&trailers, "m1").unwrap();
        trailers.set_downloads(false);
        let asked = fake.urls.lock().unwrap().len();
        // In the cache: it plays. Not in it: said so, nothing asked.
        assert_eq!(complete_path(&movie(&trailers, "m1").unwrap()), Some(one));
        assert_eq!(movie(&trailers, "m2").unwrap_err().kind, "net.unavailable");
        // An id the stored answer does not list is still no movie.
        assert_eq!(
            movie(&trailers, "m3").unwrap_err().kind,
            "rpc.invalid_params"
        );
        assert_eq!(fake.urls.lock().unwrap().len(), asked);
    }

    /// A trailer that is whole on disk plays with the network off, also when the store's
    /// answer it came from has expired and gone (item 8 of the review): it is found by its game
    /// and quality alone, and so is a movie by id.
    #[test]
    fn a_whole_trailer_plays_offline_after_the_stores_answer_is_gone() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let one = {
            let trailers = Trailers::new(fake.clone(), Some(dir.path()), Arc::clone(&log));
            movie_complete(&trailers, "m1").unwrap()
        };
        // The saved answers expired and were cleaned away; nothing is remembered.
        std::fs::remove_dir_all(dir.path().join("cache")).unwrap();
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        trailers.set_downloads(false);
        let asked = fake.urls.lock().unwrap().len();
        assert_eq!(complete_path(&movie(&trailers, "m1").unwrap()), Some(one));
        // What was never downloaded is still said to be unavailable.
        assert_eq!(movie(&trailers, "m2").unwrap_err().kind, "net.unavailable");
        assert_eq!(fake.urls.lock().unwrap().len(), asked);

        // The game's own trailer too.
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::steam_like(),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let whole = {
            let trailers = Trailers::new(fake.clone(), Some(dir.path()), Arc::clone(&log));
            wait_complete(&trailers, "10").unwrap()
        };
        std::fs::remove_dir_all(dir.path().join("cache")).unwrap();
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        trailers.set_downloads(false);
        let asked = fake.cdn.asked.load(Ordering::Acquire);
        assert_eq!(
            complete_path(&trailers.of_steam_app("10", None, false, &|| false).unwrap()),
            Some(whole)
        );
        assert_eq!(fake.cdn.asked.load(Ordering::Acquire), asked);
    }

    /// The game's own trailer and its movie are one file, and a demo uses it too: with the
    /// store's answers gone and the daemon restarted, every one of them still finds it, offline,
    /// by what it was bound to (item 1 of the second review).
    #[test]
    fn requests_that_share_a_file_all_find_it_offline_by_their_bindings() {
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let one = {
            let trailers = Trailers::new(fake.clone(), Some(dir.path()), Arc::clone(&log));
            let one = movie_complete(&trailers, "m1").unwrap();
            // The game's own trailer is movie 1's file: found, not downloaded again.
            assert_eq!(wait_complete(&trailers, "20"), Some(one.clone()));
            one
        };
        std::fs::remove_dir_all(dir.path().join("cache")).unwrap();
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        trailers.set_downloads(false);
        let asked = fake.urls.lock().unwrap().len();
        assert_eq!(
            complete_path(&movie(&trailers, "m1").unwrap()),
            Some(one.clone())
        );
        assert_eq!(
            complete_path(&trailers.of_steam_app("20", None, false, &|| false).unwrap()),
            Some(one)
        );
        // Another language of the same movie was never asked: not this file by luck.
        assert_eq!(
            trailers
                .movie_of_steam_app("20", Some("ru"), "m1", MovieAsk::default(), &|| false)
                .unwrap_err()
                .kind,
            "net.unavailable"
        );
        assert_eq!(fake.urls.lock().unwrap().len(), asked);
    }

    /// The store's answer fetched fresh while the switch is turned off, before the answer is
    /// chosen: no `pending`, no download, nothing asked of the CDN.
    #[test]
    fn turning_downloads_off_while_the_store_answers_hands_out_nothing() {
        struct Flipping {
            inner: FakeSteam,
            trailers: Mutex<Option<Arc<Trailers>>>,
        }
        impl Fetch for Flipping {
            fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
                let body = self.inner.get(url, max);
                if url.as_str().contains("appdetails")
                    && let Some(t) = self.trailers.lock().unwrap().clone()
                {
                    t.set_downloads(false);
                }
                body
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(Flipping {
            inner: FakeSteam {
                cdn: FakeCdn::steam_like(),
            },
            trailers: Mutex::new(None),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Arc::new(Trailers::new(fake.clone(), Some(dir.path()), log));
        *fake.trailers.lock().unwrap() = Some(Arc::clone(&trailers));
        assert_eq!(
            trailers.of_steam_app("10", None, false, &|| false).unwrap(),
            TrailerAnswer::None
        );
        assert_eq!(fake.inner.cdn.asked.load(Ordering::Acquire), 0);
        assert!(trailers.jobs.lock().unwrap().is_empty());
        *fake.trailers.lock().unwrap() = None;
    }

    /// With downloads off a download under way is not handed out: no partial file, no
    /// `pending`; the window gets nothing for the game's trailer, and `net.unavailable`
    /// for a movie it asked for.
    #[test]
    fn with_downloads_off_a_download_under_way_is_not_handed_out() {
        let dir = tempfile::tempdir().unwrap();
        let fake = Arc::new(FakeSteam {
            cdn: FakeCdn::gated(8),
        });
        let log = Arc::new(Log::open(dir.path(), false));
        let trailers = Trailers::new(fake.clone(), Some(dir.path()), log);
        let ask = || trailers.of_steam_app("10", None, false, &|| false).unwrap();
        assert_eq!(ask(), TrailerAnswer::Pending { progress: None });
        fake.cdn.allow(6);
        assert!(until(|| matches!(
            ask(),
            TrailerAnswer::Ready {
                complete: false,
                ..
            }
        )));
        trailers.set_downloads(false);
        assert_eq!(ask(), TrailerAnswer::None);
        fake.cdn.allow(usize::MAX);
    }

    #[test]
    fn remembered_failures_are_capped() {
        let mut jobs = Jobs::new();
        jobs.insert("running".into(), (1, Job::Running));
        for n in 0..MAX_FAILED_JOBS + 40 {
            remember_failure(&mut jobs, format!("k{n}"), 1, DOWNLOAD_RETRY_AFTER);
        }
        // One that replaces a running download is a new failure too (Codex review).
        jobs.insert("was-running".into(), (1, Job::Running));
        remember_failure(&mut jobs, "was-running".into(), 1, DOWNLOAD_RETRY_AFTER);
        let failed = jobs
            .values()
            .filter(|(_, j)| matches!(j, Job::Failed(..)))
            .count();
        assert_eq!(failed, MAX_FAILED_JOBS);
        assert!(jobs.contains_key("running"));
        assert!(jobs.contains_key(&format!("k{}", MAX_FAILED_JOBS + 39)));
    }

    /// Codex review (fixes, 4): the store's answer gone, a whole movie in the cache, and the
    /// switch turned off and on while the store is asked again: the movie plays from the cache.
    #[test]
    fn a_movie_lookup_the_switch_was_turned_under_plays_from_the_cache() {
        struct FlipOnStore {
            inner: Arc<FakeMovies>,
            trailers: Mutex<Option<Arc<Trailers>>>,
        }
        impl Fetch for FlipOnStore {
            fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
                if url.as_str().contains("appdetails")
                    && let Some(t) = self.trailers.lock().unwrap().clone()
                {
                    t.set_downloads(false);
                    t.set_downloads(true);
                }
                self.inner.get(url, max)
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let fake = FakeMovies::new();
        let log = Arc::new(Log::open(dir.path(), false));
        let one = {
            let trailers = Trailers::new(fake.clone(), Some(dir.path()), Arc::clone(&log));
            movie_complete(&trailers, "m1").unwrap()
        };
        std::fs::remove_dir_all(dir.path().join("cache")).unwrap();
        let flip = Arc::new(FlipOnStore {
            inner: fake,
            trailers: Mutex::new(None),
        });
        let trailers = Arc::new(Trailers::new(flip.clone(), Some(dir.path()), log));
        *flip.trailers.lock().unwrap() = Some(Arc::clone(&trailers));
        assert_eq!(complete_path(&movie(&trailers, "m1").unwrap()), Some(one));
        *flip.trailers.lock().unwrap() = None;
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
            .of_steam_app("10", None, false, &|| false)
            .is_err()));
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("trailer: download failed: media.io"), "{log}");
        let jobs = trailers.jobs.lock().unwrap();
        assert!(jobs.values().any(|(app, job)| *app == 10
            && matches!(job, Job::Failed(_, wait) if *wait == LOCAL_RETRY_AFTER)));
    }
}
