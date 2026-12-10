//! The Epic store's page of a game that has an Epic copy and no Steam copy: the About tab's
//! text and screenshots (`game.about`, `game.media`) and the page's logo (`game.get`), as
//! the Steam store gives them for a Steam game (`store/about.rs`).
//!
//! ```text
//! the copy's store page keys (CopyRecord::store_page: catalog namespace, item id, app name)
//!   -> the namespace's product: the store's map of namespaces to products
//!      cache/epic-store/productmapping.json, fresh for a day, else
//!      GET https://store-content-ipv4.ak.epicgames.com/api/content/productmapping
//!   -> the product's page in the window's language
//!      cache/epic-store/<product>-<locale>.json, 14 days (none 1 day, an answer of another
//!      shape or a failure 10 minutes), else
//!      GET https://store-content-ipv4.ak.epicgames.com/api/<locale>/content/products/<product>
//!   -> the page's `home` entry, read (page.rs), and only when it is about this copy's game
//!      (its namespaces, its item id or app name: one namespace may hold several games)
//! ```
//!
//! **The same rules as Steam's store data.** Requests go through the network switch
//! (`trailers.download`: off, only what is in the cache is given, nothing is asked; a request
//! the switch refused or cut is never remembered: `NetError::SwitchedOff`), under a rate limit
//! of their own (a burst of 4, then one every 1.5 s), one request per thing asked at a time,
//! each body capped. Only `https` on the store's own hosts ([`API_HOST`] for the JSON,
//! [`page::PICTURE_HOST`] for the pictures). The store's API is not an official one: an
//! answer of an unexpected shape is "nothing to show" (an empty About), a failure of the
//! network `net.unavailable`, never a broken page. The store's GraphQL is behind a bot check
//! and is never used.
//!
//! **The map of products is kept, not replaced by a failure** (red team M1). A map fetched
//! whole stays the last good one, on disk and in memory: past its day it is asked for again,
//! and while that fails (remembered 10 minutes, in memory) or the switch is off, the old map
//! still names the products, so pages kept for 14 days still show.
//!
//! **Pictures** (`game.media`'s `s<n>`, the logo) are downloaded by the same loader as
//! Steam's (`pictures.rs`), into `cache/epic-media/`, with the size rule of the store media
//! (4096 pixels a side, 16 million in all). A thumbnail is the store's own resize of the
//! picture ([`page::thumb_url`]). `s<n>` is made from the picture's URL, so an id keeps
//! naming the same picture when the page changes ([`page::shot_number`]).
//!
//! **The logo** is given by `game.get` only when it is already in the cache, so the page
//! never waits for the network: the page in any language already kept is looked in. When it
//! is not there, it is fetched in the background by one worker (a short queue, one entry per
//! namespace: Codex review 1), in the language the window last asked `game.about` in (kept
//! across runs), and the next opening of the page shows it. A picture whose own header says
//! it is about square is not a logo (some games' pages put a square icon there).
//!
//! **Logs** say what happened in machine words, never which game, product or address.

mod cache;
pub mod page;

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_api::StorePageRef;
use asobia_net::{Fetch, HttpsUrl, NetError, RateLimit};
use asobia_platform::plain_dir::PlainDirError;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::{AboutText, MediaSize, ScreenshotRef};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pictures::{PictureCaps, Pictures};
use super::store::{StoreData, steam_language, unix_now};
use super::switch::{Switch, Token};
use crate::log::Log;
use crate::trust::plain_page_key;
use cache::{Draft, JsonCache, LOCALE_FILE, LOCALES, MAPPING_FILE};
use page::{Page, logo_shape_ok, page_of, thumb_url};

pub use cache::FOLDER as CACHE_FOLDER;

/// The host of the store's content API.
pub const API_HOST: &str = "store-content-ipv4.ak.epicgames.com";

/// The folder of the pictures, under the data folder.
pub const PICTURE_FOLDER: [&str; 2] = ["cache", "epic-media"];

/// How long a map of products is used before it is asked for again.
pub const FRESH_MAPPING: Duration = Duration::from_secs(24 * 3600);
/// How long a page is used; a product the store has no page of; an answer of another shape;
/// a failure (of the map too).
pub const FRESH_PAGE: Duration = Duration::from_secs(14 * 24 * 3600);
pub const FRESH_UNKNOWN: Duration = Duration::from_secs(24 * 3600);
pub const FRESH_FAILED: Duration = Duration::from_secs(10 * 60);

/// Requests to the store: a burst of 4, then one every 1.5 s (as Steam's store data).
pub const RATE_BURST: u32 = 4;
pub const RATE_EVERY: Duration = Duration::from_millis(1500);

/// The largest map of products read (some 70 KB in December 2026), and the most entries kept.
const MAX_MAPPING_BYTES: u64 = 1024 * 1024;
const MAX_MAPPING_ENTRIES: usize = 50_000;
/// The largest map file, written and read back: the map of an answer of at most
/// [`MAX_MAPPING_BYTES`] (plain keys, nothing escaped) and the few fields around it. The
/// same bound on both sides, so a map that is written is one that is read (Codex review 8).
const MAX_MAPPING_FILE_BYTES: u64 = MAX_MAPPING_BYTES + 4 * 1024;
/// The largest product page read (a few dozen kilobytes is usual, the largest seen some 160).
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;
/// The largest cache file of a page, written and read back: some 30 KiB of text, 30
/// picture URLs of at most 1 KiB and the logo's.
const MAX_PAGE_CACHE_BYTES: u64 = 128 * 1024;
/// The longest product name kept (66 seen).
const MAX_PRODUCT_CHARS: usize = 96;
/// The most pages kept in memory.
const MEMO_ENTRIES: usize = 512;
/// The version of the cache files; another one is ignored (2: screenshot ids from URLs).
const CACHE_VERSION: u32 = 2;
/// The number the picture loader puts first in a file's name: one URL is one file.
const OWNER: u32 = 0;
/// The cache is trimmed after this many writes (and at start).
const TRIM_EVERY: usize = 64;
/// The most logos waiting for the background worker.
const MAX_QUEUE: usize = 64;
/// How long a logo the rate limit holds back waits in the line at most: twice the time the
/// limit takes to let a full line's pages through. A try the limit held back never reached
/// the network and is not counted (Codex review 3: six tries ran out at once for most of a
/// cold line of 64).
const MAX_LOGO_WAIT: Duration = RATE_EVERY.saturating_mul(2 * MAX_QUEUE as u32);

/// The size rule of the pictures (as the store media's: `store_media.rs`).
const MAX_SIDE: u32 = 4096;
const MAX_PIXELS: u64 = 16_000_000;

/// The store's name of the language a window asks in (a BCP 47 tag), through the same
/// reading as Steam's (`store::steam_language`); anything else is English.
pub fn epic_locale(tag: Option<&str>) -> &'static str {
    match steam_language(tag) {
        "russian" => "ru",
        "schinese" => "zh-CN",
        "tchinese" => "zh-Hant",
        "spanish" => "es-ES",
        "latam" => "es-MX",
        "brazilian" | "portuguese" => "pt-BR",
        "german" => "de",
        "french" => "fr",
        "japanese" => "ja",
        "koreana" => "ko",
        _ => "en-US",
    }
}

/// What `game.about` answers from the store page: the text and the screenshots' ids.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EpicAbout {
    pub about: Option<AboutText>,
    pub screenshots: Vec<ScreenshotRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Kind {
    Page,
    /// The store has no page of the product (or nothing on it to show).
    Unknown,
    /// An answer of another shape than the API's: nothing to show, asked again soon.
    Unreadable,
    Failed,
}

/// One cache file of a page.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    v: u32,
    /// Unix seconds.
    fetched_at: u64,
    kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<Page>,
}

impl Entry {
    fn new(kind: Kind, page: Option<Page>) -> Self {
        Self {
            v: CACHE_VERSION,
            fetched_at: unix_now(),
            kind,
            page,
        }
    }

    fn fresh(&self, now: u64) -> bool {
        let keep = match self.kind {
            Kind::Page => FRESH_PAGE,
            Kind::Unknown => FRESH_UNKNOWN,
            Kind::Unreadable | Kind::Failed => FRESH_FAILED,
        };
        fresh(self.v, self.fetched_at, keep, now)
    }
}

/// A map of namespaces to products that was fetched whole, as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mapping {
    v: u32,
    fetched_at: u64,
    #[serde(default)]
    map: BTreeMap<String, String>,
}

impl Mapping {
    fn fresh(&self, now: u64) -> bool {
        fresh(self.v, self.fetched_at, FRESH_MAPPING, now)
    }

    /// The same map with every entry checked again (a file the user may have changed).
    fn checked(self) -> Self {
        let map = self
            .map
            .into_iter()
            .filter(|(ns, product)| plain_page_key(ns) && plain_product(product))
            .take(MAX_MAPPING_ENTRIES)
            .collect();
        Self { map, ..self }
    }
}

/// What is known of the map: the last good one, and the last failure to get a new one.
#[derive(Default)]
struct MapState {
    /// The disk was looked at (once a run).
    loaded: bool,
    good: Option<Arc<Mapping>>,
    /// When asking for a map last failed (unix seconds), and whether the answer was of
    /// another shape (nothing to show) rather than a failure of the network.
    failed: Option<(u64, bool)>,
}

/// A time from the future (a clock set back) is not trusted.
fn fresh(v: u32, fetched_at: u64, keep: Duration, now: u64) -> bool {
    v == CACHE_VERSION
        && fetched_at <= now.saturating_add(60)
        && now.saturating_sub(fetched_at) < keep.as_secs()
}

/// A product name as the store writes it, and as it may go into a URL and a file name:
/// lower case letters, digits and `-`, starting with a letter or digit.
fn plain_product(product: &str) -> bool {
    product.len() <= MAX_PRODUCT_CHARS
        && product
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && product
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// The map of an answer: `{"<namespace>": "<product>", ...}`; `None` when it is not one.
/// Entries that are not plain are left out.
fn mapping_of(body: &[u8]) -> Option<BTreeMap<String, String>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let map = value
        .as_object()?
        .iter()
        .take(MAX_MAPPING_ENTRIES)
        .filter_map(|(ns, product)| Some((ns, product.as_str()?)))
        .filter(|(ns, product)| plain_page_key(ns) && plain_product(product))
        .map(|(ns, product)| (ns.clone(), product.to_owned()))
        .collect::<BTreeMap<_, _>>();
    // A map with no product at all (`{"error": ...}` with a 200) is no map: the last good one
    // stays (Codex review).
    (!map.is_empty()).then_some(map)
}

/// How asking the store ended, when it gave no answer to keep.
enum Asked<T> {
    Got(T),
    /// The answer was not of the API's shape.
    Unreadable,
    /// The network failed (a status, a timeout, too large).
    Failed,
    /// The switch refused the request or was turned under it: nothing to remember.
    SwitchedOff,
}

/// The logos waiting for the background worker, one per namespace.
#[derive(Default)]
struct Queue {
    /// Each with how many times it was tried and when it may be tried next.
    jobs: VecDeque<LogoJob>,
    /// The namespaces waiting or being worked on.
    names: HashSet<String>,
    running: bool,
}

/// A logo waiting for the worker.
struct LogoJob {
    page: StorePageRef,
    locale: &'static str,
    /// When it was put in the line.
    queued: Instant,
    due: Instant,
}

impl LogoJob {
    /// After a try at `now`: back in the line one step of the limit later when the rate limit
    /// held it back, until it has waited [`MAX_LOGO_WAIT`]; `None`: done.
    fn again(mut self, held_back: bool, now: Instant) -> Option<Self> {
        if !held_back || now.saturating_duration_since(self.queued) >= MAX_LOGO_WAIT {
            return None;
        }
        self.due = now + RATE_EVERY;
        Some(self)
    }
}

/// The Epic store's pages, for one daemon run.
pub struct EpicStore {
    /// Behind the network switch (`Trailers::gated_fetch`).
    fetch: Arc<dyn Fetch>,
    switch: Arc<Switch>,
    limit: RateLimit,
    /// `None`: no data folder (answers are kept in memory only, no pictures).
    cache: Option<JsonCache>,
    writes: AtomicUsize,
    pictures: Option<Pictures>,
    mapping: Mutex<MapState>,
    memo: Mutex<HashMap<(String, &'static str), Entry>>,
    /// Pages in `memo` the folder was too full to take: written once it takes pages again
    /// ([`EpicStore::write_late`]).
    unwritten: Mutex<HashSet<(String, &'static str)>>,
    /// One lock per thing asked: two asks make one request, a slow one holds up no other.
    asking: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    queue: Mutex<Queue>,
    /// The language the window last asked `game.about` in, kept across runs: the language of
    /// a logo's page when no page of the product is kept yet; and whether it is on disk
    /// (written under this lock, so writes land in order; one that failed is tried again).
    last_locale: Mutex<(&'static str, bool)>,
    log: Arc<Log>,
}

impl EpicStore {
    /// `fetch` must be the gated one, `switch` the switch it is behind.
    pub fn new(
        fetch: Arc<dyn Fetch>,
        switch: Arc<Switch>,
        data_dir: Option<&Path>,
        log: Arc<Log>,
    ) -> Self {
        let pictures = data_dir.map(|d| {
            let caps = PictureCaps {
                max_side: MAX_SIDE,
                max_pixels: MAX_PIXELS,
                ..PictureCaps::default()
            };
            let pictures = Pictures::in_folder(
                Arc::clone(&fetch),
                d,
                &PICTURE_FOLDER,
                caps,
                Arc::clone(&log),
            )
            .with_switch(Arc::clone(&switch));
            // At start: the cache keeps its size, drafts of a dead run go.
            pictures.trim(None);
            pictures
        });
        let cache = data_dir.map(JsonCache::new);
        let last_locale = cache
            .as_ref()
            .and_then(|c| c.read(LOCALE_FILE, 16))
            .and_then(|bytes| {
                let text = String::from_utf8(bytes).ok()?;
                LOCALES.into_iter().find(|l| *l == text.trim())
            })
            .unwrap_or("en-US");
        if let Some(cache) = &cache {
            cache.trim();
        }
        Self {
            fetch,
            switch,
            limit: RateLimit::new(RATE_BURST, RATE_EVERY),
            cache,
            writes: AtomicUsize::new(0),
            pictures,
            mapping: Mutex::new(MapState::default()),
            memo: Mutex::new(HashMap::new()),
            unwritten: Mutex::new(HashSet::new()),
            asking: Mutex::new(HashMap::new()),
            queue: Mutex::new(Queue::default()),
            last_locale: Mutex::new((last_locale, true)),
            log,
        }
    }

    fn online(&self) -> bool {
        self.switch.on()
    }

    /// The store page's text and screenshots for `game.about`, in the window's language
    /// `lang`. With the network switched off only what is in the cache is given; anything
    /// else is nothing. `net.unavailable` when the store could not be asked now or a moment
    /// ago, `net.rate_limited` over the limit, `rpc.cancelled` while it waits for another
    /// ask of the same thing.
    pub fn about(
        &self,
        page: &StorePageRef,
        lang: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<EpicAbout, RpcError> {
        let locale = epic_locale(lang);
        self.remember_locale(locale);
        let state = self.switch.state();
        let found = match self.page_for(page, locale, self.online(), cancelled) {
            Ok(found) => found,
            // Off, or turned while the store was asked: only what the cache has.
            Err(_) if self.switch.moved_since(state) => {
                self.page_for(page, locale, false, cancelled).ok().flatten()
            }
            Err(e) => return Err(e),
        };
        Ok(found.map_or_else(EpicAbout::default, |p| EpicAbout {
            screenshots: p.refs(),
            about: p.about,
        }))
    }

    /// Keeps the window's language for the logos, on disk when it changed (or when the last
    /// write failed), under the lock: two asks in two languages land in their order.
    fn remember_locale(&self, locale: &'static str) {
        let mut last = lock(&self.last_locale);
        if last.0 == locale && last.1 {
            return;
        }
        let saved = self.write(LOCALE_FILE, locale.as_bytes());
        *last = (locale, saved);
    }

    /// A screenshot of the store page as a local file (`game.media`): `s<n>` only (the page
    /// lists no trailer), looked up in the stored page of `lang`; `rpc.invalid_params` for
    /// an id it does not list. With the network off only a picture already in the cache is
    /// given, anything else is `net.unavailable`. `retry`: the user asked again.
    pub fn media(
        &self,
        page: &StorePageRef,
        lang: Option<&str>,
        id: &str,
        size: MediaSize,
        retry: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<PathBuf, RpcError> {
        let invalid = || RpcError::new(codes::INVALID_PARAMS);
        let Some(n) = page::shot_id(id) else {
            return Err(invalid());
        };
        let Some(pictures) = self.pictures.as_ref() else {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        };
        let online = self.online();
        let found = self
            .page_for(page, epic_locale(lang), online, cancelled)?
            .ok_or_else(invalid)?;
        let full = found.shot_url(n).ok_or_else(invalid)?;
        let (url, role) = match size {
            MediaSize::Thumb => (thumb_url(&full).ok_or_else(invalid)?, MediaSize::Thumb),
            MediaSize::Full => (full, MediaSize::Full),
        };
        if let Some(path) = pictures.cached(OWNER, &url, role) {
            return Ok(path);
        }
        if !online {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        pictures.get(OWNER, &url, role, retry, &|| self.online(), cancelled)
    }

    /// The store page's logo for `game.get`, when it is in the cache now (a local file whose
    /// own header says it is wider than tall); never waits for the network. The page is
    /// looked for in every language already kept (the window's last first, then English).
    /// When there is none, or its logo is not downloaded yet, and the network is on, it is
    /// fetched in the background for the next ask.
    pub fn logo(self: &Arc<Self>, page: &StorePageRef) -> Option<String> {
        let pictures = self.pictures.as_ref()?;
        let preferred = lock(&self.last_locale).0;
        let product = match self.product_of(&page.namespace, false, &|| false) {
            Ok(Some(product)) => Some(product),
            // A map that does not name it: no page to look in.
            Ok(None) => return None,
            Err(_) => None,
        };
        let Some(product) = product else {
            // No map yet: the worker asks for it.
            if self.online() {
                self.fetch_logo_later(page, preferred);
            }
            return None;
        };
        // Every language kept, the window's last first, then English: the first page of this
        // game with a logo is the one (a page without one, another game's, a language the
        // store has no page in or a failure do not end the search: Codex review).
        let mut tried_preferred = false;
        let order = std::iter::once(preferred)
            .chain(std::iter::once("en-US"))
            .chain(LOCALES);
        for locale in order {
            let Some(entry) = self.entry_cached(&product, locale, unix_now()) else {
                continue;
            };
            tried_preferred |= locale == preferred && entry.kind != Kind::Failed;
            let Some(url) = entry
                .page
                .filter(|p| entry.kind == Kind::Page && Self::is_for(p, page))
                .and_then(|p| p.logo_url())
            else {
                continue;
            };
            if let Some(path) = pictures.cached(OWNER, &url, MediaSize::Full) {
                let size = pictures.cached_size(OWNER, &url, MediaSize::Full);
                return logo_shape_ok(size)
                    .then(|| path.to_str().map(str::to_owned))
                    .flatten();
            }
            if self.online() {
                self.fetch_logo_later(page, locale);
            }
            return None;
        }
        // No kept page has a logo: the window's language is asked once (when it has no
        // answer yet).
        if !tried_preferred && self.online() {
            self.fetch_logo_later(page, preferred);
        }
        None
    }

    fn is_for(found: &Page, page: &StorePageRef) -> bool {
        found.is_for(
            &page.namespace,
            page.item_id.as_deref(),
            page.app_name.as_deref(),
        )
    }

    /// Puts the logo of `page` in the line of the one background worker (started when none
    /// runs; it ends when the line is empty). A namespace already waiting or being worked on
    /// is not put again; past [`MAX_QUEUE`] the ask is dropped (the next `game.get` asks
    /// again).
    fn fetch_logo_later(self: &Arc<Self>, page: &StorePageRef, locale: &'static str) {
        {
            let mut queue = lock(&self.queue);
            if queue.names.contains(&page.namespace) || queue.jobs.len() >= MAX_QUEUE {
                return;
            }
            queue.names.insert(page.namespace.clone());
            let now = Instant::now();
            queue.jobs.push_back(LogoJob {
                page: page.clone(),
                locale,
                queued: now,
                due: now,
            });
            if queue.running {
                return;
            }
            queue.running = true;
        }
        let store = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("store page logos".into())
            .spawn(move || store.work_logos());
        if spawned.is_err() {
            let mut queue = lock(&self.queue);
            *queue = Queue::default();
            self.log.line("epic store: the logo thread could not start");
        }
    }

    /// The background worker: the logos in the line whose time has come, one after another,
    /// until the line is empty. One the rate limit held back goes to the back of the line
    /// with a time one step of the limit later (for at most [`MAX_LOGO_WAIT`]), and the
    /// others go on meanwhile; the worker sleeps only when no job's time has come (Codex
    /// review: one held-back logo stopped the whole line).
    fn work_logos(&self) {
        loop {
            let job = {
                let mut queue = lock(&self.queue);
                let now = Instant::now();
                match queue.jobs.iter().position(|j| j.due <= now) {
                    Some(at) => queue.jobs.remove(at),
                    None => match queue.jobs.iter().map(|j| j.due).min() {
                        Some(next) => {
                            drop(queue);
                            std::thread::sleep(next.saturating_duration_since(now));
                            continue;
                        }
                        None => {
                            queue.running = false;
                            return;
                        }
                    },
                }
            };
            let Some(job) = job else {
                continue;
            };
            // The switch turned off meanwhile: nothing goes out, the job ends.
            let held_back = self.online() && self.fetch_logo(&job.page, job.locale);
            let namespace = job.page.namespace.clone();
            let mut queue = lock(&self.queue);
            match job.again(held_back, Instant::now()) {
                Some(job) => queue.jobs.push_back(job),
                None => {
                    queue.names.remove(&namespace);
                }
            }
        }
    }

    /// Fetches the page and its logo; true when the rate limit held it back (try again).
    fn fetch_logo(&self, page: &StorePageRef, locale: &'static str) -> bool {
        let found = match self.page_for(page, locale, true, &|| !self.online()) {
            Ok(Some(found)) => found,
            Err(e) => return e.kind == codes::NET_RATE_LIMITED.kind,
            Ok(None) => return false,
        };
        let (Some(url), Some(pictures)) = (found.logo_url(), self.pictures.as_ref()) else {
            return false;
        };
        let got = pictures.get(
            OWNER,
            &url,
            MediaSize::Full,
            false,
            &|| self.online(),
            &|| false,
        );
        self.log.line(if got.is_ok() {
            "epic store: logo kept"
        } else {
            "epic store: logo not kept"
        });
        matches!(got, Err(e) if e.kind == codes::NET_RATE_LIMITED.kind)
    }

    /// The page of the copy's game in `locale`: `Ok(None)` when the store has none, its
    /// answer was of another shape, or the page is of another game. With `network` false
    /// only answers in the cache are looked at, and a missing one is `net.unavailable`.
    fn page_for(
        &self,
        page: &StorePageRef,
        locale: &'static str,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Page>, RpcError> {
        if !plain_page_key(&page.namespace) {
            return Ok(None);
        }
        let Some(product) = self.product_of(&page.namespace, network, cancelled)? else {
            return Ok(None);
        };
        let entry = self.entry(&product, locale, network, cancelled)?;
        match entry.kind {
            Kind::Failed => Err(RpcError::new(codes::NET_UNAVAILABLE)),
            Kind::Unknown | Kind::Unreadable => Ok(None),
            Kind::Page => Ok(entry.page.filter(|p| Self::is_for(p, page))),
        }
    }

    /// The product of a namespace, by the store's map (`Ok(None)`: the map does not name it,
    /// or the store answered no map but something of another shape).
    fn product_of(
        &self,
        namespace: &str,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, RpcError> {
        let mapping = self.mapping(network, cancelled)?;
        Ok(mapping.and_then(|m| m.map.get(namespace).cloned()))
    }

    /// The map: the last good one while fresh; else asked for (with `network`), and while
    /// asking fails or cannot be done, the last good one whatever its age. `Ok(None)`: no
    /// good map, and the store's answer was of another shape. `net.unavailable`: no good
    /// map and the network failed, or is off.
    fn mapping(
        &self,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<Arc<Mapping>>, RpcError> {
        let now = unix_now();
        let (good, failed) = self.map_state();
        if let Some(good) = good.as_ref().filter(|m| m.fresh(now)) {
            return Ok(Some(Arc::clone(good)));
        }
        // What stands when no new map comes.
        let fallback = |failed: Option<(u64, bool)>| match (&good, failed) {
            (Some(good), _) => Ok(Some(Arc::clone(good))),
            (None, Some((_, true))) => Ok(None),
            (None, _) => Err(RpcError::new(codes::NET_UNAVAILABLE)),
        };
        let recent = |failed: Option<(u64, bool)>| {
            failed.filter(|(at, _)| {
                *at <= now.saturating_add(60) && now.saturating_sub(*at) < FRESH_FAILED.as_secs()
            })
        };
        if !network || recent(failed).is_some() {
            return fallback(failed);
        }
        self.exclusive("mapping".to_owned(), cancelled, || {
            let (fresh_now, failed) = self.map_state();
            if let Some(good) = fresh_now.filter(|m| m.fresh(unix_now())) {
                return Ok(Some(good));
            }
            if recent(failed).is_some() {
                return fallback(failed);
            }
            if !self.limit.try_take() {
                self.log.line("epic store: held back by the rate limit");
                return match &good {
                    Some(good) => Ok(Some(Arc::clone(good))),
                    None => Err(RpcError::new(codes::NET_RATE_LIMITED)),
                };
            }
            let Some(token) = self.switch.token() else {
                return fallback(None);
            };
            // What the ask brought is kept only when the switch stayed on and untouched, under
            // its lock; otherwise it is as if nothing was asked.
            let failed_now = |unreadable: bool| {
                self.switch
                    .publish(token, || {
                        lock(&self.mapping).failed = Some((unix_now(), unreadable));
                    })
                    .map_or_else(|| fallback(None), |()| fallback(Some((0, unreadable))))
            };
            match self.ask_mapping() {
                Asked::Got(mapping) => {
                    let mapping = Arc::new(mapping);
                    // The draft first; under the switch's lock only the memory and the rename.
                    let draft = self.stage_mapping(&mapping);
                    let kept = self.publish_file(token, draft, MAPPING_FILE, || {
                        let mut state = lock(&self.mapping);
                        state.good = Some(Arc::clone(&mapping));
                        state.failed = None;
                    });
                    if kept {
                        Ok(Some(mapping))
                    } else {
                        fallback(None)
                    }
                }
                Asked::SwitchedOff => fallback(None),
                Asked::Unreadable => failed_now(true),
                Asked::Failed => failed_now(false),
            }
        })
    }

    /// The last good map (read from the disk the first time) and the last failure.
    fn map_state(&self) -> (Option<Arc<Mapping>>, Option<(u64, bool)>) {
        let mut state = lock(&self.mapping);
        if !state.loaded {
            state.loaded = true;
            state.good = self
                .read(MAPPING_FILE, MAX_MAPPING_FILE_BYTES)
                .and_then(|bytes| serde_json::from_slice::<Mapping>(&bytes).ok())
                .filter(|m| m.v == CACHE_VERSION)
                .map(|m| Arc::new(m.checked()));
        }
        (state.good.clone(), state.failed)
    }

    /// The map's draft, written (`None` when it is too large or cannot be written).
    fn stage_mapping(&self, mapping: &Mapping) -> Option<Draft> {
        let text = serde_json::to_vec(mapping).ok()?;
        if text.len() as u64 > MAX_MAPPING_FILE_BYTES {
            self.log
                .line("epic store: the product map is too large for the cache");
            return None;
        }
        self.stage(MAPPING_FILE, &text).ok()
    }

    fn ask_mapping(&self) -> Asked<Mapping> {
        let raw = format!("https://{API_HOST}/api/content/productmapping");
        let body = HttpsUrl::new(&raw, &[API_HOST])
            .ok_or(NetError::RefusedUrl)
            .and_then(|url| self.fetch.get(&url, MAX_MAPPING_BYTES));
        match body.map(|body| mapping_of(&body)) {
            Ok(Some(map)) => {
                self.log.line(&format!(
                    "epic store: product map fetched, {} entries",
                    map.len()
                ));
                Asked::Got(Mapping {
                    v: CACHE_VERSION,
                    fetched_at: unix_now(),
                    map,
                })
            }
            Ok(None) => {
                self.log
                    .line("epic store: product map request failed: store.unreadable_answer");
                Asked::Unreadable
            }
            Err(NetError::SwitchedOff) => Asked::SwitchedOff,
            Err(e) => {
                self.log.line(&format!(
                    "epic store: product map request failed: {}",
                    e.key()
                ));
                Asked::Failed
            }
        }
    }

    /// The page entry of a product in `locale`: from memory or the cache while fresh, else
    /// asked (with `network`).
    fn entry(
        &self,
        product: &str,
        locale: &'static str,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Entry, RpcError> {
        if !plain_product(product) {
            return Ok(Entry::new(Kind::Unknown, None));
        }
        if let Some(entry) = self.entry_cached(product, locale, unix_now()) {
            return Ok(entry);
        }
        if !network {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        self.exclusive(format!("page {product} {locale}"), cancelled, || {
            if let Some(entry) = self.entry_cached(product, locale, unix_now()) {
                return Ok(entry);
            }
            if !self.limit.try_take() {
                self.log.line("epic store: held back by the rate limit");
                return Err(RpcError::new(codes::NET_RATE_LIMITED));
            }
            let unavailable = || RpcError::new(codes::NET_UNAVAILABLE);
            let token: Token = self.switch.token().ok_or_else(unavailable)?;
            // Refused by the switch: no answer of the store's, nothing remembered. Kept (and
            // answered) only when the switch stayed on and untouched since the ask began, under
            // its lock (Codex review: a turn during the parsing was not seen).
            let entry = self.ask_page(product, locale).ok_or_else(unavailable)?;
            if !self.keep(token, product, locale, &entry) {
                return Err(unavailable());
            }
            Ok(entry)
        })
    }

    fn file_name(product: &str, locale: &str) -> String {
        format!("{product}-{locale}.json")
    }

    /// The fresh entry of a product in `locale`, from memory, else from its file (then kept
    /// in memory too: red team L2).
    fn entry_cached(&self, product: &str, locale: &'static str, now: u64) -> Option<Entry> {
        let key = (product.to_owned(), locale);
        let remembered = lock(&self.memo).get(&key).filter(|e| e.fresh(now)).cloned();
        if let Some(entry) = remembered {
            self.write_late(key, &entry);
            return Some(entry);
        }
        let bytes = self.read(&Self::file_name(product, locale), MAX_PAGE_CACHE_BYTES)?;
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        let entry = Entry {
            page: entry.page.map(Page::checked),
            ..entry
        };
        // A failure is remembered in memory only (one written by an older build is no answer).
        if !entry.fresh(now) || matches!(entry.kind, Kind::Failed | Kind::Unreadable) {
            return None;
        }
        self.memorize(product, locale, &entry, false);
        Some(entry)
    }

    /// A page answered from memory that the folder was too full to take, written now when the
    /// folder takes pages again (looked at again at most once a minute: `cache.rs`; Codex
    /// review 3: a folder freed meanwhile left the page in memory only, for up to 14 days).
    /// Outside every lock but the cache's own; nothing logged while the folder is still full.
    fn write_late(&self, key: (String, &'static str), entry: &Entry) {
        if !lock(&self.unwritten).contains(&key) {
            return;
        }
        let (Some(cache), Ok(text)) = (self.cache.as_ref(), serde_json::to_vec(entry)) else {
            return;
        };
        let name = Self::file_name(&key.0, key.1);
        let renamed = match cache.stage(&name, &text) {
            Err(PlainDirError::TooMany) => return,
            Err(e) => Err(e),
            Ok(mut draft) => cache.renames().place(&mut draft, &name),
        };
        // Written, or failing for another reason: not tried again (a new answer writes it).
        lock(&self.unwritten).remove(&key);
        self.after_rename(Some(renamed));
    }

    /// The store's answer as an entry; `None` when the switch refused the request.
    fn ask_page(&self, product: &str, locale: &str) -> Option<Entry> {
        let raw = format!("https://{API_HOST}/api/{locale}/content/products/{product}");
        let body = HttpsUrl::new(&raw, &[API_HOST])
            .ok_or(NetError::RefusedUrl)
            .and_then(|url| self.fetch.get(&url, MAX_PAGE_BYTES));
        let body = match body {
            Ok(body) => body,
            Err(NetError::SwitchedOff) => return None,
            // The store has no page of this product.
            Err(NetError::Status(404)) => {
                self.log.line("epic store: page fetched, none");
                return Some(Entry::new(Kind::Unknown, None));
            }
            Err(e) => {
                self.log
                    .line(&format!("epic store: page request failed: {}", e.key()));
                return Some(Entry::new(Kind::Failed, None));
            }
        };
        Some(match page_of(&body, locale == "en-US") {
            Some(Some(page)) => {
                self.log.line("epic store: page fetched");
                Entry::new(Kind::Page, Some(page))
            }
            Some(None) => {
                self.log.line("epic store: page fetched, none");
                Entry::new(Kind::Unknown, None)
            }
            None => {
                self.log
                    .line("epic store: page of another shape (store.unreadable_answer)");
                Entry::new(Kind::Unreadable, None)
            }
        })
    }

    /// `unwritten`: its file is still to be written (the folder was too full for it).
    fn memorize(&self, product: &str, locale: &'static str, entry: &Entry, unwritten: bool) {
        let key = (product.to_owned(), locale);
        let mut memo = lock(&self.memo);
        let mut late = lock(&self.unwritten);
        // Bounded: a long session over a big library starts the memory over.
        if memo.len() >= MEMO_ENTRIES {
            memo.clear();
            late.clear();
        }
        if unwritten {
            late.insert(key.clone());
        } else {
            late.remove(&key);
        }
        memo.insert(key, entry.clone());
    }

    /// Keeps the entry in memory and in its file, only when the switch was not turned since
    /// `token`; false when it was ([`EpicStore::publish_file`]). A failure, or an answer of
    /// another shape, is for this run only
    /// (one written to disk outlived a restart), and a file too large for reading back is
    /// skipped (memory still answers this run).
    fn keep(&self, token: Token, product: &str, locale: &'static str, entry: &Entry) -> bool {
        let name = Self::file_name(product, locale);
        let persist = !matches!(entry.kind, Kind::Failed | Kind::Unreadable);
        let text = persist
            .then(|| serde_json::to_vec(entry).ok())
            .flatten()
            .filter(|text| {
                let fits = text.len() as u64 <= MAX_PAGE_CACHE_BYTES;
                if !fits {
                    self.log
                        .line("epic store: the page is too large for the cache");
                }
                fits
            });
        let staged = text.map(|text| self.stage(&name, &text));
        let too_full = matches!(staged, Some(Err(PlainDirError::TooMany)));
        let draft = staged.and_then(Result::ok);
        self.publish_file(token, draft, &name, || {
            self.memorize(product, locale, entry, too_full)
        })
    }

    /// Runs `remember` and renames `draft` (when there is one) over `name`, under the switch's
    /// lock and only when the switch was not turned since `token`; false when it was (nothing
    /// run). The draft is written before; the lock trims' deletions take is taken before the
    /// switch's (`cache.rs`), so under the switch's lock only the memory and the rename run:
    /// a turn never waits for the disk's writing, a trim's deletion or a draft's removal
    /// (Codex review 3). The log line of a failed rename, the draft's removal and the trim
    /// that may follow come after both locks.
    fn publish_file(
        &self,
        token: Token,
        mut draft: Option<Draft>,
        name: &str,
        remember: impl FnOnce(),
    ) -> bool {
        let placed = {
            let renames = draft
                .as_ref()
                .and(self.cache.as_ref())
                .map(JsonCache::renames);
            self.switch.publish(token, || {
                remember();
                draft
                    .as_mut()
                    .zip(renames.as_ref())
                    .map(|(draft, renames)| renames.place(draft, name))
            })
        };
        drop(draft);
        match placed {
            None => false,
            Some(renamed) => {
                self.after_rename(renamed);
                true
            }
        }
    }

    /// Writes a cache file (true when it was written).
    fn write(&self, name: &str, bytes: &[u8]) -> bool {
        let Some(cache) = self.cache.as_ref() else {
            return false;
        };
        let Ok(mut draft) = self.stage(name, bytes) else {
            return false;
        };
        let renamed = cache.renames().place(&mut draft, name);
        drop(draft);
        let placed = renamed.is_ok();
        self.after_rename(Some(renamed));
        placed
    }

    /// The draft of a cache file, written (a folder too full for a new page is looked at
    /// again first, at most once a minute: `cache.rs`); a failure is logged. Without a cache:
    /// `plain_dir.not_found`.
    fn stage(&self, name: &str, bytes: &[u8]) -> Result<Draft, PlainDirError> {
        let cache = self.cache.as_ref().ok_or(PlainDirError::NotFound)?;
        cache.stage(name, bytes).inspect_err(|e| {
            self.log.line(&format!(
                "epic store: the cache could not be written: {}",
                e.key()
            ));
        })
    }

    /// After a rename (`None`: there was no draft), outside every lock: a failure logged, a
    /// success counted for the trim.
    fn after_rename(&self, renamed: Option<Result<(), PlainDirError>>) {
        match renamed {
            Some(Ok(())) => self.after_write(),
            Some(Err(e)) => self.log.line(&format!(
                "epic store: the cache could not be written: {}",
                e.key()
            )),
            None => {}
        }
    }

    /// Every [`TRIM_EVERY`] writes, the cache is trimmed (never under the switch's lock).
    fn after_write(&self) {
        if self.writes.fetch_add(1, Ordering::AcqRel) % TRIM_EVERY == TRIM_EVERY - 1
            && let Some(cache) = self.cache.as_ref()
        {
            cache.trim();
        }
    }

    fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        self.cache.as_ref()?.read(name, max)
    }

    /// Runs `run` while no other call holds `key`; `rpc.cancelled` when `cancelled` says so
    /// while it waits.
    fn exclusive<T>(
        &self,
        key: String,
        cancelled: &dyn Fn() -> bool,
        run: impl FnOnce() -> Result<T, RpcError>,
    ) -> Result<T, RpcError> {
        let held = Arc::clone(lock(&self.asking).entry(key.clone()).or_default());
        let result = StoreData::hold(&held, cancelled).and_then(|_this_one| run());
        // Its own hold goes first: the map's is then the only one when nobody else asks.
        drop(held);
        let mut asking = lock(&self.asking);
        if asking.get(&key).is_some_and(|l| Arc::strong_count(l) == 1) {
            asking.remove(&key);
        }
        result
    }
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
pub(crate) mod tests;
