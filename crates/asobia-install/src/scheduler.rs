//! The queue run on threads: one thread per running job, the engine's progress passed on
//! at a measured pace, the saves hook before an uninstall, the queue kept by the caller.
//!
//! Every change of the queue happens under one lock, and the news of it (`Sink::changed`)
//! and the file of it (`Sink::save`) go out under the same lock: a window never sees an
//! old state after a newer one, and the file never goes back.

use std::collections::HashMap;
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

use crate::engine::{Control, InstallEngine, RunEnd, Work};
use crate::kinds;
use crate::queue::{
    Added, End, Failure, Installation, Job, JobId, LaunchRefused, NotStoppable, Phase, Queue,
    Refused, Request, Saved, Stop, Target, Verb,
};

/// Whatever a hook must hold until the job's engine returned (the daemon: the game's
/// launch lock, so nobody starts the game while its files go).
pub type Guard = Box<dyn Send>;

/// What the caller does around a job, on the job's thread.
pub trait Hooks: Send + Sync {
    /// Before the engine runs; `owner` is the game's owner as the queue keeps it (with the
    /// last folder its engine named), if any. The daemon copies the saves before an
    /// uninstall here. An error ends the job failed, and the engine never runs.
    fn before(&self, job: &Job, owner: Option<&Installation>) -> Result<Option<Guard>, Failure>;
}

/// Hooks that do nothing.
pub struct NoHooks;

impl Hooks for NoHooks {
    fn before(&self, _job: &Job, _owner: Option<&Installation>) -> Result<Option<Guard>, Failure> {
        Ok(None)
    }
}

/// Where the news goes.
pub trait Sink: Send + Sync {
    /// A job changed (its phase, its stage, its progress). `files_unfinished`: its game's
    /// files may be half done now (Q9, [`Queue::is_unfinished`]).
    fn changed(&self, job: &Job, files_unfinished: bool);
    /// What to keep for the next run, after every change that matters (progress at most
    /// every [`Timing::save_every`]).
    fn save(&self, saved: &Saved);
}

/// The pace of the news.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// At most one progress event per job this often.
    pub progress_every: Duration,
    /// The bytes done are kept at most this often while a job runs.
    pub save_every: Duration,
    /// The window the rate is measured over.
    pub rate_window: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            progress_every: Duration::from_millis(250),
            save_every: Duration::from_secs(2),
            rate_window: Duration::from_secs(1),
        }
    }
}

/// The queue on threads; see the module docs.
#[derive(Clone)]
pub struct Scheduler {
    inner: Arc<Inner>,
}

struct Inner {
    queue: Mutex<Queue>,
    /// Told whenever a job's engine returned.
    ended: Condvar,
    engines: Vec<Arc<dyn InstallEngine>>,
    hooks: Arc<dyn Hooks>,
    sink: Arc<dyn Sink>,
    timing: Timing,
    meters: Mutex<HashMap<JobId, Meter>>,
}

/// The pace of one running job's news.
struct Meter {
    last_emit: Instant,
    last_save: Instant,
    window_start: Instant,
    window_bytes: u64,
    /// Progress came that was not passed on yet (it came too soon after the last).
    pending: bool,
}

impl Scheduler {
    /// A scheduler over `queue` (a fresh one, or the last run's). Nothing runs until
    /// [`Scheduler::pump`].
    pub fn new(
        queue: Queue,
        engines: Vec<Arc<dyn InstallEngine>>,
        hooks: Arc<dyn Hooks>,
        sink: Arc<dyn Sink>,
        timing: Timing,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                queue: Mutex::new(queue),
                ended: Condvar::new(),
                engines,
                hooks,
                sink,
                timing,
                meters: Mutex::new(HashMap::new()),
            }),
        }
    }

    /// The engines' ids, in the order they are asked.
    pub fn engines(&self) -> Vec<String> {
        self.inner
            .engines
            .iter()
            .map(|e| e.id().to_owned())
            .collect()
    }

    /// The providers some engine downloads the games of.
    pub fn stores(&self) -> Vec<String> {
        let mut stores: Vec<String> = self.inner.engines.iter().flat_map(|e| e.stores()).collect();
        stores.sort();
        stores.dedup();
        stores
    }

    /// The providers some engine would download the games of once an account of theirs
    /// is signed in, and that no engine serves now.
    pub fn stores_after_sign_in(&self) -> Vec<String> {
        let now = self.stores();
        let mut stores: Vec<String> = self
            .inner
            .engines
            .iter()
            .flat_map(|e| e.stores_after_sign_in())
            .filter(|s| !now.contains(s))
            .collect();
        stores.sort();
        stores.dedup();
        stores
    }

    /// The first engine that can do `verb` for this game, and the disk it would use.
    pub fn engine_for(&self, target: &Target, verb: Verb) -> Option<(String, String)> {
        self.inner
            .engines
            .iter()
            .find(|e| e.can(target, verb))
            .map(|e| (e.id().to_owned(), e.disk(target)))
    }

    /// The folder the engine `id` says the game's files are in (`InstallEngine::folder`).
    pub fn engine_folder(&self, id: &str, target: &Target) -> Option<std::path::PathBuf> {
        self.inner
            .engines
            .iter()
            .find(|e| e.id() == id)
            .and_then(|e| e.folder(target))
    }

    /// The engine `id`'s disk for this game, if it can do `verb` for it.
    pub fn engine_disk(&self, id: &str, target: &Target, verb: Verb) -> Option<String> {
        self.inner
            .engines
            .iter()
            .find(|e| e.id() == id && e.can(target, verb))
            .map(|e| e.disk(target))
    }

    /// A new job; it starts when its turn comes.
    pub fn submit(&self, request: Request) -> Result<Added, Refused> {
        let added = {
            let mut queue = self.inner.lock();
            let added = queue.add(request)?;
            if let Added::New(id) = &added {
                self.inner.announce(&queue, std::slice::from_ref(id), true);
            }
            added
        };
        self.pump();
        Ok(added)
    }

    pub fn pause(&self, id: &JobId) -> Result<(), NotStoppable> {
        self.change(id, Queue::pause)
    }

    pub fn resume(&self, id: &JobId) -> Result<(), NotStoppable> {
        self.change(id, Queue::resume)
    }

    pub fn cancel(&self, id: &JobId) -> Result<(), NotStoppable> {
        self.change(id, Queue::cancel)
    }

    /// Whether a launch of `game` may start ([`Queue::launch_check`]).
    pub fn launch_check(&self, game: &str) -> Result<(), LaunchRefused> {
        self.inner.lock().launch_check(game)
    }

    /// A launch of `game` starts ([`Queue::launch_starts`]): refused while the game has an
    /// update, a repair or an uninstall on its way or left unfinished, else every job is
    /// held at once (not half a second later, when a watch would look).
    pub fn launch_starts(&self, game: &str) -> Result<(), LaunchRefused> {
        let mut queue = self.inner.lock();
        let changed = queue.launch_starts(game)?;
        if !changed.is_empty() {
            self.inner.announce(&queue, &changed, true);
        }
        Ok(())
    }

    /// A game started (`true`) or every game ended (`false`).
    pub fn set_playing(&self, playing: bool) {
        {
            let mut queue = self.inner.lock();
            let changed = queue.set_playing(playing);
            if !changed.is_empty() {
                self.inner.announce(&queue, &changed, true);
            }
        }
        if !playing {
            self.pump();
        }
    }

    /// Every job listed, in the order they came.
    pub fn jobs(&self) -> Vec<Job> {
        self.inner.lock().jobs().to_vec()
    }

    /// Every job listed, each with whether its game's files may be half done now (Q9), in
    /// one look at the queue.
    pub fn jobs_and_marks(&self) -> Vec<(Job, bool)> {
        let queue = self.inner.lock();
        queue
            .jobs()
            .iter()
            .map(|j| (j.clone(), queue.is_unfinished(&j.game)))
            .collect()
    }

    pub fn job(&self, id: &JobId) -> Option<Job> {
        self.inner.lock().get(id).cloned()
    }

    /// The game's active job.
    pub fn active_of(&self, game: &str) -> Option<Job> {
        self.inner.lock().active_of(game).cloned()
    }

    pub fn owner_of(&self, game: &str) -> Option<Installation> {
        self.inner.lock().owner_of(game).cloned()
    }

    pub fn owners(&self) -> Vec<Installation> {
        self.inner.lock().owners().to_vec()
    }

    /// Whether a job goes on without the user (queued, running or held): the daemon then
    /// stays, so a job held for a game is not left in the file when the game ends.
    pub fn busy(&self) -> bool {
        self.inner.lock().goes_on()
    }

    /// Starts every job whose turn it is.
    pub fn pump(&self) {
        let started = {
            let mut queue = self.inner.lock();
            let started = queue.take_starts();
            if !started.is_empty() {
                self.inner.announce(&queue, &started, true);
            }
            started
        };
        for id in started {
            let inner = Arc::clone(&self.inner);
            let thread_id = id.clone();
            let spawned = thread::Builder::new()
                .name("install job".into())
                .spawn(move || run_job(&inner, &thread_id));
            if spawned.is_err() {
                self.inner
                    .finish(&id, End::Failed(Failure::new(kinds::FAILED, true)), None);
            }
        }
    }

    /// The daemon stops: running jobs are asked to stop (they go on at the next start)
    /// and are waited for up to `wait`. True when none is left running.
    pub fn shutdown(&self, wait: Duration) -> bool {
        let deadline = Instant::now() + wait;
        let mut queue = self.inner.lock();
        queue.shutdown();
        while queue.running() > 0 {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            queue = match self.inner.ended.wait_timeout(queue, left) {
                Ok((queue, _)) => queue,
                Err(poisoned) => poisoned.into_inner().0,
            };
        }
        self.inner.sink.save(&queue.saved());
        true
    }

    fn change(
        &self,
        id: &JobId,
        f: fn(&mut Queue, &JobId) -> Result<(), NotStoppable>,
    ) -> Result<(), NotStoppable> {
        {
            let mut queue = self.inner.lock();
            f(&mut queue, id)?;
            self.inner.announce(&queue, std::slice::from_ref(id), true);
        }
        self.pump();
        Ok(())
    }
}

impl Inner {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn meters(&self) -> MutexGuard<'_, HashMap<JobId, Meter>> {
        self.meters.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Tells the sink of `ids` (each still listed), and keeps the queue when `save`.
    fn announce(&self, queue: &Queue, ids: &[JobId], save: bool) {
        for id in ids {
            if let Some(job) = queue.get(id) {
                self.sink.changed(job, queue.is_unfinished(&job.game));
            }
        }
        if save {
            self.sink.save(&queue.saved());
        }
    }

    /// [`Queue::begin_work`], told and kept before the engine starts: a restart must know
    /// that an uninstall's files began to go (Q8).
    fn begin_work(&self, id: &JobId) -> bool {
        let mut queue = self.lock();
        let begun = queue.begin_work(id);
        if begun {
            self.announce(&queue, std::slice::from_ref(id), true);
        }
        begun
    }

    /// The job's engine returned (or never ran). `folder`: the folder the engine names for
    /// the game after a finished install, update or repair, kept with its owner.
    fn finish(&self, id: &JobId, end: End, folder: Option<&str>) {
        self.meters().remove(id);
        {
            let mut queue = self.lock();
            queue.finished(id, end);
            if let Some((game, folder)) = queue.get(id).map(|j| j.game.clone()).zip(folder) {
                queue.remember_folder(&game, folder);
            }
            self.announce(&queue, std::slice::from_ref(id), true);
        }
        self.ended.notify_all();
    }

    fn engine(&self, id: &str) -> Option<Arc<dyn InstallEngine>> {
        self.engines.iter().find(|e| e.id() == id).cloned()
    }

    /// The folder the job's engine names for the game now, as text (`None`: it names none,
    /// or not as text).
    fn folder_now(&self, job: &Job) -> Option<String> {
        self.engine(&job.engine)?
            .folder(&job.target)
            .and_then(|p| p.to_str().map(str::to_owned))
    }
}

/// One job on its thread: the hook, the engine, the end. A panic on the way ends the job
/// failed instead of keeping its disk forever.
fn run_job(inner: &Arc<Inner>, id: &JobId) {
    let ran = panic::catch_unwind(AssertUnwindSafe(|| run_steps(inner, id)));
    let end = ran.unwrap_or_else(|_| End::Failed(Failure::new(kinds::FAILED, true)));
    // Where a finished install, update or repair left the game: kept with its owner.
    let job = inner.lock().get(id).cloned();
    let folder = job
        .filter(|j| end == End::Finished && j.verb != Verb::Uninstall)
        .and_then(|j| inner.folder_now(&j));
    let scheduler = Scheduler {
        inner: Arc::clone(inner),
    };
    inner.finish(id, end, folder.as_deref());
    scheduler.pump();
}

fn run_steps(inner: &Arc<Inner>, id: &JobId) -> End {
    let Some(job) = inner.lock().get(id).cloned() else {
        return End::Stopped;
    };
    let Some(engine) = inner.engine(&job.engine) else {
        return End::Failed(Failure::new(kinds::FAILED, false));
    };
    // The folder the engine names now is kept with the owner before anything changes the
    // files: an uninstall after the engine forgot the game still knows where it was.
    let folder = inner.folder_now(&job);
    let owner = {
        let mut queue = inner.lock();
        if let Some(folder) = &folder {
            queue.remember_folder(&job.game, folder);
        }
        queue.owner_of(&job.game).cloned()
    };
    // The stage is `saves` from the start when the job copies them (`Queue::take_starts`).
    let guard = match inner.hooks.before(&job, owner.as_ref()) {
        Ok(guard) => guard,
        Err(failure) => return End::Failed(failure),
    };
    // Paused or cancelled while the saves were copied: the engine never starts.
    if !inner.begin_work(id) {
        return End::Stopped;
    }
    let now = Instant::now();
    inner.meters().insert(
        id.clone(),
        Meter {
            last_emit: now,
            last_save: now,
            window_start: now,
            window_bytes: job.done_bytes,
            pending: false,
        },
    );
    let work = Work {
        job: id.clone(),
        target: job.target.clone(),
        verb: job.verb,
        resume_from: job.done_bytes,
    };
    let control = JobControl {
        inner: Arc::clone(inner),
        id: id.clone(),
    };
    let end = engine.run(&work, &control);
    drop(guard);
    match end {
        Ok(RunEnd::Finished) => End::Finished,
        Ok(RunEnd::Stopped) => End::Stopped,
        Err(failure) => End::Failed(failure),
    }
}

/// The scheduler's side of one run.
struct JobControl {
    inner: Arc<Inner>,
    id: JobId,
}

impl Control for JobControl {
    fn progress(&self, done: u64, total: Option<u64>) {
        let timing = self.inner.timing;
        let now = Instant::now();
        let (emit, save, rate) = {
            let mut meters = self.inner.meters();
            let Some(meter) = meters.get_mut(&self.id) else {
                return;
            };
            let mut rate = None;
            let window = now.duration_since(meter.window_start);
            if window >= timing.rate_window {
                let bytes = done.saturating_sub(meter.window_bytes);
                let ms = u64::try_from(window.as_millis()).unwrap_or(u64::MAX).max(1);
                rate = Some(bytes.saturating_mul(1000) / ms);
                meter.window_start = now;
                meter.window_bytes = done;
            }
            let emit = now.duration_since(meter.last_emit) >= timing.progress_every;
            if emit {
                meter.last_emit = now;
            }
            meter.pending = !emit;
            let save = now.duration_since(meter.last_save) >= timing.save_every;
            if save {
                meter.last_save = now;
            }
            (emit, save, rate)
        };
        let mut queue = self.inner.lock();
        queue.progress(&self.id, done, total);
        if rate.is_some() {
            queue.set_rate(&self.id, rate);
        }
        if emit {
            self.inner
                .announce(&queue, std::slice::from_ref(&self.id), save);
        } else if save {
            self.inner.sink.save(&queue.saved());
        }
    }

    fn stop(&self) -> Option<Stop> {
        // The last progress before a long wait (a slow server, a held step) still reaches
        // the window: engines ask this often, and it passes on what was held back.
        let flush = {
            let mut meters = self.inner.meters();
            match meters.get_mut(&self.id) {
                Some(meter)
                    if meter.pending
                        && meter.last_emit.elapsed() >= self.inner.timing.progress_every =>
                {
                    meter.pending = false;
                    meter.last_emit = Instant::now();
                    true
                }
                _ => false,
            }
        };
        let queue = self.inner.lock();
        if flush {
            self.inner
                .announce(&queue, std::slice::from_ref(&self.id), false);
        }
        match queue.get(&self.id) {
            Some(job) if job.phase == Phase::Running => job.stopping,
            // Gone or no longer running: nothing to do here any more.
            _ => Some(Stop::Cancel),
        }
    }
}

#[cfg(test)]
mod tests;
