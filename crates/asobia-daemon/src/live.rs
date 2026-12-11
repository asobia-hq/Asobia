//! The library kept up to date while the daemon runs: a game installed, removed or
//! moved in Steam (or Epic), or a new account, shows up without a restart.
//!
//! ```text
//! every poll:  the stores' change_stamp, joined into one (listings and stats, no file contents)
//!   │ moved?  ── no ──> nothing (the common case, a few ms)
//!   │ yes: wait until it stops moving (settle), at most one scan per gap
//!   v
//! rescan: Steam scan, then the other stores' -> store -> view;  version moved? ── yes ──> library.changed
//! ```
//!
//! The other stores (Epic) are watched beside Steam, each on its own: its own stamp, its
//! own settle wait, gap and retries, and a rescan of that store only. One store that
//! gives no stamp, or whose scans fail, never holds another's changes (or the
//! `library.changed` they bring) back. A store may also ask for a periodic rescan
//! whatever its stamp says ([`LiveWorld::other_backstop`]): Epic's stamp is made of
//! file times, and a backstop catches a change those times cannot show.
//!
//! Why a poll and not the system's folder watch (`ReadDirectoryChangesW`, inotify):
//! the folders to watch are not known in advance (Steam's library folders are read from
//! `libraryfolders.vdf` and move with the user's drives), a watch on a drive that is
//! unplugged or a folder that appears later needs care of its own, and every watch is
//! unsafe OS code that belongs in `asobia-platform`. A stamp of the few files a scan
//! reads costs a listing per library and a `stat` per manifest, and works the same on
//! every system and through the host that already refuses links. The price is up to one
//! poll of delay, which the settle wait would add anyway. See `docs/spec/providers.md`,
//! "Noticing changes".
//!
//! Principle 5 (nothing steals from a game): while any launch is live the daemon looks at
//! nothing and wakes only to ask again whether it still is; the first poll after it looks
//! once and, if Steam changed meanwhile, rescans after the usual settle wait.

use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use asobia_api::LibraryProvider;
use asobia_platform::LocalHost;
use asobia_store::Store;

use crate::library::Library;
use crate::log::Log;
use crate::save_sources::SaveSources;
use crate::serve::{note_known_saves, scan_steam, scan_store};

/// The timing of the watch.
#[derive(Debug, Clone, Copy)]
pub struct LiveTiming {
    /// How often the stamp is taken while nobody plays.
    pub poll: Duration,
    /// How often the daemon asks "still playing?" during a launch.
    pub poll_playing: Duration,
    /// A change must hold this long, unchanged, before the rescan (Steam writes files in
    /// bursts).
    pub settle: Duration,
    /// At least this long between the starts of two rescans.
    pub min_gap: Duration,
    /// A change that never settles (a download rewrites its manifest all the time) is
    /// scanned anyway after this long, as far as `min_gap` allows.
    pub max_wait: Duration,
}

impl Default for LiveTiming {
    fn default() -> Self {
        Self {
            poll: Duration::from_secs(5),
            poll_playing: Duration::from_secs(20),
            settle: Duration::from_secs(10),
            min_gap: Duration::from_secs(30),
            max_wait: Duration::from_secs(120),
        }
    }
}

/// What the watch needs from the daemon; tests give a fake.
pub trait LiveWorld: Send + Sync {
    /// The first scan is in.
    fn ready(&self) -> bool;
    /// A launch is live: the watch sleeps.
    fn playing(&self) -> bool;
    /// The provider's change stamp (`LibraryProvider::change_stamp`), `None` when the
    /// provider gave none (its process is down or refused the call): nothing is judged
    /// then, the next poll asks again.
    fn stamp(&self) -> Option<u64>;
    /// Scans again and, when the library changed, says so (`library.changed`). False when
    /// the scan failed: the change is then still waiting, and is tried again later.
    fn rescan(&self) -> bool;

    /// Called at every poll while no game runs: the pictures of a store whose download stopped
    /// for a game or the network switch go on now, not at the next scan.
    fn resume_media(&self) {}

    /// How many other stores are watched beside the first (Epic). Each has a stamp, a
    /// rescan and retries of its own.
    fn others(&self) -> usize {
        0
    }

    /// The stamp of other store `i`, `None` when it gave none.
    fn other_stamp(&self, i: usize) -> Option<u64> {
        let _ = i;
        None
    }

    /// Scans other store `i` alone and, when the library changed, says so. False when
    /// the scan failed.
    fn other_rescan(&self, i: usize) -> bool {
        let _ = i;
        false
    }

    /// How often other store `i` is scanned again even when its stamp did not move.
    fn other_backstop(&self, i: usize) -> Option<Duration> {
        let _ = i;
        None
    }
}

/// When to scan: a stamp that differs from the last scanned one, once it has stopped
/// moving, and not sooner than `min_gap` after the last scan. Pure; times are given.
#[derive(Debug)]
pub struct Settle {
    timing: LiveTiming,
    /// The stamp of the last scan that worked, if any: with none, any stamp is a change.
    known: Option<u64>,
    /// The stamp that differs from `known`: its value, when a change was first seen since
    /// the last scan, and when the stamp last moved.
    pending: Option<Pending>,
    last_scan: Option<Instant>,
    /// Scans that failed in a row: each doubles the gap before the next try.
    failures: u32,
}

#[derive(Debug, Clone, Copy)]
struct Pending {
    stamp: u64,
    first: Instant,
    stable_since: Instant,
}

impl Settle {
    /// `known`: the stamp taken before the scan the library came from, if that scan
    /// worked.
    pub fn new(timing: LiveTiming, known: Option<u64>) -> Self {
        Self {
            timing,
            known,
            pending: None,
            last_scan: None,
            failures: 0,
        }
    }

    /// Looks at a new stamp; true when the library should be scanned now.
    pub fn observe(&mut self, now: Instant, stamp: u64) -> bool {
        if Some(stamp) == self.known {
            self.pending = None;
            return false;
        }
        let pending = match self.pending {
            Some(p) if p.stamp == stamp => p,
            other => Pending {
                stamp,
                first: other.map_or(now, |p| p.first),
                stable_since: now,
            },
        };
        self.pending = Some(pending);
        let settled = now.saturating_duration_since(pending.stable_since) >= self.timing.settle;
        let overdue = now.saturating_duration_since(pending.first) >= self.timing.max_wait;
        let gap = self
            .timing
            .min_gap
            .saturating_mul(1 << self.failures.min(5));
        let gap_kept = self
            .last_scan
            .is_none_or(|at| now.saturating_duration_since(at) >= gap);
        (settled || overdue) && gap_kept
    }

    /// The scan that `stamp` (taken **before** it) led to is done.
    pub fn scanned(&mut self, now: Instant, stamp: u64) {
        self.known = Some(stamp);
        self.pending = None;
        self.last_scan = Some(now);
        self.failures = 0;
    }

    /// The scan failed: the stamp is not taken as seen, so the change stays and is
    /// scanned again, after `min_gap`, then twice as long each time (up to 32 times).
    pub fn failed(&mut self, now: Instant) {
        self.last_scan = Some(now);
        self.failures = self.failures.saturating_add(1);
    }

    /// A launch began: what was waiting is forgotten, the first look after it starts the
    /// wait again.
    pub fn paused(&mut self) {
        self.pending = None;
    }

    /// A look that worked without a stamp to take as seen (a backstop scan while the
    /// store gave none): the time counts for the gaps, what was seen stays.
    pub fn looked(&mut self, now: Instant) {
        self.last_scan = Some(now);
        self.failures = 0;
    }

    /// The first poll of a store scanned at the daemon's start: its backstop counts
    /// from now.
    fn began(mut self, now: Instant) -> Self {
        self.last_scan = Some(now);
        self
    }

    /// Whether the backstop is due: the last scan (or failed try) was `every` ago or
    /// more, and the failures' gap is kept.
    pub fn backstop_due(&self, now: Instant, every: Duration) -> bool {
        let gap = self
            .timing
            .min_gap
            .saturating_mul(1 << self.failures.min(5));
        self.last_scan.is_some_and(|at| {
            let since = now.saturating_duration_since(at);
            since >= every && since >= gap
        })
    }
}

/// The watch's state between polls: one [`Settle`] for the first store and one for each
/// other store.
pub struct Watch {
    settle: Settle,
    others: Vec<Settle>,
    timing: LiveTiming,
}

impl Watch {
    pub fn new(timing: LiveTiming, known: Option<u64>) -> Self {
        Self {
            settle: Settle::new(timing, known),
            others: Vec::new(),
            timing,
        }
    }

    /// The other stores' turn of one poll: each looked at, and scanned when its stamp
    /// moved and settled or its backstop is due, on its own.
    ///
    /// The backstop runs also when the store gives no stamp (its data folder gone, its
    /// plugin failing): the rescan then tells a store confirmed absent (its games shown
    /// as not installed) from a failure to try again (`serve::scan_store`). The stores
    /// are asked one after another on this one thread: every call into a plugin has its
    /// own deadline (`docs/spec/plugins.md`, "Containment"), so a stuck store costs a
    /// poll at most that long, and a thread per store is not needed.
    fn tick_others(&mut self, now: Instant, world: &dyn LiveWorld) {
        let count = world.others();
        // Nothing seen yet for a store: its first stamp is a change (one cheap scan). It
        // was scanned at the daemon's start, so its backstop counts from the first poll.
        let timing = self.timing;
        self.others
            .resize_with(count, || Settle::new(timing, None).began(now));
        for (i, settle) in self.others.iter_mut().enumerate() {
            let stamp = world.other_stamp(i);
            let backstop = world
                .other_backstop(i)
                .is_some_and(|every| settle.backstop_due(now, every));
            let moved = stamp.is_some_and(|stamp| settle.observe(now, stamp));
            if !(moved || backstop) {
                continue;
            }
            match (world.other_rescan(i), stamp) {
                (true, Some(stamp)) => settle.scanned(now, stamp),
                (true, None) => settle.looked(now),
                (false, _) => settle.failed(now),
            }
        }
    }

    /// One poll at `now`; returns how long to sleep before the next. A scan runs inside it.
    pub fn tick(&mut self, now: Instant, world: &dyn LiveWorld) -> Duration {
        if !world.ready() {
            return self.timing.poll;
        }
        if world.playing() {
            self.settle.paused();
            for settle in &mut self.others {
                settle.paused();
            }
            return self.timing.poll_playing;
        }
        world.resume_media();
        self.tick_others(now, world);
        let Some(stamp) = world.stamp() else {
            return self.timing.poll;
        };
        if self.settle.observe(now, stamp) {
            if world.rescan() {
                self.settle.scanned(now, stamp);
            } else {
                self.settle.failed(now);
            }
        }
        self.timing.poll
    }
}

/// The daemon's side of the watch: Steam's files, the library and what says "playing".
pub struct SteamWorld {
    /// In its own process or in the daemon (`ASOBIA_STEAM_PROVIDER`, `config.rs`).
    pub steam: Arc<dyn LibraryProvider>,
    /// The other stores on this computer (Epic), each watched on its own.
    pub others: Vec<Arc<dyn LibraryProvider>>,
    pub host: LocalHost,
    pub store: Store,
    pub library: Arc<Library>,
    pub sources: Arc<SaveSources>,
    pub log: Arc<Log>,
    pub data_dir: PathBuf,
    /// True while a launch is live (`Launcher::busy`).
    pub playing: Box<dyn Fn() -> bool + Send + Sync>,
    /// Called when a rescan changed the library: the daemon emits `library.changed`.
    pub announce: Box<dyn Fn() + Send + Sync>,
}

impl LiveWorld for SteamWorld {
    fn ready(&self) -> bool {
        self.library.wait_ready(Duration::ZERO, || false)
    }

    fn playing(&self) -> bool {
        (self.playing)()
    }

    fn stamp(&self) -> Option<u64> {
        steam_stamp(self.steam.as_ref(), &self.host)
    }

    fn rescan(&self) -> bool {
        let before = self.library.view().version;
        let scanned = scan_steam(
            &self.store,
            self.steam.as_ref(),
            &self.host,
            (&self.sources, &self.library),
            &self.log,
        );
        scanned && self.publish(before)
    }

    fn resume_media(&self) {
        self.library.resume_store_media();
    }

    fn others(&self) -> usize {
        self.others.len()
    }

    fn other_stamp(&self, i: usize) -> Option<u64> {
        self.others.get(i)?.change_stamp(&self.host).ok()
    }

    fn other_rescan(&self, i: usize) -> bool {
        let Some(other) = self.others.get(i) else {
            return false;
        };
        let before = self.library.view().version;
        scan_store(
            &self.store,
            other.as_ref(),
            &self.host,
            &self.log,
            &self.library,
        ) && self.publish(before)
    }

    fn other_backstop(&self, _i: usize) -> Option<Duration> {
        Some(OTHER_BACKSTOP)
    }
}

/// How often another store (Epic) is scanned again whatever its stamp says: a backstop
/// for what file times cannot show. A scan of Epic reads a few small files.
pub const OTHER_BACKSTOP: Duration = Duration::from_secs(5 * 60);

impl SteamWorld {
    /// After a scan that worked: the save states, the view, and `library.changed` when the
    /// games differ from `before` (the view's version then). False when the view could
    /// not be read.
    fn publish(&self, before: u64) -> bool {
        note_known_saves(&self.store, &self.data_dir, &self.sources, &self.library);
        if let Err(e) = self.library.refresh() {
            self.log
                .line(&format!("cannot read the library: {}", e.key()));
            return false;
        }
        // The version moves only when the games differ: no change, no event.
        if self.library.view().version != before {
            self.log.line("the library changed: telling the windows");
            (self.announce)();
        }
        true
    }
}

/// The Steam provider's stamp; `None` when it gave none.
pub fn steam_stamp(steam: &dyn LibraryProvider, host: &LocalHost) -> Option<u64> {
    steam.change_stamp(host).ok()
}

/// A flag the watch's thread sleeps on, so stopping does not wait for a poll.
#[derive(Default)]
struct Stop {
    stopped: Mutex<bool>,
    changed: Condvar,
}

impl Stop {
    fn stop(&self) {
        if let Ok(mut stopped) = self.stopped.lock() {
            *stopped = true;
        }
        self.changed.notify_all();
    }

    /// Sleeps up to `time`; true when stopped.
    fn sleep(&self, time: Duration) -> bool {
        let Ok(stopped) = self.stopped.lock() else {
            return true;
        };
        match self.changed.wait_timeout_while(stopped, time, |s| !*s) {
            Ok((stopped, _)) => *stopped,
            Err(_) => true,
        }
    }
}

/// The running watch: a thread, and the means to end it.
pub struct Live {
    stop: Arc<Stop>,
    thread: Option<JoinHandle<()>>,
    /// Set by the thread as it ends, however it ends.
    ended: Arc<(Mutex<bool>, Condvar)>,
}

/// Tells [`Live::shutdown`] the thread is over, also when it returns early.
struct Ending(Arc<(Mutex<bool>, Condvar)>);

impl Drop for Ending {
    fn drop(&mut self) {
        if let Ok(mut ended) = self.0.0.lock() {
            *ended = true;
        }
        self.0.1.notify_all();
    }
}

impl Live {
    /// Starts the thread. `known`: the stamp taken before the library's first scan, set by
    /// the scan's own thread (so asking a provider in its own process for it never holds up
    /// the daemon's start) once that scan and the view's refresh worked; `None` in it, or
    /// never set, means nothing was seen yet, and the first stamp the provider gives is a
    /// change. The watch begins once the first scan is in. `None` when the thread cannot
    /// start (the library then stays as scanned).
    pub fn start(
        world: Arc<dyn LiveWorld>,
        timing: LiveTiming,
        known: Arc<OnceLock<Option<u64>>>,
    ) -> Option<Self> {
        let stop = Arc::new(Stop::default());
        let thread_stop = Arc::clone(&stop);
        let ended = Arc::new((Mutex::new(false), Condvar::new()));
        let ending = Ending(Arc::clone(&ended));
        let thread = thread::Builder::new()
            .name("library watch".into())
            .spawn(move || {
                let _ending = ending;
                // Until the first scan is in, `known` may not be set yet.
                while !world.ready() {
                    if thread_stop.sleep(timing.poll) {
                        return;
                    }
                }
                let known = known.get().copied().flatten();
                let mut watch = Watch::new(timing, known);
                loop {
                    let wait = watch.tick(Instant::now(), world.as_ref());
                    if thread_stop.sleep(wait) {
                        return;
                    }
                }
            })
            .ok()?;
        Some(Self {
            stop,
            thread: Some(thread),
            ended,
        })
    }

    /// Ends the watch and waits up to `within` for a scan in progress. False when the
    /// thread did not end in time (a scan stuck on a disk that does not answer): it is
    /// then let go, never waited for again.
    pub fn shutdown(&mut self, within: Duration) -> bool {
        self.stop.stop();
        let Some(thread) = self.thread.take() else {
            return true;
        };
        let ended = match self.ended.0.lock() {
            Ok(ended) => self
                .ended
                .1
                .wait_timeout_while(ended, within, |ended| !*ended)
                .is_ok_and(|(ended, _)| *ended),
            Err(_) => false,
        };
        if ended {
            let _ = thread.join();
        }
        ended
    }
}

/// How long dropping a [`Live`] waits for its thread.
const DROP_WAIT: Duration = Duration::from_secs(5);

impl Drop for Live {
    fn drop(&mut self) {
        self.shutdown(DROP_WAIT);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};

    use super::*;

    fn timing() -> LiveTiming {
        LiveTiming {
            poll: Duration::from_secs(5),
            poll_playing: Duration::from_secs(20),
            settle: Duration::from_secs(10),
            min_gap: Duration::from_secs(30),
            max_wait: Duration::from_secs(120),
        }
    }

    #[derive(Default)]
    struct World {
        stamp: AtomicU64,
        playing: AtomicBool,
        not_ready: AtomicBool,
        scans: AtomicUsize,
        stamps_taken: AtomicUsize,
        /// Every scan fails.
        failing: AtomicBool,
    }

    impl LiveWorld for World {
        fn ready(&self) -> bool {
            !self.not_ready.load(Ordering::Relaxed)
        }
        fn playing(&self) -> bool {
            self.playing.load(Ordering::Relaxed)
        }
        fn stamp(&self) -> Option<u64> {
            self.stamps_taken.fetch_add(1, Ordering::Relaxed);
            Some(self.stamp.load(Ordering::Relaxed))
        }
        fn rescan(&self) -> bool {
            self.scans.fetch_add(1, Ordering::Relaxed);
            !self.failing.load(Ordering::Relaxed)
        }
    }

    fn scans(w: &World) -> usize {
        w.scans.load(Ordering::Relaxed)
    }

    /// Polls every 5 s from `start` for `seconds` (the first poll at `start`), the stamp
    /// at each poll being `stamp_at(seconds since start)`.
    fn run(
        watch: &mut Watch,
        world: &World,
        start: Instant,
        seconds: u64,
        stamp_at: impl Fn(u64) -> u64,
    ) {
        let mut t = 0;
        while t <= seconds {
            world.stamp.store(stamp_at(t), Ordering::Relaxed);
            watch.tick(start + Duration::from_secs(t), world);
            t += 5;
        }
    }

    #[test]
    fn a_failed_scan_is_tried_again_later_and_less_often() {
        let (world, start) = (World::default(), Instant::now());
        world.failing.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        // A change at 0 s: settled at 10 s, then retried after 30, 60, 120, ... s.
        run(&mut watch, &world, start, 300, |_| 1);
        let failed = scans(&world);
        assert!((3..=5).contains(&failed), "{failed} tries in 300 s");
        // Once a scan works, the change is taken as seen and nothing more runs.
        world.failing.store(false, Ordering::Relaxed);
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(305),
            1200,
            |_| 1,
        );
        let after = scans(&world);
        assert_eq!(after, failed + 1, "one good scan, then quiet");
    }

    /// Steam (the first store) and one other store (Epic), each with its own stamp and
    /// scans; Steam may give no stamp, or fail every scan.
    #[derive(Default)]
    struct TwoStores {
        steam: World,
        steam_silent: AtomicBool,
        epic_silent: AtomicBool,
        epic_stamp: AtomicU64,
        epic_scans: AtomicUsize,
        epic_failing: AtomicBool,
        backstop: Option<Duration>,
    }

    impl LiveWorld for TwoStores {
        fn ready(&self) -> bool {
            true
        }
        fn playing(&self) -> bool {
            self.steam.playing()
        }
        fn stamp(&self) -> Option<u64> {
            if self.steam_silent.load(Ordering::Relaxed) {
                return None;
            }
            self.steam.stamp()
        }
        fn rescan(&self) -> bool {
            self.steam.rescan()
        }
        fn others(&self) -> usize {
            1
        }
        fn other_stamp(&self, _i: usize) -> Option<u64> {
            if self.epic_silent.load(Ordering::Relaxed) {
                return None;
            }
            Some(self.epic_stamp.load(Ordering::Relaxed))
        }
        fn other_rescan(&self, _i: usize) -> bool {
            self.epic_scans.fetch_add(1, Ordering::Relaxed);
            !self.epic_failing.load(Ordering::Relaxed)
        }
        fn other_backstop(&self, _i: usize) -> Option<Duration> {
            self.backstop
        }
    }

    fn poll_two(watch: &mut Watch, world: &TwoStores, start: Instant, from: u64, to: u64) {
        let mut t = from;
        while t <= to {
            watch.tick(start + Duration::from_secs(t), world);
            t += 5;
        }
    }

    /// One store failing, or giving no stamp, never holds another's changes back.
    #[test]
    fn each_store_is_watched_on_its_own() {
        let start = Instant::now();
        // Steam gives no stamp at all: Epic's change is still scanned once.
        let world = TwoStores::default();
        world.steam_silent.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 60);
        let first = world.epic_scans.load(Ordering::Relaxed);
        assert_eq!(first, 1, "the first stamp of a store is a change");
        world.epic_stamp.store(7, Ordering::Relaxed);
        poll_two(&mut watch, &world, start, 65, 200);
        assert_eq!(world.epic_scans.load(Ordering::Relaxed), 2);

        // Steam's scans keep failing (its retries back off): Epic's change goes through
        // on Epic's own time.
        let world = TwoStores::default();
        world.steam.failing.store(true, Ordering::Relaxed);
        world.steam.stamp.store(1, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 60);
        world.epic_stamp.store(9, Ordering::Relaxed);
        poll_two(&mut watch, &world, start, 65, 100);
        assert_eq!(world.epic_scans.load(Ordering::Relaxed), 2);
        assert!(scans(&world.steam) >= 1);

        // Epic failing does not stop Steam.
        let world = TwoStores::default();
        world.epic_failing.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 30);
        world.steam.stamp.store(3, Ordering::Relaxed);
        poll_two(&mut watch, &world, start, 35, 60);
        assert_eq!(scans(&world.steam), 1);
    }

    /// A store with a backstop is scanned again every so often, whatever its stamp.
    #[test]
    fn the_backstop_rescans_a_quiet_store_now_and_then() {
        let start = Instant::now();
        let world = TwoStores {
            backstop: Some(Duration::from_secs(300)),
            ..TwoStores::default()
        };
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 3600);
        let scans = world.epic_scans.load(Ordering::Relaxed);
        // The first stamp, then one every 5 minutes for an hour.
        assert!((11..=13).contains(&scans), "{scans}");
        // Without one, a quiet store is scanned once.
        let world = TwoStores::default();
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 3600);
        assert_eq!(world.epic_scans.load(Ordering::Relaxed), 1);
        // A store that gives no stamp at all (its folder gone, its plugin failing) is
        // still looked at by the backstop, so its absence (or return) is seen.
        let world = TwoStores {
            backstop: Some(Duration::from_secs(300)),
            ..TwoStores::default()
        };
        world.epic_silent.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 3600);
        let scans = world.epic_scans.load(Ordering::Relaxed);
        assert!((11..=12).contains(&scans), "{scans}");
        // Its scans failing: tried again, less often, never stuck.
        let world = TwoStores {
            backstop: Some(Duration::from_secs(300)),
            ..TwoStores::default()
        };
        world.epic_silent.store(true, Ordering::Relaxed);
        world.epic_failing.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        poll_two(&mut watch, &world, start, 0, 3600);
        let tries = world.epic_scans.load(Ordering::Relaxed);
        assert!((5..=12).contains(&tries), "{tries}");
    }

    #[test]
    fn nothing_changes_nothing_is_scanned() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        run(&mut watch, &world, start, 600, |_| 0);
        assert_eq!(scans(&world), 0);
    }

    #[test]
    fn a_change_is_scanned_once_it_has_held_for_the_settle_time() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        // The stamp moves at 20 s and holds.
        run(&mut watch, &world, start, 25, |t| u64::from(t >= 20));
        assert_eq!(scans(&world), 0, "5 s after the change: too early");
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(30),
            30,
            |_| 1,
        );
        assert_eq!(scans(&world), 1);
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(70),
            300,
            |_| 1,
        );
        assert_eq!(scans(&world), 1, "the scanned stamp is the known one now");
    }

    #[test]
    fn a_burst_of_twenty_rewrites_is_one_scan() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        // A new stamp at every poll for 100 s: it never holds for the settle time, so
        // nothing is scanned until the rewrites stop.
        run(&mut watch, &world, start, 100, |t| t / 5 + 1);
        assert_eq!(scans(&world), 0);
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(105),
            40,
            |_| 99,
        );
        assert_eq!(scans(&world), 1);
    }

    #[test]
    fn a_change_that_never_settles_is_scanned_at_most_every_gap() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        // A download: a new stamp at every poll, for ten minutes (120 polls). Overdue
        // after 120 s, then once per 30 s gap.
        run(&mut watch, &world, start, 600, |t| t + 1);
        let n = scans(&world);
        assert!((4..=6).contains(&n), "{n} scans");
    }

    #[test]
    fn a_second_change_right_after_a_scan_waits_for_the_gap() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        run(&mut watch, &world, start, 15, |_| 1);
        assert_eq!(scans(&world), 1, "scanned at 10 s");
        // Another change at 20 s, settled by 30 s, but the gap ends at 40 s.
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(20),
            15,
            |_| 2,
        );
        assert_eq!(scans(&world), 1);
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(40),
            5,
            |_| 2,
        );
        assert_eq!(scans(&world), 2);
    }

    #[test]
    fn nothing_is_looked_at_while_a_launch_is_live_and_it_catches_up_after() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), Some(0));
        world.playing.store(true, Ordering::Relaxed);
        run(&mut watch, &world, start, 300, |_| 7);
        assert_eq!(world.stamps_taken.load(Ordering::Relaxed), 0, "no look");
        assert_eq!(scans(&world), 0);
        let sleep = watch.tick(start + Duration::from_secs(305), &world);
        assert_eq!(sleep, Duration::from_secs(20), "slower while playing");
        world.playing.store(false, Ordering::Relaxed);
        // The first look after the game: one settle wait, then one scan.
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(310),
            30,
            |_| 7,
        );
        assert_eq!(scans(&world), 1);
        run(
            &mut watch,
            &world,
            start + Duration::from_secs(350),
            300,
            |_| 7,
        );
        assert_eq!(scans(&world), 1);
    }

    #[test]
    fn nothing_is_looked_at_before_the_first_scan_is_in() {
        let (world, start) = (World::default(), Instant::now());
        world.not_ready.store(true, Ordering::Relaxed);
        let mut watch = Watch::new(timing(), Some(0));
        run(&mut watch, &world, start, 100, |_| 5);
        assert_eq!(world.stamps_taken.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_change_during_the_scan_is_seen_by_the_next_look() {
        // The stamp is taken before the scan and kept as the known one, so a change that
        // lands during the scan differs from it.
        let mut settle = Settle::new(timing(), Some(0));
        let t0 = Instant::now();
        assert!(!settle.observe(t0, 1));
        assert!(settle.observe(t0 + Duration::from_secs(10), 1));
        settle.scanned(t0 + Duration::from_secs(10), 1);
        assert!(!settle.observe(t0 + Duration::from_secs(15), 2));
        assert!(settle.observe(t0 + Duration::from_secs(40), 2));
    }

    /// A provider stuck in a call (a disk that does not answer) never holds up the
    /// daemon's stop: the watch is let go after the wait.
    #[test]
    fn a_watch_stuck_in_a_call_is_let_go_at_shutdown() {
        struct Stuck;
        impl LiveWorld for Stuck {
            fn ready(&self) -> bool {
                true
            }
            fn playing(&self) -> bool {
                false
            }
            fn stamp(&self) -> Option<u64> {
                std::thread::sleep(Duration::from_secs(10));
                None
            }
            fn rescan(&self) -> bool {
                true
            }
        }
        let mut live = Live::start(
            Arc::new(Stuck),
            LiveTiming::default(),
            Arc::new(OnceLock::new()),
        )
        .unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let asked = Instant::now();
        assert!(!live.shutdown(Duration::from_millis(200)));
        assert!(asked.elapsed() < Duration::from_secs(2));
    }

    #[test]
    fn nothing_seen_yet_makes_the_first_stamp_a_change_and_no_stamp_judges_nothing() {
        let (world, start) = (World::default(), Instant::now());
        let mut watch = Watch::new(timing(), None);
        run(&mut watch, &world, start, 60, |_| 7);
        assert_eq!(
            scans(&world),
            1,
            "the first stamp after a failed first scan"
        );
    }

    #[test]
    fn the_thread_stops_at_once() {
        let world = Arc::new(World::default());
        let started = Instant::now();
        let mut live =
            Live::start(world, LiveTiming::default(), Arc::new(OnceLock::new())).unwrap();
        assert!(live.shutdown(Duration::from_secs(4)));
        assert!(started.elapsed() < Duration::from_secs(4));
    }
}
