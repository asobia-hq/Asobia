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
    assert_eq!(q.pause(&id("nobody")), Err(NotActive));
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
    assert_eq!(q.cancel(&id("a")), Err(NotActive));
    assert_eq!(q.resume(&id("a")), Err(NotActive));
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
        if q.playing() && job.phase == Phase::Running {
            prop_assert!(job.stopping.is_some(), "Q3: runs on while a game runs");
        }
        if !q.playing() {
            prop_assert!(job.phase != Phase::Held, "Q3: held with no game running");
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
                    prop_assert!(started.is_empty() || !q.playing(), "Q3: started while playing");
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
