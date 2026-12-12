//! The jobs and the owners as plain data, and every rule of the queue. No threads, no
//! clock: the [`Scheduler`](crate::Scheduler) calls these in order and runs what
//! [`Queue::take_starts`] hands out. The invariants (`docs/spec/install.md`,
//! "Invariants") are tested here, one test each, and together by a property test:
//!
//! - **Q1** at most one job per game is active (queued, running, paused or held);
//! - **Q2** at most `per_disk` jobs run on one disk (a job that was asked to stop still
//!   runs until its engine returns);
//! - **Q3** nothing starts while a game runs, and every running job is asked to stop
//!   (but an uninstall whose files already go: it ends by itself); a job held for a
//!   game goes on by itself once no game runs, a job the user paused does not;
//! - **Q4** an update, a repair or an uninstall goes only to the engine that installed
//!   the game (its owner); a game no engine of Asobia installed is not touched;
//! - **Q5** a finished install records its engine as the owner, a finished uninstall
//!   forgets it; a failed or cancelled job changes no owner;
//! - **Q6** after a restart a job that ran or waited goes on from the bytes it had, a
//!   paused one stays paused, and a finished one is gone;
//! - **Q7** jobs of one disk start in the order they came;
//! - **Q8** once an uninstall's files began to go it is neither paused nor cancelled nor
//!   held for a game (also after a restart, and it starts first on its disk), and after a
//!   restart it goes on deleting without a new copy of the saves (a copy of a
//!   half-deleted folder would pass for the newest one);
//! - **Q9** a game whose files an update, a repair or an uninstall began to change and
//!   that did not finish is **unfinished**: no launch until an update, a repair, an
//!   install or an uninstall of it finishes (cancelling keeps half an update on the disk).
//!   A run whose engine failed before it touched any file ([`Failure::untouched`]) takes
//!   back the mark it set; a mark set earlier stays.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};

/// A job, as the daemon names it (a UUID).
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(pub String);

/// What a job does to a game.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verb {
    Install,
    Update,
    /// Checks the game's files and fetches what is broken.
    Repair,
    /// Removes the game's files (after a copy of its saves, `docs/spec/install.md`).
    Uninstall,
}

/// Where a job is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Waits for its turn (another job runs on its disk).
    Queued,
    Running,
    /// The user paused it: it waits for the user.
    Paused,
    /// A game runs: it waits for it to end, then goes on by itself.
    Held,
    Done,
    Failed,
    Cancelled,
}

impl Phase {
    /// The job is over: nothing will change it again.
    pub fn is_final(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// What part of its work a running job is in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// The copy of the saves before an uninstall.
    Saves,
    /// The engine's own work.
    #[default]
    Work,
}

/// The copy of the saves an uninstall demands before the files go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavesCopy {
    /// A complete copy, or no uninstall.
    #[default]
    Required,
    /// A copy, even one that misses files: the user was told and said yes.
    AllowIncomplete,
    /// No copy: the user said "uninstall without a copy" (nobody knows where the saves
    /// are, or the game keeps none).
    Skip,
}

/// The game in its store, as the engine knows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Target {
    /// The provider of the game's copy, such as `epic`.
    pub provider: String,
    /// The copy's id in its store (Epic: the AppName).
    pub external_id: String,
}

/// Why a job failed: a stable machine key (the window translates it) and whether the same
/// job may work if simply tried again.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    pub kind: String,
    pub retryable: bool,
    /// The engine no longer has the game all the same (an uninstall that could not delete
    /// every file: the engine forgot it): the owner is forgotten as by a finished
    /// uninstall, while the job still says what went wrong.
    #[serde(default, skip_serializing_if = "is_false")]
    pub gone: bool,
    /// The game's folder, when the failure is about files left in it (the window names
    /// it). Personal: never in a log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
    /// The engine surely changed no file of the game before it failed (it never began its
    /// work: the network switch off, no sign-in, its program missing, the game not
    /// there): a game this job's run marked unfinished is whole again (Q9). False when
    /// the engine cannot tell.
    #[serde(default, skip_serializing_if = "is_false")]
    pub untouched: bool,
}

impl Failure {
    pub fn new(kind: &str, retryable: bool) -> Self {
        Self {
            kind: kind.to_owned(),
            retryable,
            gone: false,
            folder: None,
            untouched: false,
        }
    }

    /// A failure before the engine changed any file of the game (see
    /// [`Failure::untouched`]).
    pub fn untouched(kind: &str, retryable: bool) -> Self {
        Self {
            untouched: true,
            ..Self::new(kind, retryable)
        }
    }

    /// A failure after which the engine no longer has the game (see [`Failure::gone`]).
    pub fn gone(kind: &str, folder: Option<String>) -> Self {
        Self {
            gone: true,
            folder,
            ..Self::new(kind, false)
        }
    }
}

// Not derived: the folder may hold the user's name.
impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Failure")
            .field("kind", &self.kind)
            .field("retryable", &self.retryable)
            .field("gone", &self.gone)
            .field("folder", &self.folder.is_some())
            .field("untouched", &self.untouched)
            .finish()
    }
}

/// Why [`Queue::launch_starts`] refused a launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchRefused {
    /// An update, a repair or an uninstall of the game is on its way: this job.
    Busy(JobId),
    /// An update, a repair or an uninstall of the game began and did not finish (Q9).
    Unfinished,
}

/// What a running job was asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stop {
    /// The user paused it.
    Pause,
    /// A game started.
    Hold,
    /// The user cancelled it.
    Cancel,
    /// The daemon stops: the job goes on at the next start.
    Shutdown,
}

/// One job.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Job {
    pub id: JobId,
    /// The library's game id.
    pub game: String,
    pub target: Target,
    pub verb: Verb,
    /// The engine that does it.
    pub engine: String,
    /// The disk it works on: jobs of one disk take turns.
    pub disk: String,
    pub phase: Phase,
    /// Bytes done so far; where a job goes on from after a pause or a restart.
    #[serde(default)]
    pub done_bytes: u64,
    #[serde(default)]
    pub total_bytes: Option<u64>,
    #[serde(default)]
    pub saves_copy: SavesCopy,
    /// With [`Phase::Failed`].
    #[serde(default)]
    pub failure: Option<Failure>,
    /// The order jobs came in.
    pub order: u64,
    /// What the running job was asked to do; never saved.
    #[serde(skip)]
    pub stopping: Option<Stop>,
    /// The part of its work a running job is in; never saved.
    #[serde(skip)]
    pub stage: Stage,
    /// Bytes a second, measured while it runs; never saved.
    #[serde(skip)]
    pub rate_bps: Option<u64>,
    /// An uninstall whose files began to go (its engine was started): it can no longer be
    /// paused or cancelled, and a restart goes on deleting without a new copy (Q8). Saved.
    #[serde(default, skip_serializing_if = "is_false")]
    pub files_going: bool,
    /// Something asked the running job to stop since it started (even if taken back): an
    /// engine that stops without any ask failed. Never saved.
    #[serde(skip)]
    pub stop_asked: bool,
    /// This run marked the game unfinished (Q9; it was whole before): a failure that
    /// touched no file takes the mark back. Never saved: after a restart the mark stays.
    #[serde(skip)]
    pub marked_unfinished: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Job {
    /// Queued, running, paused or held.
    pub fn is_active(&self) -> bool {
        !self.phase.is_final()
    }

    /// Whether the user may still pause or cancel it (Q8).
    pub fn stoppable(&self) -> bool {
        self.is_active() && !self.files_going
    }

    /// Asks the running job to stop.
    fn ask(&mut self, stop: Stop) {
        self.stopping = Some(stop);
        self.stop_asked = true;
    }

    /// Seconds left at the measured rate, when both are known.
    pub fn eta_s(&self) -> Option<u64> {
        let rate = self.rate_bps.filter(|&r| r > 0)?;
        let left = self.total_bytes?.saturating_sub(self.done_bytes);
        Some(left.div_ceil(rate))
    }
}

/// A game an engine of Asobia installed: only that engine updates, repairs or removes it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Installation {
    pub game: String,
    pub target: Target,
    pub engine: String,
    /// The last folder the engine named for the game's files ([`Queue::remember_folder`]):
    /// kept so that an uninstall after the engine forgot the game can still name what
    /// stayed. Personal: never in a log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

// Not derived: the folder may hold the user's name.
impl std::fmt::Debug for Installation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Installation")
            .field("game", &self.game)
            .field("target", &self.target)
            .field("engine", &self.engine)
            .field("folder", &self.folder.is_some())
            .finish()
    }
}

/// A new job.
#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub id: JobId,
    pub game: String,
    pub target: Target,
    pub verb: Verb,
    pub engine: String,
    pub disk: String,
    pub saves_copy: SavesCopy,
}

/// What [`Queue::add`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    /// A new job, queued.
    New(JobId),
    /// The game already had an active job of the same verb: that one (pressing Download
    /// twice is one download).
    Existing(JobId),
}

/// Why [`Queue::add`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refused {
    /// The game has an active job of another verb.
    GameBusy(JobId),
    /// No engine of Asobia installed the game (its store's own launcher did), or another
    /// engine did: an update, a repair or an uninstall is not this engine's to do.
    NotOurs,
}

/// Why a job cannot be paused, resumed or cancelled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotStoppable {
    /// It is over, or unknown.
    NotActive,
    /// An uninstall whose files already go (Q8): it ends by itself.
    FilesGoing,
}

/// How a running job ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Finished,
    /// The engine stopped because it was asked to ([`Stop`]).
    Stopped,
    Failed(Failure),
}

/// What the queue keeps between runs: the active jobs, the owners and the games whose
/// files a job left unfinished (Q9).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub version: u32,
    #[serde(default)]
    pub jobs: Vec<Job>,
    #[serde(default)]
    pub owners: Vec<Installation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unfinished: Vec<String>,
}

impl Saved {
    /// The version of [`Saved`] this crate writes and reads.
    pub const VERSION: u32 = 1;
}

/// The jobs and the owners; see the module docs for the rules.
#[derive(Debug, Clone)]
pub struct Queue {
    jobs: Vec<Job>,
    owners: Vec<Installation>,
    /// Games whose files a job began to change and did not finish (Q9).
    unfinished: Vec<String>,
    per_disk: usize,
    playing: bool,
    /// The daemon stops: nothing starts any more.
    closed: bool,
    next_order: u64,
    /// How many finished jobs stay listed (the window shows what just ended).
    keep_finished: usize,
}

impl Queue {
    /// How many finished jobs a queue keeps listed.
    pub const KEEP_FINISHED: usize = 8;

    /// An empty queue that runs at most `per_disk` jobs per disk (at least one).
    pub fn new(per_disk: usize) -> Self {
        Self {
            jobs: Vec::new(),
            owners: Vec::new(),
            unfinished: Vec::new(),
            per_disk: per_disk.max(1),
            playing: false,
            closed: false,
            next_order: 0,
            keep_finished: Self::KEEP_FINISHED,
        }
    }

    /// The queue of the last run (Q6): jobs that ran or waited go on from their bytes, a
    /// paused one stays paused, finished ones are gone. The file is checked again by the
    /// rules of [`Queue::add`] (Q1, Q4): a job it should never have held is left out.
    pub fn restore(saved: Saved, per_disk: usize) -> Self {
        let mut queue = Self::new(per_disk);
        // One owner per game, the last one written winning (as `set_owner` does), without
        // a pass over the list per owner: a large file must not stall the start.
        let mut owner_at: HashMap<String, usize> = HashMap::new();
        for owner in saved.owners {
            match owner_at.get(&owner.game) {
                Some(&i) => queue.owners[i] = owner,
                None => {
                    owner_at.insert(owner.game.clone(), queue.owners.len());
                    queue.owners.push(owner);
                }
            }
        }
        for game in saved.unfinished {
            if !queue.unfinished.contains(&game) {
                queue.unfinished.push(game);
            }
        }
        let mut seen_games = HashSet::new();
        for mut job in saved.jobs {
            // A file with two jobs for one game (written by hand): the first stays (Q1).
            if job.phase.is_final() || seen_games.contains(&job.game) {
                continue;
            }
            // Q4 again: only the owner's engine updates, repairs or removes a game, and
            // with the owner's own target; nobody installs over another engine's game.
            let owner = owner_at.get(&job.game).map(|&i| &queue.owners[i]);
            let allowed = match job.verb {
                Verb::Install => owner.is_none_or(|o| o.engine == job.engine),
                Verb::Update | Verb::Repair | Verb::Uninstall => {
                    owner.is_some_and(|o| o.engine == job.engine && o.target == job.target)
                }
            };
            if !allowed {
                continue;
            }
            seen_games.insert(job.game.clone());
            if matches!(job.phase, Phase::Running | Phase::Held) {
                job.phase = Phase::Queued;
            }
            job.files_going &= job.verb == Verb::Uninstall;
            job.stopping = None;
            job.stop_asked = false;
            job.stage = Stage::default();
            job.rate_bps = None;
            job.failure = None;
            queue.next_order = queue.next_order.max(job.order.saturating_add(1));
            queue.jobs.push(job);
        }
        queue.jobs.sort_by_key(|j| j.order);
        queue
    }

    /// What to keep for the next run.
    pub fn saved(&self) -> Saved {
        Saved {
            version: Saved::VERSION,
            jobs: self
                .jobs
                .iter()
                .filter(|j| j.is_active())
                .cloned()
                .collect(),
            owners: self.owners.clone(),
            unfinished: self.unfinished.clone(),
        }
    }

    /// Every job listed: the active ones and the last few that ended, in the order they
    /// came.
    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    pub fn get(&self, id: &JobId) -> Option<&Job> {
        self.jobs.iter().find(|j| &j.id == id)
    }

    /// The game's active job.
    pub fn active_of(&self, game: &str) -> Option<&Job> {
        self.jobs.iter().find(|j| j.game == game && j.is_active())
    }

    /// The engine of Asobia that installed the game.
    pub fn owner_of(&self, game: &str) -> Option<&Installation> {
        self.owners.iter().find(|o| o.game == game)
    }

    pub fn owners(&self) -> &[Installation] {
        &self.owners
    }

    /// Keeps `folder` as the last folder the owner's engine named for the game's files
    /// ([`Installation::folder`]). Nothing for a game no engine of Asobia installed.
    pub fn remember_folder(&mut self, game: &str, folder: &str) {
        if let Some(owner) = self.owners.iter_mut().find(|o| o.game == game) {
            owner.folder = Some(folder.to_owned());
        }
    }

    /// Whether a job goes on without the user: one queued, running or held (a paused one
    /// waits for the user). The daemon stays while one does, window or not.
    pub fn goes_on(&self) -> bool {
        self.jobs
            .iter()
            .any(|j| matches!(j.phase, Phase::Queued | Phase::Running | Phase::Held))
    }

    /// Whether a job began to change the game's files and did not finish (Q9).
    pub fn is_unfinished(&self, game: &str) -> bool {
        self.unfinished.iter().any(|g| g == game)
    }

    /// Ends every active job whose engine is not there this run (turned off, or none at
    /// all): failed, so it neither waits in the queue for ever nor keeps the daemon from
    /// stopping. Returns the jobs that changed.
    pub fn fail_orphans(&mut self, engines: &[String]) -> Vec<JobId> {
        let mut changed = Vec::new();
        for job in &mut self.jobs {
            if job.is_active() && !engines.contains(&job.engine) {
                job.phase = Phase::Failed;
                job.failure = Some(Failure::new(crate::kinds::FAILED, false));
                job.stopping = None;
                changed.push(job.id.clone());
            }
        }
        self.trim();
        changed
    }

    /// Jobs that run now (also those asked to stop that did not yet).
    pub fn running(&self) -> usize {
        self.jobs
            .iter()
            .filter(|j| j.phase == Phase::Running)
            .count()
    }

    pub fn playing(&self) -> bool {
        self.playing
    }

    /// What the running job was asked to do, `None` while it may go on.
    pub fn stop_of(&self, id: &JobId) -> Option<Stop> {
        self.get(id)
            .filter(|j| j.phase == Phase::Running)
            .and_then(|j| j.stopping)
    }

    /// A new job (Q1, Q4).
    pub fn add(&mut self, request: Request) -> Result<Added, Refused> {
        if let Some(active) = self.active_of(&request.game) {
            return if active.verb == request.verb {
                Ok(Added::Existing(active.id.clone()))
            } else {
                Err(Refused::GameBusy(active.id.clone()))
            };
        }
        let owner = self.owner_of(&request.game);
        let ours = owner.is_some_and(|o| o.engine == request.engine);
        match request.verb {
            // A game another engine of Asobia installed is that engine's (Q4); one nobody
            // recorded, or this engine did (installed again after its files went), is free.
            Verb::Install if owner.is_some() && !ours => return Err(Refused::NotOurs),
            Verb::Update | Verb::Repair | Verb::Uninstall if !ours => {
                return Err(Refused::NotOurs);
            }
            _ => {}
        }
        let phase = if self.playing {
            Phase::Held
        } else {
            Phase::Queued
        };
        let id = request.id.clone();
        self.jobs.push(Job {
            id: request.id,
            game: request.game,
            target: request.target,
            verb: request.verb,
            engine: request.engine,
            disk: request.disk,
            phase,
            done_bytes: 0,
            total_bytes: None,
            saves_copy: request.saves_copy,
            failure: None,
            order: self.next_order,
            stopping: None,
            stage: Stage::default(),
            rate_bps: None,
            files_going: false,
            stop_asked: false,
            marked_unfinished: false,
        });
        self.next_order = self.next_order.saturating_add(1);
        Ok(Added::New(id))
    }

    /// The user pauses a job: one that waits stops waiting for its turn, one that runs is
    /// asked to stop. Pausing a paused job changes nothing. An uninstall whose files go
    /// is not paused (Q8).
    pub fn pause(&mut self, id: &JobId) -> Result<(), NotStoppable> {
        let job = self.stoppable_mut(id)?;
        match job.phase {
            Phase::Queued | Phase::Held => job.phase = Phase::Paused,
            Phase::Running if job.stopping != Some(Stop::Cancel) => job.ask(Stop::Pause),
            _ => {}
        }
        Ok(())
    }

    /// The user lets a paused job go on: it waits for its turn (or for the game that runs).
    /// A running job that was asked to pause and did not yet goes on.
    pub fn resume(&mut self, id: &JobId) -> Result<(), NotStoppable> {
        let playing = self.playing;
        let job = self.active_mut(id)?;
        match job.phase {
            Phase::Paused => {
                job.phase = if playing { Phase::Held } else { Phase::Queued };
            }
            Phase::Running if job.stopping == Some(Stop::Pause) => {
                job.stopping = playing.then_some(Stop::Hold);
            }
            _ => {}
        }
        Ok(())
    }

    /// The user cancels a job: one that waits ends at once, one that runs is asked to stop
    /// and ends when its engine returns. What it downloaded is the engine's to keep. An
    /// uninstall whose files go is not cancelled (Q8): "it stays on the disk" would be
    /// false.
    pub fn cancel(&mut self, id: &JobId) -> Result<(), NotStoppable> {
        let job = self.stoppable_mut(id)?;
        if job.phase == Phase::Running {
            job.ask(Stop::Cancel);
        } else {
            job.phase = Phase::Cancelled;
        }
        self.trim();
        Ok(())
    }

    /// Whether a launch of `game` may start (no game starts on files that change): not
    /// while the game has an update, a repair or an uninstall on its way (any state, even
    /// queued or paused: its files may be half done), nor while one left its files
    /// unfinished (Q9).
    pub fn launch_check(&self, game: &str) -> Result<(), LaunchRefused> {
        if let Some(job) = self.active_of(game).filter(|j| j.verb != Verb::Install) {
            return Err(LaunchRefused::Busy(job.id.clone()));
        }
        if self.is_unfinished(game) {
            return Err(LaunchRefused::Unfinished);
        }
        Ok(())
    }

    /// A launch of `game` starts (Q3): refused as [`Queue::launch_check`] says, else every
    /// job is held at once, as [`Queue::set_playing`] does. Returns the jobs that changed.
    pub fn launch_starts(&mut self, game: &str) -> Result<Vec<JobId>, LaunchRefused> {
        self.launch_check(game)?;
        Ok(self.set_playing(true))
    }

    /// A game started or every game ended (Q3). Returns the jobs that changed.
    pub fn set_playing(&mut self, playing: bool) -> Vec<JobId> {
        if self.playing == playing {
            return Vec::new();
        }
        self.playing = playing;
        let mut changed = Vec::new();
        for job in &mut self.jobs {
            let before = (job.phase, job.stopping);
            match (playing, job.phase, job.stopping) {
                // Q8: files that go are not left half gone for a game, also after a restart.
                (true, Phase::Queued, _) if !job.files_going => job.phase = Phase::Held,
                // Q8: files that go are not left half gone for a game.
                (true, Phase::Running, None) if !job.files_going => job.ask(Stop::Hold),
                (false, Phase::Held, _) => job.phase = Phase::Queued,
                (false, Phase::Running, Some(Stop::Hold)) => job.stopping = None,
                _ => {}
            }
            if (job.phase, job.stopping) != before {
                changed.push(job.id.clone());
            }
        }
        changed
    }

    /// The daemon stops: nothing starts any more, and every running job is asked to stop,
    /// to go on at the next start. One the user paused or cancelled keeps that word. An
    /// uninstall whose files go is not asked (Q8): the daemon waits for it as long as it
    /// may, and a restart goes on deleting if it must.
    pub fn shutdown(&mut self) {
        self.closed = true;
        for job in &mut self.jobs {
            if job.phase == Phase::Running
                && !job.files_going
                && matches!(job.stopping, None | Some(Stop::Hold))
            {
                job.ask(Stop::Shutdown);
            }
        }
    }

    /// The queued jobs that may start now (Q2, Q3, Q7), marked running, in order. An
    /// uninstall whose files go starts first on its disk, also while a game runs (Q8).
    pub fn take_starts(&mut self) -> Vec<JobId> {
        if self.closed {
            return Vec::new();
        }
        let mut busy: HashMap<String, usize> = HashMap::new();
        for job in self.jobs.iter().filter(|j| j.phase == Phase::Running) {
            *busy.entry(job.disk.clone()).or_default() += 1;
        }
        let playing = self.playing;
        let mut order: Vec<usize> = (0..self.jobs.len())
            .filter(|&i| {
                let job = &self.jobs[i];
                job.phase == Phase::Queued && (!playing || job.files_going)
            })
            .collect();
        order.sort_by_key(|&i| (!self.jobs[i].files_going, self.jobs[i].order));
        let mut started = Vec::new();
        for i in order {
            let job = &mut self.jobs[i];
            let running = busy.entry(job.disk.clone()).or_default();
            if *running >= self.per_disk {
                continue;
            }
            *running += 1;
            job.phase = Phase::Running;
            job.stopping = None;
            job.stop_asked = false;
            // An uninstall starts with the copy of the saves, unless the user said none or
            // its files already began to go (Q8).
            job.stage = if job.verb == Verb::Uninstall
                && job.saves_copy != SavesCopy::Skip
                && !job.files_going
            {
                Stage::Saves
            } else {
                Stage::Work
            };
            job.failure = None;
            started.push(job.id.clone());
        }
        started
    }

    /// The engine's word on how far a running job is, as it says it (never past the
    /// total). An engine that cannot go on from `Work::resume_from` starts over and says
    /// so here, so the bytes may go back after a pause or a restart: they are the bytes
    /// that are really there.
    pub fn progress(&mut self, id: &JobId, done: u64, total: Option<u64>) {
        if let Some(job) = self.running_mut(id) {
            job.total_bytes = total.or(job.total_bytes);
            job.done_bytes = match job.total_bytes {
                Some(total) => done.min(total),
                None => done,
            };
        }
    }

    /// The running job's engine is about to start: its stage becomes `work`, and an
    /// uninstall's files begin to go (Q8). False, with nothing changed, when it was asked
    /// to stop meanwhile (paused or cancelled while the saves were copied): the engine
    /// then never starts. One step, so no pause slips in between the check and the start.
    pub fn begin_work(&mut self, id: &JobId) -> bool {
        let Some(job) = self
            .jobs
            .iter_mut()
            .find(|j| &j.id == id && j.phase == Phase::Running)
        else {
            return false;
        };
        if job.stopping.is_some() {
            return false;
        }
        job.stage = Stage::Work;
        if job.verb == Verb::Uninstall {
            job.files_going = true;
        }
        // Q9: from here the game's files may be half changed until a job of it finishes
        // (or its engine says it touched none).
        job.marked_unfinished = false;
        if job.verb != Verb::Install && !self.unfinished.contains(&job.game) {
            job.marked_unfinished = true;
            self.unfinished.push(job.game.clone());
        }
        true
    }

    pub fn set_rate(&mut self, id: &JobId, rate_bps: Option<u64>) {
        if let Some(job) = self.running_mut(id) {
            job.rate_bps = rate_bps;
        }
    }

    /// A running job's engine returned (Q5).
    pub fn finished(&mut self, id: &JobId, end: End) {
        let playing = self.playing;
        let Some(job) = self.running_mut(id) else {
            return;
        };
        let stopping = job.stopping.take();
        let marked_unfinished = std::mem::take(&mut job.marked_unfinished);
        job.rate_bps = None;
        job.stage = Stage::default();
        let mut owner_change = None;
        // Q9: a run that marked the game unfinished and touched no file takes the mark back.
        let mut whole_again = false;
        match end {
            End::Finished => {
                job.phase = Phase::Done;
                if let Some(total) = job.total_bytes {
                    job.done_bytes = total;
                }
                owner_change = Some(match job.verb {
                    Verb::Uninstall => (job.game.clone(), None),
                    Verb::Install | Verb::Update | Verb::Repair => (
                        job.game.clone(),
                        Some(Installation {
                            game: job.game.clone(),
                            target: job.target.clone(),
                            engine: job.engine.clone(),
                            folder: None,
                        }),
                    ),
                });
            }
            End::Stopped => {
                job.phase = match stopping {
                    Some(Stop::Pause) => Phase::Paused,
                    Some(Stop::Cancel) => Phase::Cancelled,
                    Some(Stop::Hold) if playing => Phase::Held,
                    Some(Stop::Hold | Stop::Shutdown) => Phase::Queued,
                    // A hold taken back before the engine returned: it goes on.
                    None if job.stop_asked => Phase::Queued,
                    // Nobody asked: the engine is wrong. Queued again it would start again
                    // at once, and again, so it fails (the user may try again).
                    None => {
                        job.failure = Some(Failure::new(crate::kinds::FAILED, true));
                        Phase::Failed
                    }
                };
            }
            End::Failed(failure) => {
                // The engine no longer has the game (files left by an uninstall): its
                // owner goes as after a finished uninstall, and the job says what stayed.
                if failure.gone && job.verb == Verb::Uninstall {
                    owner_change = Some((job.game.clone(), None));
                }
                whole_again = failure.untouched && marked_unfinished;
                if stopping == Some(Stop::Cancel) && !failure.gone {
                    job.phase = Phase::Cancelled;
                } else {
                    job.phase = Phase::Failed;
                    job.failure = Some(failure);
                }
            }
        }
        let game = job.game.clone();
        if owner_change.is_some() || whole_again {
            // Q9: a job of the game finished (or its engine let it go, or touched nothing).
            self.unfinished.retain(|g| *g != game);
        }
        match owner_change {
            Some((game, Some(mut owner))) => {
                // The folder the engine named stays known (an update keeps the game where
                // it is) until it names another.
                if let Some(old) = self.owners.iter().find(|o| {
                    o.game == game && o.engine == owner.engine && o.target == owner.target
                }) {
                    owner.folder.clone_from(&old.folder);
                }
                self.owners.retain(|o| o.game != game);
                self.owners.push(owner);
            }
            Some((game, None)) => self.owners.retain(|o| o.game != game),
            None => {}
        }
        self.trim();
    }

    // ----- inside -------------------------------------------------------------

    fn active_mut(&mut self, id: &JobId) -> Result<&mut Job, NotStoppable> {
        self.jobs
            .iter_mut()
            .find(|j| &j.id == id && j.is_active())
            .ok_or(NotStoppable::NotActive)
    }

    fn stoppable_mut(&mut self, id: &JobId) -> Result<&mut Job, NotStoppable> {
        let job = self.active_mut(id)?;
        if job.files_going {
            return Err(NotStoppable::FilesGoing);
        }
        Ok(job)
    }

    fn running_mut(&mut self, id: &JobId) -> Option<&mut Job> {
        self.jobs
            .iter_mut()
            .find(|j| &j.id == id && j.phase == Phase::Running)
    }

    /// Only the newest finished jobs stay listed.
    fn trim(&mut self) {
        let finished = self.jobs.iter().filter(|j| !j.is_active()).count();
        let mut extra = finished.saturating_sub(self.keep_finished);
        if extra == 0 {
            return;
        }
        self.jobs.retain(|j| {
            if extra > 0 && !j.is_active() {
                extra -= 1;
                false
            } else {
                true
            }
        });
    }
}

#[cfg(test)]
mod tests;
