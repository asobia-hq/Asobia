//! The pictures a store publishes at an address (`CopyRecord::remote_assets`),
//! downloaded by the daemon and given to the window as local files.
//!
//! ```text
//! a store scan -> the copies' remote_assets are kept in the database
//!              -> Library::fetch_store_media(provider): one background thread per provider
//!                   for every copy: cover and hero, covers first
//!                     URL checked against the provider's media_hosts (the manifest's word)
//!                     in the cache?  no  -> download (at most 3 at once), checked by its bytes
//! the window's listing -> StoreMedia::picture: the file when it is in the cache, else nothing
//! ```
//!
//! **What may be asked.** A URL is requested only when it is `https:` on a
//! host of the provider's `media_hosts` (`asobia_net::HttpsUrl` makes
//! nothing else, and refuses a port, a user part and an address whatever the
//! list holds), at most [`MAX_ASSETS_PER_COPY`] per copy and only the kinds
//! the window shows (cover, hero). A provider with no hosts gets no request. The
//! network switch is the one of the trailers and store pictures
//! (`trailers.download`): the fetcher is the gated one, and nothing starts
//! while it is off. Pictures already in the cache show either way.
//!
//! **How a picture is kept.** By the loader of `game.media`
//! (`trailers/pictures.rs`, in the folder `cache/store-media/<provider>/`):
//! only JPEG or PNG by their bytes and their end (a WebP is refused: the
//! window's Qt has no WebP plugin, so it would draw nothing), at most 8 MiB, one
//! file per URL, no link in the folder, the oldest files go past 256 MiB, a
//! failed picture is not asked again for a minute. The window never sees
//! a URL and never goes to the network.
//!
//! **Fair to the network and to the player.** Three downloads at once for the whole
//! library, covers before heroes, and one pass at a time per provider: a scan that
//! comes while a pass runs asks for one more pass after it, not for a second thread.
//! Before every picture a worker asks whether it may: the network switch is on, the
//! daemon is not stopping, and **no game is running** (a download never competes with a
//! game). A switch turned off, or a game started, ends a running pass at the next picture.
//!
//! **Budgets.** A pass takes at most [`PASS_REQUESTS`] requests and [`PASS_BYTES`] new
//! bytes, both counted (and the bytes reserved, at the largest a picture may be) right
//! before a real request goes out, after the cache, the failures' waits and the wait for a
//! place and the preparing of its file are behind it: a picture that is not asked for, or
//! that a fault of this computer stops first, costs nothing. A request's reservation is
//! given back, down to the file's real size, when it ends. A request that does not fit only
//! because other requests are still out is not refused for good: it goes back in the line
//! (without a place held) until they have given their reservations back; the pass is over
//! only when what has already come leaves no room.
//!
//! **A set that does not fit the cache.** One URL named as a cover by one copy and a hero by
//! another is a cover. Covers are pinned (the cache's trim never takes them); heroes are
//! pinned only while they fit beside the covers, the others can be evicted, so a new game's
//! cover always has room. Past half the cache no hero is downloaded, past all of it nothing
//! is. The trim runs whenever the pinned set changes, also when there is nothing to fetch.
//!
//! **Interrupted.** A pass that stops because the switch went off or a game started is
//! remembered; [`StoreMedia::take_resumable`] gives it back once pictures may be asked for
//! again (the live watch asks at every poll), so it does not wait for the next scan.
//!
//! **Failures.** A picture that failed waits ten minutes, then an hour, then a day, until
//! its URL changes (the file is named by the URL's hash) or the daemon restarts; the table
//! of failures gives up its oldest entry, one at a time, when it is full. A body that says
//! it is too large is refused before it is read, and a picture over 4096 pixels a side or
//! 16 million in all (by its own header) is never kept.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use asobia_api::{AssetKind, RemoteAsset};
use asobia_net::{Fetch, HttpsUrl};
use asobia_rpc::methods::tabs::MediaSize;

use crate::log::Log;
use crate::media_plan::{self, Download, Pin};
use crate::trailers::pictures::{PictureCaps, Pictures};
use crate::trailers::switch::Switch;

/// Downloads at once, for all providers together.
pub const WORKERS: usize = 3;

/// The most requests, and the most new bytes, one pass of one provider takes.
pub const PASS_REQUESTS: usize = 400;
pub const PASS_BYTES: u64 = 128 * 1024 * 1024;

/// How long a failed picture waits: after the first failure, the second, and every one after.
pub const FAIL_STEPS: [Duration; 3] = [
    Duration::from_secs(10 * 60),
    Duration::from_secs(60 * 60),
    Duration::from_secs(24 * 60 * 60),
];

/// The largest a stored picture may be once decoded, by its own header.
pub const MAX_SIDE: u32 = 4096;
pub const MAX_PIXELS: u64 = 16_000_000;

/// The most pictures taken of one copy (the provider's own cap is the same).
pub const MAX_ASSETS_PER_COPY: usize = 8;

/// The longest address kept (`asobia_net::MAX_URL_CHARS` is the limit of a request).
pub const MAX_URL_CHARS: usize = 2048;

/// The number the loader puts first in a file's name (`<n>-<hash of the URL>.jpg`): a
/// store's pictures are named by their URL alone, so one URL is one file whichever
/// copies name it.
const OWNER: u32 = 1;

/// What a pass downloads for one copy: its id in the store and its pictures.
pub type Job = (String, Vec<RemoteAsset>);

/// The store media of one daemon run.
pub struct StoreMedia {
    fetch: Arc<dyn Fetch>,
    data_dir: PathBuf,
    log: Arc<Log>,
    caps: PictureCaps,
    /// Whether the network switch is on.
    online: Arc<dyn Fn() -> bool + Send + Sync>,
    /// Whether a game runs now (`Launcher::busy`): nothing is downloaded meanwhile.
    busy: Mutex<Option<Arc<dyn Fn() -> bool + Send + Sync>>>,
    stopping: AtomicBool,
    /// The hosts each provider's manifest names.
    hosts: Mutex<HashMap<String, Vec<String>>>,
    loaders: Mutex<HashMap<String, Arc<Pictures>>>,
    /// Providers with a pass running, and whether another was asked meanwhile.
    passes: Mutex<HashMap<String, bool>>,
    announce: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Downloads running now, for [`WORKERS`] across providers.
    active: AtomicUsize,
    /// Providers whose pass stopped for the switch or for a game (see the module docs).
    interrupted: Mutex<HashSet<String>>,
    /// The limits of one pass (tests make them small).
    pass_requests: usize,
    pass_bytes: u64,
    /// The network switch the fetcher is behind: a picture is put in place only under its
    /// download's token (`trailers/switch.rs`).
    switch: Option<Arc<Switch>>,
}

impl StoreMedia {
    /// `fetch` must be the gated one (`Trailers::gated_fetch`), `online` the
    /// switch's state (`Trailers::downloads_on`).
    pub fn new(
        fetch: Arc<dyn Fetch>,
        data_dir: &std::path::Path,
        log: Arc<Log>,
        online: Arc<dyn Fn() -> bool + Send + Sync>,
    ) -> Self {
        let caps = PictureCaps {
            max_side: MAX_SIDE,
            max_pixels: MAX_PIXELS,
            ..PictureCaps::default()
        };
        Self::with_caps(fetch, data_dir, log, online, caps)
    }

    pub fn with_caps(
        fetch: Arc<dyn Fetch>,
        data_dir: &std::path::Path,
        log: Arc<Log>,
        online: Arc<dyn Fn() -> bool + Send + Sync>,
        caps: PictureCaps,
    ) -> Self {
        Self {
            fetch,
            data_dir: data_dir.to_path_buf(),
            log,
            caps,
            online,
            busy: Mutex::new(None),
            stopping: AtomicBool::new(false),
            hosts: Mutex::new(HashMap::new()),
            loaders: Mutex::new(HashMap::new()),
            passes: Mutex::new(HashMap::new()),
            announce: Mutex::new(None),
            active: AtomicUsize::new(0),
            interrupted: Mutex::new(HashSet::new()),
            pass_requests: PASS_REQUESTS,
            pass_bytes: PASS_BYTES,
            switch: None,
        }
    }

    /// The network switch the fetcher is behind (`Trailers::switch`).
    pub fn with_switch(mut self, switch: Arc<Switch>) -> Self {
        self.switch = Some(switch);
        self
    }

    /// Smaller limits for one pass (tests).
    pub fn with_pass_limits(mut self, requests: usize, bytes: u64) -> Self {
        self.pass_requests = requests;
        self.pass_bytes = bytes;
        self
    }

    /// The hosts `provider`'s pictures may come from: its manifest's
    /// `media_hosts` (`PluginManifest::media_hosts`).
    pub fn set_hosts(&self, provider: &str, hosts: Vec<String>) {
        // An IPv4 address in any notation is no host (`HttpsUrl::new` refuses it too).
        let hosts = hosts
            .into_iter()
            .filter(|host| !asobia_net::is_ipv4_host(host))
            // The most hosts, counted after the filter: an address named first does not
            // take the place of a name named later.
            .take(asobia_plugin::MAX_MEDIA_HOSTS)
            .collect();
        lock(&self.hosts).insert(provider.to_owned(), hosts);
    }

    /// Remembers that `provider`'s pictures were not all asked for, to be resumed.
    pub fn mark_interrupted(&self, provider: &str) {
        lock(&self.interrupted).insert(provider.to_owned());
    }

    /// The providers whose pass was interrupted, once pictures may be asked for again
    /// (the switch on, no game, not stopping); empty before. Each is given once.
    pub fn take_resumable(&self) -> Vec<String> {
        if !self.allowed() {
            return Vec::new();
        }
        lock(&self.interrupted).drain().collect()
    }

    /// Tells whether a game runs now; while one does, no picture is requested.
    pub fn set_busy(&self, busy: Arc<dyn Fn() -> bool + Send + Sync>) {
        *lock(&self.busy) = Some(busy);
    }

    /// Whether a picture may be requested now: the switch is on, the daemon is not
    /// stopping and no game runs. Asked before every picture.
    fn allowed(&self) -> bool {
        if !(self.online)() || self.stopping.load(Ordering::Acquire) {
            return false;
        }
        let busy = lock(&self.busy).clone();
        !busy.is_some_and(|busy| busy())
    }

    /// What runs when a pass kept new pictures (the daemon tells the windows
    /// the library changed).
    pub fn set_announce(&self, announce: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.announce) = Some(announce);
    }

    /// No new download starts, and a waiting one gives up.
    pub fn shutdown(&self) {
        self.stopping.store(true, Ordering::Release);
    }

    pub(crate) fn announce(&self) {
        let announce = lock(&self.announce).clone();
        if let Some(announce) = announce {
            announce();
        }
    }

    /// The local file of the first of `assets` of `kind` (one copy's pictures), when
    /// it is in the cache now: a plain file that begins and ends as its
    /// format does (`Pictures::cached`). Never touches the network.
    pub fn picture(
        &self,
        provider: &str,
        assets: &[RemoteAsset],
        kind: AssetKind,
    ) -> Option<String> {
        let loader = self.loader(provider)?;
        let hosts = self.hosts_of(provider);
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        assets
            .iter()
            .take(MAX_ASSETS_PER_COPY)
            .filter(|a| a.kind == kind)
            .find_map(|a| {
                let url = checked_url(&a.url, &hosts)?;
                let path = loader.cached(OWNER, &url, MediaSize::Full)?;
                path.to_str().map(str::to_owned)
            })
    }

    /// Downloads what `jobs` list and the cache lacks, for `provider`; the number of changes
    /// to the cache, the pictures newly kept and the files the trim took away (not 0: what
    /// the window shows may have changed). Blocks until done: run it on a thread of
    /// its own ([`StoreMedia::begin`]).
    pub fn fetch(&self, provider: &str, jobs: &[Job]) -> usize {
        if !self.allowed() {
            if jobs.iter().any(|(_, assets)| !assets.is_empty()) {
                self.mark_interrupted(provider);
            }
            return 0;
        }
        let Some(loader) = self.loader(provider) else {
            return 0;
        };
        let hosts = self.hosts_of(provider);
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        let cache = self.caps.cache_bytes;
        let reserve_each = self.caps.full_bytes;

        // One URL, one role: the kind of the lowest rank any copy names it as (a cover
        // before a hero). Kinds the media plan does not download are left out.
        let mut roles: Vec<(HttpsUrl, Download)> = Vec::new();
        let mut at_url: HashMap<String, usize> = HashMap::new();
        for (_copy, assets) in jobs {
            for asset in assets.iter().take(MAX_ASSETS_PER_COPY) {
                let Some(download) = media_plan::download_of(asset.kind) else {
                    continue;
                };
                let Some(url) = checked_url(&asset.url, &hosts) else {
                    continue;
                };
                match at_url.get(url.as_str()) {
                    Some(&i) => {
                        if download.rank < roles[i].1.rank {
                            roles[i].1 = download;
                        }
                    }
                    None => {
                        at_url.insert(url.as_str().to_owned(), roles.len());
                        roles.push((url, download));
                    }
                }
            }
        }
        // What is there, what is missing, and what the trim must leave alone.
        let mut pinned = HashSet::new();
        let mut set_bytes = 0u64;
        // Missing pictures, and how many of them are pinned always.
        let mut missing: Vec<(HttpsUrl, Download)> = Vec::new();
        let mut missing_always = 0u64;
        let mut cached_while_fits: Vec<(String, u64, u8)> = Vec::new();
        for (url, download) in roles {
            let stem = Pictures::stem(OWNER, &url);
            let len = loader.cached_len(OWNER, &url, MediaSize::Full);
            match (download.pin, len) {
                (Pin::Always, Some(len)) => {
                    pinned.insert(stem);
                    set_bytes = set_bytes.saturating_add(len);
                }
                (Pin::Always, None) => {
                    pinned.insert(stem);
                    missing_always += 1;
                    missing.push((url, download));
                }
                (Pin::WhileFits, Some(len)) => cached_while_fits.push((stem, len, download.rank)),
                (Pin::WhileFits, None) => missing.push((url, download)),
            }
        }
        // The others stay while they fit beside the pictures pinned always, those still to
        // come counted at the largest a picture may be, in the order of the ranks; the rest
        // can make room.
        let mut room = set_bytes.saturating_add(reserve_each.saturating_mul(missing_always));
        cached_while_fits.sort_by_key(|(_, _, rank)| *rank);
        for (stem, len, _) in cached_while_fits {
            if room.saturating_add(len) <= cache {
                pinned.insert(stem);
                room = room.saturating_add(len);
                set_bytes = set_bytes.saturating_add(len);
            }
        }
        let evicted_before = loader.evicted();
        loader.pin(pinned);
        // The pinned set changed: the cache is trimmed to its size now, also when nothing
        // is to be fetched.
        loader.trim(None);
        // What the pass changed in the cache besides what it kept: files the trim took away
        // (the window may still hold the path of one).
        let changed = |loader: &Pictures| (loader.evicted() - evicted_before) as usize;
        // Asked for in the order of the ranks (a stable sort: within a kind, as listed).
        missing.sort_by_key(|(_, download)| download.rank);
        let work = missing;
        if work.is_empty() {
            return changed(&loader);
        }

        let reserve = self.caps.full_bytes;
        let budget = Mutex::new(Budget {
            requests: 0,
            taken: 0,
            in_flight: 0,
            set_bytes,
        });
        let verdict = |download: Download| {
            let used = lock(&budget);
            if used.requests >= self.pass_requests
                || used.taken.saturating_add(reserve) > self.pass_bytes
                || used.set_bytes >= cache
            {
                // What has come already leaves no room: over for everyone.
                Verdict::Done
            } else if !download.past_half_cache && used.set_bytes >= cache / 2 {
                Verdict::Skip
            } else if used
                .taken
                .saturating_add(used.in_flight)
                .saturating_add(reserve)
                > self.pass_bytes
            {
                // Room only if the requests still out give theirs back.
                Verdict::Wait
            } else {
                Verdict::Go
            }
        };
        // A budget that ran out, or a switch or a game, ends the pass for every worker.
        let over = AtomicBool::new(false);
        let next = AtomicUsize::new(0);
        // Pictures that had to wait for room: they go back in the line.
        let again: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let kept = AtomicUsize::new(0);
        let worker = || {
            loop {
                if over.load(Ordering::Acquire) {
                    break;
                }
                let at = lock(&again)
                    .pop()
                    .unwrap_or_else(|| next.fetch_add(1, Ordering::AcqRel));
                let Some((url, download)) = work.get(at) else {
                    break;
                };
                if !self.allowed() {
                    self.mark_interrupted(provider);
                    over.store(true, Ordering::Release);
                    break;
                }
                // A look before a place is taken (the gate below decides for good).
                match verdict(*download) {
                    Verdict::Done => {
                        over.store(true, Ordering::Release);
                        break;
                    }
                    Verdict::Skip => continue,
                    Verdict::Wait => {
                        lock(&again).push(at);
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    Verdict::Go => {}
                }
                // Three at once across providers, not three per provider.
                let Some(place) = self.take_place() else {
                    break;
                };
                // Pinned before the file can exist: a neighbour's trim must not meet it
                // unpinned between its arrival and the pin.
                loader.pin_add(Pictures::stem(OWNER, url));
                let reserved = std::cell::Cell::new(false);
                let refused = std::cell::Cell::new(None);
                // Asked right before the request, with the place ours and the file ready:
                // the switch and the games once more, then the budget, for good.
                let gate = || {
                    if !self.allowed() {
                        self.mark_interrupted(provider);
                        refused.set(Some(Verdict::Done));
                        over.store(true, Ordering::Release);
                        return false;
                    }
                    match verdict(*download) {
                        Verdict::Go => {
                            let mut used = lock(&budget);
                            used.requests += 1;
                            used.in_flight = used.in_flight.saturating_add(reserve);
                            reserved.set(true);
                            true
                        }
                        other => {
                            refused.set(Some(other));
                            false
                        }
                    }
                };
                let got = loader.get_with(
                    OWNER,
                    url,
                    MediaSize::Full,
                    false,
                    &|| self.allowed(),
                    &|| self.stopping.load(Ordering::Acquire),
                    &gate,
                );
                let len = match &got {
                    Ok(_) => loader.cached_len(OWNER, url, MediaSize::Full).unwrap_or(0),
                    Err(_) => 0,
                };
                if reserved.get() {
                    // The reservation is given back, and what really came is counted.
                    let mut used = lock(&budget);
                    used.in_flight = used.in_flight.saturating_sub(reserve);
                    used.taken = used.taken.saturating_add(len);
                    used.set_bytes = used.set_bytes.saturating_add(len);
                }
                if got.is_ok() {
                    kept.fetch_add(1, Ordering::AcqRel);
                }
                // The place goes back before anything waits.
                drop(place);
                match refused.get() {
                    Some(Verdict::Done) => {
                        over.store(true, Ordering::Release);
                        break;
                    }
                    Some(Verdict::Wait) => {
                        lock(&again).push(at);
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    _ => {}
                }
            }
        };
        std::thread::scope(|scope| {
            let mut started = 0;
            for _ in 0..WORKERS.min(work.len()) {
                // A thread that cannot start is not a panic: the others (or this one) do the work.
                let spawned = std::thread::Builder::new()
                    .name("store media download".into())
                    .spawn_scoped(scope, worker);
                if spawned.is_ok() {
                    started += 1;
                }
            }
            if started == 0 {
                worker();
            }
        });
        let kept = kept.load(Ordering::Acquire);
        self.log.line(&format!(
            "store media ({provider}): {kept} of {} pictures kept",
            work.len()
        ));
        kept + changed(&loader)
    }

    /// A place among the [`WORKERS`] downloads of all providers, waited for
    /// until the daemon stops (`None`). Given back when dropped, whatever ends the download.
    fn take_place(&self) -> Option<Place<'_>> {
        loop {
            let now = self.active.load(Ordering::Acquire);
            if now < WORKERS
                && self
                    .active
                    .compare_exchange(now, now + 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                return Some(Place(&self.active));
            }
            if self.stopping.load(Ordering::Acquire) {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Starts a pass for `provider`: the pass to run, or `None` when one is running (it
    /// will run once more when it ends). The pass is given up when dropped, however it ends.
    pub fn begin(self: &Arc<Self>, provider: &str) -> Option<Pass> {
        let mut passes = lock(&self.passes);
        match passes.get_mut(provider) {
            Some(again) => {
                *again = true;
                None
            }
            None => {
                passes.insert(provider.to_owned(), false);
                Some(Pass {
                    media: Arc::clone(self),
                    provider: provider.to_owned(),
                    done: false,
                })
            }
        }
    }

    fn hosts_of(&self, provider: &str) -> Vec<String> {
        lock(&self.hosts).get(provider).cloned().unwrap_or_default()
    }

    /// The loader of a provider's folder; `None` for a provider id that is not
    /// a plain folder name or has no media hosts. The first time in a run, the WebP files an
    /// older daemon kept there are taken away (`Pictures::drop_old_webp`): also with the
    /// network off or the store not served, when no pass would ever trim the folder.
    fn loader(&self, provider: &str) -> Option<Arc<Pictures>> {
        if !is_provider_folder(provider) || self.hosts_of(provider).is_empty() {
            return None;
        }
        let mut created = false;
        let loader = {
            let mut loaders = lock(&self.loaders);
            let loader = loaders.entry(provider.to_owned()).or_insert_with(|| {
                created = true;
                let loader = Pictures::in_folder(
                    Arc::clone(&self.fetch),
                    &self.data_dir,
                    &["cache", "store-media", provider],
                    self.caps,
                    Arc::clone(&self.log),
                )
                .with_failure_steps(&FAIL_STEPS);
                Arc::new(match &self.switch {
                    Some(switch) => loader.with_switch(Arc::clone(switch)),
                    None => loader,
                })
            });
            Arc::clone(loader)
        };
        // Outside the table's lock: another provider's loader does not wait for the disk.
        if created {
            loader.drop_old_webp();
        }
        Some(loader)
    }
}

/// What a pass has used so far, shared by its workers.
struct Budget {
    /// Requests that went out.
    requests: usize,
    /// New bytes that came.
    taken: u64,
    /// What the requests still out may yet bring, each at the largest a picture may be.
    in_flight: u64,
    /// The bytes of the pass's pinned set in the cache: what was there, and what came.
    set_bytes: u64,
}

/// Whether a thing held by a weak hand is busy: when the thing is gone (the daemon is
/// stopping) pictures are not asked for, as for a game running.
pub fn busy_when_gone<T>(held: &std::sync::Weak<T>, busy: impl Fn(&T) -> bool) -> bool {
    held.upgrade().is_none_or(|thing| busy(&thing))
}

/// What the budget says of one more request.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Verdict {
    /// Go ahead.
    Go,
    /// Not now: the room is only held by requests still out.
    Wait,
    /// Not this one (a kind the media plan stops at half the cache, past it).
    Skip,
    /// The pass is over: what has come leaves no room, or the requests are spent, or the
    /// switch or a game stopped it.
    Done,
}

/// One of the [`WORKERS`] places, given back when dropped.
struct Place<'a>(&'a AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// A provider's pass in progress ([`StoreMedia::begin`]). Dropping it, however the pass
/// ends (a panic included), lets the provider have a pass again.
pub struct Pass {
    media: Arc<StoreMedia>,
    provider: String,
    done: bool,
}

impl Pass {
    /// This pass ended: true when another was asked for meanwhile (run it), false when
    /// the provider is idle again.
    pub fn again(&mut self) -> bool {
        let mut passes = lock(&self.media.passes);
        match passes.get_mut(&self.provider) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                passes.remove(&self.provider);
                self.done = true;
                false
            }
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        if !self.done {
            lock(&self.media.passes).remove(&self.provider);
        }
    }
}

/// A provider id that may name a folder: lower case letters, digits, `-` and `_`,
/// starting with a letter or digit, at most 32.
fn is_provider_folder(provider: &str) -> bool {
    provider.len() <= 32
        && provider
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && provider
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

/// The URL as a request may carry it: at most [`MAX_URL_CHARS`] long, `https:`, on one of
/// `hosts`.
fn checked_url(url: &str, hosts: &[&str]) -> Option<HttpsUrl> {
    if url.len() > MAX_URL_CHARS {
        return None;
    }
    HttpsUrl::new(url, hosts)
}

fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

#[cfg(test)]
mod tests;
