//! Play time: the session row, the heartbeat, sleep, the totals.

use std::time::Duration;

use super::fakes::{FakeRow, Happening, World, tree_for};
use super::{Launch, SESSION, secs, spawn_plan};
use crate::launch::{Note, Playtime, SessionState};

#[test]
fn the_session_gets_a_heartbeat_every_minute() {
    let out = Launch::new(World::new(tree_for(600)), spawn_plan()).run();
    let db = out.world.db.borrow();
    let beats: Vec<Duration> = db.touches.iter().map(|(at, _)| *at).collect();
    assert!(beats.len() >= 9, "{beats:?}");
    for pair in beats.windows(2) {
        let step = pair[1] - pair[0];
        assert!(step >= secs(60) && step <= secs(62), "{beats:?}");
    }
    // The count only grows.
    for pair in db.touches.windows(2) {
        assert!(pair[1].1 >= pair[0].1);
    }
    let row = &db.rows[0];
    assert_eq!(row.id, SESSION);
    assert!(row.ended.is_some());
    assert_eq!(row.played_s, out.report.played.as_secs());
}

#[test]
fn sleep_and_hibernation_are_not_play_time() {
    for monotonic in [Duration::ZERO, secs(3 * 3600)] {
        // An hour of play, then three hours asleep, then another hour.
        let world = World::new(tree_for(5 * 3600));
        world.clock.at(
            secs(3600),
            Happening::Sleep {
                wall: secs(3 * 3600),
                monotonic,
            },
        );
        let out = Launch::new(world, spawn_plan()).run();
        assert_eq!(out.report.state, SessionState::Finished);
        assert!(out.has_note(|n| matches!(n, Note::SleepGap { .. })));
        let played = out.report.played;
        // The game's tree "ran" 5 h of fake time; with monotonic time
        // stopped it saw 5 h of looks, with it running only 2 h of them.
        let expected = if monotonic.is_zero() {
            secs(5 * 3600)
        } else {
            secs(2 * 3600)
        };
        assert!(
            played + secs(4) >= expected && played <= expected,
            "monotonic {monotonic:?}: {played:?}"
        );
        // A heartbeat follows the wake-up at once.
        let db = out.world.db.borrow();
        assert!(
            db.touches
                .iter()
                .any(|(at, _)| *at >= secs(3600) && *at <= secs(3600) + monotonic + secs(4))
        );
    }
}

#[test]
fn a_heartbeat_that_fails_does_not_stop_the_game() {
    let world = World::new(tree_for(300));
    world.db.borrow_mut().touch_fails = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| matches!(n, Note::HeartbeatFailed { .. })));
    // The end still records the play time.
    assert!(out.world.db.borrow().rows[0].played_s >= 298);
}

#[test]
fn a_session_that_cannot_be_closed_is_left_for_the_next_start() {
    let world = World::new(tree_for(120));
    world.db.borrow_mut().end_fails = true;
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| matches!(n, Note::SessionEndFailed { .. })));
    assert!(out.events.iter().any(|e| e.name() == "session.notice"));
}

#[test]
fn sessions_a_dead_launch_left_open_are_closed_first() {
    let world = World::new(tree_for(60));
    let then = world.clock_wall();
    world.db.borrow_mut().rows.push(FakeRow {
        id: uuid::Uuid::from_u128(7),
        started: then,
        last_seen: then,
        ended: None,
        played_s: 1200,
        stale: true,
    });
    let out = Launch::new(world, spawn_plan()).run();
    assert_eq!(out.report.state, SessionState::Finished);
    assert!(out.has_note(|n| *n == Note::StaleSessionsClosed(1)));
    let db = out.world.db.borrow();
    assert_eq!(db.rows[0].ended, Some(then), "closed at its last heartbeat");
}

#[test]
fn shown_play_time_is_the_larger_count_never_the_sum() {
    let world = World::new(tree_for(600));
    world.db.borrow_mut().imported_seconds = 3600;
    let out = Launch::new(world, spawn_plan()).run();
    let playtime = out.report.playtime.unwrap();
    assert!(playtime.own_seconds >= 598);
    assert_eq!(playtime.shown_seconds(), 3600);
    let more = Playtime {
        own_seconds: 7200,
        imported_seconds: 3600,
    };
    assert_eq!(more.shown_seconds(), 7200);
}
