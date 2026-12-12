//! The queue's invariants (see the module docs), one test each, then all of them under
//! random sequences of calls.

use proptest::prelude::*;

use super::*;

fn request(id: &str, game: &str, verb: Verb, disk: &str) -> Request {
    Request {
        id: JobId(id.to_owned()),
        game: game.to_owned(),
        target: Target {
            provider: "epic".to_owned(),
            external_id: format!("App{game}"),
        },
        verb,
        engine: "fake".to_owned(),
        disk: disk.to_owned(),
        saves_copy: SavesCopy::Required,
    }
}

fn id(s: &str) -> JobId {
    JobId(s.to_owned())
}

fn phase(q: &Queue, job: &str) -> Phase {
    q.get(&id(job)).map(|j| j.phase).unwrap_or(Phase::Cancelled)
}

/// Installs `game` with engine `fake` through a whole job.
fn installed(q: &mut Queue, game: &str) {
    let job = format!("install-{game}");
    q.add(request(&job, game, Verb::Install, "D")).unwrap();
    assert!(q.take_starts().contains(&id(&job)));
    q.finished(&id(&job), End::Finished);
}

#[test]
fn q1_one_active_job_per_game_and_the_same_press_twice_is_one_job() {
    let mut q = Queue::new(1);
    assert_eq!(
        q.add(request("a", "g", Verb::Install, "D")),
        Ok(Added::New(id("a")))
    );
    assert_eq!(
        q.add(request("b", "g", Verb::Install, "D")),
        Ok(Added::Existing(id("a")))
    );
    // Another verb while the install waits: refused, naming the job in the way.
    let mut owned = Queue::new(1);
    installed(&mut owned, "g");
    owned.add(request("u", "g", Verb::Update, "D")).unwrap();
    assert_eq!(
        owned.add(request("r", "g", Verb::Repair, "D")),
        Err(Refused::GameBusy(id("u")))
    );
    // Once it ended, a new one goes.
    owned.cancel(&id("u")).unwrap();
    assert_eq!(
        owned.add(request("r", "g", Verb::Repair, "D")),
        Ok(Added::New(id("r")))
    );
}

#[test]
fn q2_one_job_runs_per_disk_by_default_and_disks_run_side_by_side() {
    let mut q = Queue::new(1);
    q.add(request("a", "g1", Verb::Install, "D")).unwrap();
    q.add(request("b", "g2", Verb::Install, "D")).unwrap();
    q.add(request("c", "g3", Verb::Install, "E")).unwrap();
    assert_eq!(q.take_starts(), [id("a"), id("c")]);
    assert_eq!(phase(&q, "b"), Phase::Queued);
    assert!(q.take_starts().is_empty(), "D is busy");
    // Asked to stop is still running: its disk stays taken until the engine returns.
    q.pause(&id("a")).unwrap();
    assert!(q.take_starts().is_empty());
    q.finished(&id("a"), End::Stopped);
    assert_eq!(phase(&q, "a"), Phase::Paused);
    assert_eq!(q.take_starts(), [id("b")]);
    // Two per disk when asked.
    let mut two = Queue::new(2);
    two.add(request("a", "g1", Verb::Install, "D")).unwrap();
    two.add(request("b", "g2", Verb::Install, "D")).unwrap();
    assert_eq!(two.take_starts().len(), 2);
}

#[test]
fn q3_nothing_runs_while_a_game_runs_and_held_jobs_go_on_by_themselves() {
    let mut q = Queue::new(1);
    q.add(request("a", "g1", Verb::Install, "D")).unwrap();
    q.add(request("b", "g2", Verb::Install, "E")).unwrap();
    q.add(request("c", "g3", Verb::Install, "D")).unwrap();
    assert_eq!(q.take_starts(), [id("a"), id("b")]);
    q.pause(&id("b")).unwrap();
    let changed = q.set_playing(true);
    assert_eq!(changed, [id("a"), id("c")], "b keeps the user's pause");
    assert_eq!(q.stop_of(&id("a")), Some(Stop::Hold));
    assert_eq!(q.stop_of(&id("b")), Some(Stop::Pause));
    assert_eq!(phase(&q, "c"), Phase::Held);
    // A new job while a game runs waits for it.
    q.add(request("d", "g4", Verb::Install, "F")).unwrap();
    assert_eq!(phase(&q, "d"), Phase::Held);
    assert!(q.take_starts().is_empty());
    q.finished(&id("a"), End::Stopped);
    q.finished(&id("b"), End::Stopped);
    assert_eq!(
        (phase(&q, "a"), phase(&q, "b")),
        (Phase::Held, Phase::Paused)
    );
    q.set_playing(false);
    assert_eq!(phase(&q, "b"), Phase::Paused, "the user's pause stays");
    assert_eq!(q.take_starts(), [id("a"), id("d")], "a before c on D");
    // A hold the engine did not see yet is taken back when the game ends at once.
    q.set_playing(true);
    q.set_playing(false);
    assert_eq!(q.stop_of(&id("a")), None);
}

#[test]
fn q4_only_the_engine_that_installed_a_game_updates_repairs_or_removes_it() {
    let mut q = Queue::new(1);
    // Installed by the store's own launcher: Asobia has no owner for it.
    for verb in [Verb::Update, Verb::Repair, Verb::Uninstall] {
        assert_eq!(
            q.add(request("x", "g", verb, "D")),
            Err(Refused::NotOurs),
            "{verb:?}"
        );
    }
    installed(&mut q, "g");
    let mut other = request("y", "g", Verb::Uninstall, "D");
    other.engine = "legendary".to_owned();
    assert_eq!(q.add(other.clone()), Err(Refused::NotOurs));
    other.verb = Verb::Install;
    assert_eq!(q.add(other), Err(Refused::NotOurs), "not another engine's");
    assert_eq!(
        q.add(request("z", "g", Verb::Uninstall, "D")),
        Ok(Added::New(id("z")))
    );
}

#[test]
fn q5_owners_change_only_when_a_job_finishes() {
    let mut q = Queue::new(1);
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    q.take_starts();
    q.finished(
        &id("a"),
        End::Failed(Failure::new("install.no_space", false)),
    );
    assert!(q.owner_of("g").is_none(), "a failed install owns nothing");
    assert_eq!(
        q.get(&id("a")).and_then(|j| j.failure.clone()),
        Some(Failure::new("install.no_space", false))
    );
    q.add(request("b", "g", Verb::Install, "D")).unwrap();
    q.take_starts();
    q.cancel(&id("b")).unwrap();
    q.finished(&id("b"), End::Finished);
    assert_eq!(phase(&q, "b"), Phase::Done, "too late to cancel");
    assert_eq!(q.owner_of("g").map(|o| o.engine.as_str()), Some("fake"));
    q.add(request("c", "g", Verb::Uninstall, "D")).unwrap();
    q.take_starts();
    q.cancel(&id("c")).unwrap();
    q.finished(&id("c"), End::Failed(Failure::new("install.failed", true)));
    assert_eq!(
        phase(&q, "c"),
        Phase::Cancelled,
        "a cancel wins over the failure"
    );
    assert!(
        q.owner_of("g").is_some(),
        "a cancelled uninstall keeps the owner"
    );
    q.add(request("d", "g", Verb::Uninstall, "D")).unwrap();
    q.take_starts();
    q.finished(&id("d"), End::Finished);
    assert!(q.owner_of("g").is_none());
}

#[test]
fn q6_a_restart_goes_on_from_the_bytes_and_keeps_pauses_and_owners() {
    let mut q = Queue::new(1);
    installed(&mut q, "owned");
    q.add(request("a", "g1", Verb::Install, "D")).unwrap();
    q.add(request("b", "g2", Verb::Install, "E")).unwrap();
    q.add(request("c", "g3", Verb::Install, "F")).unwrap();
    q.take_starts();
    q.progress(&id("a"), 300, Some(1000));
    q.pause(&id("b")).unwrap();
    q.finished(&id("b"), End::Stopped);
    q.set_playing(true);
    let saved: Saved = serde_json::from_str(&serde_json::to_string(&q.saved()).unwrap()).unwrap();
    assert_eq!(saved.version, Saved::VERSION);
    assert_eq!(saved.jobs.len(), 3, "the finished install is not kept");
    let mut again = Queue::restore(saved, 1);
    assert_eq!(phase(&again, "a"), Phase::Queued);
    assert_eq!(again.get(&id("a")).map(|j| j.done_bytes), Some(300));
    assert_eq!(phase(&again, "b"), Phase::Paused);
    assert_eq!(
        phase(&again, "c"),
        Phase::Queued,
        "held for a game of the last run"
    );
    assert!(again.owner_of("owned").is_some());
    assert_eq!(again.take_starts(), [id("a"), id("c")]);
    // New jobs come after the old ones.
    again.add(request("d", "g4", Verb::Install, "D")).unwrap();
    assert!(again.get(&id("d")).map(|j| j.order) > again.get(&id("c")).map(|j| j.order));
}

#[test]
fn q6_a_file_with_two_jobs_for_one_game_keeps_the_first() {
    let mut q = Queue::new(1);
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    let mut saved = q.saved();
    let mut twin = saved.jobs[0].clone();
    twin.id = id("b");
    twin.order = 5;
    saved.jobs.push(twin);
    let again = Queue::restore(saved, 1);
    assert_eq!(again.jobs().len(), 1);
}

#[test]
fn q7_jobs_of_one_disk_start_in_the_order_they_came() {
    let mut q = Queue::new(1);
    for (job, game) in [("a", "g1"), ("b", "g2"), ("c", "g3")] {
        q.add(request(job, game, Verb::Install, "D")).unwrap();
    }
    let mut order = Vec::new();
    for _ in 0..3 {
        let started = q.take_starts();
        order.extend(started.iter().cloned());
        for job in started {
            q.finished(&job, End::Finished);
        }
    }
    assert_eq!(order, [id("a"), id("b"), id("c")]);
}

#[test]
fn pause_resume_and_cancel_only_touch_active_jobs() {
    let mut q = Queue::new(1);
    assert_eq!(q.pause(&id("nobody")), Err(NotStoppable::NotActive));
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    q.pause(&id("a")).unwrap();
    q.pause(&id("a")).unwrap();
    assert_eq!(phase(&q, "a"), Phase::Paused);
    assert!(q.take_starts().is_empty(), "a paused job never starts");
    q.resume(&id("a")).unwrap();
    assert_eq!(phase(&q, "a"), Phase::Queued);
    q.take_starts();
    // Paused and resumed before the engine looked: it goes on.
    q.pause(&id("a")).unwrap();
    q.resume(&id("a")).unwrap();
    assert_eq!(q.stop_of(&id("a")), None);
    q.cancel(&id("a")).unwrap();
    q.pause(&id("a")).unwrap();
    assert_eq!(
        q.stop_of(&id("a")),
        Some(Stop::Cancel),
        "a cancel is not undone"
    );
    q.finished(&id("a"), End::Stopped);
    assert_eq!(phase(&q, "a"), Phase::Cancelled);
    assert_eq!(q.cancel(&id("a")), Err(NotStoppable::NotActive));
    assert_eq!(q.resume(&id("a")), Err(NotStoppable::NotActive));
}

#[test]
fn a_shutdown_stops_running_jobs_to_go_on_and_keeps_the_users_word() {
    let mut q = Queue::new(1);
    q.add(request("a", "g1", Verb::Install, "D")).unwrap();
    q.add(request("b", "g2", Verb::Install, "E")).unwrap();
    q.take_starts();
    q.pause(&id("b")).unwrap();
    q.shutdown();
    assert_eq!(q.stop_of(&id("a")), Some(Stop::Shutdown));
    assert_eq!(q.stop_of(&id("b")), Some(Stop::Pause));
    q.finished(&id("a"), End::Stopped);
    assert_eq!(phase(&q, "a"), Phase::Queued);
    assert!(
        q.take_starts().is_empty(),
        "nothing starts once the daemon stops"
    );
}

#[test]
fn progress_never_passes_the_total_and_only_the_newest_finished_jobs_stay() {
    let mut q = Queue::new(1);
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    q.take_starts();
    q.progress(&id("a"), 2000, Some(1000));
    assert_eq!(q.get(&id("a")).map(|j| j.done_bytes), Some(1000));
    q.set_rate(&id("a"), Some(100));
    q.progress(&id("a"), 500, None);
    assert_eq!(q.get(&id("a")).and_then(Job::eta_s), Some(5));
    q.finished(&id("a"), End::Finished);
    for n in 0..Queue::KEEP_FINISHED + 3 {
        let job = format!("j{n}");
        q.add(request(&job, &format!("x{n}"), Verb::Install, "D"))
            .unwrap();
        q.cancel(&id(&job)).unwrap();
    }
    assert_eq!(q.jobs().len(), Queue::KEEP_FINISHED);
    assert!(q.get(&id("a")).is_none(), "the oldest went first");
}

#[test]
fn q8_an_uninstall_whose_files_go_is_neither_paused_nor_cancelled_nor_held() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    q.add(request("u", "g", Verb::Uninstall, "D")).unwrap();
    assert_eq!(q.take_starts(), [id("u")]);
    assert_eq!(q.get(&id("u")).map(|j| j.stage), Some(Stage::Saves));
    // While the saves are copied the user may still change their mind.
    assert!(q.get(&id("u")).is_some_and(Job::stoppable));
    assert!(q.begin_work(&id("u")));
    let job = q.get(&id("u")).cloned().unwrap();
    assert!(job.files_going && !job.stoppable());
    assert_eq!(q.pause(&id("u")), Err(NotStoppable::FilesGoing));
    assert_eq!(q.cancel(&id("u")), Err(NotStoppable::FilesGoing));
    assert!(q.set_playing(true).is_empty(), "not held for a game");
    assert_eq!(q.stop_of(&id("u")), None);
    // The daemon stops: the deletion is not asked to stop (the daemon waits for it); a
    // daemon that could not wait goes on deleting at the next start, with no new copy of a
    // half-deleted folder.
    q.shutdown();
    assert_eq!(q.stop_of(&id("u")), None);
    let saved: Saved = serde_json::from_str(&serde_json::to_string(&q.saved()).unwrap()).unwrap();
    let mut again = Queue::restore(saved, 1);
    assert_eq!(again.pause(&id("u")), Err(NotStoppable::FilesGoing));
    assert_eq!(again.take_starts(), [id("u")]);
    assert_eq!(again.get(&id("u")).map(|j| j.stage), Some(Stage::Work));
    again.finished(&id("u"), End::Finished);
    assert!(again.owner_of("g").is_none());
}

#[test]
fn q8_a_pause_while_the_saves_are_copied_keeps_the_engine_from_starting() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    q.add(request("u", "g", Verb::Uninstall, "D")).unwrap();
    q.take_starts();
    q.pause(&id("u")).unwrap();
    assert!(!q.begin_work(&id("u")), "asked to stop: no engine");
    assert!(q.get(&id("u")).is_some_and(|j| !j.files_going));
    q.finished(&id("u"), End::Stopped);
    assert_eq!(phase(&q, "u"), Phase::Paused);
}

#[test]
fn a_launch_is_refused_while_its_game_has_files_on_their_way_and_holds_the_rest() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    installed(&mut q, "h");
    for verb in [Verb::Update, Verb::Repair, Verb::Uninstall] {
        let job = format!("{verb:?}");
        q.add(request(&job, "g", verb, "D")).unwrap();
        // Queued, running or paused: its files are not to be trusted.
        assert_eq!(
            q.launch_starts("g"),
            Err(LaunchRefused::Busy(id(&job))),
            "{verb:?} queued"
        );
        q.take_starts();
        assert_eq!(
            q.launch_starts("g"),
            Err(LaunchRefused::Busy(id(&job))),
            "{verb:?} running"
        );
        q.pause(&id(&job)).unwrap();
        q.finished(&id(&job), End::Stopped);
        assert_eq!(
            q.launch_starts("g"),
            Err(LaunchRefused::Busy(id(&job))),
            "{verb:?} paused"
        );
        q.cancel(&id(&job)).unwrap();
    }
    assert!(!q.playing(), "a refused launch holds nothing");
    // A download of a game with another copy, or a job of another game: the launch goes,
    // and the other job is held at once.
    q.add(request("i", "x", Verb::Install, "D")).unwrap();
    q.add(request("r", "h", Verb::Repair, "E")).unwrap();
    q.take_starts();
    assert_eq!(q.launch_starts("x"), Ok(vec![id("i"), id("r")]));
    assert!(q.playing());
    assert_eq!(q.stop_of(&id("r")), Some(Stop::Hold));
}

#[test]
fn an_engine_that_stops_unasked_fails_instead_of_starting_again_at_once() {
    let mut q = Queue::new(1);
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    q.take_starts();
    q.finished(&id("a"), End::Stopped);
    assert_eq!(phase(&q, "a"), Phase::Failed);
    assert_eq!(
        q.get(&id("a")).and_then(|j| j.failure.clone()),
        Some(Failure::new(crate::kinds::FAILED, true))
    );
    assert!(q.take_starts().is_empty());
    // A hold taken back before the engine returned is no fault: the job goes on.
    q.add(request("b", "g", Verb::Install, "D")).unwrap();
    q.take_starts();
    q.set_playing(true);
    q.set_playing(false);
    q.finished(&id("b"), End::Stopped);
    assert_eq!(phase(&q, "b"), Phase::Queued);
}

#[test]
fn a_restored_file_is_checked_by_the_owner_rule_again() {
    let owner = |game: &str, engine: &str| Installation {
        game: game.to_owned(),
        target: Target {
            provider: "epic".to_owned(),
            external_id: format!("App{game}"),
        },
        engine: engine.to_owned(),
        folder: None,
    };
    let mut q = Queue::new(1);
    for (job, game, verb) in [
        ("ok", "mine", Verb::Update),
        ("theirs", "other", Verb::Repair),
        ("nobody", "free", Verb::Uninstall),
        ("over", "other2", Verb::Install),
        ("moved", "mine2", Verb::Uninstall),
        ("new", "fresh", Verb::Install),
    ] {
        let mut r = request(job, game, verb, "D");
        r.verb = Verb::Install;
        q.add(r).unwrap();
        q.jobs.last_mut().unwrap().verb = verb;
    }
    let mut saved = q.saved();
    saved.owners = vec![
        owner("mine", "legendary"),
        owner("mine", "fake"),
        owner("other", "legendary"),
        owner("other2", "legendary"),
        owner("mine2", "fake"),
    ];
    // Another target than the owner's: not the game the owner installed.
    saved.jobs[4].target.external_id = "Elsewhere".to_owned();
    let again = Queue::restore(saved, 1);
    let kept: Vec<&str> = again.jobs().iter().map(|j| j.id.0.as_str()).collect();
    assert_eq!(kept, ["ok", "new"]);
    assert_eq!(
        again.owner_of("mine").map(|o| o.engine.as_str()),
        Some("fake"),
        "the last owner written wins"
    );
    assert_eq!(again.owners().len(), 4);
}

// ----- all invariants under random calls -------------------------------------------

#[derive(Debug, Clone)]
enum Op {
    Add(u8, u8, u8),
    Pause(u8),
    Resume(u8),
    Cancel(u8),
    Playing(bool),
    Start,
    Finish(u8, u8),
    Shutdown,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0u8..5, 0u8..4, 0u8..2).prop_map(|(g, v, d)| Op::Add(g, v, d)),
        (0u8..12).prop_map(Op::Pause),
        (0u8..12).prop_map(Op::Resume),
        (0u8..12).prop_map(Op::Cancel),
        any::<bool>().prop_map(Op::Playing),
        Just(Op::Start),
        Just(Op::Start),
        (0u8..12, 0u8..3).prop_map(|(j, e)| Op::Finish(j, e)),
        Just(Op::Shutdown),
    ]
}

fn check(q: &Queue) -> Result<(), TestCaseError> {
    let active: Vec<&Job> = q.jobs().iter().filter(|j| j.is_active()).collect();
    for (i, a) in active.iter().enumerate() {
        prop_assert!(
            active[i + 1..].iter().all(|b| b.game != a.game),
            "Q1: two active jobs for {}",
            a.game
        );
    }
    for disk in ["D", "E"] {
        let running = active
            .iter()
            .filter(|j| j.disk == disk && j.phase == Phase::Running)
            .count();
        prop_assert!(running <= 1, "Q2: {running} running on {disk}");
    }
    for job in &active {
        if q.playing() && job.phase == Phase::Running && !job.files_going {
            prop_assert!(job.stopping.is_some(), "Q3: runs on while a game runs");
        }
        if job.files_going {
            prop_assert!(
                job.verb == Verb::Uninstall,
                "Q8: only an uninstall's files go"
            );
            prop_assert!(
                !matches!(job.stopping, Some(Stop::Pause | Stop::Cancel | Stop::Hold)),
                "Q8: files that go were asked to stop"
            );
        }
        if !q.playing() {
            prop_assert!(job.phase != Phase::Held, "Q3: held with no game running");
        }
        prop_assert!(
            !(job.files_going && matches!(job.phase, Phase::Held | Phase::Paused)),
            "Q8: files that go wait for something"
        );
        if job.files_going {
            prop_assert!(
                q.is_unfinished(&job.game),
                "Q9: files go and the game is not unfinished"
            );
        }
    }
    for owner in q.owners() {
        prop_assert!(
            q.owners().iter().filter(|o| o.game == owner.game).count() == 1,
            "one owner per game"
        );
    }
    Ok(())
}

proptest! {
    #[test]
    fn every_invariant_holds_under_random_calls(ops in proptest::collection::vec(op(), 1..80)) {
        let mut q = Queue::new(1);
        let mut n = 0u32;
        for op in ops {
            let job_id = |k: u8| id(&format!("j{k}"));
            match op {
                Op::Add(g, v, d) => {
                    let verb = [Verb::Install, Verb::Update, Verb::Repair, Verb::Uninstall][v as usize];
                    let disk = ["D", "E"][d as usize];
                    let job = format!("j{n}");
                    n += 1;
                    let was_playing = q.playing();
                    if let Ok(Added::New(new)) = q.add(request(&job, &format!("g{g}"), verb, disk)) {
                        let expected = if was_playing { Phase::Held } else { Phase::Queued };
                        prop_assert_eq!(q.get(&new).map(|j| j.phase), Some(expected));
                    }
                }
                Op::Pause(k) => { let _ = q.pause(&job_id(k)); }
                Op::Resume(k) => { let _ = q.resume(&job_id(k)); }
                Op::Cancel(k) => { let _ = q.cancel(&job_id(k)); }
                Op::Playing(p) => { q.set_playing(p); }
                Op::Start => {
                    let started = q.take_starts();
                    prop_assert!(
                        !q.playing() || started.iter().all(|j| q.get(j).is_some_and(|j| j.files_going)),
                        "Q3: started while playing"
                    );
                    // The engines of half of them start (the saves were copied).
                    for job in started.iter().step_by(2) {
                        q.begin_work(job);
                    }
                }
                Op::Finish(k, e) => {
                    let owner_before = q.get(&job_id(k)).map(|j| q.owner_of(&j.game).cloned());
                    let end = [End::Finished, End::Stopped, End::Failed(Failure::new("install.failed", true))][e as usize].clone();
                    let was_running = q.get(&job_id(k)).is_some_and(|j| j.phase == Phase::Running);
                    q.finished(&job_id(k), end.clone());
                    if let (Some(before), Some(job)) = (owner_before, q.get(&job_id(k))) {
                        let after = q.owner_of(&job.game).cloned();
                        if !(was_running && end == End::Finished) {
                            prop_assert_eq!(before, after, "Q5: owner changed without a finish");
                        }
                    }
                }
                Op::Shutdown => q.shutdown(),
            }
            check(&q)?;
            let again = Queue::restore(q.saved(), 1);
            check(&again)?;
            prop_assert!(again.jobs().iter().all(|j| j.phase != Phase::Running), "Q6: nothing runs after a restart");
        }
    }
}

// ----- after the red team of the Epic library (12.12.2026) ------------------------------

/// An update cancelled half way left half of it on the disk: the game is not launched as
/// if whole until an update or a check of its files finishes. Before, the launch went
/// through the moment the job ended.
#[test]
fn rt_a_game_whose_update_was_cancelled_half_way_is_not_launched_as_if_whole() {
    let mut queue = Queue::new(1);
    queue
        .add(request("i", "g", Verb::Install, "D"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    queue.take_starts();
    queue.finished(&JobId("i".into()), End::Finished);
    queue
        .add(request("u", "g", Verb::Update, "D"))
        .unwrap_or_else(|e| panic!("{e:?}"));
    queue.take_starts();
    assert!(queue.begin_work(&JobId("u".into())));
    queue.progress(&JobId("u".into()), 50, Some(100));
    assert!(queue.launch_starts("g").is_err(), "refused while it runs");
    queue
        .cancel(&JobId("u".into()))
        .unwrap_or_else(|e| panic!("{e:?}"));
    queue.finished(&JobId("u".into()), End::Stopped);
    assert!(
        queue.launch_starts("g").is_err(),
        "half an update is on the disk and the launch goes through"
    );
}

/// After a restart an uninstall whose files began to go goes on deleting, also while a
/// game runs (Q8). Before, it was held for the game, and could be neither paused nor
/// cancelled meanwhile.
#[test]
fn rt_an_uninstall_whose_files_go_is_not_held_after_a_restart() {
    let saved: Saved = serde_json::from_str(
        r#"{"version":1,"jobs":[{"id":"j","game":"g","target":{"provider":"epic","external_id":"X"},
        "verb":"uninstall","engine":"e","disk":"D","phase":"running","order":0,"files_going":true}],
        "owners":[{"game":"g","target":{"provider":"epic","external_id":"X"},"engine":"e"}]}"#,
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let mut queue = Queue::restore(saved, 1);
    queue.set_playing(true);
    let phase = queue.get(&JobId("j".into())).map(|j| j.phase);
    assert_ne!(
        phase,
        Some(Phase::Held),
        "held for a game with half its files gone"
    );
    assert_eq!(queue.take_starts().len(), 1, "it goes on deleting");
}

/// The daemon stops while an uninstall's files go: it is not asked to stop (Q8), the
/// others are.
#[test]
fn a_shutdown_does_not_stop_files_that_go() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    q.add(request("u", "g", Verb::Uninstall, "D")).unwrap();
    q.add(request("i", "h", Verb::Install, "E")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("u")));
    q.shutdown();
    assert_eq!(q.stop_of(&id("u")), None, "it deletes on");
    assert_eq!(q.stop_of(&id("i")), Some(Stop::Shutdown));
}

/// A job that goes on without the user keeps the daemon: queued, running or held; a paused
/// one does not.
#[test]
fn a_job_that_waits_for_its_turn_or_a_game_goes_on() {
    let mut q = Queue::new(1);
    assert!(!q.goes_on());
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    assert!(q.goes_on(), "queued");
    q.set_playing(true);
    assert_eq!(phase(&q, "a"), Phase::Held);
    assert!(q.goes_on(), "held for a game");
    q.pause(&id("a")).unwrap();
    assert!(!q.goes_on(), "paused waits for the user");
}

/// An uninstall that left files the engine forgot: the owner goes, the job says what
/// stayed, and the game is no longer unfinished (it is not installed any more).
#[test]
fn files_left_by_an_uninstall_forget_the_owner() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    q.add(request("u", "g", Verb::Uninstall, "D")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("u")));
    assert!(q.is_unfinished("g"));
    q.finished(
        &id("u"),
        End::Failed(Failure::gone(crate::kinds::FILES_LEFT, Some("X".into()))),
    );
    assert_eq!(phase(&q, "u"), Phase::Failed);
    assert_eq!(q.owner_of("g"), None);
    assert!(!q.is_unfinished("g"));
    // A plain failure keeps the owner, and the game unfinished.
    installed(&mut q, "h");
    q.add(request("r", "h", Verb::Repair, "D")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("r")));
    q.finished(&id("r"), End::Failed(Failure::new("install.failed", true)));
    assert!(q.owner_of("h").is_some());
    assert_eq!(q.launch_starts("h"), Err(LaunchRefused::Unfinished));
    // A check of its files that finishes makes it whole again; the mark outlives a restart.
    let mut again = Queue::restore(q.saved(), 1);
    assert!(again.is_unfinished("h"));
    again.add(request("r2", "h", Verb::Repair, "D")).unwrap();
    again.take_starts();
    assert!(again.begin_work(&id("r2")));
    again.finished(&id("r2"), End::Finished);
    assert!(again.launch_starts("h").is_ok());
}

/// Q9: an update whose engine failed before it touched any file (the network switch off,
/// no sign-in) leaves the game whole: the mark its run set goes. A mark an earlier job set
/// stays, and so does one after any other failure.
#[test]
fn q9_a_failure_that_touched_nothing_takes_back_its_mark() {
    let mut q = Queue::new(1);
    installed(&mut q, "g");
    q.add(request("u", "g", Verb::Update, "D")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("u")));
    assert!(q.is_unfinished("g"));
    q.finished(
        &id("u"),
        End::Failed(Failure::untouched(crate::kinds::NETWORK_OFF, true)),
    );
    assert_eq!(phase(&q, "u"), Phase::Failed);
    assert!(!q.is_unfinished("g"));
    assert!(q.launch_starts("g").is_ok());
    q.set_playing(false);
    // Half an update stays from a cancelled one: a later untouched failure keeps the mark.
    q.add(request("u2", "g", Verb::Update, "D")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("u2")));
    q.cancel(&id("u2")).unwrap();
    q.finished(&id("u2"), End::Stopped);
    assert!(q.is_unfinished("g"));
    q.add(request("u3", "g", Verb::Update, "D")).unwrap();
    q.take_starts();
    assert!(q.begin_work(&id("u3")));
    q.finished(
        &id("u3"),
        End::Failed(Failure::untouched(crate::kinds::SIGNED_OUT, false)),
    );
    assert_eq!(q.launch_starts("g"), Err(LaunchRefused::Unfinished));
}

/// Jobs of an engine that is not there this run fail at once instead of waiting for ever.
#[test]
fn jobs_of_an_engine_that_is_not_there_fail() {
    let mut q = Queue::new(1);
    q.add(request("a", "g", Verb::Install, "D")).unwrap();
    let mut b = request("b", "h", Verb::Install, "D");
    b.engine = "other".into();
    q.add(b).unwrap();
    assert_eq!(q.fail_orphans(&["other".to_owned()]), vec![id("a")]);
    assert_eq!(phase(&q, "a"), Phase::Failed);
    assert_eq!(phase(&q, "b"), Phase::Queued);
}
