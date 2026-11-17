//! Listing processes again and again, cheaply.

use std::collections::HashMap;
use std::io;
use std::time::{Duration, Instant};

use super::{ListedProcess, ProcessError, ProcessInfo, os};

/// The longest the poller answers from memory while the pid list does not
/// change.
pub const FULL_LIST_AT_LEAST_EVERY: Duration = Duration::from_secs(15);

/// How long the poller waits before it asks for the list of all sessions
/// again after that list failed.
pub const SESSIONS_RETRY_AFTER: Duration = Duration::from_secs(60);

/// Lists running processes again and again, cheaply.
///
/// Three costs, from cheap to dear: the bare pid list (about 0.1 ms on
/// Windows), the full list with parents and exe names (Toolhelp, about
/// 10 ms on the measured PC: it walks every thread of the system), and
/// opening a process to read its image path and start time. The poller
/// pays only what it must:
///
/// - If the pids are the same as in the last full list, it answers from
///   memory, but takes the full list at least every
///   [`FULL_LIST_AT_LEAST_EVERY`].
/// - Otherwise it takes the full list and opens only the processes it has
///   not seen before, and those it could not read last time.
///
/// A process counts as "the same as last time" when its pid, parent pid
/// and exe name match (on Linux also its start time and program file). If
/// the OS reuses a pid between two polls and the pid list happens to look
/// the same, the poller notices at the next full list, at most
/// [`FULL_LIST_AT_LEAST_EVERY`] later. If the new process even has the
/// same parent and exe name, it keeps the old start time. Both are rare
/// with polls seconds apart; at worst an exit is seen up to 15 s late.
pub struct ProcessPoller {
    source: Box<dyn Source>,
    /// What the last full list said, by pid.
    known: HashMap<u32, Known>,
    /// The answer of the last poll.
    list: Vec<ProcessInfo>,
    /// The sorted pids of the last full list.
    pids: Vec<u32>,
    /// When the last full list was taken.
    last_full_list: Option<Instant>,
    full_lists: u64,
    sessions: SessionsHealth,
}

/// Whether the list of all sessions works.
#[derive(Default)]
struct SessionsHealth {
    /// Not asked again before this, after a failure.
    retry_at: Option<Instant>,
    /// A failure that the caller has not been told about yet.
    unreported_failure: bool,
}

/// What the poller remembers about one process.
struct Known {
    listed: ListedProcess,
    info: ProcessInfo,
}

/// Where the poller gets its answers: the OS, or a fake in tests.
trait Source {
    /// The bare pid list, in any order. Must hold the same pids as
    /// [`Source::list`] would, just cheaper.
    fn pids(&mut self) -> io::Result<Vec<u32>>;
    fn list(&mut self) -> io::Result<Vec<ListedProcess>>;
    fn details(&mut self, listed: &ListedProcess) -> ProcessInfo;
    /// The session of every process, by pid, for those `details` could
    /// not tell. `None` when the OS would not give the list.
    fn sessions(&mut self) -> Option<HashMap<u32, u32>>;
    fn now(&mut self) -> Instant;
}

struct OsSource;

impl Source for OsSource {
    fn pids(&mut self) -> io::Result<Vec<u32>> {
        os::pids()
    }
    fn list(&mut self) -> io::Result<Vec<ListedProcess>> {
        os::list()
    }
    fn details(&mut self, listed: &ListedProcess) -> ProcessInfo {
        os::details(listed)
    }
    fn sessions(&mut self) -> Option<HashMap<u32, u32>> {
        os::sessions()
    }
    fn now(&mut self) -> Instant {
        Instant::now()
    }
}

impl Default for ProcessPoller {
    fn default() -> Self {
        Self::with_source(Box::new(OsSource))
    }
}

impl ProcessPoller {
    pub fn new() -> Self {
        Self::default()
    }

    fn with_source(source: Box<dyn Source>) -> Self {
        Self {
            source,
            known: HashMap::new(),
            list: Vec::new(),
            pids: Vec::new(),
            last_full_list: None,
            full_lists: 0,
            sessions: SessionsHealth::default(),
        }
    }

    /// The processes running now.
    pub fn poll(&mut self) -> Result<&[ProcessInfo], ProcessError> {
        let mut pids = self.source.pids().map_err(ProcessError::List)?;
        pids.sort_unstable();
        let now = self.source.now();
        let recent = self
            .last_full_list
            .is_some_and(|at| now.saturating_duration_since(at) < FULL_LIST_AT_LEAST_EVERY);
        if !(recent && pids == self.pids) {
            self.take_full_list(now)?;
        }
        Ok(&self.list)
    }

    /// How many times the poller took the full list. For measuring.
    pub fn full_lists(&self) -> u64 {
        self.full_lists
    }

    /// `true` once after the list of all sessions failed (Windows:
    /// `WTSEnumerateProcessesW`), so that the caller can log it once.
    /// Until the list works again, hidden processes have no session and
    /// name-only matches are off; the poller asks again at most every
    /// [`SESSIONS_RETRY_AFTER`].
    pub fn take_sessions_failure(&mut self) -> bool {
        std::mem::take(&mut self.sessions.unreported_failure)
    }

    fn take_full_list(&mut self, now: Instant) -> Result<(), ProcessError> {
        let listed = self.source.list().map_err(ProcessError::List)?;
        let mut previous = std::mem::take(&mut self.known);
        let mut infos = Vec::with_capacity(listed.len());
        for entry in &listed {
            let info = match previous.remove(&entry.pid) {
                Some(known) if known.listed == *entry => self.refresh(known.info, entry),
                _ => self.source.details(entry),
            };
            infos.push(info);
        }
        self.fill_missing_sessions(&mut infos, now);
        self.list.clear();
        self.pids.clear();
        for (entry, info) in listed.into_iter().zip(infos) {
            self.list.push(info.clone());
            self.pids.push(entry.pid);
            self.known.insert(
                entry.pid,
                Known {
                    listed: entry,
                    info,
                },
            );
        }
        // The baseline is what the full list saw, not the bare pid list
        // taken just before it: a process born in between is then seen as
        // new by the next poll instead of being missed for 15 s.
        self.pids.sort_unstable();
        self.last_full_list = Some(now);
        self.full_lists += 1;
        Ok(())
    }

    /// A process seen before. Reused as it is when everything was read.
    /// When its image could not be read, it is read again (a process may
    /// refuse while it is still starting), keeping the session found
    /// before: that never changes.
    fn refresh(&mut self, old: ProcessInfo, entry: &ListedProcess) -> ProcessInfo {
        if old.image.is_some() {
            return old;
        }
        let mut info = self.source.details(entry);
        info.session = info.session.or(old.session);
        info
    }

    /// Windows tells the session of a process it will not open only in a
    /// list of all sessions at once (about 5 ms). Asked only when some
    /// process has no session yet, which after the first full list means a
    /// new hidden process.
    ///
    /// If that list fails, it is not asked again for
    /// [`SESSIONS_RETRY_AFTER`].
    fn fill_missing_sessions(&mut self, infos: &mut [ProcessInfo], now: Instant) {
        if infos.iter().all(|info| info.session.is_some()) {
            return;
        }
        if self.sessions.retry_at.is_some_and(|at| now < at) {
            return;
        }
        let Some(sessions) = self.source.sessions() else {
            if self.sessions.retry_at.is_none() {
                self.sessions.unreported_failure = true;
            }
            self.sessions.retry_at = Some(now + SESSIONS_RETRY_AFTER);
            return;
        };
        self.sessions.retry_at = None;
        for info in infos.iter_mut().filter(|info| info.session.is_none()) {
            info.session = sessions.get(&info.pid).copied();
        }
    }
}

// Not derived: the remembered infos hold image paths.
impl std::fmt::Debug for ProcessPoller {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProcessPoller")
            .field("known", &self.known.len())
            .field("full_lists", &self.full_lists)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::rc::Rc;

    use super::*;

    /// A scripted OS. Tests change `processes` and `now` between polls and
    /// read the call counters.
    #[derive(Default)]
    struct World {
        processes: Vec<ListedProcess>,
        /// Pids the bare list shows but the full list does not (a process
        /// that exited between the two calls), or the other way round.
        extra_bare_pids: Vec<u32>,
        hidden: Vec<u32>,
        now_secs: u64,
        list_calls: u32,
        details_calls: Vec<u32>,
        sessions_calls: u32,
        sessions_fail: bool,
    }

    struct Fake {
        world: Rc<RefCell<World>>,
        start: Instant,
    }

    impl Source for Fake {
        fn pids(&mut self) -> io::Result<Vec<u32>> {
            let world = self.world.borrow();
            let mut pids: Vec<u32> = world.processes.iter().map(|p| p.pid).collect();
            pids.extend(&world.extra_bare_pids);
            Ok(pids)
        }
        fn list(&mut self) -> io::Result<Vec<ListedProcess>> {
            let mut world = self.world.borrow_mut();
            world.list_calls += 1;
            Ok(world.processes.clone())
        }
        fn details(&mut self, listed: &ListedProcess) -> ProcessInfo {
            let mut world = self.world.borrow_mut();
            world.details_calls.push(listed.pid);
            let hidden = world.hidden.contains(&listed.pid);
            ProcessInfo {
                pid: listed.pid,
                parent_pid: listed.parent_pid,
                exe_name: listed.name.clone(),
                image: (!hidden).then(|| PathBuf::from("/g").join(&listed.name)),
                started: None,
                // Like Windows: a process that cannot be opened does not
                // tell its session either.
                session: (!hidden).then_some(1),
            }
        }
        fn sessions(&mut self) -> Option<HashMap<u32, u32>> {
            let mut world = self.world.borrow_mut();
            world.sessions_calls += 1;
            if world.sessions_fail {
                return None;
            }
            Some(world.processes.iter().map(|p| (p.pid, 0)).collect())
        }
        fn now(&mut self) -> Instant {
            self.start + Duration::from_secs(self.world.borrow().now_secs)
        }
    }

    fn process(pid: u32, name: &str) -> ListedProcess {
        ListedProcess {
            pid,
            parent_pid: 1,
            name: OsString::from(name),
            image: None,
            started: None,
        }
    }

    fn setup(processes: Vec<ListedProcess>) -> (ProcessPoller, Rc<RefCell<World>>) {
        let world = Rc::new(RefCell::new(World {
            processes,
            ..World::default()
        }));
        let fake = Fake {
            world: Rc::clone(&world),
            start: Instant::now(),
        };
        (ProcessPoller::with_source(Box::new(fake)), world)
    }

    fn names(poller: &mut ProcessPoller) -> Vec<String> {
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        list.iter()
            .map(|p| p.exe_name.to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn unchanged_pids_are_answered_from_memory() {
        let (mut poller, world) = setup(vec![process(10, "a"), process(20, "b")]);
        assert_eq!(names(&mut poller), ["a", "b"]);
        assert_eq!(names(&mut poller), ["a", "b"]);
        assert_eq!(world.borrow().list_calls, 1);
        assert_eq!(poller.full_lists(), 1);
    }

    #[test]
    fn a_new_pid_takes_the_full_list_and_reads_only_the_new_process() {
        let (mut poller, world) = setup(vec![process(10, "a")]);
        names(&mut poller);
        world.borrow_mut().processes.push(process(30, "c"));
        assert_eq!(names(&mut poller), ["a", "c"]);
        assert_eq!(world.borrow().list_calls, 2);
        assert_eq!(poller.full_lists(), 2);
        assert_eq!(world.borrow().details_calls, [10, 30]);
    }

    #[test]
    fn a_gone_pid_takes_the_full_list() {
        let (mut poller, world) = setup(vec![process(10, "a"), process(20, "b")]);
        names(&mut poller);
        world.borrow_mut().processes.remove(0);
        assert_eq!(names(&mut poller), ["b"]);
    }

    #[test]
    fn the_full_list_is_taken_again_after_the_limit() {
        let (mut poller, world) = setup(vec![process(10, "a")]);
        names(&mut poller);
        let just_before = FULL_LIST_AT_LEAST_EVERY.as_secs() - 1;
        world.borrow_mut().now_secs = just_before;
        names(&mut poller);
        assert_eq!(poller.full_lists(), 1);
        world.borrow_mut().now_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        names(&mut poller);
        assert_eq!(poller.full_lists(), 2);
    }

    #[test]
    fn a_reused_pid_is_read_again() {
        let (mut poller, world) = setup(vec![process(10, "game.exe")]);
        names(&mut poller);
        // Same pid, another program: found at the next full list.
        world.borrow_mut().processes = vec![process(10, "other.exe")];
        world.borrow_mut().now_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        assert_eq!(names(&mut poller), ["other.exe"]);
        assert_eq!(world.borrow().details_calls, [10, 10]);
    }

    #[test]
    fn the_same_process_is_not_read_twice() {
        let (mut poller, world) = setup(vec![process(10, "a")]);
        names(&mut poller);
        world.borrow_mut().now_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        names(&mut poller);
        assert_eq!(poller.full_lists(), 2);
        assert_eq!(world.borrow().details_calls, [10]);
    }

    #[test]
    fn a_process_that_could_not_be_read_is_tried_again() {
        let (mut poller, world) = setup(vec![process(10, "a")]);
        world.borrow_mut().hidden = vec![10];
        names(&mut poller);
        world.borrow_mut().hidden.clear();
        world.borrow_mut().now_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        assert!(list.first().is_some_and(|p| p.image.is_some()));
        assert_eq!(world.borrow().details_calls, [10, 10]);
    }

    #[test]
    fn a_hidden_process_gets_its_session_from_one_list_of_all() {
        let (mut poller, world) = setup(vec![process(10, "a"), process(20, "svc")]);
        world.borrow_mut().hidden = vec![20];
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        let sessions: Vec<_> = list.iter().map(|p| p.session).collect();
        assert_eq!(sessions, [Some(1), Some(0)]);
        assert_eq!(world.borrow().sessions_calls, 1);
        // Still hidden at the next full list: read again, session kept,
        // no second list of all sessions.
        world.borrow_mut().now_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
        assert_eq!(list.get(1).and_then(|p| p.session), Some(0));
        assert_eq!(world.borrow().sessions_calls, 1);
        assert_eq!(world.borrow().details_calls, [10, 20, 20]);
    }

    #[test]
    fn a_failing_list_of_all_sessions_is_reported_once_and_asked_rarely() {
        let (mut poller, world) = setup(vec![process(20, "svc")]);
        world.borrow_mut().hidden = vec![20];
        world.borrow_mut().sessions_fail = true;
        let full_list_secs = FULL_LIST_AT_LEAST_EVERY.as_secs();
        let mut sessions_at = |secs: u64| {
            world.borrow_mut().now_secs = secs;
            let list = poller.poll().map(<[_]>::to_vec).unwrap_or_default();
            let failure = poller.take_sessions_failure();
            let session = list.first().and_then(|p| p.session);
            (world.borrow().sessions_calls, failure, session)
        };
        assert_eq!(sessions_at(0), (1, true, None));
        // Within the minute: no new attempt, no second report.
        assert_eq!(sessions_at(full_list_secs), (1, false, None));
        let retry = SESSIONS_RETRY_AFTER.as_secs();
        assert_eq!(sessions_at(retry), (2, false, None));
        world.borrow_mut().sessions_fail = false;
        assert_eq!(sessions_at(2 * retry), (3, false, Some(0)));
    }

    #[test]
    fn no_list_of_all_sessions_when_every_session_is_known() {
        let (mut poller, world) = setup(vec![process(10, "a")]);
        names(&mut poller);
        assert_eq!(world.borrow().sessions_calls, 0);
    }

    #[test]
    fn the_baseline_is_the_full_list_not_the_bare_one() {
        // The bare list saw pid 99, which exited before the full list.
        let (mut poller, world) = setup(vec![process(10, "a")]);
        world.borrow_mut().extra_bare_pids = vec![99];
        names(&mut poller);
        // Now the bare list agrees with the full list again: that is a
        // change against a baseline of {10, 99}, but none against {10}.
        world.borrow_mut().extra_bare_pids.clear();
        names(&mut poller);
        assert_eq!(poller.full_lists(), 1);
    }

    #[test]
    fn debug_shows_counts_only() {
        let (mut poller, _world) = setup(vec![process(10, "secret-name")]);
        names(&mut poller);
        let shown = format!("{poller:?}");
        assert!(shown.contains("known: 1"));
        assert!(!shown.contains("secret"));
    }
}
