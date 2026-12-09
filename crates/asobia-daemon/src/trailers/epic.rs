//! The Epic store's page of a game that has an Epic copy and no Steam copy: the About tab's
//! text and screenshots (`game.about`, `game.media`) and the page's logo (`game.get`), as
//! the Steam store gives them for a Steam game (`store/about.rs`).
//!
//! ```text
//! the copy's store page keys (CopyRecord::store_page: catalog namespace, item id, app name)
//!   -> the namespace's product: the store's map of namespaces to products
//!      cache/epic-store/productmapping.json, a day (a failure 10 minutes), else
//!      GET https://store-content-ipv4.ak.epicgames.com/api/content/productmapping
//!   -> the product's page in the window's language
//!      cache/epic-store/<product>-<locale>.json, 14 days (none 1 day, a failure 10 minutes), else
//!      GET https://store-content-ipv4.ak.epicgames.com/api/<locale>/content/products/<product>
//!   -> the page's `home` entry, read (page.rs), and only when it is about this copy's game
//!      (its item id or app name, when the page names one: one namespace may hold several games)
//! ```
//!
//! **The same rules as Steam's store data.** Requests go through the network switch
//! (`trailers.download`: off, only what is in the cache is given, nothing is asked), under a
//! rate limit of their own (a burst of 4, then one every 1.5 s), one request per thing asked
//! at a time, each body capped. Only `https` on the store's own hosts ([`API_HOST`] for the
//! JSON, [`page::PICTURE_HOST`] for the pictures). The store's API is not an official one:
//! any failure or unexpected shape is "nothing to show" for that part, never a broken page.
//! The store's GraphQL is behind a bot check and is never used.
//!
//! **Pictures** (`game.media`'s `s<n>`, the logo) are downloaded by the same loader as
//! Steam's (`pictures.rs`), into `cache/epic-media/`, with the size rule of the store media
//! (4096 pixels a side, 16 million in all). A thumbnail is the store's own resize of the
//! picture ([`page::thumb_url`]).
//!
//! **The logo** is given by `game.get` only when it is already in the cache, so the page
//! never waits for the network: when it is not, it is fetched in the background (the page,
//! then the picture) and the next opening of the page shows it. A picture whose own header
//! says it is about square is not a logo (some games' pages put a square icon there).
//!
//! **Logs** say what happened in machine words, never which game, product or address.

pub mod page;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use asobia_api::StorePageRef;
use asobia_net::{Fetch, HttpsUrl, NetError, RateLimit};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::{AboutText, MediaSize, ScreenshotRef};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::pictures::{PictureCaps, Pictures};
use super::store::media_list::PictureId;
use super::store::{StoreData, steam_language, unix_now, write_whole};
use crate::log::Log;
use crate::trust::plain_page_key;
use page::{Page, logo_shape_ok, page_of, thumb_url};

/// The host of the store's content API.
pub const API_HOST: &str = "store-content-ipv4.ak.epicgames.com";

/// The folder of the cache of answers, under the data folder.
pub const CACHE_FOLDER: [&str; 2] = ["cache", "epic-store"];
/// The folder of the pictures, under the data folder.
pub const PICTURE_FOLDER: [&str; 2] = ["cache", "epic-media"];

/// How long a map of products is used, and a failure to get one.
pub const FRESH_MAPPING: Duration = Duration::from_secs(24 * 3600);
/// How long a page is used; a product the store has no page of; a failure.
pub const FRESH_PAGE: Duration = Duration::from_secs(14 * 24 * 3600);
pub const FRESH_UNKNOWN: Duration = Duration::from_secs(24 * 3600);
pub const FRESH_FAILED: Duration = Duration::from_secs(10 * 60);

/// Requests to the store: a burst of 4, then one every 1.5 s (as Steam's store data).
pub const RATE_BURST: u32 = 4;
pub const RATE_EVERY: Duration = Duration::from_millis(1500);

/// The largest map of products read (some 70 KB in December 2026), and the most entries kept.
const MAX_MAPPING_BYTES: u64 = 1024 * 1024;
const MAX_MAPPING_ENTRIES: usize = 50_000;
/// The largest product page read (a few dozen kilobytes is usual, the largest seen some 160).
const MAX_PAGE_BYTES: u64 = 2 * 1024 * 1024;
/// The largest cache file of a page, written and read back: some 30 KiB of text, 30
/// picture URLs of at most 1 KiB and the logo's.
const MAX_PAGE_CACHE_BYTES: u64 = 128 * 1024;
/// The longest product name kept (66 seen).
const MAX_PRODUCT_CHARS: usize = 96;
/// The most pages kept in memory.
const MEMO_ENTRIES: usize = 512;
/// The version of the cache files; another one is ignored.
const CACHE_VERSION: u32 = 1;
/// The number the picture loader puts first in a file's name: one URL is one file.
const OWNER: u32 = 0;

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
            Kind::Failed => FRESH_FAILED,
        };
        fresh(self.v, self.fetched_at, keep, now)
    }
}

/// The map of namespaces to products, as kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mapping {
    v: u32,
    fetched_at: u64,
    ok: bool,
    #[serde(default)]
    map: BTreeMap<String, String>,
}

impl Mapping {
    fn fresh(&self, now: u64) -> bool {
        let keep = if self.ok { FRESH_MAPPING } else { FRESH_FAILED };
        fresh(self.v, self.fetched_at, keep, now)
    }

    fn failed() -> Self {
        Self {
            v: CACHE_VERSION,
            fetched_at: unix_now(),
            ok: false,
            map: BTreeMap::new(),
        }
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
        .collect();
    Some(map)
}

/// The Epic store's pages, for one daemon run.
pub struct EpicStore {
    /// Behind the network switch (`Trailers::gated_fetch`).
    fetch: Arc<dyn Fetch>,
    online: Arc<AtomicBool>,
    limit: RateLimit,
    /// `None`: no data folder (answers are kept in memory only, no pictures).
    dir: Option<PathBuf>,
    pictures: Option<Pictures>,
    mapping: Mutex<Option<Mapping>>,
    memo: Mutex<HashMap<(String, &'static str), Entry>>,
    /// One lock per thing asked: two asks make one request, a slow one holds up no other.
    asking: Mutex<HashMap<String, Arc<Mutex<()>>>>,
    /// The namespaces whose logo is being fetched in the background.
    logos: Mutex<HashSet<String>>,
    /// The language the window last asked in: the logo's page is the one in that language.
    last_locale: Mutex<&'static str>,
    log: Arc<Log>,
}

impl EpicStore {
    /// `fetch` must be the gated one, `online` the switch it is behind.
    pub fn new(
        fetch: Arc<dyn Fetch>,
        online: Arc<AtomicBool>,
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
            );
            // At start: the cache keeps its size, drafts of a dead run go.
            pictures.trim(None);
            pictures
        });
        Self {
            fetch,
            online,
            limit: RateLimit::new(RATE_BURST, RATE_EVERY),
            dir: data_dir.map(|d| d.join(CACHE_FOLDER[0]).join(CACHE_FOLDER[1])),
            pictures,
            mapping: Mutex::new(None),
            memo: Mutex::new(HashMap::new()),
            asking: Mutex::new(HashMap::new()),
            logos: Mutex::new(HashSet::new()),
            last_locale: Mutex::new("en-US"),
            log,
        }
    }

    fn online(&self) -> bool {
        self.online.load(Ordering::Acquire)
    }

    /// Whether an answer is kept: not a failure while the switch is off (the switch refused
    /// it, the store did not fail).
    fn keeps(&self, failed: bool) -> bool {
        !failed || self.online()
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
        *lock(&self.last_locale) = locale;
        let found = if self.online() {
            self.page_for(page, locale, true, cancelled)?
        } else {
            self.page_for(page, locale, false, cancelled).ok().flatten()
        };
        Ok(found.map_or_else(EpicAbout::default, |p| EpicAbout {
            screenshots: p.refs(),
            about: p.about,
        }))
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
        let Some(PictureId::Screenshot(n)) = PictureId::parse(id) else {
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
    /// own header says it is wider than tall); never waits for the network. When it is not,
    /// and the network is on, it is fetched in the background for the next ask.
    pub fn logo(self: &Arc<Self>, page: &StorePageRef) -> Option<String> {
        let pictures = self.pictures.as_ref()?;
        let locale = *lock(&self.last_locale);
        match self.page_for(page, locale, false, &|| false) {
            // Nothing on this game's page to show, or another game's page.
            Ok(None) => return None,
            Ok(Some(found)) => {
                // No logo, or one whose file name says it is square.
                let url = found.logo_url()?;
                if let Some(path) = pictures.cached(OWNER, &url, MediaSize::Full) {
                    let size = pictures.cached_size(OWNER, &url, MediaSize::Full);
                    return logo_shape_ok(size)
                        .then(|| path.to_str().map(str::to_owned))
                        .flatten();
                }
            }
            // Not in the cache (or a failure remembered): asked for below.
            Err(_) => {}
        }
        if self.online() {
            self.fetch_logo_later(page, locale);
        }
        None
    }

    /// The page, then its logo, on a thread of its own; one at a time per namespace.
    fn fetch_logo_later(self: &Arc<Self>, page: &StorePageRef, locale: &'static str) {
        if !lock(&self.logos).insert(page.namespace.clone()) {
            return;
        }
        let store = Arc::clone(self);
        let namespace = page.namespace.clone();
        let page = page.clone();
        let spawned = std::thread::Builder::new()
            .name("store page logo".into())
            .spawn(move || {
                let found = store.page_for(&page, locale, true, &|| false);
                if let (Ok(Some(found)), Some(pictures)) = (found, store.pictures.as_ref())
                    && let Some(url) = found.logo_url()
                {
                    let got = pictures.get(
                        OWNER,
                        &url,
                        MediaSize::Full,
                        false,
                        &|| store.online(),
                        &|| false,
                    );
                    store.log.line(if got.is_ok() {
                        "epic store: logo kept"
                    } else {
                        "epic store: logo not kept"
                    });
                }
                lock(&store.logos).remove(&page.namespace);
            });
        if spawned.is_err() {
            lock(&self.logos).remove(&namespace);
            self.log.line("epic store: the logo thread could not start");
        }
    }

    /// The page of the copy's game in `locale`: `Ok(None)` when the store has none, or the
    /// page is of another game. With `network` false only fresh answers in the cache are
    /// looked at, and a missing one is `net.unavailable`.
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
            Kind::Unknown => Ok(None),
            Kind::Page => Ok(entry.page.filter(|p| {
                p.is_for(
                    &page.namespace,
                    page.item_id.as_deref(),
                    page.app_name.as_deref(),
                )
            })),
        }
    }

    /// The product of a namespace, by the store's map (`Ok(None)`: the map does not name it).
    fn product_of(
        &self,
        namespace: &str,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, RpcError> {
        let mapping = self.mapping(network, cancelled)?;
        if !mapping.ok {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        Ok(mapping.map.get(namespace).cloned())
    }

    fn mapping(&self, network: bool, cancelled: &dyn Fn() -> bool) -> Result<Mapping, RpcError> {
        if let Some(mapping) = self.mapping_cached(unix_now()) {
            return Ok(mapping);
        }
        if !network {
            return Err(RpcError::new(codes::NET_UNAVAILABLE));
        }
        self.exclusive("mapping".to_owned(), cancelled, || {
            if let Some(mapping) = self.mapping_cached(unix_now()) {
                return Ok(mapping);
            }
            if !self.limit.try_take() {
                self.log.line("epic store: held back by the rate limit");
                return Err(RpcError::new(codes::NET_RATE_LIMITED));
            }
            let mapping = self.ask_mapping();
            if self.keeps(!mapping.ok) {
                *lock(&self.mapping) = Some(mapping.clone());
                if let Ok(text) = serde_json::to_vec(&mapping) {
                    self.write("productmapping.json", &text);
                }
            }
            Ok(mapping)
        })
    }

    fn mapping_cached(&self, now: u64) -> Option<Mapping> {
        if let Some(mapping) = lock(&self.mapping).as_ref().filter(|m| m.fresh(now)) {
            return Some(mapping.clone());
        }
        let bytes = self.read("productmapping.json", MAX_MAPPING_BYTES)?;
        let mapping: Mapping = serde_json::from_slice::<Mapping>(&bytes).ok()?.checked();
        if !mapping.fresh(now) {
            return None;
        }
        *lock(&self.mapping) = Some(mapping.clone());
        Some(mapping)
    }

    fn ask_mapping(&self) -> Mapping {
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
                Mapping {
                    v: CACHE_VERSION,
                    fetched_at: unix_now(),
                    ok: true,
                    map,
                }
            }
            Ok(None) => {
                self.log
                    .line("epic store: product map request failed: store.unreadable_answer");
                Mapping::failed()
            }
            Err(e) => {
                self.log.line(&format!(
                    "epic store: product map request failed: {}",
                    e.key()
                ));
                Mapping::failed()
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
            let entry = self.ask_page(product, locale);
            if self.keeps(entry.kind == Kind::Failed) {
                self.keep(product, locale, &entry);
            }
            Ok(entry)
        })
    }

    fn file_name(product: &str, locale: &str) -> String {
        format!("{product}-{locale}.json")
    }

    fn entry_cached(&self, product: &str, locale: &'static str, now: u64) -> Option<Entry> {
        let key = (product.to_owned(), locale);
        if let Some(entry) = lock(&self.memo).get(&key).filter(|e| e.fresh(now)) {
            return Some(entry.clone());
        }
        let bytes = self.read(&Self::file_name(product, locale), MAX_PAGE_CACHE_BYTES)?;
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        let entry = Entry {
            page: entry.page.map(Page::checked),
            ..entry
        };
        entry.fresh(now).then_some(entry)
    }

    fn ask_page(&self, product: &str, locale: &str) -> Entry {
        let raw = format!("https://{API_HOST}/api/{locale}/content/products/{product}");
        let body = HttpsUrl::new(&raw, &[API_HOST])
            .ok_or(NetError::RefusedUrl)
            .and_then(|url| self.fetch.get(&url, MAX_PAGE_BYTES));
        let body = match body {
            Ok(body) => body,
            // The store has no page of this product.
            Err(NetError::Status(404)) => {
                self.log.line("epic store: page fetched, none");
                return Entry::new(Kind::Unknown, None);
            }
            Err(e) => {
                self.log
                    .line(&format!("epic store: page request failed: {}", e.key()));
                return Entry::new(Kind::Failed, None);
            }
        };
        match page_of(&body, locale == "en-US") {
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
                    .line("epic store: page request failed: store.unreadable_answer");
                Entry::new(Kind::Failed, None)
            }
        }
    }

    /// Keeps the entry in memory and in its file (a file too large for reading back, or
    /// a cache that cannot be written, is skipped: memory still answers this run).
    fn keep(&self, product: &str, locale: &'static str, entry: &Entry) {
        {
            let mut memo = lock(&self.memo);
            if memo.len() >= MEMO_ENTRIES {
                memo.clear();
            }
            memo.insert((product.to_owned(), locale), entry.clone());
        }
        let Ok(text) = serde_json::to_vec(entry) else {
            return;
        };
        if text.len() as u64 > MAX_PAGE_CACHE_BYTES {
            self.log
                .line("epic store: the page is too large for the cache");
            return;
        }
        self.write(&Self::file_name(product, locale), &text);
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        let Some(dir) = self.dir.as_ref() else {
            return;
        };
        if write_whole(dir, name, bytes).is_err() {
            self.log.line("epic store: the cache could not be written");
        }
    }

    /// A cache file of at most `max` bytes, read whole; `None` when it is not there or larger.
    fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let path = self.dir.as_ref()?.join(name);
        // Never through a link: the cache folder is the daemon's own.
        let meta = std::fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() || asobia_platform::links::is_link(&meta) {
            return None;
        }
        let file = std::fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(&mut std::io::Read::take(file, max + 1), &mut bytes).ok()?;
        (bytes.len() as u64 <= max).then_some(bytes)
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
        let mut asking = lock(&self.asking);
        if asking.get(&key).is_some_and(|l| Arc::strong_count(l) == 2) {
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
