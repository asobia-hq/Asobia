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
//! only JPEG, PNG or WebP by their bytes and their end, at most 8 MiB, one
//! file per URL, no link in the folder, the oldest files go past 256 MiB, a
//! failed picture is not asked again for a minute. The window never sees
//! a URL and never goes to the network.
//!
//! **Fair to the network.** Three downloads at once for the whole library,
//! covers before heroes, and one pass at a time per provider: a scan that
//! comes while a pass runs asks for one more pass after it, not for a second
//! thread.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use asobia_api::{AssetKind, RemoteAsset};
use asobia_net::{Fetch, HttpsUrl};
use asobia_rpc::methods::tabs::MediaSize;

use crate::log::Log;
use crate::trailers::pictures::{PictureCaps, Pictures};

/// Downloads at once, for all providers together.
pub const WORKERS: usize = 3;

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
    stopping: AtomicBool,
    /// The hosts each provider's manifest names.
    hosts: Mutex<HashMap<String, Vec<String>>>,
    loaders: Mutex<HashMap<String, Arc<Pictures>>>,
    /// Providers with a pass running, and whether another was asked meanwhile.
    passes: Mutex<HashMap<String, bool>>,
    announce: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Downloads running now, for [`WORKERS`] across providers.
    active: AtomicUsize,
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
        Self::with_caps(fetch, data_dir, log, online, PictureCaps::default())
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
            stopping: AtomicBool::new(false),
            hosts: Mutex::new(HashMap::new()),
            loaders: Mutex::new(HashMap::new()),
            passes: Mutex::new(HashMap::new()),
            announce: Mutex::new(None),
            active: AtomicUsize::new(0),
        }
    }

    /// The hosts `provider`'s pictures may come from: its manifest's
    /// `media_hosts` (`PluginManifest::media_hosts`).
    pub fn set_hosts(&self, provider: &str, hosts: Vec<String>) {
        lock(&self.hosts).insert(provider.to_owned(), hosts);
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

    /// Downloads what `jobs` list and the cache lacks, for `provider`; the
    /// number of pictures newly kept. Blocks until done: run it on a thread of
    /// its own ([`StoreMedia::begin`]).
    pub fn fetch(&self, provider: &str, jobs: &[Job]) -> usize {
        if !(self.online)() || self.stopping.load(Ordering::Acquire) {
            return 0;
        }
        let Some(loader) = self.loader(provider) else {
            return 0;
        };
        let hosts = self.hosts_of(provider);
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        // Covers first (the card needs them at once), then heroes.
        let mut work: Vec<(HttpsUrl, AssetKind)> = Vec::new();
        let mut seen = HashSet::new();
        for (_copy, assets) in jobs {
            for asset in assets.iter().take(MAX_ASSETS_PER_COPY) {
                if !matches!(asset.kind, AssetKind::Cover | AssetKind::Hero) {
                    continue;
                }
                let Some(url) = checked_url(&asset.url, &hosts) else {
                    continue;
                };
                if loader.cached(OWNER, &url, MediaSize::Full).is_some()
                    || !seen.insert(url.as_str().to_owned())
                {
                    continue;
                }
                work.push((url, asset.kind));
            }
        }
        work.sort_by_key(|(_, kind)| *kind != AssetKind::Cover);
        if work.is_empty() {
            return 0;
        }
        let next = AtomicUsize::new(0);
        let kept = AtomicUsize::new(0);
        std::thread::scope(|scope| {
            for _ in 0..WORKERS.min(work.len()) {
                scope.spawn(|| {
                    loop {
                        let at = next.fetch_add(1, Ordering::AcqRel);
                        let Some((url, _)) = work.get(at) else {
                            break;
                        };
                        if !(self.online)() || self.stopping.load(Ordering::Acquire) {
                            break;
                        }
                        // Three at once across providers, not three per provider.
                        if !self.take_place() {
                            break;
                        }
                        let got = loader.get(
                            OWNER,
                            url,
                            MediaSize::Full,
                            false,
                            &|| (self.online)(),
                            &|| self.stopping.load(Ordering::Acquire),
                        );
                        self.active.fetch_sub(1, Ordering::AcqRel);
                        if got.is_ok() {
                            kept.fetch_add(1, Ordering::AcqRel);
                        }
                    }
                });
            }
        });
        let kept = kept.load(Ordering::Acquire);
        self.log.line(&format!(
            "store media ({provider}): {kept} of {} pictures kept",
            work.len()
        ));
        kept
    }

    /// A place among the [`WORKERS`] downloads of all providers, waited for
    /// until the daemon stops; false when it stops.
    fn take_place(&self) -> bool {
        loop {
            let now = self.active.load(Ordering::Acquire);
            if now < WORKERS
                && self
                    .active
                    .compare_exchange(now, now + 1, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
            {
                return true;
            }
            if self.stopping.load(Ordering::Acquire) {
                return false;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    /// Starts a pass for `provider`: true when the caller should run it, false
    /// when one is running (it will run once more when it ends).
    pub fn begin(&self, provider: &str) -> bool {
        let mut passes = lock(&self.passes);
        match passes.get_mut(provider) {
            Some(again) => {
                *again = true;
                false
            }
            None => {
                passes.insert(provider.to_owned(), false);
                true
            }
        }
    }

    /// A pass ended: true when another was asked meanwhile (run it), false when the
    /// provider is idle again.
    pub fn finish(&self, provider: &str) -> bool {
        let mut passes = lock(&self.passes);
        match passes.get_mut(provider) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                passes.remove(provider);
                false
            }
        }
    }

    fn hosts_of(&self, provider: &str) -> Vec<String> {
        lock(&self.hosts).get(provider).cloned().unwrap_or_default()
    }

    /// The loader of a provider's folder; `None` for a provider id that is not
    /// a plain folder name or has no media hosts.
    fn loader(&self, provider: &str) -> Option<Arc<Pictures>> {
        if !is_provider_folder(provider) || self.hosts_of(provider).is_empty() {
            return None;
        }
        let mut loaders = lock(&self.loaders);
        let loader = loaders.entry(provider.to_owned()).or_insert_with(|| {
            Arc::new(Pictures::in_folder(
                Arc::clone(&self.fetch),
                &self.data_dir,
                &["cache", "store-media", provider],
                self.caps,
                Arc::clone(&self.log),
            ))
        });
        Some(Arc::clone(loader))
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
