//! Keeps Steam's helper processes quiet while a game runs (`docs/spec/launch.md`,
//! "Keeping Steam quiet").
//!
//! [`QuietSteam`] is the bookkeeping: it holds what each helper had before, and
//! its [`tick`](QuietSteam::tick) decides from "how many games run now" what to do.
//! A small thread ([`QuietSteam::start`]) ticks once a second. Nothing here is on the
//! path of a launch: the launch only changes a counter that the thread reads, and an
//! error is logged once and ignored.
//!
//! ```text
//! first game running  -> find the helpers, make each quiet (kept with its old values)
//! every 60 s          -> the helpers that appeared since (Steam restarts them) too
//! no game running     -> wait 15 s (a quick relaunch keeps it), then put everything back
//! setting turned off, daemon stops -> put everything back at once
//! ```
//!
//! A helper is named by pid and start time, so a pid that was reused is a new process:
//! the old entry is dropped without touching the pid.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use asobia_platform::processes::{QuietBackup, QuietError, QuietOs, QuietTarget, SystemQuiet};

use crate::log::Log;

/// Steam's helper program (the browser parts of its window).
#[cfg(windows)]
const HELPER: &str = "steamwebhelper.exe";
#[cfg(not(windows))]
const HELPER: &str = "steamwebhelper";

/// How often helpers that appeared since are made quiet too.
const RESCAN_EVERY: Duration = Duration::from_secs(60);

/// How long no game must run before the helpers are put back.
const RESTORE_AFTER: Duration = Duration::from_secs(15);

/// How often the thread looks.
const TICK_EVERY: Duration = Duration::from_secs(1);

pub struct QuietSteam {
    os: Arc<dyn QuietOs>,
    log: Arc<Log>,
    /// The setting `play.quiet_steam`.
    enabled: AtomicBool,
    state: Mutex<State>,
    /// Wakes the thread early when the daemon stops.
    stop: (Mutex<bool>, Condvar),
    thread: Mutex<Option<JoinHandle<()>>>,
}

#[derive(Default)]
struct State {
    /// Every helper made quiet, with what it had before.
    held: HashMap<QuietTarget, QuietBackup>,
    /// A game ran at the last tick.
    playing: bool,
    /// Since when no game runs (while helpers are held).
    idle_since: Option<Instant>,
    last_scan: Option<Instant>,
    /// The system cannot do this at all: do not ask again.
    unsupported: bool,
    /// Something failed and was logged already.
    logged: bool,
}

impl QuietSteam {
    pub fn new(os: Arc<dyn QuietOs>, log: Arc<Log>, enabled: bool) -> Self {
        Self {
            os,
            log,
            enabled: AtomicBool::new(enabled),
            state: Mutex::new(State::default()),
            stop: (Mutex::new(false), Condvar::new()),
            thread: Mutex::new(None),
        }
    }

    /// The real system.
    pub fn system(log: Arc<Log>) -> Self {
        Self::new(Arc::new(SystemQuiet), log, true)
    }

    /// The setting `play.quiet_steam`; off puts the helpers back at the next tick.
    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// Starts the thread that ticks with `running()`, the number of games that run now.
    pub fn start(self: &Arc<Self>, running: impl Fn() -> usize + Send + 'static) {
        let me = Arc::clone(self);
        let spawned = thread::Builder::new()
            .name("quiet steam".into())
            .spawn(move || {
                loop {
                    me.tick(Instant::now(), running());
                    let (flag, wake) = &me.stop;
                    let stopped = flag.lock().unwrap_or_else(|p| p.into_inner());
                    let (stopped, _) = wake
                        .wait_timeout_while(stopped, TICK_EVERY, |stopped| !*stopped)
                        .unwrap_or_else(|p| p.into_inner());
                    if *stopped {
                        return;
                    }
                }
            });
        match spawned {
            Ok(handle) => *self.thread.lock().unwrap_or_else(|p| p.into_inner()) = Some(handle),
            Err(_) => self.log.line("quiet steam: the thread could not start"),
        }
    }

    /// Ends the thread and puts everything back, at once.
    pub fn shutdown(&self) {
        *self.stop.0.lock().unwrap_or_else(|p| p.into_inner()) = true;
        self.stop.1.notify_all();
        let handle = self.thread.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
        self.restore_all(&mut self.state());
    }

    /// One look: `running` games run at `now`.
    pub fn tick(&self, now: Instant, running: usize) {
        let mut state = self.state();
        if !self.enabled.load(Ordering::Relaxed) {
            self.restore_all(&mut state);
            return;
        }
        if running > 0 {
            state.idle_since = None;
            let due = state
                .last_scan
                .is_none_or(|last| now.duration_since(last) >= RESCAN_EVERY);
            if !state.playing || due {
                state.playing = true;
                state.last_scan = Some(now);
                self.make_quiet(&mut state);
            }
        } else if state.playing {
            let since = *state.idle_since.get_or_insert(now);
            if now.duration_since(since) >= RESTORE_AFTER {
                self.restore_all(&mut state);
            }
        }
    }

    /// How many helpers are quiet now.
    pub fn held(&self) -> usize {
        self.state().held.len()
    }

    // ----- inside -------------------------------------------------------------

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Makes the helpers quiet that are not yet, and forgets those that are gone.
    fn make_quiet(&self, state: &mut State) {
        if state.unsupported {
            return;
        }
        let found = match self.os.find(HELPER) {
            Ok(found) => found,
            Err(e) => {
                self.fail(state, "cannot look for the helpers", &e);
                return;
            }
        };
        // A helper that is gone (or whose pid is another process now) needs nothing back.
        state.held.retain(|target, _| found.contains(target));
        for target in found {
            if state.held.contains_key(&target) {
                continue;
            }
            match self.os.quiet(&target) {
                Ok(backup) => {
                    state.held.insert(target, backup);
                }
                Err(e) => self.fail(state, "cannot quiet a helper", &e),
            }
        }
    }

    /// Puts every helper back and forgets them.
    fn restore_all(&self, state: &mut State) {
        let held = std::mem::take(&mut state.held);
        for (target, backup) in held {
            match self.os.restore(&target, &backup) {
                // Gone: nothing to put back.
                Ok(()) | Err(QuietError::Gone) => {}
                Err(e) => self.fail(state, "cannot put a helper back", &e),
            }
        }
        state.playing = false;
        state.idle_since = None;
        state.last_scan = None;
    }

    /// Logs the first failure only; a system that cannot do it is not asked again.
    fn fail(&self, state: &mut State, what: &str, error: &QuietError) {
        if matches!(error, QuietError::NotSupported) {
            state.unsupported = true;
        }
        if !state.logged {
            state.logged = true;
            self.log.line(&format!("quiet steam: {what}: {error}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use super::*;

    /// The values a fake process has: priority class, memory priority, throttling.
    type Values = (u32, u32, (u32, u32));
    const NORMAL: Values = (32, 5, (0, 0));
    const QUIET: Values = (16384, 2, (1, 1));

    #[derive(Default)]
    struct Fake {
        /// Running helpers and their values.
        processes: Mutex<Vec<(QuietTarget, Values)>>,
        /// What `find` fails with, once.
        find_error: Mutex<Option<QuietError>>,
        calls: Mutex<Vec<String>>,
    }

    impl Fake {
        fn add(&self, pid: u32, start: u64, values: Values) -> QuietTarget {
            let target = target(pid, start);
            self.processes.lock().unwrap().push((target, values));
            target
        }
        fn remove(&self, pid: u32) {
            self.processes.lock().unwrap().retain(|(t, _)| t.pid != pid);
        }
        fn values(&self, pid: u32) -> Values {
            let all = self.processes.lock().unwrap();
            all.iter().find(|(t, _)| t.pid == pid).unwrap().1
        }
        fn calls(&self) -> Vec<String> {
            self.calls.lock().unwrap().clone()
        }
    }

    impl QuietOs for Fake {
        fn find(&self, exe_name: &str) -> Result<Vec<QuietTarget>, QuietError> {
            assert_eq!(exe_name, HELPER);
            self.calls.lock().unwrap().push("find".into());
            if let Some(e) = self.find_error.lock().unwrap().take() {
                return Err(e);
            }
            Ok(self.processes.lock().unwrap().iter().map(|p| p.0).collect())
        }

        fn quiet(&self, t: &QuietTarget) -> Result<QuietBackup, QuietError> {
            self.calls.lock().unwrap().push(format!("quiet {}", t.pid));
            let mut all = self.processes.lock().unwrap();
            let (_, values) = all
                .iter_mut()
                .find(|(o, _)| o == t)
                .ok_or(QuietError::Gone)?;
            let old = *values;
            *values = QUIET;
            Ok(QuietBackup {
                priority_class: Some(old.0),
                memory_priority: Some(old.1),
                throttling: Some(old.2),
                ..QuietBackup::default()
            })
        }

        fn restore(&self, t: &QuietTarget, b: &QuietBackup) -> Result<(), QuietError> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("restore {}", t.pid));
            let mut all = self.processes.lock().unwrap();
            let (_, values) = all
                .iter_mut()
                .find(|(o, _)| o == t)
                .ok_or(QuietError::Gone)?;
            *values = (
                b.priority_class.unwrap(),
                b.memory_priority.unwrap(),
                b.throttling.unwrap(),
            );
            Ok(())
        }
    }

    fn target(pid: u32, start: u64) -> QuietTarget {
        QuietTarget {
            pid,
            started: SystemTime::UNIX_EPOCH + Duration::from_secs(start),
        }
    }

    fn keeper(fake: &Arc<Fake>) -> (QuietSteam, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let log = Arc::new(Log::open(dir.path(), false));
        (QuietSteam::new(Arc::clone(fake) as _, log, true), dir)
    }

    fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn helpers_are_quiet_while_a_game_runs_and_back_as_they_were_after_the_delay() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        fake.add(2, 100, (128, 3, (1, 0)));
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();

        quiet.tick(t0, 0);
        assert_eq!(fake.calls(), Vec::<String>::new(), "no game, nothing done");

        quiet.tick(t0, 1);
        assert_eq!((fake.values(1), fake.values(2)), (QUIET, QUIET));
        assert_eq!(quiet.held(), 2);

        // The game ends: still quiet during the delay, back right after it.
        quiet.tick(t0 + secs(10), 0);
        quiet.tick(t0 + secs(24), 0);
        assert_eq!(fake.values(1), QUIET);
        quiet.tick(t0 + secs(25), 0);
        assert_eq!(fake.values(1), NORMAL);
        assert_eq!(fake.values(2), (128, 3, (1, 0)));
        assert_eq!(quiet.held(), 0);
    }

    #[test]
    fn a_relaunch_inside_the_delay_keeps_quiet_without_doing_it_twice() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        quiet.tick(t0, 1);
        quiet.tick(t0 + secs(5), 0);
        quiet.tick(t0 + secs(10), 1); // the next game
        // The delay starts over from the next end.
        quiet.tick(t0 + secs(12), 0);
        quiet.tick(t0 + secs(26), 0);
        assert_eq!(fake.values(1), QUIET);
        quiet.tick(t0 + secs(27), 0);
        assert_eq!(fake.values(1), NORMAL);
        assert_eq!(
            fake.calls().iter().filter(|c| *c == "quiet 1").count(),
            1,
            "{:?}",
            fake.calls()
        );
    }

    #[test]
    fn helpers_that_appear_later_are_found_by_the_minute_scan() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        quiet.tick(t0, 1);
        fake.add(2, 200, NORMAL);
        quiet.tick(t0 + secs(30), 1);
        assert_eq!(fake.values(2), NORMAL, "not before the minute");
        quiet.tick(t0 + secs(60), 1);
        assert_eq!(fake.values(2), QUIET);
        assert_eq!(
            fake.calls().iter().filter(|c| *c == "quiet 1").count(),
            1,
            "a helper already quiet is not touched again"
        );
    }

    #[test]
    fn a_reused_pid_is_a_new_process_and_the_old_one_is_not_restored_into_it() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, (128, 3, (1, 0)));
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        quiet.tick(t0, 1);
        // The helper ends; its pid comes back for another process.
        fake.remove(1);
        fake.add(1, 500, NORMAL);
        quiet.tick(t0 + secs(60), 1);
        assert_eq!(fake.values(1), QUIET);
        quiet.tick(t0 + secs(61), 0);
        quiet.tick(t0 + secs(80), 0);
        assert_eq!(fake.values(1), NORMAL, "the new process had normal values");
        // Only the new process was put back; the old entry was just dropped.
        assert_eq!(fake.calls().iter().filter(|c| *c == "restore 1").count(), 1);
    }

    #[test]
    fn a_helper_that_ended_meanwhile_is_forgotten_quietly() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        quiet.tick(t0, 1);
        fake.remove(1);
        quiet.tick(t0 + secs(1), 0);
        quiet.tick(t0 + secs(20), 0);
        assert_eq!(quiet.held(), 0);
    }

    #[test]
    fn turning_the_setting_off_restores_at_once_and_on_again_quiets_again() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        quiet.tick(t0, 1);
        quiet.set_enabled(false);
        quiet.tick(t0 + secs(1), 1);
        assert_eq!(fake.values(1), NORMAL);
        quiet.tick(t0 + secs(2), 1);
        assert_eq!(fake.values(1), NORMAL, "off stays off while a game runs");
        quiet.set_enabled(true);
        quiet.tick(t0 + secs(3), 1);
        assert_eq!(fake.values(1), QUIET);
    }

    #[test]
    fn shutdown_restores_at_once() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        quiet.tick(Instant::now(), 1);
        quiet.shutdown();
        assert_eq!(fake.values(1), NORMAL);
        assert_eq!(quiet.held(), 0);
    }

    #[test]
    fn errors_are_logged_once_and_never_stop_the_rest() {
        let fake = Arc::new(Fake::default());
        let (quiet, dir) = keeper(&fake);
        let t0 = Instant::now();
        *fake.find_error.lock().unwrap() = Some(QuietError::List(std::io::Error::other("x")));
        quiet.tick(t0, 1);
        fake.add(1, 100, NORMAL);
        // The next scan works.
        quiet.tick(t0 + secs(60), 1);
        assert_eq!(fake.values(1), QUIET);
        drop(dir);
    }

    #[test]
    fn a_system_that_cannot_is_asked_only_once() {
        let fake = Arc::new(Fake::default());
        let (quiet, _dir) = keeper(&fake);
        let t0 = Instant::now();
        *fake.find_error.lock().unwrap() = Some(QuietError::NotSupported);
        quiet.tick(t0, 1);
        quiet.tick(t0 + secs(60), 1);
        quiet.tick(t0 + secs(120), 1);
        assert_eq!(fake.calls(), ["find"]);
    }

    #[test]
    fn the_thread_ticks_and_shutdown_ends_it() {
        let fake = Arc::new(Fake::default());
        fake.add(1, 100, NORMAL);
        let (quiet, _dir) = keeper(&fake);
        let quiet = Arc::new(quiet);
        quiet.start(|| 1);
        let deadline = Instant::now() + secs(10);
        while fake.values(1) != QUIET && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(fake.values(1), QUIET);
        quiet.shutdown();
        assert_eq!(fake.values(1), NORMAL);
    }
}
