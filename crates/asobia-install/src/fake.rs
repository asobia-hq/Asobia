//! An engine that downloads nothing: it counts bytes in steps, sleeps a tick between
//! them, and can be held before a step, told to fail at one, or told what to do when it
//! finished. The daemon's tests and the window's fake daemon use it; no real engine is
//! wired yet.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread;
use std::time::Duration;

use crate::engine::{Control, InstallEngine, RunEnd, Work};
use crate::queue::{Failure, Target, Verb};

/// One game as the fake engine sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeGame {
    /// Bytes an install or an update brings.
    pub size: u64,
    /// Steps of an install, an update or a repair (an uninstall takes a quarter of them).
    pub steps: u32,
    pub disk: String,
    /// Fails before this step, with this failure.
    pub fail: Option<(u32, Failure)>,
}

impl Default for FakeGame {
    fn default() -> Self {
        Self {
            size: 64 * 1024 * 1024,
            steps: 16,
            disk: "D".to_owned(),
            fail: None,
        }
    }
}

/// One run the fake engine was asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FakeCall {
    pub verb: Verb,
    pub external_id: String,
    pub resume_from: u64,
}

/// Called with the work once a run finished (a test makes the store's files appear).
pub type OnFinished = Arc<dyn Fn(&Work) + Send + Sync>;

/// See the module docs.
pub struct FakeEngine {
    id: String,
    providers: Vec<String>,
    games: Mutex<HashMap<String, FakeGame>>,
    default_game: FakeGame,
    tick: Duration,
    /// Held before this step until released (by external id).
    holds: Mutex<HashMap<String, u32>>,
    calls: Mutex<Vec<FakeCall>>,
    /// The games it holds as installed (an install finished, no uninstall since).
    installed: Mutex<HashSet<String>>,
    on_finished: Mutex<Option<OnFinished>>,
    /// Where the games it installed are: `<folder>/<external id>` (`None`: not known).
    games_dir: Option<std::path::PathBuf>,
}

impl FakeEngine {
    /// An engine `id` for the games of `providers`, a tick of 10 ms per step.
    pub fn new(id: &str, providers: &[&str]) -> Self {
        Self {
            id: id.to_owned(),
            providers: providers.iter().map(|p| (*p).to_owned()).collect(),
            games: Mutex::new(HashMap::new()),
            default_game: FakeGame::default(),
            tick: Duration::from_millis(10),
            holds: Mutex::new(HashMap::new()),
            calls: Mutex::new(Vec::new()),
            installed: Mutex::new(HashSet::new()),
            on_finished: Mutex::new(None),
            games_dir: None,
        }
    }

    /// Says the games it installed are in `<dir>/<external id>` ([`InstallEngine::folder`]).
    pub fn with_games_dir(mut self, dir: &std::path::Path) -> Self {
        self.games_dir = Some(dir.to_path_buf());
        self
    }

    /// How long one step takes.
    pub fn with_tick(mut self, tick: Duration) -> Self {
        self.tick = tick;
        self
    }

    /// The game every external id without its own entry is.
    pub fn with_default_game(mut self, game: FakeGame) -> Self {
        self.default_game = game;
        self
    }

    pub fn with_game(self, external_id: &str, game: FakeGame) -> Self {
        lock(&self.games).insert(external_id.to_owned(), game);
        self
    }

    /// Holds the runs of `external_id` before step `step` until [`FakeEngine::release`]
    /// (or until the run is asked to stop).
    pub fn hold(&self, external_id: &str, step: u32) {
        lock(&self.holds).insert(external_id.to_owned(), step);
    }

    pub fn release(&self, external_id: &str) {
        lock(&self.holds).remove(external_id);
    }

    pub fn on_finished(&self, f: OnFinished) {
        *lock(&self.on_finished) = Some(f);
    }

    /// Every run it was asked for, in order.
    pub fn calls(&self) -> Vec<FakeCall> {
        lock(&self.calls).clone()
    }

    pub fn is_installed(&self, external_id: &str) -> bool {
        lock(&self.installed).contains(external_id)
    }

    fn game(&self, external_id: &str) -> FakeGame {
        lock(&self.games)
            .get(external_id)
            .cloned()
            .unwrap_or_else(|| self.default_game.clone())
    }

    fn held_at(&self, external_id: &str, step: u32) -> bool {
        lock(&self.holds).get(external_id) == Some(&step)
    }
}

impl InstallEngine for FakeEngine {
    fn id(&self) -> &str {
        &self.id
    }

    fn stores(&self) -> Vec<String> {
        self.providers.clone()
    }

    fn can(&self, target: &Target, _verb: Verb) -> bool {
        self.providers.contains(&target.provider)
    }

    fn disk(&self, target: &Target) -> String {
        self.game(&target.external_id).disk
    }

    fn folder(&self, target: &Target) -> Option<std::path::PathBuf> {
        self.games_dir
            .as_ref()
            .map(|dir| dir.join(&target.external_id))
    }

    fn run(&self, work: &Work, control: &dyn Control) -> Result<RunEnd, Failure> {
        let ext = &work.target.external_id;
        lock(&self.calls).push(FakeCall {
            verb: work.verb,
            external_id: ext.clone(),
            resume_from: work.resume_from,
        });
        let game = self.game(ext);
        let (steps, total) = match work.verb {
            Verb::Uninstall => ((game.steps / 4).max(1), None),
            _ => (game.steps.max(1), Some(game.size)),
        };
        let per_step = (game.size / u64::from(steps)).max(1);
        // An install or an update goes on from where it stopped; a repair checks
        // everything again, an uninstall removes from the start.
        let first = match work.verb {
            Verb::Install | Verb::Update => {
                u32::try_from(work.resume_from / per_step).unwrap_or(u32::MAX)
            }
            Verb::Repair | Verb::Uninstall => 0,
        };
        for step in first.min(steps)..steps {
            loop {
                if control.stop().is_some() {
                    return Ok(RunEnd::Stopped);
                }
                if !self.held_at(ext, step) {
                    break;
                }
                thread::sleep(Duration::from_millis(2));
            }
            if let Some((at, failure)) = &game.fail
                && *at == step
            {
                return Err(failure.clone());
            }
            thread::sleep(self.tick);
            let done = if step + 1 == steps {
                game.size
            } else {
                per_step * u64::from(step + 1)
            };
            control.progress(if total.is_some() { done } else { 0 }, total);
        }
        {
            let mut installed = lock(&self.installed);
            match work.verb {
                Verb::Uninstall => {
                    installed.remove(ext);
                }
                _ => {
                    installed.insert(ext.clone());
                }
            }
        }
        let finished = lock(&self.on_finished).clone();
        if let Some(f) = finished {
            f(work);
        }
        Ok(RunEnd::Finished)
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}
