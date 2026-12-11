//! The movies of a Steam app, from the Steam store's public data:
//!
//! ```text
//! cache/steam-store/<appid>.json, while fresh
//!   -> otherwise, one request per app at a time, under the rate limit:
//!      GET https://store.steampowered.com/api/appdetails?appids=<id>&filters=movies
//!      (asobia-net: https only, pinned host, 5 s connect, 10 s in all, 1 MiB)
//!      (`success: false`, the store's "I do not know it" for an app it hides
//!      in the region it reads from the address: asked once more with &cc=us,
//!      the same cache file either way, and while the daemon runs that app is
//!      asked with &cc=us straight away; see `get_appdetails`)
//!   -> the movies, each URL checked (https, Steam's own video hosts, .m3u8)
//!   -> cached: movies 7 days, none 1 day, a failure 10 minutes
//!   -> the first highlighted HLS playlist (else any)
//! ```
//!
//! Steam's old `mp4` field (gone since 2025) is not read: one large file
//! would neither play while it downloads nor stay out of memory.
//!
//! The cache files hold app ids and URLs: they are local data, like the
//! database, and every URL in them is checked again when read.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use asobia_net::{Fetch, HttpsUrl, NetError, RateLimit};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::switch::{Bound, Switch, Token};
use crate::log::Log;

mod about;
pub mod media_list;

pub use about::{AboutAnswer, steam_language};

/// The store's API host.
pub const STORE_HOST: &str = "store.steampowered.com";

/// Steam's own video hosts: a trailer URL on any other host is dropped.
pub const VIDEO_HOSTS: &[&str] = &[
    "video.akamai.steamstatic.com",
    "video.fastly.steamstatic.com",
    "video.cloudflare.steamstatic.com",
];

/// The largest `appdetails` answer read (a few kilobytes is usual).
pub const MAX_ANSWER_BYTES: u64 = 1024 * 1024;

/// The most movies kept per game.
pub const MAX_MOVIES: usize = 16;

/// How long a cached answer is used.
pub const FRESH_MOVIES: Duration = Duration::from_secs(7 * 24 * 3600);
pub const FRESH_NONE: Duration = Duration::from_secs(24 * 3600);
pub const FRESH_FAILED: Duration = Duration::from_secs(10 * 60);

/// Requests to the store: a burst of 4, then one every 1.5 s (about 200
/// in 5 minutes, the store's known limit, would take 5 minutes of opening
/// a new game page every 1.5 s).
pub const RATE_BURST: u32 = 4;
pub const RATE_EVERY: Duration = Duration::from_millis(1500);

/// The folder of the cache, under the data folder.
pub const CACHE_FOLDER: [&str; 2] = ["cache", "steam-store"];

/// The store region of the second ask, when the first said `success: false`
/// (`get_appdetails`). An app the store hides in the region it reads from the address
/// answers `success: false` there and in full with `cc=us`, text still in the language
/// asked.
pub const RETRY_REGION: &str = "us";

/// What one `appdetails` ask brought (`get_appdetails`).
pub(super) enum Asked {
    /// The answer's bytes (the second ask's, when there was one).
    Body(Vec<u8>),
    /// No answer: the machine word of the failure, for the log.
    Failed(&'static str),
    /// The network switch refused it or was turned under it: nothing to remember.
    SwitchedOff,
    /// The second ask did not fit the rate limit: nothing to remember either, but the app is
    /// known to be hidden here, so the next lookup asks only as region us.
    RateLimited,
    /// The caller gave up after the first answer: the second ask is not made.
    Cancelled,
}

/// The most apps remembered as hidden in this region while the daemon runs (a library's
/// worth; past it, an app is asked here first, as before).
const MAX_HIDDEN: usize = 4096;

/// The largest cache file read back.
const MAX_CACHE_BYTES: u64 = 64 * 1024;

/// The version of the cache files; another one is ignored.
const CACHE_VERSION: u32 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Outcome {
    Movies,
    /// The store has no movie of this app, or does not know it.
    None,
    /// The request failed; asked again after [`FRESH_FAILED`].
    Failed,
}

/// One movie, as kept: only URLs that passed [`video_url`].
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
struct Movie {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hls: Option<String>,
    #[serde(default)]
    highlight: bool,
}

/// One cache file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    v: u32,
    /// Unix seconds.
    fetched_at: u64,
    outcome: Outcome,
    #[serde(default)]
    movies: Vec<Movie>,
}

impl Entry {
    fn fresh(&self, now: u64) -> bool {
        let keep = match self.outcome {
            Outcome::Movies => FRESH_MOVIES,
            Outcome::None => FRESH_NONE,
            Outcome::Failed => FRESH_FAILED,
        };
        // A time from the future (a clock set back) is not trusted.
        self.v == CACHE_VERSION
            && self.fetched_at <= now.saturating_add(60)
            && now.saturating_sub(self.fetched_at) < keep.as_secs()
    }
}

/// What is being asked: an app and a kind (`""` for its movies, a Steam
/// language for its text).
type AskKey = (u32, &'static str);

/// The store's movie data, for one daemon run.
pub struct StoreData {
    fetch: Arc<dyn Fetch>,
    limit: RateLimit,
    /// `None`: no data folder to cache in (answers are not kept).
    dir: Option<PathBuf>,
    /// One lock per app being asked: two lookups of one game make one
    /// request, and a slow answer for one game holds up no other.
    asking: Mutex<HashMap<AskKey, Arc<Mutex<()>>>>,
    /// The texts of `game.about` asked while the daemon runs, beside their
    /// files: a cache that cannot be written still asks the store at most
    /// once per freshness span (`about.rs`).
    about_memo: Mutex<HashMap<(u32, &'static str), about::Entry>>,
    /// Apps the store answered `success: false` for in the region it reads from the address,
    /// while the daemon runs: their next ask (the movies or a text) goes as region us at once,
    /// one request, so a first answer is never asked for twice (`get_appdetails`).
    hidden_here: Mutex<HashSet<u32>>,
    /// The network switch (`trailers.download`), when there is one: a
    /// request it refused is no failure of the store's to remember.
    switch: Option<Arc<Switch>>,
    log: Arc<Log>,
}

impl StoreData {
    pub fn new(fetch: Arc<dyn Fetch>, data_dir: Option<&Path>, log: Arc<Log>) -> Self {
        Self {
            fetch,
            limit: RateLimit::new(RATE_BURST, RATE_EVERY),
            dir: data_dir.map(|d| d.join(CACHE_FOLDER[0]).join(CACHE_FOLDER[1])),
            asking: Mutex::new(HashMap::new()),
            about_memo: Mutex::new(HashMap::new()),
            hidden_here: Mutex::new(HashSet::new()),
            switch: None,
            log,
        }
    }

    /// A rate limit of `burst`, then one place every `every` (tests: a long `every` makes the
    /// limit independent of how fast the machine runs).
    #[cfg(test)]
    pub(crate) fn with_rate_limit(mut self, burst: u32, every: Duration) -> Self {
        self.limit = RateLimit::new(burst, every);
        self
    }

    /// The network switch `fetch` is behind. A failure while it is off was
    /// the switch refusing (turned off between the caller's look at it and
    /// the request), not the store: it is not remembered, so turning the
    /// network on again asks at once instead of after 10 minutes.
    pub fn with_switch(mut self, switch: Arc<Switch>) -> Self {
        self.switch = Some(switch);
        self
    }

    /// The switch's token for an ask starting now: `Some(None)` while it is off (nothing the
    /// ask brings is kept), `None` without a switch (everything is).
    pub(super) fn token(&self) -> Option<Option<Token>> {
        self.switch.as_ref().map(|s| s.token())
    }

    /// Keeps what an ask that started with `token` brought: only when the switch stayed on
    /// and untouched meanwhile, under the switch's lock (a turn waits for it; one that came
    /// first refuses it). A failure seen while the switch was off is the switch's, not the
    /// store's, and is not remembered either.
    /// False when the switch refused it (the caller answers as the switch being off: from the
    /// cache, Codex review: a fresh URL it gave anyway could replace a trailer's binding).
    pub(super) fn publish(&self, token: Option<Option<Token>>, keep: impl FnOnce()) -> bool {
        match (&self.switch, token) {
            (Some(switch), Some(Some(token))) => switch.publish(token, keep).is_some(),
            (None, _) => {
                keep();
                true
            }
            _ => false,
        }
    }

    /// Keeps a cache file and what goes with it in memory (`remember`): the draft is written
    /// first, then only the rename and `remember` run under the switch's lock, and a draft
    /// that did not land is taken away after it (a turn never waits for the disk's writing
    /// nor a deletion: Codex review 3). False when the switch refused it.
    pub(super) fn keep_file(
        &self,
        token: Option<Option<Token>>,
        dir: &Path,
        name: &str,
        bytes: Option<&[u8]>,
        remember: impl FnOnce(),
    ) -> bool {
        let staged = bytes.and_then(|bytes| match stage_whole(dir, name, bytes) {
            Ok(draft) => Some(draft),
            Err(_) => {
                self.log.line("store data: the cache could not be written");
                None
            }
        });
        let mut placed = None;
        let published = self.publish(token, || {
            remember();
            if let Some(draft) = &staged {
                placed = Some(std::fs::rename(draft, dir.join(name)).is_ok());
            }
        });
        if let Some(draft) = &staged
            && placed != Some(true)
        {
            if placed == Some(false) {
                self.log.line("store data: the cache could not be written");
            }
            let _ = std::fs::remove_file(draft);
        }
        published
    }

    /// [`StoreData::lookup`] that is never cancelled (tests).
    pub fn of_steam_app(&self, appid: &str) -> Result<Option<String>, RpcError> {
        self.lookup(appid, &|| false)
    }

    /// The trailer URL of a Steam app, `None` for none (or an id that is
    /// not a strict Steam app id). `net.unavailable` when the store could
    /// not be asked now or a moment ago, `net.rate_limited` when asking
    /// would go over the limit, `rpc.cancelled` when `cancelled` says so
    /// while it waits for another lookup of the same app.
    pub fn lookup(
        &self,
        appid: &str,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, RpcError> {
        let Some(appid) = strict_appid(appid) else {
            return Ok(None);
        };
        if let Some(entry) = self.cached(appid, unix_now()) {
            return answer(&entry);
        }
        self.exclusive((appid, ""), cancelled, || {
            // Another lookup of this app may have asked meanwhile.
            if let Some(entry) = self.cached(appid, unix_now()) {
                return answer(&entry);
            }
            if !self.limit.try_take() {
                self.log.line("store data: held back by the rate limit");
                return Err(RpcError::new(codes::NET_RATE_LIMITED));
            }
            let token = self.token();
            // Refused by the switch, before or after the answer came, a second ask held back
            // or given up: no answer of the store's, nothing remembered.
            let entry = self.ask_store(appid, token, cancelled)?;
            if !self.keep(token, appid, &entry) {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            answer(&entry)
        })
    }

    /// Runs `run` while no other call holds `key` (an app and what is asked
    /// of it: movies or one language's text), so two lookups of one thing
    /// make one request and a slow answer holds up nothing else.
    /// `rpc.cancelled` when `cancelled` says so while it waits.
    fn exclusive<T>(
        &self,
        key: AskKey,
        cancelled: &dyn Fn() -> bool,
        run: impl FnOnce() -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let lock = {
            let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
            Arc::clone(asking.entry(key).or_default())
        };
        let result = Self::hold(&lock, cancelled).and_then(|_this_one| run());
        // The last one out takes the lock away (the map stays small): its own hold goes first,
        // so the map's is the only one left when nobody else asks (Codex review: two that
        // ended together each saw the other's and left it).
        drop(lock);
        let mut asking = self.asking.lock().unwrap_or_else(|p| p.into_inner());
        if asking.get(&key).is_some_and(|l| Arc::strong_count(l) == 1) {
            asking.remove(&key);
        }
        result
    }

    pub(super) fn hold<'a>(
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
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
        }
    }

    /// The answer of the cache alone, `None` when it has none that is
    /// fresh (nothing is asked over the network): `Some(None)` for a game
    /// without a trailer or a failure remembered, `Some(Some(url))` for one.
    pub fn cached_only(&self, appid: &str) -> Option<Option<String>> {
        let appid = strict_appid(appid)?;
        let entry = self.cached(appid, unix_now())?;
        Some(answer(&entry).ok().flatten())
    }

    /// The store's answer as an entry, asked under `token` (`get_appdetails`).
    /// `net.unavailable` when the network switch refused the request or was turned under it
    /// (`net.switched_off`), `net.rate_limited` when the second ask did not fit the limit,
    /// `rpc.cancelled` when `cancelled` said so before it: none is an answer to remember.
    fn ask_store(
        &self,
        appid: u32,
        token: Option<Option<Token>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Entry, RpcError> {
        let raw = format!("https://{STORE_HOST}/api/appdetails?appids={appid}&filters=movies");
        let failed = |log: &Log, key: &str| {
            log.line(&format!("store data: request failed: {key}"));
            Entry {
                v: CACHE_VERSION,
                fetched_at: unix_now(),
                outcome: Outcome::Failed,
                movies: Vec::new(),
            }
        };
        let body = match self.get_appdetails(&raw, appid, MAX_ANSWER_BYTES, token, cancelled) {
            Asked::Body(body) => body,
            Asked::Failed(key) => return Ok(failed(&self.log, key)),
            Asked::SwitchedOff => return Err(RpcError::new(codes::NET_UNAVAILABLE)),
            Asked::RateLimited => return Err(RpcError::new(codes::NET_RATE_LIMITED)),
            Asked::Cancelled => return Err(RpcError::cancelled()),
        };
        Ok(match movies_of(&body, appid) {
            Some(movies) => {
                let outcome = if movies.is_empty() {
                    Outcome::None
                } else {
                    Outcome::Movies
                };
                self.log.line(&format!(
                    "store data: fetched, {} usable movies",
                    movies.len()
                ));
                Entry {
                    v: CACHE_VERSION,
                    fetched_at: unix_now(),
                    outcome,
                    movies,
                }
            }
            None => failed(&self.log, "store.unreadable_answer"),
        })
    }

    /// GETs the `appdetails` URL `raw` (for `appid`, at most `max` bytes), every request
    /// under the operation's `token` (`switch::Bound`: a turn of the switch since, off and on
    /// again too, lets none out). When the store answers `success: false` (it does not know
    /// the app, or hides it in the region it reads from the address), it is asked **once**
    /// more with `&cc=`[`RETRY_REGION`], and that answer is the one: whatever it says, there
    /// is no third ask. The second ask takes its own place in the rate limit (without one:
    /// [`Asked::RateLimited`]) and is not made once `cancelled` says so
    /// ([`Asked::Cancelled`]). Either way the first answer is not lost: the app is remembered
    /// as hidden here for the daemon's run, and its next ask goes as region us straight away,
    /// one request. The caller keeps the answer under the same name as before (the region is
    /// not in the cache's key: one app and language is one file).
    pub(super) fn get_appdetails(
        &self,
        raw: &str,
        appid: u32,
        max: u64,
        token: Option<Option<Token>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Asked {
        let in_us = format!("{raw}&cc={RETRY_REGION}");
        if self.known_hidden(appid) {
            self.log.line(&format!(
                "store data: hidden here before, asked as region {RETRY_REGION}"
            ));
            return self.get_once(&in_us, max, token);
        }
        let first = self.get_once(raw, max, token);
        let Asked::Body(body) = &first else {
            return first;
        };
        if !store_does_not_know(body, appid) {
            return first;
        }
        // Under the switch's lock, like everything an ask keeps: refused after a turn, and then
        // no second request goes out either (Codex review: a turn off and on again between
        // the asks let the second out under the new state, only for its answer to be refused).
        if !self.publish(token, || self.remember_hidden(appid)) {
            return Asked::SwitchedOff;
        }
        if cancelled() {
            return Asked::Cancelled;
        }
        if !self.limit.try_take() {
            self.log
                .line("store data: unknown here, the second ask held back by the rate limit");
            return Asked::RateLimited;
        }
        self.log.line(&format!(
            "store data: unknown here, asked again as region {RETRY_REGION}"
        ));
        self.get_once(&in_us, max, token)
    }

    fn known_hidden(&self, appid: u32) -> bool {
        self.hidden_here
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(&appid)
    }

    fn remember_hidden(&self, appid: u32) {
        let mut hidden = self.hidden_here.lock().unwrap_or_else(|p| p.into_inner());
        if hidden.len() < MAX_HIDDEN {
            hidden.insert(appid);
        }
    }

    /// One GET under `token`: `Some(Some(_))` binds it to the switch's state the operation
    /// began in, `Some(None)` (the switch was off then) refuses it, `None` (no switch) lets
    /// it out.
    fn get_once(&self, raw: &str, max: u64, token: Option<Option<Token>>) -> Asked {
        let Some(url) = HttpsUrl::new(raw, &[STORE_HOST]) else {
            return Asked::Failed(NetError::RefusedUrl.key());
        };
        let got = match (&self.switch, token) {
            (Some(switch), Some(Some(token))) => {
                Bound::new(self.fetch.as_ref(), switch, token).get(&url, max)
            }
            (Some(_), _) => Err(NetError::SwitchedOff),
            (None, _) => self.fetch.get(&url, max),
        };
        match got {
            Ok(body) => Asked::Body(body),
            Err(NetError::SwitchedOff) => Asked::SwitchedOff,
            Err(e) => Asked::Failed(e.key()),
        }
    }

    fn path(&self, appid: u32) -> Option<PathBuf> {
        self.dir.as_ref().map(|d| d.join(format!("{appid}.json")))
    }

    /// The cached entry of `appid`, if it is there, readable and fresh.
    fn cached(&self, appid: u32, now: u64) -> Option<Entry> {
        let path = self.path(appid)?;
        let file = std::fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(file, MAX_CACHE_BYTES + 1),
            &mut bytes,
        )
        .ok()?;
        if bytes.len() as u64 > MAX_CACHE_BYTES {
            return None;
        }
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        // Every URL is checked again: the file is the user's to change.
        let movies = entry
            .movies
            .iter()
            .take(MAX_MOVIES)
            .map(|m| Movie {
                hls: m.hls.as_deref().and_then(|u| video_url(u, ".m3u8")),
                highlight: m.highlight,
            })
            .collect();
        let entry = Entry { movies, ..entry };
        entry.fresh(now).then_some(entry)
    }

    /// Writes the entry whole (a new file renamed over the old one). A
    /// cache that cannot be written is skipped: the next lookup asks again,
    /// under the rate limit.
    fn keep(&self, token: Option<Option<Token>>, appid: u32, entry: &Entry) -> bool {
        let Some(dir) = self.dir.as_ref() else {
            return self.publish(token, || {});
        };
        let text = serde_json::to_vec(entry).ok();
        self.keep_file(token, dir, &format!("{appid}.json"), text.as_deref(), || {})
    }
}

/// Writes `bytes` as `dir/name` whole, in two halves: into a new draft beside it, then
/// renamed over it. The draft is always a file of its own, made new (a
/// leftover draft, even a hard link to another file, is taken away first,
/// never written through), and nothing is written when `dir` or the cache
/// folder above it is a link or junction (Codex review, 02.12.2026: either
/// would carry the write out of the cache).
/// The first half (the draft, written; its path). The second, the rename, runs under the
/// switch's lock ([`StoreData::keep_file`]).
fn stage_whole(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write;
    std::fs::create_dir_all(dir)?;
    for folder in [Some(dir), dir.parent()].into_iter().flatten() {
        // `is_link`: every kind of reparse point on Windows, as the rest of the cache code asks.
        if asobia_platform::links::is_link(&std::fs::symlink_metadata(folder)?) {
            return Err(std::io::Error::other("the cache folder is a link"));
        }
    }
    let draft = dir.join(format!("{name}.draft"));
    match std::fs::remove_file(&draft) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&draft)
        .and_then(|mut file| file.write_all(bytes));
    match written {
        Ok(()) => Ok(draft),
        Err(e) => {
            let _ = std::fs::remove_file(&draft);
            Err(e)
        }
    }
}

/// The answer a cache entry gives.
fn answer(entry: &Entry) -> Result<Option<String>, RpcError> {
    match entry.outcome {
        Outcome::Failed => Err(RpcError::new(codes::NET_UNAVAILABLE)),
        Outcome::None => Ok(None),
        Outcome::Movies => Ok(pick(&entry.movies)),
    }
}

/// The trailer of the movies: the first highlighted HLS playlist, else any
/// HLS playlist.
fn pick(movies: &[Movie]) -> Option<String> {
    let first = |highlight: bool| {
        movies
            .iter()
            .filter(|m| !highlight || m.highlight)
            .find_map(|m| m.hls.clone())
    };
    first(true).or_else(|| first(false))
}

/// The movies of an `appdetails` answer for `appid`, each URL checked;
/// `None` when the answer is not what the store sends.
///
/// ```text
/// {"<appid>": {"success": true, "data": {"movies": [
///     {"id": .., "name": .., "thumbnail": .., "dash_av1": .., "dash_h264": ..,
///      "hls_h264": "https://video.akamai.steamstatic.com/.../hls_264_master.m3u8?t=..",
///      "highlight": true}, ...]}}}
/// ```
///
/// `success: false` (an app the store does not know) and an app without
/// movies (`data` without `movies`, or `data: []`) give no movies. An answer without
/// `success` is no answer of the store's shape: a failure, asked again in 10 minutes, as
/// `game.about` reads it (Codex review: `{"34":{}}` hid a trailer for a day).
fn movies_of(body: &[u8], appid: u32) -> Option<Vec<Movie>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let app = value.as_object()?.get(&appid.to_string())?.as_object()?;
    match app.get("success").and_then(Value::as_bool) {
        Some(true) => {}
        Some(false) => return Some(Vec::new()),
        None => return None,
    }
    let Some(list) = app
        .get("data")
        .and_then(Value::as_object)
        .and_then(|d| d.get("movies"))
        .and_then(Value::as_array)
    else {
        return Some(Vec::new());
    };
    let movies = list
        .iter()
        .filter_map(Value::as_object)
        .map(movie_of)
        .filter(|m| m.hls.is_some())
        .take(MAX_MOVIES)
        .collect();
    Some(movies)
}

/// Whether an `appdetails` answer is the store's `{"<appid>": {"success": false}}`. Anything
/// else (an answer that says nothing of the app, or that is no JSON) is not: it is no word of
/// the store's about the app, and asking again in another region would not change it.
fn store_does_not_know(body: &[u8], appid: u32) -> bool {
    serde_json::from_slice::<Value>(body)
        .ok()
        .as_ref()
        .and_then(Value::as_object)
        .and_then(|o| o.get(&appid.to_string()))
        .and_then(Value::as_object)
        .and_then(|app| app.get("success"))
        .and_then(Value::as_bool)
        == Some(false)
}

fn movie_of(movie: &serde_json::Map<String, Value>) -> Movie {
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_owned);
    Movie {
        hls: text(movie.get("hls_h264")).and_then(|u| video_url(&u, ".m3u8")),
        highlight: movie.get("highlight").and_then(Value::as_bool) == Some(true),
    }
}

/// `raw` if it is an `https:` URL on one of [`VIDEO_HOSTS`] whose path ends
/// in `ending` (before the query); see [`HttpsUrl::new`] for the rest.
fn video_url(raw: &str, ending: &str) -> Option<String> {
    let url = HttpsUrl::new(raw, VIDEO_HOSTS)?;
    let path = url.as_str().split('?').next().unwrap_or_default();
    path.to_ascii_lowercase()
        .ends_with(ending)
        .then(|| url.as_str().to_owned())
}

/// A Steam app id the way Steam writes it: digits, no leading zero, not 0,
/// a `u32`.
fn strict_appid(text: &str) -> Option<u32> {
    let digits = !text.is_empty()
        && text.len() <= 10
        && text.bytes().all(|b| b.is_ascii_digit())
        && !text.starts_with('0');
    digits.then(|| text.parse().ok()).flatten()
}

pub(super) fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A fake store for tests: answers by app id, counts the requests, and
/// never touches the network.
#[cfg(test)]
pub(crate) mod fake {
    use std::collections::BTreeMap;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Default)]
    pub(crate) struct FakeStore {
        pub(crate) answers: Mutex<BTreeMap<String, Result<Vec<u8>, NetError>>>,
        /// The answers to an ask with `&cc=us`, by app id, when they differ from
        /// [`FakeStore::answers`] (the store hides some apps in the region it reads).
        pub(crate) answers_us: Mutex<BTreeMap<String, Result<Vec<u8>, NetError>>>,
        pub(crate) asked: AtomicUsize,
        pub(crate) last_url: Mutex<Option<String>>,
        /// Every URL asked, in order.
        pub(crate) urls: Mutex<Vec<String>>,
        /// Answers that take this long, by app id.
        pub(crate) slow: Mutex<BTreeMap<String, std::time::Duration>>,
    }

    impl Fetch for FakeStore {
        fn get(&self, url: &HttpsUrl, max_bytes: u64) -> Result<Vec<u8>, NetError> {
            self.asked.fetch_add(1, Ordering::AcqRel);
            if let Ok(mut last) = self.last_url.lock() {
                *last = Some(url.as_str().to_owned());
            }
            if let Ok(mut urls) = self.urls.lock() {
                urls.push(url.as_str().to_owned());
            }
            let appid = url
                .as_str()
                .split("appids=")
                .nth(1)
                .and_then(|rest| rest.split('&').next())
                .unwrap_or_default()
                .to_owned();
            let delay = self.slow.lock().ok().and_then(|s| s.get(&appid).copied());
            if let Some(delay) = delay {
                std::thread::sleep(delay);
            }
            let in_us = url.as_str().ends_with("&cc=us");
            let answer = in_us
                .then(|| {
                    self.answers_us
                        .lock()
                        .ok()
                        .and_then(|a| a.get(&appid).cloned())
                })
                .flatten()
                .or_else(|| {
                    self.answers
                        .lock()
                        .ok()
                        .and_then(|a| a.get(&appid).cloned())
                })
                .unwrap_or(Err(NetError::Unreachable))?;
            if answer.len() as u64 > max_bytes {
                return Err(NetError::TooLarge);
            }
            Ok(answer)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use super::fake::FakeStore;
    use super::*;

    const HLS: &str =
        "https://video.akamai.steamstatic.com/store_trailers/10/1/abc/1/hls_264_master.m3u8?t=1";
    const HLS_2: &str =
        "https://video.fastly.steamstatic.com/store_trailers/10/2/def/1/hls_264_master.m3u8?t=2";

    /// An answer in the shape Steam sends (22.11.2026), with made-up ids.
    fn answer_with(appid: u32, movies: &str) -> Vec<u8> {
        format!(r#"{{"{appid}":{{"success":true,"data":{{"movies":[{movies}]}}}}}}"#).into_bytes()
    }

    fn movie(hls: &str, highlight: bool) -> String {
        format!(
            r#"{{"id":1,"name":"Trailer","thumbnail":"https://shared.akamai.steamstatic.com/t.jpg",
                "dash_av1":"https://video.akamai.steamstatic.com/x/dash_av1.mpd",
                "dash_h264":"https://video.akamai.steamstatic.com/x/dash_h264.mpd",
                "hls_h264":"{hls}","highlight":{highlight}}}"#
        )
    }

    fn setup() -> (tempfile::TempDir, Arc<FakeStore>, StoreData) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeStore::default());
        let log = Arc::new(Log::open(dir.path(), false));
        // The burst as in the daemon, but no place comes back while a test runs, however slow
        // the machine is (review: a place back after 1.5 s let a held-back ask through).
        let trailers = StoreData::new(store.clone(), Some(dir.path()), log)
            .with_rate_limit(RATE_BURST, SLOW_REFILL);
        (dir, store, trailers)
    }

    /// No new place in the rate limit while a test runs.
    pub(crate) const SLOW_REFILL: Duration = Duration::from_secs(3600);

    /// The log's messages without their time stamps (a stamp may hold any digits).
    fn log_messages(dir: &Path) -> Vec<String> {
        std::fs::read_to_string(dir.join("logs/daemon.log"))
            .unwrap()
            .lines()
            .map(|l| l.split_once(' ').map_or(l, |(_, m)| m).to_owned())
            .collect()
    }

    fn set(store: &FakeStore, appid: &str, answer: Result<Vec<u8>, NetError>) {
        store
            .answers
            .lock()
            .unwrap()
            .insert(appid.to_owned(), answer);
    }

    /// Codex review 3: under the switch's lock only the rename; a draft that did not land
    /// (refused by a turn, or the rename failed) is taken away after it, and a failed rename
    /// still keeps what goes in memory.
    #[test]
    fn a_draft_that_does_not_land_is_taken_away_after_the_switchs_lock() {
        let (dir, _store, trailers) = setup();
        let switch = Arc::new(Switch::new(true));
        let trailers = trailers.with_switch(Arc::clone(&switch));
        let folder = dir.path().join("kept");
        // A folder where the file goes: the rename fails.
        std::fs::create_dir_all(folder.join("a.json").join("inside")).unwrap();
        let mut remembered = false;
        assert!(
            trailers.keep_file(trailers.token(), &folder, "a.json", Some(b"{}"), || {
                remembered = true
            })
        );
        assert!(remembered);
        assert!(!folder.join("a.json.draft").exists());
        assert!(folder.join("a.json").is_dir());
        // Refused by a turn: nothing kept, the draft taken away.
        let token = trailers.token();
        switch.set(false);
        switch.set(true);
        assert!(!trailers.keep_file(token, &folder, "b.json", Some(b"{}"), || {}));
        assert!(!folder.join("b.json").exists() && !folder.join("b.json.draft").exists());
    }

    #[test]
    fn the_highlighted_hls_playlist_is_the_trailer_and_is_cached() {
        let (dir, store, trailers) = setup();
        let movies = [movie(HLS_2, false), movie(HLS, true)].join(",");
        set(&store, "10", Ok(answer_with(10, &movies)));
        assert_eq!(trailers.of_steam_app("10").unwrap().as_deref(), Some(HLS));
        assert_eq!(
            store.last_url.lock().unwrap().as_deref(),
            Some("https://store.steampowered.com/api/appdetails?appids=10&filters=movies")
        );
        // From the cache now: the store is not asked again.
        assert_eq!(trailers.of_steam_app("10").unwrap().as_deref(), Some(HLS));
        assert_eq!(store.asked.load(Ordering::Acquire), 1);
        assert!(
            dir.path()
                .join(CACHE_FOLDER[0])
                .join(CACHE_FOLDER[1])
                .join("10.json")
                .is_file()
        );
        // The log names neither the game nor the address.
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("store data: fetched"), "{log}");
        for secret in ["appids", "steamstatic", "steampowered", "m3u8"] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn urls_off_steams_video_hosts_or_formats_are_dropped() {
        for bad in [
            "http://video.akamai.steamstatic.com/a/hls_264_master.m3u8",
            "https://video.akamai.steamstatic.com.evil.test/a/hls.m3u8",
            "https://evil.test/video.akamai.steamstatic.com/hls.m3u8",
            "https://video.akamai.steamstatic.com:444/a/hls.m3u8",
            "https://user@video.akamai.steamstatic.com/a/hls.m3u8",
            "https://video.akamai.steamstatic.com/a/dash_h264.mpd",
            "https://video.akamai.steamstatic.com/a/hls.m3u8#x",
            "https://video.akamai.steamstatic.com/a/x.m3u8.exe",
            "https://127.0.0.1/a/hls.m3u8",
            "file:///C:/hls.m3u8",
        ] {
            assert_eq!(video_url(bad, ".m3u8"), None, "{bad}");
        }
        assert!(video_url(HLS, ".m3u8").is_some());
        let (_dir, store, trailers) = setup();
        let movies = [
            movie("https://evil.test/hls.m3u8", true),
            movie("javascript:alert(1)", true),
        ]
        .join(",");
        set(&store, "20", Ok(answer_with(20, &movies)));
        assert_eq!(trailers.of_steam_app("20").unwrap(), None);
    }

    #[test]
    fn no_movies_unknown_apps_and_odd_answers() {
        let (_dir, store, trailers) = setup();
        set(
            &store,
            "30",
            Ok(br#"{"30":{"success":true,"data":[]}}"#.to_vec()),
        );
        set(&store, "32", Ok(b"<html>busy</html>".to_vec()));
        set(&store, "33", Ok(br#"{"99":{"success":true}}"#.to_vec()));
        assert_eq!(trailers.of_steam_app("30").unwrap(), None);
        for odd in ["32", "33"] {
            assert_eq!(
                trailers.of_steam_app(odd).unwrap_err().kind,
                "net.unavailable",
                "{odd}"
            );
        }
        // Unknown takes two asks (the second as region us): a store of its own, so the
        // burst of 4 is not what is tested.
        let (_dir2, store2, trailers2) = setup();
        set(&store2, "31", Ok(br#"{"31":{"success":false}}"#.to_vec()));
        assert_eq!(trailers2.of_steam_app("31").unwrap(), None);
        // Not a strict Steam id: never asked.
        let before = store.asked.load(Ordering::Acquire);
        for id in [
            "",
            "0",
            "010",
            "10&x=1",
            "+10",
            "10 -shutdown",
            "99999999999",
        ] {
            assert_eq!(trailers.of_steam_app(id).unwrap(), None, "{id:?}");
        }
        assert_eq!(store.asked.load(Ordering::Acquire), before);
    }

    fn set_us(store: &FakeStore, appid: &str, answer: Result<Vec<u8>, NetError>) {
        store
            .answers_us
            .lock()
            .unwrap()
            .insert(appid.to_owned(), answer);
    }

    /// The store hides some apps in the region it reads from the address (`success: false`):
    /// asked once more as region us, and that answer is kept under the same file name.
    #[test]
    fn an_app_the_store_hides_here_is_asked_once_more_as_region_us() {
        let (dir, store, trailers) = setup();
        set(&store, "34", Ok(br#"{"34":{"success":false}}"#.to_vec()));
        set_us(&store, "34", Ok(answer_with(34, &movie(HLS, true))));
        assert_eq!(trailers.of_steam_app("34").unwrap().as_deref(), Some(HLS));
        assert_eq!(
            *store.urls.lock().unwrap(),
            [
                "https://store.steampowered.com/api/appdetails?appids=34&filters=movies",
                "https://store.steampowered.com/api/appdetails?appids=34&filters=movies&cc=us",
            ]
        );
        // Kept as before: one file per app, the region is not in its name.
        let folder = dir.path().join(CACHE_FOLDER[0]).join(CACHE_FOLDER[1]);
        let names: Vec<_> = std::fs::read_dir(&folder)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(names, ["34.json"]);
        assert_eq!(trailers.of_steam_app("34").unwrap().as_deref(), Some(HLS));
        assert_eq!(store.asked.load(Ordering::Acquire), 2, "from the cache now");
        let log = log_messages(dir.path());
        assert!(
            log.iter().any(|m| m.contains("asked again as region us")),
            "{log:?}"
        );
        assert!(log.iter().all(|m| !m.contains("34")), "{log:?}");
    }

    /// One second ask, never more: unknown in both regions is "no movie", remembered as
    /// before. A known app, and an answer that is no word of the store's (a failure), are
    /// asked once.
    #[test]
    fn the_second_ask_is_the_last_and_only_follows_success_false() {
        let (_dir, store, trailers) = setup();
        set(&store, "35", Ok(br#"{"35":{"success":false}}"#.to_vec()));
        assert_eq!(trailers.of_steam_app("35").unwrap(), None);
        assert_eq!(trailers.of_steam_app("35").unwrap(), None);
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
        set(&store, "36", Ok(answer_with(36, &movie(HLS, true))));
        assert_eq!(trailers.of_steam_app("36").unwrap().as_deref(), Some(HLS));
        assert_eq!(store.asked.load(Ordering::Acquire), 3);
        set(&store, "37", Ok(br#"{"37":{}}"#.to_vec()));
        assert_eq!(
            trailers.of_steam_app("37").unwrap_err().kind,
            "net.unavailable"
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 4);
        assert!(
            store.urls.lock().unwrap()[2..]
                .iter()
                .all(|u| !u.contains("cc=")),
            "{:?}",
            store.urls.lock().unwrap()
        );
    }

    /// The second ask takes its own place in the rate limit: without one it is
    /// `net.rate_limited` and nothing is kept (not a day of "unknown").
    #[test]
    fn the_second_ask_needs_its_own_place_in_the_rate_limit() {
        let (dir, store, trailers) = setup();
        for appid in 41..=43 {
            set(&store, &appid.to_string(), Ok(answer_with(appid, "")));
            trailers.of_steam_app(&appid.to_string()).unwrap();
        }
        set(&store, "38", Ok(br#"{"38":{"success":false}}"#.to_vec()));
        set_us(&store, "38", Ok(answer_with(38, &movie(HLS, true))));
        let held = trailers.of_steam_app("38").unwrap_err();
        assert_eq!(held.kind, "net.rate_limited");
        assert_eq!(store.asked.load(Ordering::Acquire), 4);
        let kept = dir
            .path()
            .join(CACHE_FOLDER[0])
            .join(CACHE_FOLDER[1])
            .join("38.json");
        assert!(!kept.exists());
    }

    /// A second answer without `success` is no answer of the store's shape: a failure for
    /// 10 minutes, as `game.about` reads it, not a day of "no trailer" (Codex review).
    #[test]
    fn a_second_answer_without_success_is_a_failure_not_a_day_without_trailer() {
        let (dir, store, trailers) = setup();
        set(&store, "47", Ok(br#"{"47":{"success":false}}"#.to_vec()));
        set_us(&store, "47", Ok(br#"{"47":{}}"#.to_vec()));
        assert_eq!(
            trailers.of_steam_app("47").unwrap_err().kind,
            "net.unavailable"
        );
        let kept = dir
            .path()
            .join(CACHE_FOLDER[0])
            .join(CACHE_FOLDER[1])
            .join("47.json");
        let entry: Entry = serde_json::from_slice(&std::fs::read(kept).unwrap()).unwrap();
        assert_eq!(entry.outcome, Outcome::Failed);
    }

    /// A second ask held back by the rate limit does not cost the first one again: the app
    /// is remembered as hidden here, and the next lookup asks only as region us, one request
    /// in one place (review: each try spent a request on the local ask and ended held back).
    #[test]
    fn a_held_back_second_ask_does_not_cost_the_first_again() {
        let (_dir, store, trailers) = setup();
        let trailers = trailers.with_rate_limit(1, SLOW_REFILL);
        set(&store, "48", Ok(br#"{"48":{"success":false}}"#.to_vec()));
        set_us(&store, "48", Ok(answer_with(48, &movie(HLS, true))));
        assert_eq!(
            trailers.of_steam_app("48").unwrap_err().kind,
            "net.rate_limited"
        );
        // One place again: enough now.
        let trailers = trailers.with_rate_limit(1, SLOW_REFILL);
        assert_eq!(trailers.of_steam_app("48").unwrap().as_deref(), Some(HLS));
        assert_eq!(
            *store.urls.lock().unwrap(),
            [
                "https://store.steampowered.com/api/appdetails?appids=48&filters=movies",
                "https://store.steampowered.com/api/appdetails?appids=48&filters=movies&cc=us",
            ]
        );
    }

    /// A lookup given up after the first answer makes no second ask and keeps nothing; the
    /// next one asks as region us straight away.
    #[test]
    fn a_lookup_given_up_after_the_first_answer_makes_no_second_ask() {
        let (dir, store, trailers) = setup();
        set(&store, "49", Ok(br#"{"49":{"success":false}}"#.to_vec()));
        set_us(&store, "49", Ok(answer_with(49, &movie(HLS, true))));
        assert_eq!(
            trailers.lookup("49", &|| true).unwrap_err().kind,
            RpcError::cancelled().kind
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 1);
        let kept = dir
            .path()
            .join(CACHE_FOLDER[0])
            .join(CACHE_FOLDER[1])
            .join("49.json");
        assert!(!kept.exists());
        assert_eq!(trailers.of_steam_app("49").unwrap().as_deref(), Some(HLS));
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
        assert!(store.urls.lock().unwrap()[1].ends_with("&cc=us"));
    }

    /// The network switch turned off and on again after the first answer came: the second
    /// ask belongs to an operation the turn ended, so it does not go out under the new state
    /// (Codex review: it went out, and only its answer was refused). The turn is made where
    /// the lookup looks whether it was given up, between the two asks.
    #[test]
    fn a_turn_of_the_switch_between_the_asks_lets_no_second_ask_out() {
        let (dir, store, trailers) = setup();
        let switch = Arc::new(Switch::new(true));
        let trailers = trailers.with_switch(Arc::clone(&switch));
        set(&store, "50", Ok(br#"{"50":{"success":false}}"#.to_vec()));
        set_us(&store, "50", Ok(answer_with(50, &movie(HLS, true))));
        let first_answer_seen = || {
            if store.asked.load(Ordering::Acquire) == 1 {
                switch.set(false);
                switch.set(true);
            }
            false
        };
        assert_eq!(
            trailers.lookup("50", &first_answer_seen).unwrap_err().kind,
            "net.unavailable"
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 1, "no second ask");
        let kept = dir
            .path()
            .join(CACHE_FOLDER[0])
            .join(CACHE_FOLDER[1])
            .join("50.json");
        assert!(!kept.exists());
        // A turn during the first ask itself: its answer is not used, nothing more is asked.
        set(&store, "51", Ok(br#"{"51":{"success":false}}"#.to_vec()));
        let token = trailers.token();
        switch.set(false);
        switch.set(true);
        assert!(matches!(
            trailers.get_appdetails(
                "https://store.steampowered.com/api/appdetails?appids=51&filters=movies",
                51,
                MAX_ANSWER_BYTES,
                token,
                &|| false,
            ),
            Asked::SwitchedOff
        ));
        assert_eq!(store.asked.load(Ordering::Acquire), 1, "none went out");
    }

    /// A file kept before the second ask existed reads as it did: the same name, the same
    /// shape, no request. An "unknown" kept then stays unknown until it ages out.
    #[test]
    fn answers_kept_before_the_second_ask_are_read_as_they_were() {
        let (dir, store, trailers) = setup();
        let folder = dir.path().join(CACHE_FOLDER[0]).join(CACHE_FOLDER[1]);
        std::fs::create_dir_all(&folder).unwrap();
        let now = unix_now();
        std::fs::write(
            folder.join("39.json"),
            format!(
                r#"{{"v":1,"fetched_at":{now},"outcome":"movies","movies":[{{"hls":"{HLS}","highlight":true}}]}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            folder.join("45.json"),
            format!(r#"{{"v":1,"fetched_at":{now},"outcome":"none","movies":[]}}"#),
        )
        .unwrap();
        assert_eq!(trailers.of_steam_app("39").unwrap().as_deref(), Some(HLS));
        assert_eq!(trailers.of_steam_app("45").unwrap(), None);
        assert_eq!(store.asked.load(Ordering::Acquire), 0);
    }

    /// The network switch turned off under the second ask: nothing remembered, so turning it
    /// on again asks at once.
    #[test]
    fn a_second_ask_the_switch_refused_is_not_remembered() {
        let (dir, store, trailers) = setup();
        set(&store, "46", Ok(br#"{"46":{"success":false}}"#.to_vec()));
        set_us(&store, "46", Err(NetError::SwitchedOff));
        assert_eq!(
            trailers.of_steam_app("46").unwrap_err().kind,
            "net.unavailable"
        );
        let kept = dir
            .path()
            .join(CACHE_FOLDER[0])
            .join(CACHE_FOLDER[1])
            .join("46.json");
        assert!(!kept.exists());
        set_us(&store, "46", Ok(answer_with(46, &movie(HLS, true))));
        assert_eq!(trailers.of_steam_app("46").unwrap().as_deref(), Some(HLS));
    }

    #[test]
    fn a_failure_is_remembered_briefly_and_the_rate_is_limited() {
        let (_dir, store, trailers) = setup();
        set(&store, "40", Err(NetError::Timeout));
        assert_eq!(
            trailers.of_steam_app("40").unwrap_err().kind,
            "net.unavailable"
        );
        assert_eq!(
            trailers.of_steam_app("40").unwrap_err().kind,
            "net.unavailable"
        );
        assert_eq!(
            store.asked.load(Ordering::Acquire),
            1,
            "the failure is cached"
        );
        // The burst is spent after 4 requests in all; the 5th is held back.
        for appid in 41..=43 {
            set(&store, &appid.to_string(), Ok(answer_with(appid, "")));
            assert_eq!(trailers.of_steam_app(&appid.to_string()).unwrap(), None);
        }
        set(&store, "44", Ok(answer_with(44, "")));
        let held = trailers.of_steam_app("44").unwrap_err();
        assert_eq!(held.kind, "net.rate_limited");
        assert!(held.retryable);
        assert_eq!(store.asked.load(Ordering::Acquire), 4);
    }

    #[test]
    fn a_cache_entry_ages_and_a_hostile_one_is_checked() {
        let fresh = |outcome, age: u64| Entry {
            v: CACHE_VERSION,
            fetched_at: 1_000_000_000 - age,
            outcome,
            movies: Vec::new(),
        };
        let now = 1_000_000_000;
        assert!(fresh(Outcome::Movies, 6 * 24 * 3600).fresh(now));
        assert!(!fresh(Outcome::Movies, 8 * 24 * 3600).fresh(now));
        assert!(!fresh(Outcome::None, 25 * 3600).fresh(now));
        assert!(fresh(Outcome::Failed, 5 * 60).fresh(now));
        assert!(!fresh(Outcome::Failed, 11 * 60).fresh(now));
        let future = Entry {
            fetched_at: now + 3600,
            ..fresh(Outcome::Movies, 0)
        };
        assert!(!future.fresh(now), "a time from the future is stale");

        // A cache file edited to point elsewhere gives no trailer.
        let (dir, store, trailers) = setup();
        let folder = dir.path().join(CACHE_FOLDER[0]).join(CACHE_FOLDER[1]);
        std::fs::create_dir_all(&folder).unwrap();
        let forged = Entry {
            v: CACHE_VERSION,
            fetched_at: unix_now(),
            outcome: Outcome::Movies,
            movies: vec![Movie {
                hls: Some("https://evil.test/a.m3u8".into()),
                highlight: true,
            }],
        };
        std::fs::write(folder.join("50.json"), serde_json::to_vec(&forged).unwrap()).unwrap();
        assert_eq!(trailers.of_steam_app("50").unwrap(), None);
        assert_eq!(store.asked.load(Ordering::Acquire), 0);
        // A cache file too big or not JSON is no cache.
        std::fs::write(folder.join("51.json"), vec![b' '; 70 * 1024]).unwrap();
        set(&store, "51", Ok(answer_with(51, &movie(HLS, true))));
        assert_eq!(trailers.of_steam_app("51").unwrap().as_deref(), Some(HLS));
    }

    /// Red team L3: a slow answer for one game held every other lookup
    /// behind one lock. Now one lookup per app: another game goes on, the
    /// same game is asked once, and a waiting call can be cancelled.
    #[test]
    fn a_slow_game_holds_up_no_other_and_one_game_is_asked_once() {
        use std::time::Instant;
        let (_dir, store, trailers) = setup();
        let trailers = Arc::new(trailers);
        set(&store, "70", Ok(answer_with(70, &movie(HLS, true))));
        set(&store, "71", Ok(answer_with(71, &movie(HLS_2, true))));
        store
            .slow
            .lock()
            .unwrap()
            .insert("70".into(), Duration::from_millis(800));
        let slow: Vec<_> = (0..2)
            .map(|_| {
                let t = Arc::clone(&trailers);
                std::thread::spawn(move || t.of_steam_app("70").unwrap())
            })
            .collect();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        assert_eq!(trailers.of_steam_app("71").unwrap().as_deref(), Some(HLS_2));
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "71 waited for 70"
        );
        // A third call for 70, cancelled while it waits.
        let started = Instant::now();
        let flag = std::sync::atomic::AtomicBool::new(false);
        let cancel_soon = || {
            if started.elapsed() > Duration::from_millis(100) {
                flag.store(true, Ordering::Release);
            }
            flag.load(Ordering::Acquire)
        };
        assert_eq!(
            trailers.lookup("70", &cancel_soon).unwrap_err().kind,
            "rpc.cancelled"
        );
        assert!(started.elapsed() < Duration::from_millis(600));
        for t in slow {
            assert_eq!(t.join().unwrap().as_deref(), Some(HLS));
        }
        assert_eq!(store.asked.load(Ordering::Acquire), 2, "70 once, 71 once");
    }

    #[test]
    fn the_old_mp4_field_is_not_a_trailer() {
        let body = br#"{"60":{"success":true,"data":{"movies":[
            {"mp4":{"480":"https://video.akamai.steamstatic.com/a/movie480.mp4",
                    "max":"https://video.akamai.steamstatic.com/a/movie_max.mp4"},"highlight":true}]}}}"#;
        let movies = movies_of(body, 60).unwrap();
        assert!(movies.is_empty());
        assert_eq!(pick(&movies), None);
        // An old cache file that still names one: read, and no trailer.
        let old = br#"{"v":1,"fetched_at":1,"outcome":"movies","movies":[{"mp4":"https://video.akamai.steamstatic.com/a/m.mp4","highlight":true}]}"#;
        let entry: Entry = serde_json::from_slice(old).unwrap();
        assert_eq!(pick(&entry.movies), None);
    }
}
