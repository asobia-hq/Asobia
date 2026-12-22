//! The library the daemon serves: what the stores' scans find goes into the
//! store, and the store becomes the list `library.list` pages through.
//!
//! ```text
//! a store provider's scan (Steam, Epic; in its own process or in the daemon; through LocalHost, read-only)
//!   -> sync_store: games, copies, accounts, the store's play time -> asobia.db
//!   -> Library::refresh: asobia.db -> View { version, games }
//!   -> library.list pages over the View
//! ```
//!
//! Which games are shown: every game of the database that has a playable
//! copy the last scan still saw; a game without any copy (added through
//! the command line, or brought back from the vault); and a game whose
//! copies are gone but that has snapshots (its saves are still there).
//! Hidden games stay in the view with `hidden: true`; the pages of
//! `library.list` leave them out unless asked (protocol 1.6). Tools, DLC
//! and redistributables never become games.
//!
//! Each game lists the store accounts that have it (`accounts.rs`). The
//! games added by hand (`manual.rs`) come with their program's icon and
//! its colour.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Duration, Instant};

use asobia_api::{
    AssetKind, CloudInfo, EntryKind, HealthState, HostApi, InstallState, LibraryProvider,
    LocalAsset, ProviderError, ScanRequest, StorePageRef, StoreUserId,
};
use asobia_provider_epic::EPIC_PROVIDER_ID;
use asobia_provider_steam::STEAM_PROVIDER_ID;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::library::{
    GameAccount, GameSummary, InstallBlock, LogoPosition, MAX_GAME_ACCOUNTS, PlayState, Protection,
};
use asobia_rpc::methods::saves::{SnapshotKind, SnapshotSummary};
use asobia_rpc::methods::tabs::{GameSessionsResult, PlaySession};
use asobia_rpc::methods::{GameId, SnapshotId};
use asobia_saves::{GameKey, SnapshotKind as ManifestKind};
use asobia_store::{Game, Reader, SnapshotRow, Store, StoreError, StoredCopy};
use jiff::Timestamp;

use crate::accounts::{AccountBook, account_secret, random_secret};
use crate::media_plan::{self, Source};
use crate::steam_art::ArtScan;
use crate::store_media::{MAX_WANTS_PER_GAME, StoreMedia, Want};
use crate::trailers::epic::EpicStore;

/// The name the window shows for a store, by provider id. A provider not
/// listed here shows its id (the window has words of its own for some).
fn store_name(provider: &str) -> Option<String> {
    match provider {
        STEAM_PROVIDER_ID => Some("Steam".to_owned()),
        EPIC_PROVIDER_ID => Some("Epic Games".to_owned()),
        _ => None,
    }
}

/// The key of a store's game: `<provider>-<id>` when the id is made of
/// lower case letters and digits only (Steam's `steam-730`), else the id
/// made readable (lower case, other characters as `-`, at most 40) and a
/// hash of the exact id, so two ids that differ only in case or
/// punctuation (Epic's `AppName`s may) never share a key:
/// `epic-fortnite-1a2b3c4d5e6f7a8b`. The key names the game's folder in
/// the vault, so it never changes for the same id.
pub fn store_game_key(provider: &str, id: &str) -> Option<GameKey> {
    let plain = !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
    if plain {
        return GameKey::new(format!("{provider}-{id}")).ok();
    }
    let readable: String = id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .take(40)
        .collect();
    let readable = readable.trim_matches('-');
    let hash = blake3::hash(id.as_bytes());
    let mut short = String::with_capacity(16);
    for byte in &hash.as_bytes()[..8] {
        short.push_str(&format!("{byte:02x}"));
    }
    let text = if readable.is_empty() {
        format!("{provider}-{short}")
    } else {
        format!("{provider}-{readable}-{short}")
    };
    GameKey::new(text).ok()
}

/// What `library.list` pages over. A new version whenever the games
/// change; cursors carry the version, so a listing that spans a change
/// expires instead of mixing two states.
#[derive(Debug, Default)]
pub struct View {
    pub version: u64,
    /// Sorted by id, so pages follow one stable order.
    pub games: Vec<GameSummary>,
}

/// The served library: the store, the current view and whether the first
/// scan is in.
pub struct Library {
    store: Store,
    /// Looks at each cover before it is sent (the host's rules: local,
    /// no links, a disk file).
    host: Arc<dyn HostApi>,
    view: RwLock<Arc<View>>,
    ready: Mutex<bool>,
    ready_changed: Condvar,
    /// The key of account keys (`accounts.rs`), read once.
    secret: std::sync::OnceLock<[u8; 32]>,
    /// The colours of games added by hand (`#rrggbb`, by game id), from the
    /// games file (`manual.rs`): their `seed_color`.
    seeds: RwLock<HashMap<String, String>>,
    /// What the save layers (`save_sources.rs`) say of games without a copy yet, by game
    /// id: `known` (they know where the saves are) or `online` (played only with others);
    /// any other game without a copy is `unknown_paths`.
    save_states: RwLock<HashMap<String, Protection>>,
    /// Where the store sets each game's logo, by game id (`steam_art.rs`, from the last
    /// Steam scan): `game.get`'s `logo_position`, with a logo of that store.
    logo_positions: RwLock<HashMap<String, LogoPosition>>,
    /// Providers whose copies are kept but not served this run (Epic turned off, or its
    /// data folder gone): their copies show as not installed, never as playable.
    inactive: RwLock<std::collections::HashSet<String>>,
    /// Providers whose games an install engine of Asobia downloads (`install/`): a copy
    /// of theirs that is not installed gets Download instead of `install_block: later`;
    /// (1.17) or `sign_in` while its engine waits for a signed-in account.
    engines: RwLock<EngineProviders>,
    /// The pictures stores publish at an address, downloaded by the daemon
    /// (`store_media.rs`); `None` until the daemon hands them in.
    store_media: RwLock<Option<Arc<StoreMedia>>>,
    /// The Epic store's pages (`trailers/epic.rs`): the logo of a game with an Epic copy and
    /// no Steam copy; `None` until the daemon hands them in.
    epic_store: RwLock<Option<Arc<EpicStore>>>,
    /// One refresh at a time, from reading what a view is built of to publishing it: two
    /// that overlapped could publish in the order opposite to the one they read the store
    /// in, and the view would go back to an older state.
    refreshing: Mutex<()>,
}

impl Library {
    pub fn new(store: Store, host: Arc<dyn HostApi>) -> Self {
        Self {
            store,
            host,
            // A random start: a cursor of an earlier run (or another
            // daemon) is expired, never taken for one of this run.
            view: RwLock::new(Arc::new(View {
                version: random_version(),
                games: Vec::new(),
            })),
            ready: Mutex::new(false),
            ready_changed: Condvar::new(),
            secret: std::sync::OnceLock::new(),
            seeds: RwLock::new(HashMap::new()),
            save_states: RwLock::new(HashMap::new()),
            logo_positions: RwLock::new(HashMap::new()),
            inactive: RwLock::new(std::collections::HashSet::new()),
            engines: RwLock::new(EngineProviders::default()),
            store_media: RwLock::new(None),
            epic_store: RwLock::new(None),
            refreshing: Mutex::new(()),
        }
    }

    /// The store media of this run, for the covers and heroes of games whose store
    /// publishes them (`CopyRecord::remote_assets`), from the next [`Library::refresh`].
    pub fn set_store_media(&self, media: Arc<StoreMedia>) {
        match self.store_media.write() {
            Ok(mut kept) => *kept = Some(media),
            Err(poisoned) => *poisoned.into_inner() = Some(media),
        }
    }

    /// The Epic store's pages of this run, for the logo of a game whose only store page is
    /// Epic's ([`Library::details`]).
    pub fn set_epic_store(&self, epic: Arc<EpicStore>) {
        match self.epic_store.write() {
            Ok(mut kept) => *kept = Some(epic),
            Err(poisoned) => *poisoned.into_inner() = Some(epic),
        }
    }

    fn epic_store(&self) -> Option<Arc<EpicStore>> {
        match self.epic_store.read() {
            Ok(kept) => kept.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    fn store_media(&self) -> Option<Arc<StoreMedia>> {
        match self.store_media.read() {
            Ok(kept) => kept.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        }
    }

    /// Holds `wants` for a daemon owner (`StoreMedia::queue`: Steam's CDN) and, when they
    /// changed, starts its pass. False, and nothing done, for an owner that is not a daemon
    /// owner or without store media. Queue what one scan found in one call: every pass looks
    /// at all the owner's wants.
    pub fn queue_media(self: &Arc<Self>, owner: &str, wants: Vec<Want>) -> bool {
        let Some(media) = self.store_media() else {
            return false;
        };
        self.after_queue(owner, media.queue(owner, wants))
    }

    /// Holds `wants` for a daemon owner in place of all it held (`StoreMedia::replace`: a
    /// held game they do not name stays only when `keep` says so) and, when that changed
    /// anything, starts its pass. False, and nothing done, for an owner that is not a daemon
    /// owner or without store media.
    pub fn replace_media(
        self: &Arc<Self>,
        owner: &str,
        wants: Vec<Want>,
        keep: &dyn Fn(&str) -> bool,
    ) -> bool {
        let Some(media) = self.store_media() else {
            return false;
        };
        self.after_queue(owner, media.replace(owner, wants, keep))
    }

    /// Lets go of what a daemon owner holds for `games` (`StoreMedia::forget`), and builds
    /// the view again when it held anything. False for an owner that is not a daemon owner
    /// or without store media.
    pub fn forget_media(self: &Arc<Self>, owner: &str, games: &[&str]) -> bool {
        let Some(media) = self.store_media() else {
            return false;
        };
        self.after_queue(owner, media.forget(owner, games))
    }

    /// A pass after a change of a daemon owner's queue (it builds the view again too).
    fn after_queue(self: &Arc<Self>, owner: &str, changed: Option<bool>) -> bool {
        match changed {
            None => false,
            Some(changed) => {
                if changed {
                    self.fetch_store_media(owner);
                }
                true
            }
        }
    }

    /// Downloads, on a thread of its own, the pictures `owner` wants and the cache lacks: a
    /// provider's are its installed copies' (read again at every pass), a daemon owner's are
    /// the ones it holds (`StoreMedia::queue`). When new ones are kept the view is built
    /// again and the windows are told (`StoreMedia::set_announce`). One pass at a time per
    /// owner: a call while one runs asks for one more pass. Nothing happens without store
    /// media, a network switch that is on, or hosts for the owner.
    pub fn fetch_store_media(self: &Arc<Self>, owner: &str) {
        let Some(media) = self.store_media() else {
            return;
        };
        let Some(mut pass) = media.begin(owner) else {
            return;
        };
        let library = Arc::clone(self);
        let named = owner.to_owned();
        let remembered = Arc::clone(&media);
        // The pass moves into the thread; if the thread cannot start it is dropped with the
        // closure, which gives the provider its next pass back, and the pass is remembered
        // to be started again, not lost.
        let spawned = std::thread::Builder::new()
            .name("store media".into())
            .spawn(move || {
                loop {
                    // A list of jobs that cannot be read is no list: nothing is fetched, and
                    // the pass is remembered for the next try.
                    // A daemon owner's wants that changed since a pass last read them change
                    // what the window may show too (a URL already in the cache, a game gone).
                    let wants = if StoreMedia::is_daemon_owner(&named) {
                        Ok(media.queued_for_pass(&named))
                    } else {
                        library.store_media_wants(&named).map(|w| (w, false))
                    };
                    match wants {
                        // Pictures kept, and files the trim took away, both change what the
                        // window may show: the view is built again from what is in the cache.
                        Ok((wants, unread)) => {
                            // A long pass (a first Steam scan: hundreds of pictures) shows
                            // what it kept as it goes: the first picture at once, then at
                            // most once every PASS_PROGRESS_EVERY, never two at a time.
                            let shown: Mutex<Option<Instant>> = Mutex::new(None);
                            let progress = || {
                                let Ok(mut last) = shown.try_lock() else {
                                    return;
                                };
                                if last.is_some_and(|at| at.elapsed() < PASS_PROGRESS_EVERY) {
                                    return;
                                }
                                if library.refresh().is_ok() {
                                    media.announce();
                                }
                                *last = Some(Instant::now());
                            };
                            let changed = media.fetch_with_progress(&named, &wants, &progress) > 0;
                            if (changed || unread) && library.refresh().is_ok() {
                                media.announce();
                            }
                        }
                        Err(_) => media.mark_interrupted(&named),
                    }
                    if !pass.again() {
                        break;
                    }
                }
            });
        if spawned.is_err() {
            remembered.mark_interrupted(owner);
        }
    }

    /// Starts again, for every owner whose pass stopped for the network switch or a game,
    /// once pictures may be asked for (`StoreMedia::take_resumable`). Cheap when none did.
    pub fn resume_store_media(self: &Arc<Self>) {
        let Some(media) = self.store_media() else {
            return;
        };
        for owner in media.take_resumable() {
            self.fetch_store_media(&owner);
        }
    }

    /// The pictures of each live playable copy of `provider` (the first
    /// [`MAX_WANTS_PER_GAME`] of a copy), each for its copy's game: the installed copies
    /// first, then the rest (Epic's owned games that are not installed), so a pass that
    /// runs out of its budget has done the games one can play and the next pass goes on
    /// with the rest.
    pub(crate) fn store_media_wants(&self, provider: &str) -> Result<Vec<Want>, StoreError> {
        self.store.read(|r| {
            let (mut installed, mut rest) = (Vec::new(), Vec::new());
            for game in r.games()? {
                for copy in r.copies_of_game(&game.key)? {
                    if copy.provider.0 == provider
                        && copy.removed_at.is_none()
                        && copy.record.kind.is_playable()
                    {
                        let wants = if matches!(copy.record.install, InstallState::Installed(_)) {
                            &mut installed
                        } else {
                            &mut rest
                        };
                        wants.extend(
                            copy.record
                                .remote_assets
                                .iter()
                                .take(MAX_WANTS_PER_GAME)
                                .map(|asset| Want::of_asset(game.key.as_str(), asset)),
                        );
                    }
                }
            }
            installed.append(&mut rest);
            Ok(installed)
        })
    }

    /// One provider served or not from now on (its data folder came back, or went), for
    /// the next [`Library::refresh`].
    pub fn set_provider_active(&self, provider: &str, active: bool) {
        let mut kept = match self.inactive.write() {
            Ok(kept) => kept,
            Err(poisoned) => poisoned.into_inner(),
        };
        if active {
            kept.remove(provider);
        } else {
            kept.insert(provider.to_owned());
        }
    }

    /// The providers whose copies this run keeps but does not serve (see the field),
    /// for the next [`Library::refresh`].
    pub fn set_inactive_providers(&self, providers: std::collections::HashSet<String>) {
        match self.inactive.write() {
            Ok(mut kept) => *kept = providers,
            Err(poisoned) => *poisoned.into_inner() = providers,
        }
    }

    /// The providers an install engine of Asobia serves (see the field), for the next
    /// [`Library::refresh`].
    pub fn set_engine_providers(&self, providers: std::collections::HashSet<String>) {
        match self.engines.write() {
            Ok(mut kept) => kept.serve = providers,
            Err(poisoned) => poisoned.into_inner().serve = providers,
        }
    }

    /// (1.17) The providers an install engine of Asobia would serve once an account of
    /// theirs is signed in, for the next [`Library::refresh`]: their games that are not
    /// installed get `install_block: sign_in`.
    pub fn set_sign_in_providers(&self, providers: std::collections::HashSet<String>) {
        match self.engines.write() {
            Ok(mut kept) => kept.sign_in = providers,
            Err(poisoned) => poisoned.into_inner().sign_in = providers,
        }
    }

    /// The same installation-local key in the account settings and on the game's copies.
    pub(crate) fn account_key(&self, provider: &str, id: &str) -> String {
        crate::accounts::account_key(self.account_secret(), provider, id)
    }

    fn account_secret(&self) -> &[u8; 32] {
        self.secret.get_or_init(|| {
            // Without a stored key, a random one for this run: keys stay stable while
            // it runs and still tell nothing.
            account_secret(&self.store).unwrap_or_else(|_| random_secret())
        })
    }

    /// Replace the engine's ownership snapshot, including when its last profile goes.
    pub(crate) fn set_engine_accounts(&self, provider: &str, accounts: Vec<EngineAccount>) {
        let mut engines = self.engines.write().unwrap_or_else(|p| p.into_inner());
        engines.owners.insert(provider.to_owned(), accounts.into());
    }

    /// The copies an install engine could work on for a game the window shows
    /// (`game.install` and the rest, `install/`): every live, playable copy of a store
    /// other than Steam, installed ones first. `Err(None)` for a game the library does
    /// not show, `Err(Some(e))` when the store could not be read.
    pub fn engine_copies(&self, id: &GameId) -> Result<Vec<EngineCopy>, Option<StoreError>> {
        if !self.view().games.iter().any(|g| &g.id == id) {
            return Err(None);
        }
        let key = GameKey::new(id.0.clone()).map_err(|_| None)?;
        let copies = self.store.read(|r| r.copies_of_game(&key)).map_err(Some)?;
        let mut out: Vec<EngineCopy> = copies
            .iter()
            .filter(|c| {
                c.removed_at.is_none()
                    && c.record.kind.is_playable()
                    && c.provider.0 != STEAM_PROVIDER_ID
            })
            .map(|c| EngineCopy {
                provider: c.provider.0.clone(),
                external_id: c.record.external_id.0.clone(),
                state: match c.record.install {
                    InstallState::Installed(_) => EngineCopyState::Installed,
                    InstallState::NotInstalled => EngineCopyState::NotInstalled,
                    InstallState::Incomplete(_) | InstallState::Unavailable => {
                        EngineCopyState::FilesThere
                    }
                },
            })
            .collect();
        out.sort_by_key(|c| c.state != EngineCopyState::Installed);
        Ok(out)
    }

    /// What the save layers say of each game, for the next [`Library::refresh`].
    pub fn set_save_states(&self, states: HashMap<String, Protection>) {
        match self.save_states.write() {
            Ok(mut kept) => *kept = states,
            Err(poisoned) => *poisoned.into_inner() = states,
        }
    }

    /// Where the store sets each game's logo, by game id (a Steam scan's, `steam_art.rs`):
    /// a place set before stays only when `keep` says so, then `found` is put in.
    pub fn update_logo_positions(
        &self,
        keep: &dyn Fn(&str) -> bool,
        found: HashMap<String, LogoPosition>,
    ) {
        let mut kept = match self.logo_positions.write() {
            Ok(kept) => kept,
            Err(poisoned) => poisoned.into_inner(),
        };
        kept.retain(|game, _| keep(game));
        kept.extend(found);
    }

    /// Where the store sets the logo of game `key`, if it said.
    pub(crate) fn logo_position(&self, key: &str) -> Option<LogoPosition> {
        match self.logo_positions.read() {
            Ok(kept) => kept.get(key).copied(),
            Err(poisoned) => poisoned.into_inner().get(key).copied(),
        }
    }

    /// The colours of the games added by hand, for the next [`Library::refresh`].
    pub fn set_seeds(&self, seeds: HashMap<String, String>) {
        match self.seeds.write() {
            Ok(mut kept) => *kept = seeds,
            Err(poisoned) => *poisoned.into_inner() = seeds,
        }
    }

    pub fn view(&self) -> Arc<View> {
        match self.view.read() {
            Ok(view) => Arc::clone(&view),
            Err(poisoned) => Arc::clone(&poisoned.into_inner()),
        }
    }

    /// Builds the view again from the store; returns how many games it
    /// has. The version moves only when the games changed.
    ///
    /// Refreshes take turns (the field `refreshing`): one that comes while another runs
    /// waits, and then reads the store as it is by then, so the view published last is
    /// always built from the newest state.
    pub fn refresh(&self) -> Result<usize, StoreError> {
        self.refresh_with(&|| {})
    }

    /// [`Library::refresh`], calling `after_read` once everything the view is built of has
    /// been read and before it is published (tests hold a refresh there).
    pub(crate) fn refresh_with(&self, after_read: &dyn Fn()) -> Result<usize, StoreError> {
        let _turn = self.refreshing.lock().unwrap_or_else(|p| p.into_inner());
        let host = Arc::clone(&self.host);
        let secret = *self.account_secret();
        let seeds = match self.seeds.read() {
            Ok(seeds) => seeds.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let states = match self.save_states.read() {
            Ok(states) => states.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let inactive = match self.inactive.read() {
            Ok(inactive) => inactive.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let engines = match self.engines.read() {
            Ok(engines) => engines.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        let media = self.store_media();
        let games = self.store.read(|r| {
            build_games(
                r,
                host.as_ref(),
                secret,
                (&seeds, &states),
                (&inactive, &engines),
                media.as_deref(),
            )
        })?;
        let count = games.len();
        after_read();
        self.publish(games);
        Ok(count)
    }

    /// Makes `games` the view; the version moves only when they changed.
    fn publish(&self, games: Vec<GameSummary>) {
        let mut view = match self.view.write() {
            Ok(view) => view,
            Err(poisoned) => poisoned.into_inner(),
        };
        if view.games != games {
            *view = Arc::new(View {
                version: view.version.wrapping_add(1),
                games,
            });
        }
    }

    /// The first scan is in (or failed): listings stop waiting for it.
    pub fn mark_ready(&self) {
        if let Ok(mut ready) = self.ready.lock() {
            *ready = true;
        }
        self.ready_changed.notify_all();
    }

    /// Waits until [`Library::mark_ready`], at most `timeout`; `stop` is
    /// asked every 50 ms (a cancelled call). True when ready.
    pub fn wait_ready(&self, timeout: Duration, stop: impl Fn() -> bool) -> bool {
        let deadline = Instant::now() + timeout;
        let Ok(mut ready) = self.ready.lock() else {
            return false;
        };
        while !*ready {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() || stop() {
                return false;
            }
            ready = match self
                .ready_changed
                .wait_timeout(ready, left.min(Duration::from_millis(50)))
            {
                Ok((ready, _)) => ready,
                Err(_) => return false,
            };
        }
        true
    }

    /// The folder a game is installed in, as its installed copy names it (a Steam
    /// library's `steamapps/common/<installdir>`, a game added by hand: its own
    /// folder). `Ok(None)`: the game has no installed copy. `Err(None)` for a game the
    /// library does not show, `Err(Some(e))` when the store could not be read.
    pub fn install_dir(&self, id: &GameId) -> Result<Option<String>, Option<StoreError>> {
        if !self.view().games.iter().any(|g| &g.id == id) {
            return Err(None);
        }
        let key = GameKey::new(id.0.clone()).map_err(|_| None)?;
        let copies = self.store.read(|r| r.copies_of_game(&key)).map_err(Some)?;
        // A copy of a store not served now has no folder to open, as it has no Play: the
        // database's path may be stale (the card says "not installed" too).
        let inactive = match self.inactive.read() {
            Ok(inactive) => inactive.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        Ok(copies
            .iter()
            .filter(|c| {
                c.removed_at.is_none()
                    && c.record.kind.is_playable()
                    && !inactive.contains(&c.provider.0)
            })
            .find_map(|c| match &c.record.install {
                InstallState::Installed(install) => Some(install.dir.as_str().to_owned()),
                _ => None,
            }))
    }

    /// The Steam app of a game the window shows: `None` for a game in the
    /// library that has no Steam copy; `Err(None)` for a game the library
    /// does not show (`library.unknown_game`), `Err(Some(e))` when the store
    /// could not be read.
    pub fn steam_app(&self, id: &GameId) -> Result<Option<SteamApp>, Option<StoreError>> {
        if !self.view().games.iter().any(|g| &g.id == id) {
            return Err(None);
        }
        let key = GameKey::new(id.0.clone()).map_err(|_| None)?;
        let copies = self.store.read(|r| r.copies_of_game(&key)).map_err(Some)?;
        let steam: Vec<&StoredCopy> = copies
            .iter()
            .filter(|c| {
                c.removed_at.is_none()
                    && c.record.kind.is_playable()
                    && c.provider.0 == STEAM_PROVIDER_ID
            })
            .collect();
        let Some(first) = steam.first() else {
            return Ok(None);
        };
        Ok(Some(SteamApp {
            appid: first.record.external_id.0.clone(),
            installed: steam
                .iter()
                .any(|c| matches!(c.record.install, InstallState::Installed(_))),
        }))
    }

    /// Where a game the window shows has its store page (`game.about`, `game.media`): Steam
    /// when it has a Steam copy (as [`Library::steam_app`]), else Epic when it has an Epic
    /// copy whose store page keys are known, else none. `Err(None)` for a game the library
    /// does not show, `Err(Some(e))` when the store could not be read.
    pub fn store_page(&self, id: &GameId) -> Result<StorePage, Option<StoreError>> {
        if let Some(app) = self.steam_app(id)? {
            return Ok(StorePage::Steam(app));
        }
        let key = GameKey::new(id.0.clone()).map_err(|_| None)?;
        let copies = self.store.read(|r| r.copies_of_game(&key)).map_err(Some)?;
        let live: Vec<&StoredCopy> = copies
            .iter()
            .filter(|c| c.removed_at.is_none() && c.record.kind.is_playable())
            .collect();
        Ok(epic_page(&live).map_or(StorePage::None, StorePage::Epic))
    }

    /// A game's play sessions for its history tab (`game.sessions`): the
    /// newest `limit`, and the count, total and longest over all of them.
    /// `Err(None)` for a game the library does not show, `Err(Some(e))`
    /// when the store could not be read.
    pub fn sessions(
        &self,
        id: &GameId,
        limit: u32,
    ) -> Result<GameSessionsResult, Option<StoreError>> {
        let key = self.listed_key(id).map_err(|_| None)?;
        let (rows, totals) = self
            .store
            .read(|r| {
                Ok((
                    r.recent_sessions_of_game(&key, limit)?,
                    r.session_totals(&key)?,
                ))
            })
            .map_err(Some)?;
        Ok(GameSessionsResult {
            sessions: rows
                .iter()
                .map(|s| PlaySession {
                    started_at: s.started_at,
                    ended_at: s.ended_at,
                    played_s: s.played_s,
                })
                .collect(),
            count: u32::try_from(totals.count).unwrap_or(u32::MAX),
            total_s: totals.total_s,
            longest_s: totals.longest_s,
        })
    }

    /// A game the library's view lists, as a vault key: hidden ones count
    /// too (they can be brought back). `library.unknown_game` for anything
    /// else.
    pub fn listed_key(&self, id: &GameId) -> Result<GameKey, RpcError> {
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        if self.view().games.iter().any(|g| &g.id == id) {
            Ok(key)
        } else {
            Err(RpcError::new(codes::UNKNOWN_GAME))
        }
    }

    /// `game.set_hidden` (protocol 1.6, feature `game_actions`): hides a
    /// game from the library or brings it back. The flag lives in the
    /// database with the game's row, so scans keep it.
    pub fn set_hidden(&self, id: &GameId, hidden: bool) -> Result<(), RpcError> {
        let key = self.listed_key(id)?;
        self.store
            .write(move |w| w.set_hidden(&key, hidden))
            .map_err(|_| RpcError::new(codes::LIBRARY_NOT_SAVED))?;
        self.refreshed()
    }

    /// `game.set_no_saves` (protocol 1.6, feature `game_actions`): the
    /// user's word that a game keeps no saves, or its taking back. While it
    /// stands the game's `protection` is `off` and its launches take no
    /// copy (`launch/mod.rs`).
    pub fn set_no_saves(&self, id: &GameId, no_saves: bool) -> Result<(), RpcError> {
        let key = self.listed_key(id)?;
        self.store
            .write(move |w| w.set_no_save(&key, no_saves))
            .map_err(|_| RpcError::new(codes::LIBRARY_NOT_SAVED))?;
        self.refreshed()
    }

    /// The library read again after one of its games changed. A read that
    /// fails keeps the old view (the next refresh or the next start catches
    /// up); the call still answers, because the change itself was written.
    fn refreshed(&self) -> Result<(), RpcError> {
        let _ = self.refresh();
        Ok(())
    }
}

impl Library {
    /// The game of the library whose installed Steam copy holds `exe`
    /// (a program dropped from its folder): it is in the library already.
    /// Windows paths compare without case; `None` when the store cannot be
    /// read.
    pub fn steam_game_holding(&self, exe: &str) -> Option<GameId> {
        let exe = exe.replace('/', "\\").to_lowercase();
        let view = self.view();
        let steam = view
            .games
            .iter()
            .filter(|g| g.provider == STEAM_PROVIDER_ID);
        for game in steam {
            let key = GameKey::new(game.id.0.clone()).ok()?;
            let copies = self.store.read(|r| r.copies_of_game(&key)).ok()?;
            let holds = copies.iter().any(|c| {
                let InstallState::Installed(install) = &c.record.install else {
                    return false;
                };
                let dir = install.dir.as_str().replace('/', "\\").to_lowercase();
                let dir = dir.trim_end_matches('\\');
                c.removed_at.is_none()
                    && !dir.is_empty()
                    && exe
                        .strip_prefix(dir)
                        .is_some_and(|rest| rest.starts_with('\\'))
            });
            if holds {
                return Some(game.id.clone());
            }
        }
        None
    }

    /// What the game's page shows besides the listing (`game.get`): the
    /// summary as listed, the snapshot count and the newest snapshot, and
    /// the header art and logo of its copies (a plain local file now, see
    /// [`picture_of`]). `Err(None)` for a game the library does not show,
    /// `Err(Some(e))` when the store could not be read.
    pub fn details(&self, id: &GameId) -> Result<Details, Option<StoreError>> {
        let Some(game) = self.view().games.iter().find(|g| &g.id == id).cloned() else {
            return Err(None);
        };
        let key = GameKey::new(id.0.clone()).map_err(|_| None)?;
        let (copies, snapshots) = self
            .store
            .read(|r| Ok((r.copies_of_game(&key)?, r.snapshots_of_game(&key)?)))
            .map_err(Some)?;
        let mut live: Vec<&StoredCopy> = copies
            .iter()
            .filter(|c| c.removed_at.is_none() && c.record.kind.is_playable())
            .collect();
        // The copy the card shows first (installed ones), as for the cover.
        live.sort_by_key(|c| !matches!(c.record.install, InstallState::Installed(_)));
        let host = self.host.as_ref();
        let media = self.store_media();
        let last_snapshot = snapshots
            .iter()
            .max_by_key(|s| s.created_at)
            .map(snapshot_summary);
        // The Epic store page's logo only for a game with no Steam copy, and only when it is
        // in the cache (never waited for: see `EpicStore::logo`).
        let has_steam = live.iter().any(|c| c.provider.0 == STEAM_PROVIDER_ID);
        let epic_logo = || {
            if has_steam {
                return None;
            }
            let page = epic_page(&live)?;
            self.epic_store()?.logo(&page)
        };
        let picture = |kind| {
            game_picture(
                kind,
                key.as_str(),
                &live,
                host,
                media.as_deref(),
                &epic_logo,
            )
        };
        let logo = picture(AssetKind::Logo);
        // Steam's place for the logo, only with Steam's logo: a game with a Steam copy shows
        // no other store's.
        let logo_position = logo
            .as_ref()
            .filter(|_| has_steam)
            .and_then(|_| self.logo_position(key.as_str()));
        Ok(Details {
            snapshot_count: u32::try_from(snapshots.len()).unwrap_or(u32::MAX),
            last_snapshot,
            hero: picture(AssetKind::Hero),
            logo,
            logo_position,
            game,
        })
    }
}

/// [`Library::details`]: what `game.get` answers, but for the event number.
#[derive(Debug, Clone, PartialEq)]
pub struct Details {
    pub game: GameSummary,
    pub snapshot_count: u32,
    pub last_snapshot: Option<SnapshotSummary>,
    pub hero: Option<String>,
    pub logo: Option<String>,
    /// Where the store sets the logo (protocol 1.14), with a logo of that store only.
    pub logo_position: Option<LogoPosition>,
}

/// A snapshot of the index as the protocol carries it.
fn snapshot_summary(row: &SnapshotRow) -> SnapshotSummary {
    SnapshotSummary {
        id: SnapshotId(row.id.to_string()),
        kind: match row.kind {
            ManifestKind::PreLaunch => SnapshotKind::PreLaunch,
            ManifestKind::PostExit => SnapshotKind::PostExit,
            ManifestKind::PreRestore => SnapshotKind::PreRestore,
            ManifestKind::Manual => SnapshotKind::Manual,
            ManifestKind::ExternalChange => SnapshotKind::ExternalChange,
            ManifestKind::Baseline => SnapshotKind::Baseline,
            ManifestKind::Unknown => SnapshotKind::Unknown,
        },
        created_at: row.created_at,
        label: row.label.clone(),
        pinned: row.pinned,
        complete: row.complete,
        files: row.file_count,
        bytes: row.bytes,
    }
}

/// Where a game has its store page ([`Library::store_page`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StorePage {
    Steam(SteamApp),
    /// The keys of the Epic copy's page (`CopyRecord::store_page`).
    Epic(StorePageRef),
    None,
}

/// The store page keys of the first Epic copy among `copies` that has them.
fn epic_page(copies: &[&StoredCopy]) -> Option<StorePageRef> {
    copies
        .iter()
        .filter(|c| c.provider.0 == EPIC_PROVIDER_ID)
        .find_map(|c| c.record.store_page.clone())
}

/// A copy an install engine could work on ([`Library::engine_copies`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineCopy {
    pub provider: String,
    pub external_id: String,
    pub state: EngineCopyState,
}

/// Where an [`EngineCopy`]'s files are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineCopyState {
    Installed,
    NotInstalled,
    /// Files may be there but cannot be played (a folder that cannot be reached, a
    /// download that did not finish): never a fresh download over them.
    FilesThere,
}

/// A game's Steam app, as `game.install` and `game.trailer` need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SteamApp {
    /// As the store keeps it; checked again (strict digits) by whoever
    /// turns it into a link or a URL.
    pub appid: String,
    /// Some Steam copy of it is installed.
    pub installed: bool,
}

/// What one store sync did, in numbers (for the log).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SyncSummary {
    /// Playable copies written (one game each).
    pub games: usize,
    pub accounts: usize,
    /// Steam play time counts written.
    pub playtimes: usize,
    /// Entries the store refused (an odd id or title); each alone.
    pub skipped: usize,
    /// Copies the scan no longer saw, marked removed.
    pub removed: u64,
    /// Copies the scan no longer saw among installed ones, after a scan that
    /// did not see every not-installed one: marked not installed, kept.
    pub uninstalled: u64,
    /// Issues the provider reported (files skipped, folders missing).
    pub issues: usize,
    pub health: Option<HealthState>,
    /// The Steam Cloud setup of each playable app the scan saw, by app id
    /// (layer 1 of the save rules, `save_sources.rs`). Kept in memory only: the
    /// database does not hold it.
    pub cloud: BTreeMap<String, CloudInfo>,
    /// The values of `<storeUserId>` for Steam games (both forms of each account
    /// with a `userdata` folder; `Debug` hides them).
    pub store_user_ids: Vec<StoreUserId>,
    /// What the scan said of the store's art of each playable Steam copy written, with the
    /// kinds its `librarycache` has (`steam_art.rs`). Kept in memory only: the database does
    /// not hold it.
    pub steam_art: ArtScan,
}

#[derive(Debug, thiserror::Error)]
pub enum SyncError {
    #[error("{}", .0.key())]
    Provider(ProviderError),
    #[error("{}", .0.key())]
    Store(StoreError),
}

impl SyncError {
    pub fn key(&self) -> &'static str {
        match self {
            Self::Provider(e) => e.key(),
            Self::Store(e) => e.key(),
        }
    }
}

/// How often a running store media pass builds the view again for what it kept so far
/// ([`Library::fetch_store_media`]); the first picture of a pass is shown at once.
pub const PASS_PROGRESS_EVERY: Duration = Duration::from_secs(2);

/// Scans Steam and writes what it found into the store ([`sync_store`]).
pub fn sync_steam(
    store: &Store,
    steam: &dyn LibraryProvider,
    host: &dyn HostApi,
) -> Result<SyncSummary, SyncError> {
    sync_store(store, steam, host)
}

/// Scans one store (Steam, Epic) and writes what it found into the store,
/// in one transaction. Read-only towards the store: the provider only
/// reads, through `host`. Each playable copy is a game of its own, keyed
/// by [`store_game_key`], with the copy's id under the provider's id in
/// the game's external ids. Copies of this provider the scan no longer
/// saw are marked removed; other providers' are not touched.
pub fn sync_store(
    store: &Store,
    provider: &dyn LibraryProvider,
    host: &dyn HostApi,
) -> Result<SyncSummary, SyncError> {
    let provider_id = provider.descriptor().id;
    let request = ScanRequest {
        include_not_installed: true,
    };
    let report = provider.scan(host, &request).map_err(SyncError::Provider)?;
    // Without the store's own counts the library still works (Epic has none).
    let playtime = provider.playtime(host).ok();
    let now = Timestamp::now();
    let mut summary = SyncSummary {
        issues: report.health.issues.len(),
        health: Some(report.health.state),
        store_user_ids: report.store_user_ids.clone(),
        ..SyncSummary::default()
    };
    store
        .write(move |w| {
            let provider = provider_id;
            for account in &report.accounts {
                match w.put_account(&provider, account, now) {
                    Ok(()) => summary.accounts += 1,
                    Err(e) if skippable(&e) => summary.skipped += 1,
                    Err(e) => return Err(e),
                }
            }
            for copy in report.copies.iter().filter(|c| c.kind.is_playable()) {
                if copy.cloud != CloudInfo::default() {
                    summary.cloud.insert(
                        copy.external_id.0.clone(),
                        crate::trust::sane_cloud(&copy.cloud),
                    );
                }
                let Some(key) = store_game_key(&provider.0, &copy.external_id.0) else {
                    summary.skipped += 1;
                    continue;
                };
                let title = copy
                    .title
                    .as_deref()
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map_or_else(|| key.as_str().to_owned(), str::to_owned);
                let mut game = match w.reader().game(&key)? {
                    Some(mut game) => {
                        // A row is reused only when it is this very game: no other id of
                        // this store under the key (two ids whose readable keys and
                        // hashes met), and no copy of another provider (a game added
                        // by hand under the key before it was reserved). Otherwise the
                        // copy is skipped, never merged into someone else's history.
                        let other_id = game
                            .ext
                            .get(&provider.0)
                            .is_some_and(|id| *id != copy.external_id.0);
                        let other_copies = w
                            .reader()
                            .copies_of_game(&key)?
                            .iter()
                            .any(|c| c.provider != provider);
                        if other_id || other_copies {
                            summary.skipped += 1;
                            continue;
                        }
                        if !game.title_by_user {
                            game.title = title;
                        }
                        game
                    }
                    None => Game::new(key.clone(), title, now),
                };
                game.ext
                    .insert(provider.0.clone(), copy.external_id.0.clone());
                if let Err(e) = w.put_game(&game) {
                    if skippable(&e) {
                        summary.skipped += 1;
                        continue;
                    }
                    return Err(e);
                }
                let copy = &crate::trust::with_sane_store_page(
                    crate::trust::with_sane_remote_assets(copy),
                );
                match w.put_copy(&key, &provider, copy, now) {
                    Ok(_) => {
                        summary.games += 1;
                        if provider.0 == STEAM_PROVIDER_ID {
                            let local: Vec<AssetKind> =
                                copy.local_assets.iter().map(|a| a.kind).collect();
                            summary.steam_art.saw(
                                key.as_str(),
                                &copy.external_id.0,
                                copy.store_art.as_ref(),
                                &local,
                            );
                        }
                    }
                    Err(e) if skippable(&e) => summary.skipped += 1,
                    Err(e) => return Err(e),
                }
            }
            // Only a complete scan says a copy it did not see is gone: after an incomplete
            // one (a manifest unreadable, half-written, over a limit) nothing is removed.
            // A scan that saw every installed copy but not every not-installed one (Epic
            // without its owned list) removes nothing either, but a copy it did not see is
            // no longer installed: never Play on a folder that is gone.
            // A complete scan that could not show some not-installed games yet (Epic: an
            // owned game the catalog cache does not hold) keeps those copies alone, no
            // longer installed, and removes the rest (another account's games, a refund).
            if report.incomplete {
            } else if report.not_installed_incomplete {
                summary.uninstalled = w.mark_unseen_copies_not_installed(&provider, now)?;
            } else {
                summary.removed = w.mark_unseen_copies_removed_except(
                    &provider,
                    now,
                    now,
                    &report.not_installed_kept,
                )?;
                if !report.not_installed_kept.is_empty() {
                    summary.uninstalled = w.mark_unseen_copies_not_installed(&provider, now)?;
                }
            }
            // The same for the art: a game a whole scan did not see lets go of what was held.
            summary.steam_art.whole = !report.incomplete;
            for record in playtime.iter().flat_map(|p| &p.records) {
                match w.put_playtime_import(&provider, record, now) {
                    Ok(()) => summary.playtimes += 1,
                    // A count for a tool, or an app without a copy row.
                    Err(e) if skippable(&e) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(summary)
        })
        .map_err(SyncError::Store)
}

/// Errors that concern one entry only: it is skipped, the rest goes in.
fn skippable(error: &StoreError) -> bool {
    matches!(
        error,
        StoreError::Invalid { .. } | StoreError::NotFound { .. } | StoreError::BadExternalId
    )
}

/// The games as the window gets them; see the module docs for which.
fn build_games(
    r: &Reader<'_>,
    host: &dyn HostApi,
    secret: [u8; 32],
    (seeds, save_states): (&HashMap<String, String>, &HashMap<String, Protection>),
    (inactive, engines): (&std::collections::HashSet<String>, &EngineProviders),
    media: Option<&StoreMedia>,
) -> Result<Vec<GameSummary>, StoreError> {
    // A copy of a provider not served this run is kept, but never shown as playable.
    let playable_now = |c: &StoredCopy| {
        matches!(c.record.install, InstallState::Installed(_)) && !inactive.contains(&c.provider.0)
    };
    let mut out = Vec::new();
    // The setting is an array of account keys; one that is not (never stored) hides nobody.
    let hidden = r
        .setting::<Vec<String>>(asobia_rpc::methods::settings::keys::HIDDEN_ACCOUNTS)
        .ok()
        .flatten()
        .unwrap_or_default();
    let mut accounts = AccountBook::new(secret, host).with_hidden(hidden);
    for game in r.games()? {
        let copies = r.copies_of_game(&game.key)?;
        let mut live: Vec<&StoredCopy> = copies
            .iter()
            .filter(|c| c.removed_at.is_none() && c.record.kind.is_playable())
            .collect();
        // Installed copies first: the card shows the copy one can play.
        live.sort_by_key(|c| !playable_now(c));
        let has_snapshots = r.latest_snapshot(&game.key)?.is_some();
        if live.is_empty() && !copies.is_empty() && !has_snapshots {
            continue;
        }
        let provider = match live.first() {
            Some(copy) => copy.provider.0.clone(),
            None => game
                .ext
                .keys()
                .next()
                .cloned()
                .unwrap_or_else(|| "manual".to_owned()),
        };
        let installed = live.iter().any(|c| playable_now(c));
        let install_block = if installed {
            None
        } else {
            install_block(live.first().copied(), &provider, inactive, engines)
        };
        let mut game_accounts = accounts.of_game(r, &game.key)?;
        // Not installed and only accounts the user signed out of have it: not theirs now.
        if !installed && game_accounts.only_unnamed && !has_snapshots {
            continue;
        }
        // Store play times and install engines can describe the same profile. Keep the
        // count when there is one. Match the exact store id, never a title or a path.
        if let Some(owners) = engines.owners.get(&provider) {
            for owner in owners.iter() {
                if game_accounts.accounts.len() >= MAX_GAME_ACCOUNTS {
                    break;
                }
                if live.iter().any(|c| {
                    c.provider.0 == provider && owner.apps.contains(&c.record.external_id.0)
                }) && !game_accounts
                    .accounts
                    .iter()
                    .any(|a| a.key == owner.profile.key)
                {
                    game_accounts.accounts.push(owner.profile.clone());
                }
            }
        }
        // What gone and hidden accounts played is not added in (`accounts.rs`).
        // The listing never asks a store page (that is the game page's, `Library::details`).
        let picture = |kind| game_picture(kind, game.key.as_str(), &live, host, media, &|| None);
        let playtime = r.playtime_counting(&game.key, |provider, account| {
            !game_accounts
                .uncounted
                .iter()
                .any(|(p, a)| p == provider && a == account)
        })?;
        out.push(GameSummary {
            id: GameId(game.key.as_str().to_owned()),
            sort_title: sort_title(&game.title),
            title: game.title.clone(),
            provider_name: store_name(&provider),
            provider,
            installed,
            playtime_s: playtime.shown_seconds(),
            last_played: playtime.last_played_at,
            cover: picture(AssetKind::Cover),
            seed_color: seeds.get(game.key.as_str()).cloned(),
            // Not checked against the files yet: a snapshot is the best
            // sign there is; without one, the save layers say whether the
            // next launch can make one. The user's word that the game
            // keeps no saves wins over both (protocol 1.6).
            protection: if game.no_save {
                Protection::Off
            } else if has_snapshots {
                Protection::Protected
            } else {
                save_states
                    .get(game.key.as_str())
                    .copied()
                    .unwrap_or(Protection::UnknownPaths)
            },
            trailer: None,
            accounts: game_accounts.accounts,
            icon: picture(AssetKind::Icon),
            header: picture(AssetKind::Header),
            // The launcher sets it for the games it follows (`launch::Launcher::mark`).
            state: PlayState::Idle,
            // Out of every listing that does not ask for hidden games (`page`).
            hidden: game.hidden,
            install_block,
            // The install queue marks it for each listing (`install::Installs::mark`).
            installed_by: None,
        });
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

/// Why the window offers no Download for a game that is not installed (protocol 1.15), by its
/// first live copy, `copy`, or (none left, a card kept for its saves) by its store, `provider`:
/// only Steam's download is opened today (`install.rs`), so an Epic game has none. While Epic
/// is not served this run (`inactive`), one whose files the store said were there waits for
/// Epic; otherwise one whose folder cannot be reached waits for its folder (a drive not plugged
/// in, a folder moved or deleted), one that is not whole for its store, and any other (an owned
/// game) for Asobia's own Epic downloads. Never a link that would start a download of a game
/// whose files are there. Other stores keep the window's Download as before.
///
/// Protocol 1.16: a copy that is not installed (`not_installed`, also while Epic's
/// launcher is not served) of a provider an install engine of Asobia serves (`engines`)
/// gets Download: Asobia downloads it itself (`install/`, `docs/spec/install.md`). A card
/// with no copy left, a folder that cannot be reached and an unfinished download keep
/// their block.
fn install_block(
    copy: Option<&StoredCopy>,
    provider: &str,
    inactive: &std::collections::HashSet<String>,
    engines: &EngineProviders,
) -> Option<InstallBlock> {
    if provider != EPIC_PROVIDER_ID {
        return None;
    }
    let Some(copy) = copy else {
        return Some(InstallBlock::Later);
    };
    let has_files = !matches!(copy.record.install, InstallState::NotInstalled);
    if !has_files && engines.serve.contains(&copy.provider.0) {
        return None;
    }
    if !has_files && engines.sign_in.contains(&copy.provider.0) {
        return Some(InstallBlock::SignIn);
    }
    if inactive.contains(&copy.provider.0) {
        return Some(if has_files {
            InstallBlock::StoreMissing
        } else {
            InstallBlock::Later
        });
    }
    Some(match copy.record.install {
        InstallState::Unavailable => InstallBlock::FolderMissing,
        InstallState::Incomplete(_) => InstallBlock::Unfinished,
        InstallState::Installed(_) | InstallState::NotInstalled => InstallBlock::Later,
    })
}

/// The providers install engines of Asobia serve now, and those they would serve once an
/// account of theirs is signed in (1.17).
#[derive(Clone, Default)]
pub struct EngineProviders {
    pub serve: std::collections::HashSet<String>,
    pub sign_in: std::collections::HashSet<String>,
    owners: HashMap<String, Arc<[EngineAccount]>>,
}

/// Games of one profile as reported by an engine, independent of store play time.
pub(crate) struct EngineAccount {
    pub profile: GameAccount,
    pub apps: HashSet<String>,
}

/// Lower case, no trademark signs, single spaces, no leading "the".
fn sort_title(title: &str) -> String {
    let key = asobia_store::sort_title(title);
    match key.strip_prefix("the ") {
        Some(rest) if !rest.is_empty() => rest.to_owned(),
        _ => key,
    }
}

/// A copy's picture of one kind that a store keeps on disk (the cover, the hero, the
/// logo): the default language before a localized one, the normal size before the double
/// one (the card decodes a cover small anyway, and Steam's normal hero is already 1920 px
/// wide). Only a path the host passes now as a plain file (local, no link or junction on
/// the way, a disk file): the window opens it as a `file:` URL, and a link there could
/// lead it to a network share.
fn picture_of(assets: &[LocalAsset], kind: AssetKind, host: &dyn HostApi) -> Option<String> {
    let mut pictures: Vec<&LocalAsset> = assets
        .iter()
        .filter(|a| a.kind == kind && a.path.is_local_absolute(host.os()))
        .collect();
    pictures.sort_by_key(|a| (a.language.is_some(), a.high_res));
    pictures
        .into_iter()
        .find(|a| host.stat(&a.path).is_ok_and(|s| s.kind == EntryKind::File))
        .map(|a| a.path.as_str().to_owned())
}

/// A game's picture of `kind`: from the first source of its row in the media plan
/// (`media_plan.rs`) that has one now, over the game's live copies in the order the card
/// shows them, then what a daemon owner holds for the game's key. `epic_logo` answers for
/// the Epic store page's logo.
fn game_picture(
    kind: AssetKind,
    game: &str,
    live: &[&StoredCopy],
    host: &dyn HostApi,
    media: Option<&StoreMedia>,
    epic_logo: &dyn Fn() -> Option<String>,
) -> Option<String> {
    media_plan::choose(kind, |source| match source {
        Source::CopyFile => live
            .iter()
            .find_map(|c| picture_of(&c.record.local_assets, kind, host)),
        Source::CopyDownload => remote_picture(media, live, kind),
        Source::EpicStorePage if kind == AssetKind::Logo => epic_logo(),
        Source::EpicStorePage => None,
        Source::DaemonDownload => media.and_then(|m| m.queued_picture(game, kind)),
    })
}

/// The picture of `kind` a store publishes at an address, when the daemon has already
/// downloaded it (never asks the network): a local file of a store's own wins over it.
fn remote_picture(
    media: Option<&StoreMedia>,
    copies: &[&StoredCopy],
    kind: AssetKind,
) -> Option<String> {
    let media = media?;
    copies
        .iter()
        .find_map(|c| media.picture(&c.provider.0, &c.record.remote_assets, kind))
}

/// A random number to start the view's versions at.
fn random_version() -> u64 {
    use std::hash::{BuildHasher, Hasher};
    // Seeded from the system's randomness.
    std::collections::hash_map::RandomState::new()
        .build_hasher()
        .finish()
        >> 1
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_api::fake_host::FakeHost;
    use asobia_api::{HostOs, HostPath, ProviderId};

    fn cover_of(assets: &[LocalAsset], host: &dyn HostApi) -> Option<String> {
        picture_of(assets, AssetKind::Cover, host)
    }

    fn asset(language: Option<&str>, high_res: bool, path: &str) -> LocalAsset {
        LocalAsset {
            kind: AssetKind::Cover,
            language: language.map(str::to_owned),
            high_res,
            path: HostPath::new(path),
        }
    }

    #[test]
    fn the_cover_is_the_plain_default_one_that_is_a_file_now() {
        let mut host = FakeHost::new(HostOs::Windows);
        for file in [r"C:\S\ru.jpg", r"C:\S\big.jpg", r"C:\S\c.jpg"] {
            host.add_file(file, b"x".to_vec());
        }
        let assets = vec![
            asset(Some("russian"), false, r"C:\S\ru.jpg"),
            asset(None, true, r"C:\S\big.jpg"),
            asset(None, false, r"\\server\share\c.jpg"),
            asset(None, false, r"C:\S\gone.jpg"),
            asset(None, false, r"C:\S\c.jpg"),
            LocalAsset {
                kind: AssetKind::Hero,
                ..asset(None, false, r"C:\S\hero.jpg")
            },
        ];
        assert_eq!(cover_of(&assets, &host).as_deref(), Some(r"C:\S\c.jpg"));
        assert_eq!(
            cover_of(&assets[..2], &host).as_deref(),
            Some(r"C:\S\big.jpg")
        );
        assert_eq!(
            cover_of(&assets[2..4], &host),
            None,
            "a share, a missing file"
        );
    }

    #[test]
    fn hero_and_logo_follow_the_cover_rules() {
        let mut host = FakeHost::new(HostOs::Windows);
        for file in [r"C:\S\hero.jpg", r"C:\S\hero_2x.jpg", r"C:\S\logo.png"] {
            host.add_file(file, b"x".to_vec());
        }
        let picture = |kind, language: Option<&str>, high_res, path: &str| LocalAsset {
            kind,
            language: language.map(str::to_owned),
            high_res,
            path: HostPath::new(path),
        };
        let assets = vec![
            picture(AssetKind::Hero, None, true, r"C:\S\hero_2x.jpg"),
            picture(AssetKind::Hero, None, false, r"C:\S\hero.jpg"),
            picture(AssetKind::Logo, None, false, r"\server\share\logo.png"),
            picture(AssetKind::Logo, Some("russian"), false, r"C:\S\logo.png"),
            picture(AssetKind::Cover, None, false, r"C:\S\hero.jpg"),
        ];
        assert_eq!(
            picture_of(&assets, AssetKind::Hero, &host).as_deref(),
            Some(r"C:\S\hero.jpg"),
            "the normal size first"
        );
        assert_eq!(
            picture_of(&assets, AssetKind::Logo, &host).as_deref(),
            Some(r"C:\S\logo.png"),
            "never a share; a localized one when it is the only file"
        );
        assert_eq!(picture_of(&assets[..2], AssetKind::Logo, &host), None);
        assert_eq!(
            picture_of(&assets[2..3], AssetKind::Logo, &host),
            None,
            "a share only"
        );
    }

    /// A fake Epic with the given installed games (`AppName`, folder).
    fn fake_epic(games: &[(&str, &str)]) -> FakeHost {
        let mut host = FakeHost::new(HostOs::Windows);
        host.set_known_dir(asobia_api::KnownDir::ProgramData, r"C:\ProgramData");
        host.set_known_dir(asobia_api::KnownDir::Home, r"C:\Profiles\u");
        let manifests = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
        host.add_dir(manifests);
        for (i, (app, dir)) in games.iter().enumerate() {
            let item = serde_json::json!({
                "AppName": app,
                "DisplayName": format!("Game {app}"),
                "InstallLocation": dir,
                "AppCategories": ["games"],
                "CatalogNamespace": "ns",
                "CatalogItemId": "item",
            });
            host.add_file(&format!(r"{manifests}\{i}.item"), item.to_string());
            host.add_dir(dir);
        }
        host
    }

    /// An Epic game without a Steam copy has its store page from its manifest's keys, and
    /// the page's logo once the Epic store has it in its cache (never waited for).
    #[test]
    fn an_epic_game_has_its_store_page_and_the_logo_of_the_epic_store() {
        use crate::trailers::epic::tests::{API, CDN, FakeEpic, png, product, until};
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let host = fake_epic(&[("one", r"D:\Games\One")]);
        sync_store(
            &store,
            &asobia_provider_epic::EpicProvider::default(),
            &host,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let library = Library::new(store, Arc::new(host));
        library.refresh().unwrap_or_else(|e| panic!("{e}"));
        let id = library.view().games[0].id.clone();
        let page = StorePageRef {
            namespace: "ns".into(),
            item_id: Some("item".into()),
            app_name: Some("one".into()),
        };
        assert!(
            matches!(library.store_page(&id), Ok(StorePage::Epic(ref p)) if *p == page),
            "{:?}",
            library.store_page(&id).ok()
        );
        assert!(matches!(
            library.store_page(&GameId("epic-nothing".into())),
            Err(None)
        ));
        // No Epic store handed in: no logo, nothing asked.
        assert_eq!(library.details(&id).map(|d| d.logo).ok(), Some(None));
        let fake = Arc::new(FakeEpic::default());
        fake.put(
            &format!("{API}/content/productmapping"),
            Ok(br#"{"ns":"made-up-game"}"#.to_vec()),
        );
        fake.put(
            &format!("{API}/en-US/content/products/made-up-game"),
            // The made-up page of namespace `ns`, as `fake_epic` names it.
            Ok(
                String::from_utf8_lossy(&product("item", "one", "logo-2000x500-1.png"))
                    .replace(r#""ns0001""#, r#""ns""#)
                    .into_bytes(),
            ),
        );
        fake.put(&format!("{CDN}/logo-2000x500-1.png"), Ok(png(2000, 500)));
        let log = Arc::new(crate::log::Log::open(dir.path(), false));
        let epic = Arc::new(EpicStore::new(
            fake.clone(),
            Arc::new(crate::trailers::switch::Switch::new(true)),
            Some(dir.path()),
            log,
        ));
        library.set_epic_store(epic);
        // The first look starts the fetch and does not wait for it.
        assert_eq!(library.details(&id).map(|d| d.logo).ok(), Some(None));
        let mut logo = None;
        assert!(until(|| {
            logo = library.details(&id).ok().and_then(|d| d.logo);
            logo.is_some()
        }));
        assert!(logo.is_some_and(|l| l.ends_with(".png")));
    }

    /// A store not served this run (Epic off, or its data folder gone): its games stay
    /// with their copies, shown as not installed, and installed again once it is served.
    #[test]
    fn a_store_not_served_shows_its_games_as_not_installed() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let host = fake_epic(&[("one", r"D:\Games\One")]);
        sync_store(
            &store,
            &asobia_provider_epic::EpicProvider::default(),
            &host,
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let library = Library::new(store, Arc::new(host));
        let installed = |library: &Library| {
            library.refresh().unwrap_or_else(|e| panic!("{e}"));
            let view = library.view();
            assert_eq!(view.games.len(), 1, "the game stays listed");
            view.games[0].installed
        };
        assert!(installed(&library));
        let id = library.view().games[0].id.clone();
        assert!(matches!(library.install_dir(&id), Ok(Some(_))));
        library.set_inactive_providers(["epic".to_owned()].into_iter().collect());
        assert!(!installed(&library));
        // No folder to open either: the database's path is not offered.
        assert!(matches!(library.install_dir(&id), Ok(None)));
        library.set_inactive_providers(std::collections::HashSet::new());
        assert!(installed(&library));
    }

    /// Only a complete scan removes copies: a manifest the host cannot read now (or one
    /// caught half-written) leaves its game in the library, and a folder that cannot be
    /// listed fails the sync without touching anything.
    #[test]
    fn an_incomplete_scan_removes_nothing() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let provider = asobia_provider_epic::EpicProvider::default();
        let mut host = fake_epic(&[("one", r"D:\Games\One"), ("two", r"D:\Games\Two")]);
        let first = sync_store(&store, &provider, &host).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(first.games, 2);
        host.deny(r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests\1.item");
        let second = sync_store(&store, &provider, &host).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((second.games, second.removed), (1, 0), "{second:?}");
        let two = store_game_key("epic", "two").unwrap_or_else(|| panic!("key"));
        let copies = store
            .read(move |r| r.copies_of_game(&two))
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(copies.iter().all(|c| c.removed_at.is_none()), "still there");
        // Once the manifest reads again and is gone for real, the copy goes.
        let host = fake_epic(&[("one", r"D:\Games\One")]);
        let third = sync_store(&store, &provider, &host).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(third.removed, 1);
    }

    /// Epic's owned list gone (signed out of the launcher): nothing is removed; a game
    /// uninstalled meanwhile is no longer installed (not Play on a folder that is gone; no
    /// Download either, Epic's says why) and stays; once the list is back, a game it no
    /// longer has goes.
    #[test]
    fn a_game_uninstalled_while_the_owned_list_is_gone_is_not_installed_and_stays() {
        const V2: &str = r"C:\Profiles\u\Local\com.epicgames.eglv2";
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let provider = asobia_provider_epic::EpicProvider::default();
        let mut host = crate::store_media::tests::fake_epic_with_owned_game();
        let library = |host: &FakeHost| {
            let library = Library::new(store.clone(), Arc::new(host.clone()));
            library.refresh().unwrap_or_else(|e| panic!("{e}"));
            let mut games: Vec<(String, bool)> = library
                .view()
                .games
                .iter()
                .map(|g| (g.title.clone(), g.installed))
                .collect();
            games.sort();
            games
        };
        let sync =
            |host: &FakeHost| sync_store(&store, &provider, host).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(sync(&host).games, 2);
        let both = vec![("Owned Game".to_owned(), false), ("Thing".to_owned(), true)];
        assert_eq!(library(&host), both);

        host.remove(&format!(r"{V2}\cache\prod\account"));
        let gone = sync(&host);
        assert_eq!((gone.removed, gone.uninstalled), (0, 0), "{gone:?}");
        assert_eq!(library(&host), both, "the owned list stays");

        // Uninstalled by hand: no longer in the install list, and no owned list says it.
        host.add_file(
            &format!(r"{V2}\installations.jsonl"),
            r#"{"version":1,"entries":0}"#.to_owned() + "\n",
        );
        let uninstalled = sync(&host);
        assert_eq!((uninstalled.removed, uninstalled.uninstalled), (0, 1));
        assert_eq!(
            library(&host),
            [
                ("Owned Game".to_owned(), false),
                ("Thing".to_owned(), false)
            ],
            "listed, and not installed"
        );

        // The owned list is back, without the other game (refunded): that one goes.
        let entry = serde_json::json!({"appId": {"namespaceId": "0123456789abcdef0123456789abcdef",
            "itemId": "11111111111111111111111111111111", "appName": "ThingApp"},
            "recordType": "APPLICATION", "owned": true});
        host.add_file(
            &format!(
                r"{V2}\cache\prod\account\{}\library-cache.json",
                "a".repeat(32)
            ),
            serde_json::json!({"schemaVersion": 3, "items": [entry]}).to_string(),
        );
        let back = sync(&host);
        assert_eq!(back.removed, 1, "{back:?}");
        assert_eq!(library(&host), [("Thing".to_owned(), false)]);
    }

    /// No Download for an Epic game: an owned one waits for Asobia's own downloads, one on a
    /// drive that is not plugged in for the drive, one not whole for its store. An installed
    /// one has no reason at all (it has Play).
    #[test]
    fn an_epic_game_that_is_not_installed_says_why_it_has_no_download() {
        let blocks = |host: &FakeHost| {
            let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
            let store =
                Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
            sync_store(&store, &asobia_provider_epic::EpicProvider::default(), host)
                .unwrap_or_else(|e| panic!("{e}"));
            let library = Library::new(store, Arc::new(host.clone()));
            library.refresh().unwrap_or_else(|e| panic!("{e}"));
            let mut out: Vec<(String, Option<InstallBlock>)> = library
                .view()
                .games
                .iter()
                .map(|g| (g.title.clone(), g.install_block))
                .collect();
            out.sort_by(|a, b| a.0.cmp(&b.0));
            out
        };
        let owned = crate::store_media::tests::fake_epic_with_owned_game();
        assert_eq!(
            blocks(&owned),
            [
                ("Owned Game".to_owned(), Some(InstallBlock::Later)),
                ("Thing".to_owned(), None)
            ]
        );
        let mut old = fake_epic(&[("one", r"D:\Games\One"), ("two", r"D:\Games\Two")]);
        old.remove(r"D:\Games\Two");
        let manifests = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
        old.add_dir(r"D:\Games\Three");
        old.add_file(
            &format!(r"{manifests}\9.item"),
            serde_json::json!({"AppName": "three", "DisplayName": "Game three",
                "InstallLocation": r"D:\Games\Three", "AppCategories": ["games"],
                "bIsIncompleteInstall": true})
            .to_string(),
        );
        assert_eq!(
            blocks(&old),
            [
                ("Game one".to_owned(), None),
                ("Game three".to_owned(), Some(InstallBlock::Unfinished)),
                ("Game two".to_owned(), Some(InstallBlock::FolderMissing)),
            ]
        );
    }

    /// Another account signs in to the new launcher, and one of its games is not in the
    /// catalog cache yet: the first account's games still go (never a mix of two accounts),
    /// and a game shown before whose catalog entry is gone or has no kind stays.
    #[test]
    fn an_owned_game_not_shown_yet_keeps_its_copy_and_never_the_other_accounts_games() {
        const ACCOUNTS: &str = r"C:\Profiles\u\Local\com.epicgames.eglv2\cache\prod\account";
        const CATALOG: &str =
            r"C:\Profiles\u\Local\com.epicgames.eglv2\cache\prod\catalog-cache.json";
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let provider = asobia_provider_epic::EpicProvider::default();
        let mut host = crate::store_media::tests::fake_epic_with_owned_game();
        let titles = |host: &FakeHost| {
            let library = Library::new(store.clone(), Arc::new(host.clone()));
            library.refresh().unwrap_or_else(|e| panic!("{e}"));
            let mut titles: Vec<String> = library
                .view()
                .games
                .iter()
                .map(|g| g.title.clone())
                .collect();
            titles.sort();
            titles
        };
        let sync =
            |host: &FakeHost| sync_store(&store, &provider, host).unwrap_or_else(|e| panic!("{e}"));
        let ns = "0123456789abcdef0123456789abcdef";
        let entry = |app: &str, item: &str| {
            serde_json::json!({"appId": {"namespaceId": ns, "itemId": item, "appName": app},
                               "recordType": "APPLICATION", "owned": true})
        };
        let (a, b) = ("a".repeat(32), "b".repeat(32));
        host.touch(&format!(r"{ACCOUNTS}\{a}\library-cache.json"), 100);
        sync(&host);
        assert_eq!(titles(&host), ["Owned Game", "Thing"]);

        // The owned game's catalog entry loses its kind, then goes: kept both times.
        let catalog = |owned: Option<serde_json::Value>| {
            let thing = "11111111111111111111111111111111";
            let mut items = serde_json::Map::new();
            items.insert(
                thing.into(),
                serde_json::json!({"item": {"id": thing, "namespace": ns,
                "title": "Thing", "categories": [{"path": "games"}]}}),
            );
            if let Some(owned) = owned {
                items.insert("22222222222222222222222222222222".into(), owned);
            }
            serde_json::json!({"schemaVersion": 1, "items": items}).to_string()
        };
        host.add_file(
            CATALOG,
            catalog(Some(
                serde_json::json!({"item": {"id": "22222222222222222222222222222222",
                "namespace": ns, "title": "Owned Game", "categories": []}}),
            )),
        );
        let no_kind = sync(&host);
        assert_eq!(
            (no_kind.removed, no_kind.uninstalled),
            (0, 0),
            "{no_kind:?}"
        );
        assert_eq!(titles(&host), ["Owned Game", "Thing"], "no kind: kept");
        host.add_file(CATALOG, catalog(None));
        assert_eq!(sync(&host).removed, 0);
        assert_eq!(
            titles(&host),
            ["Owned Game", "Thing"],
            "not in the catalog: kept"
        );

        // B signs in: its list has a game the catalog does not hold yet. A's game goes.
        host.add_file(
            &format!(r"{ACCOUNTS}\{b}\library-cache.json"),
            serde_json::json!({"schemaVersion": 3, "items": [
                entry("ThingApp", "11111111111111111111111111111111"),
                entry("NewGame", "33333333333333333333333333333333")]})
            .to_string(),
        );
        host.touch(&format!(r"{ACCOUNTS}\{b}\library-cache.json"), 200);
        let switched = sync(&host);
        assert_eq!(switched.removed, 1, "{switched:?}");
        assert_eq!(titles(&host), ["Thing"], "the other account's game is gone");
    }

    /// Why an Epic game that is not installed has no Download, for every state its first live
    /// copy can be in, with Epic served or not, and for a card kept with no live copy.
    #[test]
    fn every_epic_game_without_download_says_why() {
        use asobia_api::Installation;
        let copy = |provider: &str, install: InstallState| StoredCopy {
            id: asobia_store::CopyId(1),
            game: GameKey::new("epic-x".to_owned()).unwrap_or_else(|e| panic!("{e:?}")),
            provider: ProviderId(provider.into()),
            record: asobia_api::CopyRecord {
                external_id: asobia_api::ExternalId("x".into()),
                account: None,
                title: None,
                kind: asobia_api::AppKind::Game,
                install,
                save_roots: Default::default(),
                local_assets: Vec::new(),
                remote_assets: Vec::new(),
                store_page: None,
                store_art: None,
                cloud: Default::default(),
                flags: Default::default(),
            },
            first_seen_at: jiff::Timestamp::UNIX_EPOCH,
            last_seen_at: jiff::Timestamp::UNIX_EPOCH,
            removed_at: None,
        };
        let installation = || Installation {
            library: asobia_api::HostPath::new(r"D:\Games"),
            dir: asobia_api::HostPath::new(r"D:\Games\X"),
            size_bytes: None,
            build: None,
        };
        let served = std::collections::HashSet::new();
        let off: std::collections::HashSet<String> = ["epic".to_owned()].into_iter().collect();
        let none = EngineProviders::default();
        let block = |state: InstallState, inactive: &std::collections::HashSet<String>| {
            install_block(Some(&copy("epic", state)), "epic", inactive, &none)
        };
        assert_eq!(
            block(InstallState::NotInstalled, &served),
            Some(InstallBlock::Later)
        );
        assert_eq!(
            block(InstallState::Unavailable, &served),
            Some(InstallBlock::FolderMissing)
        );
        assert_eq!(
            block(InstallState::Incomplete(installation()), &served),
            Some(InstallBlock::Unfinished)
        );
        // Epic not served: a game whose files are there waits for Epic, whatever their state.
        assert_eq!(
            block(InstallState::Installed(installation()), &off),
            Some(InstallBlock::StoreMissing)
        );
        assert_eq!(
            block(InstallState::Incomplete(installation()), &off),
            Some(InstallBlock::StoreMissing)
        );
        assert_eq!(
            block(InstallState::Unavailable, &off),
            Some(InstallBlock::StoreMissing)
        );
        assert_eq!(
            block(InstallState::NotInstalled, &off),
            Some(InstallBlock::Later)
        );
        // A card kept for its saves with no live copy: still no Download for Epic.
        assert_eq!(
            install_block(None, "epic", &served, &none),
            Some(InstallBlock::Later)
        );
        // Other stores keep Download.
        assert_eq!(install_block(None, "steam", &served, &none), None);
        let steam = copy("steam", InstallState::NotInstalled);
        assert_eq!(install_block(Some(&steam), "steam", &served, &none), None);

        // 1.16: with an install engine for Epic, a game that is not installed gets
        // Download, also while Epic's launcher is not served; files that may be there and
        // a card with no copy keep their block.
        let engines = EngineProviders {
            serve: ["epic".to_owned()].into_iter().collect(),
            ..EngineProviders::default()
        };
        let with_engine = |state: InstallState, inactive: &std::collections::HashSet<String>| {
            install_block(Some(&copy("epic", state)), "epic", inactive, &engines)
        };
        assert_eq!(with_engine(InstallState::NotInstalled, &served), None);
        assert_eq!(with_engine(InstallState::NotInstalled, &off), None);
        assert_eq!(
            with_engine(InstallState::Unavailable, &served),
            Some(InstallBlock::FolderMissing)
        );
        assert_eq!(
            with_engine(InstallState::Incomplete(installation()), &served),
            Some(InstallBlock::Unfinished)
        );
        assert_eq!(
            with_engine(InstallState::Installed(installation()), &off),
            Some(InstallBlock::StoreMissing)
        );
        assert_eq!(
            install_block(None, "epic", &served, &engines),
            Some(InstallBlock::Later)
        );

        // 1.17: an engine that waits for a signed-in account: "sign in" instead of Download,
        // only for a game without files.
        let waiting = EngineProviders {
            sign_in: ["epic".to_owned()].into_iter().collect(),
            ..EngineProviders::default()
        };
        let signing = |state: InstallState, inactive: &std::collections::HashSet<String>| {
            install_block(Some(&copy("epic", state)), "epic", inactive, &waiting)
        };
        assert_eq!(
            signing(InstallState::NotInstalled, &served),
            Some(InstallBlock::SignIn)
        );
        assert_eq!(
            signing(InstallState::NotInstalled, &off),
            Some(InstallBlock::SignIn)
        );
        assert_eq!(
            signing(InstallState::Unavailable, &served),
            Some(InstallBlock::FolderMissing)
        );
        assert_eq!(
            install_block(None, "epic", &served, &waiting),
            Some(InstallBlock::Later)
        );
    }

    /// A key a store's game would take is already used by another game: by another id
    /// of the same store (its hash met), or by a game added by hand before the key was
    /// reserved. The store's copy is skipped, never merged into that game.
    #[test]
    fn a_store_game_never_merges_into_another_game_under_its_key() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let now = Timestamp::now();
        let epic = ProviderId(EPIC_PROVIDER_ID.into());
        let collided = store_game_key("epic", "ThingApp").unwrap_or_else(|| panic!("key"));
        let by_hand = store_game_key("epic", "plain").unwrap_or_else(|| panic!("key"));
        let (c, h) = (collided.clone(), by_hand.clone());
        store
            .write(move |w| {
                // Another id under the key the scan computes for `ThingApp`.
                let mut other = Game::new(c.clone(), "Other", now);
                other.ext.insert("epic".into(), "OtherApp".into());
                w.put_game(&other)?;
                // A game added by hand as `epic-plain`, with its copy.
                w.put_game(&Game::new(h.clone(), "Mine", now))?;
                let mut record = asobia_api::CopyRecord {
                    external_id: asobia_api::ExternalId("epic-plain".into()),
                    account: None,
                    title: None,
                    kind: asobia_api::AppKind::Game,
                    install: InstallState::NotInstalled,
                    save_roots: asobia_api::SaveRoots::default(),
                    local_assets: Vec::new(),
                    remote_assets: Vec::new(),
                    store_page: None,
                    store_art: None,
                    cloud: CloudInfo::default(),
                    flags: asobia_api::CopyFlags::default(),
                };
                record.title = Some("Mine".into());
                w.put_copy(&h, &ProviderId("manual".into()), &record, now)?;
                Ok(())
            })
            .unwrap_or_else(|e| panic!("{e}"));
        let host = fake_epic(&[
            ("ThingApp", r"D:\Games\Thing"),
            ("plain", r"D:\Games\Plain"),
        ]);
        let provider = asobia_provider_epic::EpicProvider::default();
        let summary = sync_store(&store, &provider, &host).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((summary.games, summary.skipped), (0, 2), "{summary:?}");
        let (other, mine, copies) = store
            .read(move |r| {
                Ok((
                    r.game(&collided)?,
                    r.game(&by_hand)?,
                    (r.copies_of_game(&collided)?, r.copies_of_game(&by_hand)?),
                ))
            })
            .unwrap_or_else(|e| panic!("{e}"));
        let other = other.unwrap_or_else(|| panic!("kept"));
        assert_eq!(other.title, "Other");
        assert_eq!(other.ext.get("epic").map(String::as_str), Some("OtherApp"));
        assert!(copies.0.is_empty(), "no Epic copy under another id's game");
        assert_eq!(mine.unwrap_or_else(|| panic!("kept")).title, "Mine");
        assert!(copies.1.iter().all(|c| c.provider != epic));
    }

    #[test]
    fn store_keys_are_plain_for_plain_ids_and_never_shared_otherwise() {
        let key =
            |provider: &str, id: &str| store_game_key(provider, id).map(|k| k.as_str().to_owned());
        assert_eq!(key("steam", "730").as_deref(), Some("steam-730"));
        assert_eq!(key("epic", "fn").as_deref(), Some("epic-fn"));
        let upper = key("epic", "Fortnite").unwrap();
        let lower = key("epic", "fortnite").unwrap();
        let dotted = key("epic", "Fort.nite").unwrap();
        assert!(upper.starts_with("epic-fortnite-") && upper.len() == "epic-fortnite-".len() + 16);
        assert_ne!(upper, lower);
        assert_ne!(upper, dotted);
        assert!(dotted.starts_with("epic-fort-nite-"));
        // The same id always gives the same key (it names the vault's folder).
        assert_eq!(key("epic", "Fortnite").unwrap(), upper);
        let odd = key("epic", "__").unwrap();
        assert_eq!(odd.len(), "epic-".len() + 16);
        assert!(key("epic", &"A".repeat(64)).is_some());
    }

    /// Two refreshes overlap: the first has read the store and is held before it publishes,
    /// the store changes, the second begins. The second waits its turn, reads the new state
    /// and publishes last: the view ends as the store is, whichever way they interleave.
    #[test]
    fn overlapping_refreshes_take_turns_and_the_last_view_is_the_newest_state() {
        use std::sync::mpsc;
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let store = Store::open(&dir.path().join("asobia.db")).unwrap_or_else(|e| panic!("{e}"));
        let host = fake_epic(&[("one", r"D:\Games\One")]);
        let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
        let provider = asobia_provider_epic::EpicProvider::default();
        sync_store(&store, &provider, &host).unwrap_or_else(|e| panic!("{e}"));

        let (read_tx, read_rx) = mpsc::channel::<()>();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let first = {
            let library = Arc::clone(&library);
            std::thread::spawn(move || {
                library
                    .refresh_with(&|| {
                        // Read one game; now wait to be released.
                        let _ = read_tx.send(());
                        let _ = go_rx.recv();
                    })
                    .unwrap_or_else(|e| panic!("{e}"))
            })
        };
        read_rx.recv().unwrap_or_else(|e| panic!("{e}"));
        // The store changes after the first read, then a second refresh begins.
        let two = fake_epic(&[("one", r"D:\Games\One"), ("two", r"D:\Games\Two")]);
        sync_store(&store, &provider, &two).unwrap_or_else(|e| panic!("{e}"));
        let second = {
            let library = Arc::clone(&library);
            std::thread::spawn(move || library.refresh().unwrap_or_else(|e| panic!("{e}")))
        };
        // The second cannot get in while the first holds its turn.
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(!second.is_finished(), "the second waits for the first");
        go_tx.send(()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            first.join().unwrap_or_default(),
            1,
            "the first built the old state"
        );
        assert_eq!(second.join().unwrap_or_default(), 2);
        assert_eq!(
            library.view().games.len(),
            2,
            "the view is the newest state"
        );
    }

    #[test]
    fn sort_titles_drop_the_leading_article() {
        assert_eq!(sort_title("The Ninth  Lighthouse™"), "ninth lighthouse");
        assert_eq!(sort_title("The"), "the");
        assert_eq!(sort_title("Theme Park"), "theme park");
    }
}
