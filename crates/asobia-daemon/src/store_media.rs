//! The pictures stores publish at an address, downloaded by the daemon and given to the
//! window as local files: a queue of (owner, URL, kind, game), each owner with its own hosts.
//!
//! ```text
//! a store scan -> the copies' remote_assets are kept in the database
//!              -> Library::fetch_store_media(provider): the provider is the owner, its
//!                   wants are read from its installed copies at every pass
//! the daemon (later: Steam's CDN by appinfo) -> Library::queue_media(owner, wants): a daemon
//!                   owner's wants are held here, by game, and a pass is started
//!   one background pass per owner:
//!     the kinds the media plan downloads (cover, icon, logo, hero), in its order
//!       URL checked against the owner's hosts
//!       in the cache?  no  -> download (at most 3 at once), checked by its bytes
//! the window's listing and page -> media_plan: StoreMedia::picture (a copy's address) or
//!                   StoreMedia::queued_picture (a daemon owner's): the file when it is in
//!                   the cache, else nothing
//! ```
//!
//! **Owners and their hosts.** Every picture belongs to an owner, and only the owner's hosts
//! are ever asked. A provider is the owner of its copies' `remote_assets`, with the hosts its
//! plugin manifest names (`media_hosts`, given by [`StoreMedia::set_hosts`]). A daemon owner
//! is one whose pictures the daemon itself finds (not a provider's word): its hosts are fixed
//! in [`DAEMON_OWNERS`], and no manifest can name hosts for it or take its name: a provider of
//! that name gets no hosts, no pass after its scan and none of the daemon's pictures
//! ([`StoreMedia::picture`]). The policy of the cache, owner by owner, is written in
//! `docs/spec/store-media.md`.
//!
//! **A daemon owner's queue.** Its wants are held by game ([`StoreMedia::queue`]): naming a
//! game again replaces what it had, [`StoreMedia::forget`] lets go of it. A change of the
//! wants ends a running pass at its next picture and runs one more with the new ones, and
//! that pass builds the window's view again even when it downloads nothing (a URL already
//! in the cache, a game gone).
//!
//! **What may be asked.** A URL is requested only when it is `https:` on a
//! host of its owner (`asobia_net::HttpsUrl` makes nothing else, and refuses a port, a user
//! part and an address whatever the list holds), at most [`MAX_WANTS_PER_GAME`] per game in a
//! daemon owner's queue and per copy of a provider, and only the kinds the media plan downloads (`media_plan.rs`: cover, icon, logo,
//! hero; never the header). An owner with no hosts gets no request. The network switch is the
//! one of the trailers and store pictures (`trailers.download`): the fetcher is the gated
//! one, and nothing starts while it is off. Pictures already in the cache show either way.
//!
//! **How a picture is kept.** By the loader of `game.media`
//! (`trailers/pictures.rs`, in the folder `cache/store-media/<owner>/`):
//! only JPEG or PNG by their bytes and their end (a WebP is refused: the
//! window's Qt has no WebP plugin, so it would draw nothing), at most 8 MiB, one
//! file per URL, no link in the folder, the oldest files go past 256 MiB, a
//! failed picture is not asked again for a minute. The window never sees
//! a URL and never goes to the network.
//!
//! **Fair to the network and to the player.** Three downloads at once for the whole
//! library, in the media plan's order (covers, icons, logos, heroes), and one pass at a time
//! per owner: a scan that comes while a pass runs asks for one more pass after it, not for a
//! second thread. Before every picture a worker asks whether it may: the network switch is
//! on, the daemon is not stopping, and **no game is running** (a download never competes
//! with a game). A switch turned off, or a game started, ends a running pass at the next
//! picture.
//!
//! **Budgets.** A pass takes at most [`PASS_REQUESTS`] requests and [`PASS_BYTES`] new
//! bytes, both counted (and the bytes reserved, at the largest a picture may be) right
//! before a real request goes out, after the cache, the failures' waits and the wait for a
//! place and the preparing of its file are behind it: a picture that is not asked for, or
//! that a fault of this computer stops first, costs nothing. A request's reservation is
//! given back, down to the file's real size, when it ends. A request that does not fit only
//! because other requests are still out is not refused for good: it goes back in the line
//! (without a place held) until they have given their reservations back; the pass is over
//! only when what has already come leaves no room. The verdict and the reservation are one
//! step under one lock, so the limits are never passed. A pass that spent its budget with
//! pictures left goes on like an interrupted one (below), not at the next scan.
//!
//! **A set that does not fit the cache.** One URL named as two kinds is the kind the media
//! plan asks for first (a cover before a hero). Covers and icons are pinned (the cache's trim
//! never takes them); logos and then heroes are pinned only while they fit beside them (those
//! still to come counted at the largest size, but not one that waits out a failure: it will
//! not be asked in this pass), the others can be evicted, so a new game's cover has room as
//! long as the covers and icons themselves fit. Past half the cache no logo
//! or hero is downloaded, past all of it nothing is. The trim runs whenever the pinned set
//! changes, also when there is nothing to fetch.
//!
//! **Interrupted.** A pass that stops because the switch went off, a game started or its
//! budget ran out is remembered; [`StoreMedia::take_resumable`] gives its owner back once pictures may be asked
//! for again (the live watch asks at every poll), so it does not wait for the next scan. A
//! daemon owner's wants are still held then; a provider's are read again from its copies.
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
use asobia_saves::GameKey;

use crate::log::Log;
use crate::media_plan::{self, Download, Pin};
use crate::trailers::pictures::{PictureCaps, Pictures};
use crate::trailers::switch::Switch;

/// Downloads at once, for all owners together.
pub const WORKERS: usize = 3;

/// The most requests, and the most new bytes, one pass of one owner takes.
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

/// The most pictures a daemon owner holds of one game, and the most the library takes of one
/// copy of a provider (two copies of a game may name twice as many).
pub const MAX_WANTS_PER_GAME: usize = 8;

/// The most games a daemon owner holds wants for: past it, the game queued longest ago goes.
pub const MAX_QUEUED_GAMES: usize = 4096;

/// The daemon owner of the pictures on Steam's public CDN: found by the daemon (appinfo's
/// art, the store's lookups), not by a plugin.
pub const STEAM_STORE_OWNER: &str = "steam-store";

/// The only hosts [`STEAM_STORE_OWNER`]'s pictures may come from.
pub const STEAM_STORE_HOSTS: &[&str] = &[
    "shared.akamai.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
];

/// The owners whose pictures the daemon finds itself, with their fixed hosts. A provider of
/// one of these names gets no hosts of its own ([`StoreMedia::set_hosts`]).
pub const DAEMON_OWNERS: &[(&str, &[&str])] = &[(STEAM_STORE_OWNER, STEAM_STORE_HOSTS)];

/// The fixed hosts of a daemon owner; `None` for any other name.
pub fn daemon_owner_hosts(owner: &str) -> Option<&'static [&'static str]> {
    DAEMON_OWNERS
        .iter()
        .find(|(name, _)| *name == owner)
        .map(|(_, hosts)| *hosts)
}

/// The longest address kept (`asobia_net::MAX_URL_CHARS` is the limit of a request).
pub const MAX_URL_CHARS: usize = 2048;

/// The number the loader puts first in a file's name (`<n>-<hash of the URL>.jpg`): a
/// store's pictures are named by their URL alone, so one URL is one file whichever
/// copies name it.
const FILE_NUMBER: u32 = 1;

/// One picture an owner wants downloaded: what it is for, its address (the owner's word,
/// checked against the owner's hosts before anything is asked) and the game, by its key in
/// the library.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    pub kind: AssetKind,
    pub url: String,
    pub game: String,
}

impl Want {
    /// A copy's picture, for the game the copy belongs to.
    pub fn of_asset(game: &str, asset: &RemoteAsset) -> Self {
        Self {
            kind: asset.kind,
            url: asset.url.clone(),
            game: game.to_owned(),
        }
    }
}

/// What a daemon owner was last asked to download, by game.
#[derive(Default)]
struct Queue {
    /// Each game's wants, and the turn it was last named at: a pass goes by the turns, and
    /// past [`MAX_QUEUED_GAMES`] the game named longest ago goes first.
    games: HashMap<String, (u64, Vec<Want>)>,
    /// The turn the next game named gets.
    turn: u64,
    /// One more at every change of the wants: a pass that sees it move ends at its next
    /// picture, and the pass after it reads the new wants.
    generation: u64,
    /// The wants changed since a pass last read them: what the window shows may have
    /// changed (a URL already in the cache, a game gone), so that pass builds the view again
    /// even when it downloads nothing.
    unread: bool,
}

impl Queue {
    /// The wants, game by game in the order of their turns.
    fn wants(&self) -> Vec<Want> {
        let mut games: Vec<&(u64, Vec<Want>)> = self.games.values().collect();
        games.sort_by_key(|(turn, _)| *turn);
        games
            .into_iter()
            .flat_map(|(_, wants)| wants.iter().cloned())
            .collect()
    }
}

/// Wants by game, in the order the games are first named: a want whose game is no game key of
/// the library (`GameKey`) is dropped, as is one whose address is over [`MAX_URL_CHARS`] or
/// that repeats one of its game's; at most [`MAX_WANTS_PER_GAME`] of a game are kept. A game
/// named only by wants that are dropped is still named, with none.
fn by_game(wants: Vec<Want>) -> Vec<(String, Vec<Want>)> {
    let mut by_game: Vec<(String, Vec<Want>)> = Vec::new();
    let mut at_game: HashMap<String, usize> = HashMap::new();
    for want in wants {
        // A key the library could not have names no game.
        if GameKey::new(want.game.as_str()).is_err() {
            continue;
        }
        let at = match at_game.get(&want.game) {
            Some(&at) => at,
            None => {
                at_game.insert(want.game.clone(), by_game.len());
                by_game.push((want.game.clone(), Vec::new()));
                by_game.len() - 1
            }
        };
        let list = &mut by_game[at].1;
        // An address longer than a request may carry is never asked: it is not held
        // either (its game is still named, so what it had before goes). A repeat takes
        // no place of another picture.
        if want.url.len() <= MAX_URL_CHARS
            && list.len() < MAX_WANTS_PER_GAME
            && !list.contains(&want)
        {
            list.push(want);
        }
    }
    by_game
}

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
    /// The hosts each provider's manifest names (daemon owners' are fixed: [`DAEMON_OWNERS`]).
    hosts: Mutex<HashMap<String, Vec<String>>>,
    /// What each daemon owner was last asked to download ([`StoreMedia::queue`]).
    queues: Mutex<HashMap<String, Queue>>,
    loaders: Mutex<HashMap<String, Arc<Pictures>>>,
    /// Owners with a pass running, and whether another was asked meanwhile.
    passes: Mutex<HashMap<String, bool>>,
    announce: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    /// Downloads running now, for [`WORKERS`] across owners.
    active: AtomicUsize,
    /// Owners whose pass stopped for the switch or for a game (see the module docs).
    interrupted: Mutex<HashSet<String>>,
    /// The limits of one pass (tests make them small).
    pass_requests: usize,
    pass_bytes: u64,
    /// The workers one pass starts (tests make it one, for a fixed order).
    pass_workers: usize,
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
            queues: Mutex::new(HashMap::new()),
            loaders: Mutex::new(HashMap::new()),
            passes: Mutex::new(HashMap::new()),
            announce: Mutex::new(None),
            active: AtomicUsize::new(0),
            interrupted: Mutex::new(HashSet::new()),
            pass_requests: PASS_REQUESTS,
            pass_bytes: PASS_BYTES,
            pass_workers: WORKERS,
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

    /// One worker per pass (tests: the requests go out in the order they are handed out).
    #[cfg(test)]
    pub fn with_one_worker(mut self) -> Self {
        self.pass_workers = 1;
        self
    }

    /// The hosts `provider`'s pictures may come from: its manifest's
    /// `media_hosts` (`PluginManifest::media_hosts`). A provider that has a daemon owner's
    /// name gets none: that owner's hosts are the daemon's, not a manifest's.
    pub fn set_hosts(&self, provider: &str, hosts: Vec<String>) {
        if daemon_owner_hosts(provider).is_some() {
            self.log.line(&format!(
                "store media: {provider} is a daemon owner, its hosts are not a plugin's"
            ));
            return;
        }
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

    /// Holds `wants` for a daemon owner: each game they name replaces what that game had
    /// before (a game named only by wants that are dropped here is no longer held), the
    /// others stay. A want is dropped when its game is no game key of the library
    /// (`GameKey`), when its address is over [`MAX_URL_CHARS`], or when it repeats one of its
    /// game's; at most [`MAX_WANTS_PER_GAME`] of a game are kept, and at most
    /// [`MAX_QUEUED_GAMES`] games (the game named longest ago goes first).
    ///
    /// `None`, and nothing held, for an owner that is not a daemon owner (a provider's wants
    /// are its copies'); else whether the wants changed. A change while the owner's pass
    /// runs ends that pass at its next picture and runs one more with the new wants.
    ///
    /// Every pass looks at all the owner's wants in the cache, so a producer queues what one
    /// scan found in one call, not game by game.
    pub fn queue(&self, owner: &str, wants: Vec<Want>) -> Option<bool> {
        daemon_owner_hosts(owner)?;
        Some(self.change_queue(owner, by_game(wants), None))
    }

    /// [`StoreMedia::queue`] in place of everything the owner held: a held game `wants` do
    /// not name keeps what it had only when `keep` says so, else it goes. One change, so at
    /// most one pass (a producer that saw its whole world: one Steam scan, `steam_art.rs`).
    pub fn replace(
        &self,
        owner: &str,
        wants: Vec<Want>,
        keep: &dyn Fn(&str) -> bool,
    ) -> Option<bool> {
        daemon_owner_hosts(owner)?;
        Some(self.change_queue(owner, by_game(wants), Some(keep)))
    }

    /// Lets go of what a daemon owner holds for `games`: `None` for an owner that is not a
    /// daemon owner, else whether anything was held (see [`StoreMedia::queue`]).
    pub fn forget(&self, owner: &str, games: &[&str]) -> Option<bool> {
        daemon_owner_hosts(owner)?;
        let by_game = games
            .iter()
            .map(|g| ((*g).to_owned(), Vec::new()))
            .collect();
        Some(self.change_queue(owner, by_game, None))
    }

    /// Puts each game's new wants in place of its old ones (none: the game goes); with
    /// `keep`, a held game not named goes too unless `keep` says so. Whether anything changed.
    fn change_queue(
        &self,
        owner: &str,
        by_game: Vec<(String, Vec<Want>)>,
        keep: Option<&dyn Fn(&str) -> bool>,
    ) -> bool {
        let changed = {
            let mut queues = lock(&self.queues);
            let queue = queues.entry(owner.to_owned()).or_default();
            let mut changed = false;
            if let Some(keep) = keep {
                let named: HashSet<&str> = by_game.iter().map(|(g, _)| g.as_str()).collect();
                let before = queue.games.len();
                queue
                    .games
                    .retain(|game, _| named.contains(game.as_str()) || keep(game));
                changed |= queue.games.len() != before;
            }
            for (game, list) in by_game {
                queue.turn += 1;
                let turn = queue.turn;
                if list.is_empty() {
                    changed |= queue.games.remove(&game).is_some();
                    continue;
                }
                match queue.games.get_mut(&game) {
                    // Named again: its turn is now, whether or not its wants changed.
                    Some(held) => {
                        held.0 = turn;
                        if held.1 != list {
                            held.1 = list;
                            changed = true;
                        }
                    }
                    None => {
                        queue.games.insert(game, (turn, list));
                        changed = true;
                    }
                }
            }
            if queue.games.len() > MAX_QUEUED_GAMES {
                let mut by_turn: Vec<(u64, String)> = queue
                    .games
                    .iter()
                    .map(|(game, (turn, _))| (*turn, game.clone()))
                    .collect();
                by_turn.sort_unstable();
                let over = queue.games.len() - MAX_QUEUED_GAMES;
                for (_, oldest) in by_turn.into_iter().take(over) {
                    queue.games.remove(&oldest);
                }
                changed = true;
            }
            if changed {
                queue.generation = queue.generation.wrapping_add(1);
                queue.unread = true;
            }
            changed
        };
        // Outside the queues' lock: a running pass ends at its next picture (the generation
        // moved) and runs once more, with the new wants.
        if changed && let Some(again) = lock(&self.passes).get_mut(owner) {
            *again = true;
        }
        changed
    }

    /// What a daemon owner holds, game by game in the order they were last named; empty for
    /// any other owner.
    pub fn queued(&self, owner: &str) -> Vec<Want> {
        lock(&self.queues)
            .get(owner)
            .map(Queue::wants)
            .unwrap_or_default()
    }

    /// [`StoreMedia::queued`] for a pass, and whether the wants changed since a pass last
    /// read them (the pass builds the view again then, also with nothing downloaded).
    pub fn queued_for_pass(&self, owner: &str) -> (Vec<Want>, bool) {
        let mut queues = lock(&self.queues);
        let Some(queue) = queues.get_mut(owner) else {
            return (Vec::new(), false);
        };
        let unread = std::mem::take(&mut queue.unread);
        (queue.wants(), unread)
    }

    /// How many times a daemon owner's wants changed; `None` for an owner with no queue.
    fn queue_generation(&self, owner: &str) -> Option<u64> {
        lock(&self.queues).get(owner).map(|q| q.generation)
    }

    /// Whether `owner` is one whose wants are held here ([`StoreMedia::queue`]) rather than
    /// read from a provider's copies.
    pub fn is_daemon_owner(owner: &str) -> bool {
        daemon_owner_hosts(owner).is_some()
    }

    /// Remembers that `owner`'s pictures were not all asked for, to be resumed.
    pub fn mark_interrupted(&self, owner: &str) {
        lock(&self.interrupted).insert(owner.to_owned());
    }

    /// The owners whose pass was interrupted, once pictures may be asked for again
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

    /// The local file of the first of `assets` of `kind` (one copy's pictures, owned by its
    /// provider), when it is in the cache now: a plain file that begins and ends as its
    /// format does (`Pictures::cached`). Never touches the network. Nothing for a provider
    /// with a daemon owner's name: that owner's cache is the daemon's, not a copy's.
    pub fn picture(
        &self,
        provider: &str,
        assets: &[RemoteAsset],
        kind: AssetKind,
    ) -> Option<String> {
        if Self::is_daemon_owner(provider) {
            return None;
        }
        let urls = assets
            .iter()
            .take(MAX_WANTS_PER_GAME)
            .filter(|a| a.kind == kind)
            .map(|a| a.url.as_str());
        self.cached_of(provider, urls)
    }

    /// The local file of the first picture of `kind` a daemon owner holds for `game`, the
    /// owners in the order of [`DAEMON_OWNERS`], when it is in the cache now. Never touches
    /// the network.
    pub fn queued_picture(&self, game: &str, kind: AssetKind) -> Option<String> {
        DAEMON_OWNERS.iter().find_map(|(owner, _)| {
            let urls: Vec<String> = {
                let queues = lock(&self.queues);
                let (_, wants) = queues.get(*owner)?.games.get(game)?;
                wants
                    .iter()
                    .filter(|w| w.kind == kind)
                    .map(|w| w.url.clone())
                    .collect()
            };
            self.cached_of(owner, urls.iter().map(String::as_str))
        })
    }

    /// The local file of the first of `urls` that is on `owner`'s hosts and in its cache.
    fn cached_of<'u>(&self, owner: &str, urls: impl Iterator<Item = &'u str>) -> Option<String> {
        let loader = self.loader(owner)?;
        let hosts = self.hosts_of(owner);
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        urls.into_iter().find_map(|url| {
            let url = checked_url(url, &hosts)?;
            let path = loader.cached(FILE_NUMBER, &url, MediaSize::Full)?;
            path.to_str().map(str::to_owned)
        })
    }

    /// Downloads what `wants` list and the cache lacks, for `owner`; the number of changes
    /// to the cache, the pictures newly kept and the files the trim took away (not 0: what
    /// the window shows may have changed). Blocks until done: run it on a thread of
    /// its own ([`StoreMedia::begin`]).
    ///
    /// `wants` come capped by whoever made them: [`MAX_WANTS_PER_GAME`] per game in a daemon
    /// owner's queue ([`StoreMedia::queue`]), as many per copy of a provider (the library's
    /// list, and the database's own cut of `remote_assets`), so two copies of one game both
    /// have theirs looked at.
    pub fn fetch(&self, owner: &str, wants: &[Want]) -> usize {
        self.fetch_with_progress(owner, wants, &|| {})
    }

    /// [`StoreMedia::fetch`], calling `progress` after each picture newly kept, from the
    /// worker that kept it, with no download place held (the library builds the view again
    /// there, so a long pass shows its first pictures before it ends).
    pub fn fetch_with_progress(
        &self,
        owner: &str,
        wants: &[Want],
        progress: &(dyn Fn() + Sync),
    ) -> usize {
        if !self.allowed() {
            if !wants.is_empty() {
                self.mark_interrupted(owner);
            }
            return 0;
        }
        let Some(loader) = self.loader(owner) else {
            return 0;
        };
        let hosts = self.hosts_of(owner);
        let hosts: Vec<&str> = hosts.iter().map(String::as_str).collect();
        let cache = self.caps.cache_bytes;
        let reserve_each = self.caps.full_bytes;

        // One URL, one role: the kind of the lowest rank any copy names it as (a cover
        // before a hero). Kinds the media plan does not download are left out.
        let mut roles: Vec<(HttpsUrl, Download)> = Vec::new();
        let mut at_url: HashMap<String, usize> = HashMap::new();
        for want in wants {
            let Some(download) = media_plan::download_of(want.kind) else {
                continue;
            };
            let Some(url) = checked_url(&want.url, &hosts) else {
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
        // What is there, what is missing, and what the trim must leave alone.
        let mut pinned = HashSet::new();
        let mut set_bytes = 0u64;
        // Missing pictures, and how many of them are pinned always and may be asked for
        // in this pass (one that waits out a failure is not: it holds no room).
        let mut missing: Vec<(HttpsUrl, Download)> = Vec::new();
        let mut missing_always = 0u64;
        let mut cached_while_fits: Vec<(String, u64, u8)> = Vec::new();
        for (url, download) in roles {
            let stem = Pictures::stem(FILE_NUMBER, &url);
            let len = loader.cached_len(FILE_NUMBER, &url, MediaSize::Full);
            match (download.pin, len) {
                (Pin::Always, Some(len)) => {
                    pinned.insert(stem);
                    set_bytes = set_bytes.saturating_add(len);
                }
                (Pin::Always, None) => {
                    pinned.insert(stem);
                    if !loader.is_failing(FILE_NUMBER, &url, MediaSize::Full) {
                        missing_always += 1;
                    }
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

        let limits = Limits {
            requests: self.pass_requests,
            bytes: self.pass_bytes,
            reserve: self.caps.full_bytes,
            cache,
        };
        let budget = Mutex::new(Budget {
            requests: 0,
            taken: 0,
            in_flight: 0,
            set_bytes,
        });
        // A daemon owner's wants that change meanwhile end the pass: the next one has them.
        let generation = self.queue_generation(owner);
        let stale = || self.queue_generation(owner) != generation;
        // A budget that ran out, or a switch or a game, ends the pass for every worker.
        let over = AtomicBool::new(false);
        // The budget ran out with pictures left: the pass goes on later (`take_resumable`).
        let spent = AtomicBool::new(false);
        // Whether a verdict ends the pass; it is marked so for every worker.
        let ends = |verdict: Verdict| match verdict {
            Verdict::Spent => {
                spent.store(true, Ordering::Release);
                over.store(true, Ordering::Release);
                true
            }
            Verdict::Full | Verdict::Stopped => {
                over.store(true, Ordering::Release);
                true
            }
            Verdict::Go | Verdict::Wait | Verdict::Skip => false,
        };
        let next = AtomicUsize::new(0);
        // Pictures that had to wait for room: they go back in the line.
        let again: Mutex<Vec<usize>> = Mutex::new(Vec::new());
        let kept = AtomicUsize::new(0);
        let worker = || {
            loop {
                if over.load(Ordering::Acquire) {
                    break;
                }
                if stale() {
                    over.store(true, Ordering::Release);
                    break;
                }
                let at = lock(&again)
                    .pop()
                    .unwrap_or_else(|| next.fetch_add(1, Ordering::AcqRel));
                let Some((url, download)) = work.get(at) else {
                    break;
                };
                if !self.allowed() {
                    self.mark_interrupted(owner);
                    over.store(true, Ordering::Release);
                    break;
                }
                // A look before a place is taken (the gate below decides for good).
                let verdict = lock(&budget).verdict(*download, &limits);
                if ends(verdict) {
                    break;
                }
                match verdict {
                    Verdict::Skip => continue,
                    Verdict::Wait => {
                        lock(&again).push(at);
                        std::thread::sleep(Duration::from_millis(20));
                        continue;
                    }
                    _ => {}
                }
                // Three at once across owners, not three per owner.
                let Some(place) = self.take_place() else {
                    break;
                };
                // Pinned before the file can exist: a neighbour's trim must not meet it
                // unpinned between its arrival and the pin.
                loader.pin_add(Pictures::stem(FILE_NUMBER, url));
                let reserved = std::cell::Cell::new(false);
                let refused = std::cell::Cell::new(None);
                // Asked right before the request, with the place ours and the file ready:
                // the switch and the games once more, then the budget, for good. The verdict
                // and the reservation are one step under the budget's lock, so two workers
                // cannot both take the last request or the last bytes.
                let gate = || {
                    if !self.allowed() {
                        self.mark_interrupted(owner);
                        refused.set(Some(Verdict::Stopped));
                        over.store(true, Ordering::Release);
                        return false;
                    }
                    let mut used = lock(&budget);
                    match used.verdict(*download, &limits) {
                        Verdict::Go => {
                            used.requests += 1;
                            used.in_flight = used.in_flight.saturating_add(limits.reserve);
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
                    FILE_NUMBER,
                    url,
                    MediaSize::Full,
                    false,
                    &|| self.allowed(),
                    &|| self.stopping.load(Ordering::Acquire),
                    &gate,
                );
                let len = match &got {
                    Ok(_) => loader
                        .cached_len(FILE_NUMBER, url, MediaSize::Full)
                        .unwrap_or(0),
                    Err(_) => 0,
                };
                if reserved.get() {
                    // The reservation is given back, and what really came is counted.
                    let mut used = lock(&budget);
                    used.in_flight = used.in_flight.saturating_sub(limits.reserve);
                    used.taken = used.taken.saturating_add(len);
                    used.set_bytes = used.set_bytes.saturating_add(len);
                }
                if got.is_ok() {
                    kept.fetch_add(1, Ordering::AcqRel);
                }
                // The place goes back before anything waits.
                drop(place);
                if got.is_ok() {
                    progress();
                }
                match refused.get() {
                    Some(verdict) if ends(verdict) => break,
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
            for _ in 0..self.pass_workers.min(work.len()) {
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
        // Spent with pictures left: the pass goes on at the next poll, not at the next scan
        // or queue (a pass that asked nothing has nothing to go on with).
        if spent.load(Ordering::Acquire) && lock(&budget).requests > 0 {
            self.mark_interrupted(owner);
        }
        self.log.line(&format!(
            "store media ({owner}): {kept} of {} pictures kept",
            work.len()
        ));
        kept + changed(&loader)
    }

    /// A place among the [`WORKERS`] downloads of all owners, waited for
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

    /// Starts a pass for `owner`: the pass to run, or `None` when one is running (it
    /// will run once more when it ends). The pass is given up when dropped, however it ends.
    pub fn begin(self: &Arc<Self>, owner: &str) -> Option<Pass> {
        let mut passes = lock(&self.passes);
        match passes.get_mut(owner) {
            Some(again) => {
                *again = true;
                None
            }
            None => {
                passes.insert(owner.to_owned(), false);
                Some(Pass {
                    media: Arc::clone(self),
                    owner: owner.to_owned(),
                    done: false,
                })
            }
        }
    }

    /// The hosts `owner`'s pictures may come from: a daemon owner's fixed ones, a provider's
    /// from its manifest.
    fn hosts_of(&self, owner: &str) -> Vec<String> {
        if let Some(hosts) = daemon_owner_hosts(owner) {
            return hosts.iter().map(|h| (*h).to_owned()).collect();
        }
        lock(&self.hosts).get(owner).cloned().unwrap_or_default()
    }

    /// The loader of an owner's folder; `None` for an owner that is not
    /// a plain folder name or has no hosts. The first time in a run, the WebP files an
    /// older daemon kept there are taken away (`Pictures::drop_old_webp`): also with the
    /// network off or the store not served, when no pass would ever trim the folder.
    fn loader(&self, owner: &str) -> Option<Arc<Pictures>> {
        if !is_owner_folder(owner) || self.hosts_of(owner).is_empty() {
            return None;
        }
        let mut created = false;
        let loader = {
            let mut loaders = lock(&self.loaders);
            let loader = loaders.entry(owner.to_owned()).or_insert_with(|| {
                created = true;
                let loader = Pictures::in_folder(
                    Arc::clone(&self.fetch),
                    &self.data_dir,
                    &["cache", "store-media", owner],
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
        // Outside the table's lock: another owner's loader does not wait for the disk.
        if created {
            loader.drop_old_webp();
        }
        Some(loader)
    }
}

/// The limits of one pass.
struct Limits {
    requests: usize,
    bytes: u64,
    /// What a request reserves of the bytes: the largest a picture may be.
    reserve: u64,
    /// The owner's cache.
    cache: u64,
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

impl Budget {
    /// What the budget says of one more request of `download`.
    fn verdict(&self, download: Download, limits: &Limits) -> Verdict {
        if self.requests >= limits.requests
            || self.taken.saturating_add(limits.reserve) > limits.bytes
        {
            Verdict::Spent
        } else if self.set_bytes >= limits.cache {
            Verdict::Full
        } else if !download.past_half_cache && self.set_bytes >= limits.cache / 2 {
            Verdict::Skip
        } else if self
            .taken
            .saturating_add(self.in_flight)
            .saturating_add(limits.reserve)
            > limits.bytes
        {
            // Room only if the requests still out give theirs back.
            Verdict::Wait
        } else {
            Verdict::Go
        }
    }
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
    /// The pass is over: its requests or bytes are spent (it goes on later).
    Spent,
    /// The pass is over: what has come fills the cache.
    Full,
    /// The pass is over: the switch or a game stopped it (remembered to be resumed).
    Stopped,
}

/// One of the [`WORKERS`] places, given back when dropped.
struct Place<'a>(&'a AtomicUsize);

impl Drop for Place<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// An owner's pass in progress ([`StoreMedia::begin`]). Dropping it, however the pass
/// ends (a panic included), lets the owner have a pass again.
pub struct Pass {
    media: Arc<StoreMedia>,
    owner: String,
    done: bool,
}

impl Pass {
    /// This pass ended: true when another was asked for meanwhile (run it), false when
    /// the owner is idle again.
    pub fn again(&mut self) -> bool {
        let mut passes = lock(&self.media.passes);
        match passes.get_mut(&self.owner) {
            Some(again) if *again => {
                *again = false;
                true
            }
            _ => {
                passes.remove(&self.owner);
                self.done = true;
                false
            }
        }
    }
}

impl Drop for Pass {
    fn drop(&mut self) {
        if !self.done {
            lock(&self.media.passes).remove(&self.owner);
        }
    }
}

/// An owner (a provider id or a daemon owner) that may name a folder: lower case letters,
/// digits, `-` and `_`, starting with a letter or digit, at most 32.
fn is_owner_folder(owner: &str) -> bool {
    owner.len() <= 32
        && owner
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        && owner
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
pub(crate) mod tests;
