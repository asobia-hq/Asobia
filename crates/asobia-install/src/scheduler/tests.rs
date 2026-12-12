//! The scheduler with the fake engine: whole jobs on threads.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::*;
use crate::fake::{FakeEngine, FakeGame};
use crate::queue::{SavesCopy, Stage};

#[derive(Default)]
struct Recorder {
    events: Mutex<Vec<Job>>,
    /// Each event's job id and whether its game's files were half done (Q9).
    marks: Mutex<Vec<(String, bool)>>,
    saved: Mutex<Option<Saved>>,
}

impl Sink for Recorder {
    fn changed(&self, job: &Job, files_unfinished: bool) {
        self.events.lock().unwrap().push(job.clone());
        self.marks
            .lock()
            .unwrap()
            .push((job.id.0.clone(), files_unfinished));
    }
    fn save(&self, saved: &Saved) {
        *self.saved.lock().unwrap() = Some(saved.clone());
    }
}

impl Recorder {
    fn phases(&self, id: &str) -> Vec<Phase> {
        let mut out: Vec<Phase> = Vec::new();
        for job in self.events.lock().unwrap().iter().filter(|j| j.id.0 == id) {
            if out.last() != Some(&job.phase) {
                out.push(job.phase);
            }
        }
        out
    }
    fn stages(&self, id: &str) -> Vec<Stage> {
        let mut out: Vec<Stage> = Vec::new();
        for job in self.events.lock().unwrap().iter().filter(|j| j.id.0 == id) {
            if job.phase == Phase::Running && out.last() != Some(&job.stage) {
                out.push(job.stage);
            }
        }
        out
    }
}

/// Fails every uninstall's saves step when told to; counts the calls and keeps the
/// owner's folder each uninstall was given.
#[derive(Default)]
struct SavesHook {
    fail: Option<Failure>,
    calls: AtomicUsize,
    panic: bool,
    folders: Mutex<Vec<Option<String>>>,
}

impl Hooks for SavesHook {
    fn before(&self, job: &Job, owner: Option<&Installation>) -> Result<Option<Guard>, Failure> {
        if job.verb != Verb::Uninstall {
            return Ok(None);
        }
        self.folders
            .lock()
            .unwrap()
            .push(owner.and_then(|o| o.folder.clone()));
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(!self.panic, "a bug in a hook");
        match &self.fail {
            Some(f) => Err(f.clone()),
            None => Ok(None),
        }
    }
}

fn timing() -> Timing {
    Timing {
        progress_every: Duration::ZERO,
        save_every: Duration::ZERO,
        rate_window: Duration::from_millis(5),
    }
}

fn request(id: &str, game: &str, verb: Verb) -> Request {
    Request {
        id: JobId(id.to_owned()),
        game: game.to_owned(),
        target: Target {
            provider: "epic".to_owned(),
            external_id: format!("App{game}"),
        },
        verb,
        engine: "fake".to_owned(),
        disk: "D".to_owned(),
        saves_copy: SavesCopy::Required,
    }
}

fn setup(engine: FakeEngine, hooks: Arc<dyn Hooks>) -> (Scheduler, Arc<FakeEngine>, Arc<Recorder>) {
    let engine = Arc::new(engine);
    let recorder = Arc::new(Recorder::default());
    let scheduler = Scheduler::new(
        Queue::new(1),
        vec![Arc::clone(&engine) as Arc<dyn InstallEngine>],
        hooks,
        Arc::clone(&recorder) as Arc<dyn Sink>,
        timing(),
    );
    (scheduler, engine, recorder)
}

fn wait_for(what: &str, f: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < deadline, "waited too long for {what}");
        thread::sleep(Duration::from_millis(2));
    }
}

fn phase_of(s: &Scheduler, id: &str) -> Option<Phase> {
    s.job(&JobId(id.to_owned())).map(|j| j.phase)
}

#[test]
fn an_install_runs_to_the_end_records_its_owner_and_reports_growing_bytes() {
    let (s, engine, rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    assert_eq!(
        s.engine_for(
            &Target {
                provider: "steam".into(),
                external_id: "10".into()
            },
            Verb::Install
        ),
        None,
        "Steam is never an engine's: its own client downloads"
    );
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("done", || phase_of(&s, "a") == Some(Phase::Done));
    assert_eq!(
        rec.phases("a"),
        [Phase::Queued, Phase::Running, Phase::Done]
    );
    let bytes: Vec<u64> = rec
        .events
        .lock()
        .unwrap()
        .iter()
        .filter(|j| j.phase == Phase::Running)
        .map(|j| j.done_bytes)
        .collect();
    assert!(bytes.windows(2).all(|w| w[0] <= w[1]), "{bytes:?}");
    assert!(bytes.len() > 3);
    assert_eq!(s.owner_of("g").map(|o| o.engine), Some("fake".to_owned()));
    let saved = rec.saved.lock().unwrap().clone().unwrap();
    assert!(saved.jobs.is_empty() && saved.owners.len() == 1);
    assert!(engine.is_installed("Appg"));
    assert!(!s.busy());
}

#[test]
fn a_pause_keeps_the_bytes_and_a_resume_goes_on_from_them() {
    let (s, engine, rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    engine.hold("Appg", 6);
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("six steps", || {
        s.job(&JobId("a".into())).is_some_and(|j| j.done_bytes > 0) && s.busy()
    });
    wait_for("the hold", || {
        engine.calls().len() == 1
            && s.job(&JobId("a".into()))
                .is_some_and(|j| j.done_bytes == FakeGame::default().size / 16 * 6)
    });
    s.pause(&JobId("a".into())).unwrap();
    wait_for("paused", || phase_of(&s, "a") == Some(Phase::Paused));
    engine.release("Appg");
    s.resume(&JobId("a".into())).unwrap();
    wait_for("done", || phase_of(&s, "a") == Some(Phase::Done));
    let calls = engine.calls();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[1].resume_from, FakeGame::default().size / 16 * 6);
    assert_eq!(
        rec.phases("a"),
        [
            Phase::Queued,
            Phase::Running,
            Phase::Paused,
            Phase::Queued,
            Phase::Running,
            Phase::Done
        ]
    );
}

#[test]
fn a_game_that_starts_holds_the_download_and_its_end_lets_it_go_on() {
    let (s, engine, rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    engine.hold("Appg", 3);
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("running", || s.busy());
    s.set_playing(true);
    wait_for("held", || phase_of(&s, "a") == Some(Phase::Held));
    engine.release("Appg");
    thread::sleep(Duration::from_millis(30));
    assert_eq!(
        phase_of(&s, "a"),
        Some(Phase::Held),
        "nothing runs during play"
    );
    s.set_playing(false);
    wait_for("done", || phase_of(&s, "a") == Some(Phase::Done));
    assert!(rec.phases("a").contains(&Phase::Held));
}

#[test]
fn a_cancel_stops_the_engine_and_changes_no_owner() {
    let (s, engine, _rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    engine.hold("Appg", 2);
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("running", || s.busy());
    s.cancel(&JobId("a".into())).unwrap();
    wait_for("cancelled", || phase_of(&s, "a") == Some(Phase::Cancelled));
    assert!(s.owner_of("g").is_none());
    assert!(!engine.is_installed("Appg"));
}

#[test]
fn an_uninstall_copies_the_saves_first_and_a_failed_copy_removes_nothing() {
    let hook = Arc::new(SavesHook {
        fail: Some(Failure::new("saves.scan_incomplete", true)),
        ..SavesHook::default()
    });
    let (s, engine, rec) = setup(
        FakeEngine::new("fake", &["epic"]),
        Arc::clone(&hook) as Arc<dyn Hooks>,
    );
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("installed", || phase_of(&s, "a") == Some(Phase::Done));
    s.submit(request("b", "g", Verb::Uninstall)).unwrap();
    wait_for("failed", || phase_of(&s, "b") == Some(Phase::Failed));
    assert_eq!(hook.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        engine
            .calls()
            .iter()
            .filter(|c| c.verb == Verb::Uninstall)
            .count(),
        0,
        "the files stay when the copy failed"
    );
    assert_eq!(
        s.job(&JobId("b".into())).and_then(|j| j.failure),
        Some(Failure::new("saves.scan_incomplete", true))
    );
    assert_eq!(rec.stages("b"), [Stage::Saves]);
    assert!(s.owner_of("g").is_some());

    // With a copy that works: saves first, then the files.
    let hook = Arc::new(SavesHook::default());
    let (s, engine, rec) = setup(
        FakeEngine::new("fake", &["epic"]),
        Arc::clone(&hook) as Arc<dyn Hooks>,
    );
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("installed", || phase_of(&s, "a") == Some(Phase::Done));
    s.submit(request("b", "g", Verb::Uninstall)).unwrap();
    wait_for("removed", || phase_of(&s, "b") == Some(Phase::Done));
    assert_eq!(rec.stages("b"), [Stage::Saves, Stage::Work]);
    assert!(s.owner_of("g").is_none() && !engine.is_installed("Appg"));
}

#[test]
fn an_uninstall_whose_files_go_runs_to_its_end_and_its_file_says_so_first() {
    let (s, engine, rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("installed", || phase_of(&s, "a") == Some(Phase::Done));
    engine.hold("Appg", 0);
    s.submit(request("b", "g", Verb::Uninstall)).unwrap();
    let b = JobId("b".into());
    wait_for("the engine runs", || {
        engine.calls().iter().any(|c| c.verb == Verb::Uninstall)
    });
    // Kept before the engine started: a restart goes on deleting.
    let kept = rec.saved.lock().unwrap().clone().unwrap();
    assert!(kept.jobs.iter().any(|j| j.id == b && j.files_going));
    assert_eq!(s.pause(&b), Err(NotStoppable::FilesGoing));
    assert_eq!(s.cancel(&b), Err(NotStoppable::FilesGoing));
    s.set_playing(true);
    assert_eq!(
        s.job(&b).and_then(|j| j.stopping),
        None,
        "not held for a game"
    );
    engine.release("Appg");
    wait_for("removed", || phase_of(&s, "b") == Some(Phase::Done));
    assert!(s.owner_of("g").is_none());
}

#[test]
fn a_launch_of_a_game_whose_files_change_is_refused_and_any_other_holds_at_once() {
    let (s, engine, _rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("installed", || phase_of(&s, "a") == Some(Phase::Done));
    engine.hold("Appg", 2);
    s.submit(request("r", "g", Verb::Repair)).unwrap();
    wait_for("repairing", || s.busy());
    assert_eq!(
        s.launch_starts("g"),
        Err(crate::LaunchRefused::Busy(JobId("r".into())))
    );
    assert_eq!(s.job(&JobId("r".into())).and_then(|j| j.stopping), None);
    assert_eq!(s.launch_starts("other"), Ok(()));
    wait_for("held", || phase_of(&s, "r") == Some(Phase::Held));
}

#[test]
fn a_hook_that_panics_fails_the_job_and_frees_its_disk() {
    let hook = Arc::new(SavesHook {
        panic: true,
        ..SavesHook::default()
    });
    let (s, _engine, _rec) = setup(
        FakeEngine::new("fake", &["epic"]),
        Arc::clone(&hook) as Arc<dyn Hooks>,
    );
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("installed", || phase_of(&s, "a") == Some(Phase::Done));
    s.submit(request("b", "g", Verb::Uninstall)).unwrap();
    s.submit(request("c", "h", Verb::Install)).unwrap();
    wait_for("failed", || phase_of(&s, "b") == Some(Phase::Failed));
    wait_for("the next job", || phase_of(&s, "c") == Some(Phase::Done));
}

#[test]
fn jobs_of_one_disk_take_turns_and_an_engines_failure_is_reported() {
    let engine = FakeEngine::new("fake", &["epic"]).with_game(
        "Appbroken",
        FakeGame {
            fail: Some((3, Failure::new(crate::kinds::NO_SPACE, false))),
            ..FakeGame::default()
        },
    );
    let (s, engine, rec) = setup(engine, Arc::new(NoHooks));
    engine.hold("Appg", 1);
    s.submit(request("a", "g", Verb::Install)).unwrap();
    s.submit(request("b", "broken", Verb::Install)).unwrap();
    wait_for("a runs", || phase_of(&s, "a") == Some(Phase::Running));
    thread::sleep(Duration::from_millis(20));
    assert_eq!(phase_of(&s, "b"), Some(Phase::Queued), "D is a's");
    engine.release("Appg");
    wait_for("b failed", || phase_of(&s, "b") == Some(Phase::Failed));
    assert_eq!(
        s.job(&JobId("b".into()))
            .and_then(|j| j.failure)
            .map(|f| f.kind),
        Some("install.no_space".to_owned())
    );
    let a_done = rec
        .events
        .lock()
        .unwrap()
        .iter()
        .position(|j| j.id.0 == "a" && j.phase == Phase::Done);
    let b_runs = rec
        .events
        .lock()
        .unwrap()
        .iter()
        .position(|j| j.id.0 == "b" && j.phase == Phase::Running);
    assert!(a_done < b_runs, "b started only after a ended");
}

#[test]
fn a_shutdown_keeps_the_job_and_the_next_start_goes_on_from_its_bytes() {
    let (s, engine, rec) = setup(FakeEngine::new("fake", &["epic"]), Arc::new(NoHooks));
    engine.hold("Appg", 4);
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("four steps", || {
        s.job(&JobId("a".into()))
            .is_some_and(|j| j.done_bytes == FakeGame::default().size / 16 * 4)
    });
    assert!(s.shutdown(Duration::from_secs(5)));
    let saved = rec.saved.lock().unwrap().clone().unwrap();
    assert_eq!(saved.jobs.len(), 1);
    assert_eq!(saved.jobs[0].phase, Phase::Queued);

    // The next run.
    let engine = Arc::new(FakeEngine::new("fake", &["epic"]));
    let recorder = Arc::new(Recorder::default());
    let again = Scheduler::new(
        Queue::restore(saved, 1),
        vec![Arc::clone(&engine) as Arc<dyn InstallEngine>],
        Arc::new(NoHooks),
        Arc::clone(&recorder) as Arc<dyn Sink>,
        timing(),
    );
    again.pump();
    wait_for("done", || phase_of(&again, "a") == Some(Phase::Done));
    assert_eq!(
        engine.calls()[0].resume_from,
        FakeGame::default().size / 16 * 4
    );
}

/// The folder the engine named after a finished install stays with the owner, and the hook
/// before an uninstall gets it even once the engine names none any more (it forgot the
/// game): the daemon can still say what stayed there.
#[test]
fn rt3_the_engines_last_folder_stays_with_the_owner() {
    let games = std::path::Path::new("Games");
    let hook = Arc::new(SavesHook::default());
    let (s, _engine, rec) = setup(
        FakeEngine::new("fake", &["epic"]).with_games_dir(games),
        Arc::clone(&hook) as Arc<dyn Hooks>,
    );
    s.submit(request("a", "g", Verb::Install)).unwrap();
    wait_for("done", || phase_of(&s, "a") == Some(Phase::Done));
    let kept = games.join("Appg").to_str().map(str::to_owned);
    assert_eq!(s.owner_of("g").and_then(|o| o.folder), kept);
    let saved = rec.saved.lock().unwrap().clone().unwrap();
    assert_eq!(saved.owners[0].folder, kept, "kept in the file too");
    assert!(
        !format!("{:?}", saved.owners[0]).contains("Games"),
        "the folder stays out of Debug"
    );
    // A new scheduler whose engine names no folder (it forgot the game): the owner's
    // folder from the file still reaches the hook.
    let hook = Arc::new(SavesHook::default());
    let engine = Arc::new(FakeEngine::new("fake", &["epic"]));
    let s = Scheduler::new(
        Queue::restore(saved, 1),
        vec![engine as Arc<dyn InstallEngine>],
        Arc::clone(&hook) as Arc<dyn Hooks>,
        Arc::new(Recorder::default()),
        timing(),
    );
    s.submit(request("u", "g", Verb::Uninstall)).unwrap();
    wait_for("done", || phase_of(&s, "u") == Some(Phase::Done));
    assert_eq!(*hook.folders.lock().unwrap(), vec![kept]);
}

/// Each job's news says whether its game's files are half done now (Q9): a cancelled
/// update does, one whose engine failed before it touched a file does not.
#[test]
fn rt3_the_news_say_whether_the_files_are_half_done() {
    let fails = FakeGame {
        fail: Some((0, Failure::untouched(kinds::NETWORK_OFF, true))),
        ..FakeGame::default()
    };
    let owner = |game: &str| Installation {
        game: game.to_owned(),
        target: request("x", game, Verb::Update).target,
        engine: "fake".to_owned(),
        folder: None,
    };
    let saved = Saved {
        version: Saved::VERSION,
        owners: vec![owner("g"), owner("u")],
        ..Saved::default()
    };
    let engine = Arc::new(FakeEngine::new("fake", &["epic"]).with_game("Appu", fails));
    let rec = Arc::new(Recorder::default());
    let s = Scheduler::new(
        Queue::restore(saved, 1),
        vec![Arc::clone(&engine) as Arc<dyn InstallEngine>],
        Arc::new(NoHooks),
        Arc::clone(&rec) as Arc<dyn Sink>,
        timing(),
    );
    engine.hold("Appg", 2);
    s.submit(request("c", "g", Verb::Update)).unwrap();
    wait_for("running", || {
        s.job(&JobId("c".into())).is_some_and(|j| j.done_bytes > 0)
    });
    s.cancel(&JobId("c".into())).unwrap();
    wait_for("cancelled", || phase_of(&s, "c") == Some(Phase::Cancelled));
    engine.release("Appg");
    s.submit(request("f", "u", Verb::Update)).unwrap();
    wait_for("failed", || phase_of(&s, "f") == Some(Phase::Failed));
    let last = |id: &str| {
        rec.marks
            .lock()
            .unwrap()
            .iter()
            .rev()
            .find(|(j, _)| j == id)
            .map(|(_, m)| *m)
    };
    assert_eq!(last("c"), Some(true), "half an update stays");
    assert_eq!(last("f"), Some(false), "nothing was touched");
    let listed = s.jobs_and_marks();
    assert!(listed.iter().any(|(j, m)| j.id.0 == "c" && *m));
    assert!(listed.iter().any(|(j, m)| j.id.0 == "f" && !*m));
}
