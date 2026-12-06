//! Fake ports: a clock that only moves when the pipeline sleeps, a game
//! that is a script over that clock, save files with a version number, a
//! vault that keeps a list, and a session table.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use asobia_api::{
    AccountsReport, ClientCursor, ClientNews, ClientSays, CopyRecord, HostApi, HostPath,
    LaunchPlan, LaunchStep, LibraryProvider, ProviderDescriptor, ProviderError, ProviderHealth,
    ProviderId, ScanReport, ScanRequest,
};
use jiff::{SignedDuration, Timestamp};
use uuid::Uuid;

use crate::launch::{
    CancelFlag, Clock, Events, GameId, LastState, LaunchEvent, Playtime, PortError, PortErrorKind,
    Processes, Sample, Saves, Sessions, SnapshotKind, SnapshotRef, SnapshotRequest, Taken, Tracker,
    TreeSample, Watch,
};

// ----- the clock ---------------------------------------------------------

/// Something that happens to the computer at a moment of the fake clock.
#[derive(Debug, Clone, Copy)]
pub enum Happening {
    /// The computer slept: the wall clock moved by `wall`, the monotonic
    /// one by `monotonic` (0 on Linux, where it stops during sleep).
    Sleep { wall: Duration, monotonic: Duration },
    /// The user asked to stop.
    Cancel,
    /// The game wrote its save files.
    WriteSaves,
    /// Another command takes the vault and holds it until this time
    /// (counted from the start of the test).
    HoldVault(Duration),
}

#[derive(Debug)]
struct ClockState {
    monotonic: Cell<Duration>,
    wall: Cell<Timestamp>,
    plan: RefCell<Vec<(Duration, Happening)>>,
    cancel: CancelFlag,
    vault: Rc<RefCell<FakeVault>>,
}

/// The fake clock. Cheap to clone; every clone is the same clock.
#[derive(Debug, Clone)]
pub struct FakeClock(Rc<ClockState>);

impl FakeClock {
    fn new(vault: Rc<RefCell<FakeVault>>) -> Self {
        let start = Timestamp::from_second(1_800_000_000).unwrap_or(Timestamp::UNIX_EPOCH);
        Self(Rc::new(ClockState {
            monotonic: Cell::new(Duration::from_secs(1000)),
            wall: Cell::new(start),
            plan: RefCell::new(Vec::new()),
            cancel: CancelFlag::new(),
            vault,
        }))
    }

    /// Makes `what` happen once the monotonic clock reaches `at` (counted
    /// from the start of the test).
    pub fn at(&self, at: Duration, what: Happening) {
        let at = Duration::from_secs(1000) + at;
        self.0.plan.borrow_mut().push((at, what));
        self.0.plan.borrow_mut().sort_by_key(|(t, _)| *t);
    }

    pub fn cancel_flag(&self) -> CancelFlag {
        self.0.cancel.clone()
    }

    /// Time since the start of the test.
    pub fn elapsed(&self) -> Duration {
        self.0.monotonic.get() - Duration::from_secs(1000)
    }

    fn advance(&self, by: Duration) {
        self.0.monotonic.set(self.0.monotonic.get() + by);
        self.move_wall(by);
        loop {
            let due = {
                let mut plan = self.0.plan.borrow_mut();
                match plan.first() {
                    Some((at, _)) if *at <= self.0.monotonic.get() => Some(plan.remove(0).1),
                    _ => None,
                }
            };
            match due {
                Some(Happening::Sleep { wall, monotonic }) => {
                    self.0.monotonic.set(self.0.monotonic.get() + monotonic);
                    self.move_wall(wall);
                }
                Some(Happening::Cancel) => self.0.cancel.cancel(),
                Some(Happening::WriteSaves) => self.0.vault.borrow_mut().version += 1,
                Some(Happening::HoldVault(until)) => {
                    self.0.vault.borrow_mut().busy_until = Some(until);
                }
                None => break,
            }
        }
    }

    fn move_wall(&self, by: Duration) {
        let by = SignedDuration::try_from(by).unwrap_or(SignedDuration::ZERO);
        let wall = self
            .0
            .wall
            .get()
            .checked_add(by)
            .unwrap_or(self.0.wall.get());
        self.0.wall.set(wall);
    }
}

impl Clock for FakeClock {
    fn monotonic(&self) -> Duration {
        self.0.monotonic.get()
    }
    fn wall(&self) -> Timestamp {
        self.0.wall.get()
    }
    fn sleep(&self, duration: Duration) {
        self.advance(duration);
    }
}

// ----- the world ---------------------------------------------------------

/// The game's processes as a script: what a look sees, by time since the
/// step ran.
pub type Script = Rc<dyn Fn(Duration) -> Result<Sample, PortError>>;

pub struct FakeGame {
    pub already_running: bool,
    pub start_error: Option<PortError>,
    pub script: Script,
    /// Steps run successfully.
    pub started: u32,
    pub started_at: Option<Duration>,
    pub last_step: Option<LaunchStep>,
    pub last_watch: Option<Watch>,
    pub samples: u32,
    /// When (after the step) a process of the game ends, for a tracker
    /// that can wait on its handle: `wait` then comes back at that moment.
    /// `None`: the tracker only sleeps.
    pub ends_at: Option<Duration>,
}

#[derive(Debug, Clone)]
pub struct FakeSnapshot {
    pub id: Uuid,
    pub kind: SnapshotKind,
    pub session: Uuid,
    /// The save files' version it holds.
    pub version: u64,
    pub complete: bool,
    /// Taken at this time since the start of the test.
    pub at: Duration,
    /// Written whole (a failed write is never listed; this stays true).
    pub whole: bool,
}

#[derive(Debug, Default)]
pub struct FakeVault {
    pub has_rules: bool,
    /// The save files' content, as a version number.
    pub version: u64,
    /// While the clock is before this, every look at the files finds them
    /// changed (the game keeps writing after its exit).
    pub changing_until: Option<Duration>,
    pub snapshots: Vec<FakeSnapshot>,
    /// The scan says a snapshot would be incomplete (a link, a lost root).
    pub scan_incomplete: bool,
    /// The snapshot gets written, but says it is incomplete (a busy file).
    pub reads_incomplete: bool,
    /// Snapshots of these kinds fail.
    pub failing: Vec<SnapshotKind>,
    pub compare_fails: bool,
    pub fingerprint_fails: bool,
    /// Another command holds the vault until this time: every call that
    /// needs the vault answers "busy".
    pub busy_until: Option<Duration>,
    /// Calls answered "busy".
    pub busy_answers: u32,
    pub fingerprints: u32,
}

#[derive(Debug, Clone)]
pub struct FakeRow {
    pub id: Uuid,
    pub started: Timestamp,
    pub last_seen: Timestamp,
    pub ended: Option<Timestamp>,
    pub played_s: u64,
    /// Left open by an earlier launch that died.
    pub stale: bool,
}

#[derive(Debug, Default)]
pub struct FakeDb {
    /// Another launch holds the game's lock.
    pub locked_elsewhere: bool,
    pub lock_fails: bool,
    pub held: bool,
    pub rows: Vec<FakeRow>,
    /// Heartbeats: (time since the start of the test, played seconds).
    pub touches: Vec<(Duration, u64)>,
    pub start_fails: bool,
    pub touch_fails: bool,
    pub end_fails: bool,
    pub imported_seconds: u64,
}

/// The fake computer.
#[derive(Clone)]
pub struct World {
    pub clock: FakeClock,
    pub game: Rc<RefCell<FakeGame>>,
    pub vault: Rc<RefCell<FakeVault>>,
    pub db: Rc<RefCell<FakeDb>>,
}

impl World {
    /// A game with save rules and no snapshot yet, whose processes follow
    /// `script`.
    pub fn new(script: impl Fn(Duration) -> Result<Sample, PortError> + 'static) -> Self {
        let vault = Rc::new(RefCell::new(FakeVault {
            has_rules: true,
            version: 1,
            ..FakeVault::default()
        }));
        Self {
            clock: FakeClock::new(vault.clone()),
            game: Rc::new(RefCell::new(FakeGame {
                already_running: false,
                start_error: None,
                script: Rc::new(script),
                started: 0,
                started_at: None,
                last_step: None,
                last_watch: None,
                samples: 0,
                ends_at: None,
            })),
            vault,
            db: Rc::new(RefCell::new(FakeDb::default())),
        }
    }

    pub fn processes(&self) -> FakeProcesses {
        FakeProcesses(self.clone())
    }

    pub fn saves(&self) -> FakeSaves {
        FakeSaves(self.clone())
    }

    pub fn sessions(&self) -> FakeSessions {
        FakeSessions(self.clone())
    }

    /// The wall clock now.
    pub fn clock_wall(&self) -> Timestamp {
        self.clock.wall()
    }

    /// The snapshots taken, as (kind, version of the files they hold).
    pub fn snapshots(&self) -> Vec<(SnapshotKind, u64)> {
        self.vault
            .borrow()
            .snapshots
            .iter()
            .map(|s| (s.kind, s.version))
            .collect()
    }
}

// ----- the game's processes ------------------------------------------------

/// A tree that runs for `secs` seconds after the step, then is gone.
pub fn tree_for(secs: u64) -> impl Fn(Duration) -> Result<Sample, PortError> {
    move |t| {
        let alive = t < Duration::from_secs(secs);
        Ok(Sample {
            tree: Some(TreeSample {
                live: usize::from(alive),
                all_live: usize::from(alive),
                root_exited: !alive,
            }),
            in_dirs: 0,
        })
    }
}

/// A store game that shows up in its folder from `from` to `until`
/// seconds after the client command.
pub fn folder_between(from: u64, until: u64) -> impl Fn(Duration) -> Result<Sample, PortError> {
    move |t| {
        let running = t >= Duration::from_secs(from) && t < Duration::from_secs(until);
        Ok(Sample {
            tree: None,
            in_dirs: usize::from(running),
        })
    }
}

pub struct FakeProcesses(World);

struct FakeTracker {
    world: World,
    started_at: Duration,
}

impl Tracker for FakeTracker {
    fn sample(&mut self) -> Result<Sample, PortError> {
        let since = self.world.clock.elapsed().saturating_sub(self.started_at);
        let script = self.world.game.borrow().script.clone();
        self.world.game.borrow_mut().samples += 1;
        script(since)
    }

    fn wait(&mut self, clock: &dyn Clock, most: Duration) {
        let since = self.world.clock.elapsed().saturating_sub(self.started_at);
        let ends_at = self.world.game.borrow().ends_at;
        match ends_at {
            Some(end) if end > since && end - since < most => clock.sleep(end - since),
            _ => clock.sleep(most),
        }
    }
}

impl Processes for FakeProcesses {
    fn running_in(&mut self, _watch: &Watch) -> Result<bool, PortError> {
        Ok(self.0.game.borrow().already_running)
    }

    fn start(&mut self, step: &LaunchStep, watch: &Watch) -> Result<Box<dyn Tracker>, PortError> {
        let mut game = self.0.game.borrow_mut();
        if let Some(error) = game.start_error.clone() {
            return Err(error);
        }
        let started_at = self.0.clock.elapsed();
        game.started += 1;
        game.started_at = Some(started_at);
        game.last_step = Some(step.clone());
        game.last_watch = Some(watch.clone());
        Ok(Box::new(FakeTracker {
            world: self.0.clone(),
            started_at,
        }))
    }
}

// ----- saves -----------------------------------------------------------------

pub struct FakeSaves(World);

impl Saves for FakeSaves {
    fn compare_with_last(&mut self, _game: &GameId) -> Result<LastState, PortError> {
        let now = self.0.clock.elapsed();
        let mut vault = self.0.vault.borrow_mut();
        if !vault.has_rules {
            return Ok(LastState::NoRules);
        }
        if vault.busy_until.is_some_and(|until| now < until) {
            vault.busy_answers += 1;
            return Err(PortError::new(PortErrorKind::Busy, "the vault is busy"));
        }
        if vault.compare_fails {
            return Err(PortError::failed("a manifest cannot be read"));
        }
        Ok(match vault.snapshots.last() {
            None => LastState::NoSnapshot,
            Some(last) if last.version == vault.version => LastState::Same { snapshot: last.id },
            Some(last) => LastState::Changed {
                snapshot: last.id,
                changed: 1,
                added: 0,
                gone: 0,
            },
        })
    }

    fn snapshot(&mut self, request: &SnapshotRequest) -> Result<Taken, PortError> {
        let at = self.0.clock.elapsed();
        let mut vault = self.0.vault.borrow_mut();
        if !vault.has_rules {
            return Ok(Taken::NoRules);
        }
        if vault.busy_until.is_some_and(|until| at < until) {
            vault.busy_answers += 1;
            return Err(PortError::new(PortErrorKind::Busy, "the vault is busy"));
        }
        if vault.failing.contains(&request.kind) {
            // The vault writes the manifest last: a failure leaves nothing.
            return Err(PortError::failed("the disk is full"));
        }
        if vault.scan_incomplete && !request.allow_incomplete {
            return Ok(Taken::RefusedIncomplete);
        }
        let complete = !vault.scan_incomplete && !vault.reads_incomplete;
        let id = Uuid::from_u128(
            0x0193_0000_0000_7000_8000_0000_0000_1000 + vault.snapshots.len() as u128,
        );
        let snapshot = FakeSnapshot {
            id,
            kind: request.kind,
            session: request.session,
            version: vault.version,
            complete,
            at,
            whole: true,
        };
        vault.snapshots.push(snapshot);
        Ok(Taken::Snapshot(SnapshotRef {
            id,
            kind: request.kind,
            complete,
        }))
    }

    fn fingerprint(&mut self, _game: &GameId) -> Result<u64, PortError> {
        let now = self.0.clock.elapsed();
        let mut vault = self.0.vault.borrow_mut();
        vault.fingerprints += 1;
        if vault.fingerprint_fails {
            return Err(PortError::failed("cannot list the save folder"));
        }
        if vault.changing_until.is_some_and(|until| now < until) {
            vault.version += 1;
        }
        Ok(vault.version)
    }

    fn knows_paths(&mut self, _game: &GameId) -> bool {
        self.0.vault.borrow().has_rules
    }
}

// ----- sessions ----------------------------------------------------------------

pub struct FakeSessions(World);

impl Sessions for FakeSessions {
    fn lock_game(&mut self, _game: &GameId) -> Result<(), PortError> {
        let mut db = self.0.db.borrow_mut();
        if db.lock_fails {
            return Err(PortError::failed("cannot create the lock file"));
        }
        if db.locked_elsewhere || db.held {
            return Err(PortError::new(PortErrorKind::Busy, "another launch runs"));
        }
        db.held = true;
        Ok(())
    }

    fn unlock_game(&mut self, _game: &GameId) {
        self.0.db.borrow_mut().held = false;
    }

    fn close_stale(&mut self, _game: &GameId) -> Result<u64, PortError> {
        let mut db = self.0.db.borrow_mut();
        let mut closed = 0;
        for row in db.rows.iter_mut().filter(|r| r.ended.is_none()) {
            row.ended = Some(row.last_seen);
            closed += 1;
        }
        Ok(closed)
    }

    fn start(&mut self, session: Uuid, _game: &GameId, at: Timestamp) -> Result<(), PortError> {
        let mut db = self.0.db.borrow_mut();
        if db.start_fails {
            return Err(PortError::failed("the database is locked"));
        }
        if db.rows.iter().any(|r| r.ended.is_none()) {
            return Err(PortError::failed("the game already has an open session"));
        }
        db.rows.push(FakeRow {
            id: session,
            started: at,
            last_seen: at,
            ended: None,
            played_s: 0,
            stale: false,
        });
        Ok(())
    }

    fn touch(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError> {
        let now = self.0.clock.elapsed();
        let mut db = self.0.db.borrow_mut();
        if db.touch_fails {
            return Err(PortError::failed("the database is locked"));
        }
        db.touches.push((now, played_s));
        let row = db
            .rows
            .iter_mut()
            .find(|r| r.id == session && r.ended.is_none())
            .ok_or_else(|| PortError::new(PortErrorKind::NotFound, "no open session"))?;
        row.last_seen = row.last_seen.max(at);
        row.played_s = row.played_s.max(played_s);
        Ok(())
    }

    fn end(&mut self, session: Uuid, at: Timestamp, played_s: u64) -> Result<(), PortError> {
        let mut db = self.0.db.borrow_mut();
        let fails = db.end_fails;
        let row = db
            .rows
            .iter_mut()
            .find(|r| r.id == session && r.ended.is_none())
            .ok_or_else(|| PortError::new(PortErrorKind::NotFound, "no open session"))?;
        if fails {
            // The row stays open; the test closes it "at the next start".
            row.ended = Some(row.last_seen);
            row.stale = true;
            return Err(PortError::failed("the database is locked"));
        }
        row.ended = Some(at.max(row.last_seen));
        row.last_seen = row.last_seen.max(at);
        row.played_s = row.played_s.max(played_s);
        Ok(())
    }

    fn playtime(&mut self, _game: &GameId) -> Result<Playtime, PortError> {
        let db = self.0.db.borrow();
        Ok(Playtime {
            own_seconds: db.rows.iter().map(|r| r.played_s).sum(),
            imported_seconds: db.imported_seconds,
        })
    }
}

// ----- events and the provider ---------------------------------------------------

#[derive(Default)]
pub struct Recorder {
    pub events: Vec<LaunchEvent>,
}

impl Events for Recorder {
    fn emit(&mut self, event: &LaunchEvent) {
        self.events.push(event.clone());
    }
}

/// A provider that answers every launch with the same plan.
///
/// `words`: what its store client says, as (look, word): the cursor counts
/// the calls of [`LibraryProvider::launch_news`], so the word of look `n`
/// is heard at the `n`-th look after the step (look 1 right after it, then
/// one every poll). No words: the provider cannot tell (`Unsupported`).
/// `failing_reads`: how many reads after the step fail first (the log
/// could not be read just then).
pub struct FakeProvider {
    pub plan: Result<LaunchPlan, ProviderError>,
    pub words: Vec<(u64, ClientSays)>,
    pub failing_reads: std::sync::atomic::AtomicU32,
}

impl LibraryProvider for FakeProvider {
    fn descriptor(&self) -> ProviderDescriptor {
        ProviderDescriptor {
            id: ProviderId("fake".to_owned()),
            capabilities: Vec::new(),
            permissions: Vec::new(),
        }
    }
    fn health(&self, _host: &dyn HostApi) -> ProviderHealth {
        ProviderHealth::ok()
    }
    fn accounts(&self, _host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        Err(ProviderError::Unsupported)
    }
    fn scan(&self, _host: &dyn HostApi, _r: &ScanRequest) -> Result<ScanReport, ProviderError> {
        Err(ProviderError::Unsupported)
    }
    fn launch_plan(
        &self,
        _host: &dyn HostApi,
        _copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        self.plan.clone()
    }
    fn launch_news(
        &self,
        _host: &dyn HostApi,
        _copy: &CopyRecord,
        since: Option<ClientCursor>,
    ) -> Result<ClientNews, ProviderError> {
        if self.words.is_empty() {
            return Err(ProviderError::Unsupported);
        }
        let failing = self
            .failing_reads
            .load(std::sync::atomic::Ordering::Relaxed);
        if since.is_some() && failing > 0 {
            self.failing_reads
                .store(failing - 1, std::sync::atomic::Ordering::Relaxed);
            return Err(ProviderError::Unsupported);
        }
        let look = since.map_or(0, |c| c.0 + 1);
        Ok(ClientNews {
            cursor: ClientCursor(look),
            said: self
                .words
                .iter()
                .find(|(at, _)| *at == look)
                .map(|(_, w)| *w),
        })
    }
}

/// The plan gate of the tests, by spelling (no file system here): a program
/// inside the copy's folder, and the fake Steam's own client. `dirs`: the
/// folders it vouches for (its own reading); `changed`: what it admitted no
/// longer holds at the start.
#[derive(Default)]
pub struct FakeGate {
    pub dirs: Option<Vec<HostPath>>,
    pub changed: bool,
}

/// The store client the fake caller found itself.
pub const TRUSTED_CLIENT: &str = r"C:\Steam\steam.exe";

impl crate::launch::PlanGate for FakeGate {
    fn admit(&self, step: &LaunchStep, copy: &CopyRecord) -> Result<LaunchStep, &'static str> {
        let os = asobia_api::HostOs::Windows;
        match step {
            LaunchStep::Spawn { exe, .. } => {
                let folder = copy
                    .install
                    .installation()
                    .map(|i| i.dir.comparison_key(os))
                    .ok_or("exe")?;
                let inside = exe
                    .comparison_key(os)
                    .strip_prefix(folder.trim_end_matches('/'))
                    .is_some_and(|rest| rest.starts_with('/') && rest.len() > 1);
                inside.then(|| step.clone()).ok_or("exe")
            }
            LaunchStep::ClientCommand { client, .. } => {
                let trusted =
                    client.comparison_key(os) == HostPath::new(TRUSTED_CLIENT).comparison_key(os);
                trusted.then(|| step.clone()).ok_or("client")
            }
            _ => Err("exe"),
        }
    }

    fn tracking_dirs(&self, _copy: &CopyRecord) -> Option<Vec<HostPath>> {
        self.dirs.clone()
    }

    fn still_holds(&self, _copy: &CopyRecord) -> Result<(), &'static str> {
        if self.changed { Err("command") } else { Ok(()) }
    }
}
