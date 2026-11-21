//! Counting play time without counting sleep.
//!
//! The pipeline looks at the game every poll period. Each interval
//! between two looks counts as played when the game ran at its start and
//! **both** clocks moved by at most the poll period plus a slack (30 s, as
//! Playnite does: "an iteration longer than period + 30 s is dropped").
//!
//! Why both clocks: whether the monotonic clock runs during sleep differs
//! between systems (Linux's `CLOCK_MONOTONIC` stops, others may not). If it
//! runs, the monotonic step is long; if it stops, the wall step is long.
//! Either way the interval is dropped. The amount counted is the
//! monotonic step, which a wall clock set by hand cannot stretch. A wall
//! clock set back makes the wall step negative, which is not sleep, so the
//! interval still counts.
//!
//! The price: a wall clock moved forward by more than the slack while the
//! game runs costs that one interval (a few seconds). Never counting a
//! night of sleep is worth more.

use std::time::Duration;

use jiff::Timestamp;

/// An interval that was not counted because a clock jumped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Gap {
    pub monotonic: Duration,
    pub wall_secs: i64,
}

#[derive(Debug, Clone, Copy)]
struct Look {
    monotonic: Duration,
    wall: Timestamp,
    running: bool,
}

/// Adds up the time a game ran, one poll interval at a time.
#[derive(Debug, Clone)]
pub struct PlayCounter {
    limit: Duration,
    played: Duration,
    last: Option<Look>,
}

impl PlayCounter {
    /// `period` is the poll period, `slack` the extra an interval may take.
    pub fn new(period: Duration, slack: Duration) -> Self {
        Self {
            limit: period.saturating_add(slack),
            played: Duration::ZERO,
            last: None,
        }
    }

    /// Records a look at `monotonic` and `wall` that found the game
    /// `running` (or not). Counts the interval since the last look if the
    /// game ran at its start; returns the gap if a clock jumped instead.
    pub fn look(&mut self, monotonic: Duration, wall: Timestamp, running: bool) -> Option<Gap> {
        let mut gap = None;
        if let Some(last) = self.last.filter(|l| l.running) {
            let step = monotonic.saturating_sub(last.monotonic);
            let wall_step = wall.duration_since(last.wall);
            let wall_too_long = wall_step.is_positive() && wall_step.unsigned_abs() > self.limit;
            if step > self.limit || wall_too_long {
                gap = Some(Gap {
                    monotonic: step,
                    wall_secs: wall_step.as_secs(),
                });
            } else {
                self.played = self.played.saturating_add(step);
            }
        }
        self.last = Some(Look {
            monotonic,
            wall,
            running,
        });
        gap
    }

    /// A look that could not be made: the interval up to now is not
    /// counted, whatever the game did.
    pub fn missed(&mut self, monotonic: Duration, wall: Timestamp) {
        self.last = Some(Look {
            monotonic,
            wall,
            running: false,
        });
    }

    /// The play time so far.
    pub fn played(&self) -> Duration {
        self.played
    }
}

#[cfg(test)]
mod tests {
    use jiff::SignedDuration;

    use super::*;

    const PERIOD: Duration = Duration::from_secs(2);
    const SLACK: Duration = Duration::from_secs(30);

    fn t0() -> Timestamp {
        Timestamp::from_second(1_800_000_000).unwrap()
    }

    fn wall(secs: i64) -> Timestamp {
        t0().checked_add(SignedDuration::from_secs(secs)).unwrap()
    }

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    #[test]
    fn running_intervals_add_up() {
        let mut c = PlayCounter::new(PERIOD, SLACK);
        for i in 0..=30 {
            assert_eq!(c.look(s(i * 2), wall(i as i64 * 2), true), None);
        }
        assert_eq!(c.played(), s(60));
    }

    #[test]
    fn only_intervals_that_start_running_count() {
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), false);
        c.look(s(2), wall(2), true);
        c.look(s(4), wall(4), true);
        c.look(s(6), wall(6), false);
        c.look(s(8), wall(8), false);
        assert_eq!(c.played(), s(4));
    }

    #[test]
    fn a_long_wall_step_is_sleep_whatever_the_monotonic_clock_did() {
        // Linux: the monotonic clock stopped during an hour of sleep.
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), true);
        let gap = c.look(s(2), wall(3600), true);
        assert_eq!(
            gap,
            Some(Gap {
                monotonic: s(2),
                wall_secs: 3600
            })
        );
        assert_eq!(c.played(), Duration::ZERO);
        // Play goes on after the wake-up.
        c.look(s(4), wall(3602), true);
        assert_eq!(c.played(), s(2));
    }

    #[test]
    fn a_long_monotonic_step_is_sleep_too() {
        // A clock that runs during sleep (and a wall clock that agrees).
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), true);
        assert!(c.look(s(7200), wall(7200), true).is_some());
        assert_eq!(c.played(), Duration::ZERO);
    }

    #[test]
    fn up_to_the_slack_is_still_play() {
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), true);
        assert_eq!(c.look(s(32), wall(32), true), None);
        assert!(c.look(s(65), wall(65), true).is_some());
        assert_eq!(c.played(), s(32));
    }

    #[test]
    fn a_wall_clock_set_back_does_not_stop_the_count() {
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), true);
        assert_eq!(c.look(s(2), wall(-3600), true), None);
        assert_eq!(c.played(), s(2));
    }

    #[test]
    fn a_missed_look_drops_its_interval() {
        let mut c = PlayCounter::new(PERIOD, SLACK);
        c.look(s(0), wall(0), true);
        c.missed(s(2), wall(2));
        c.look(s(4), wall(4), true);
        c.look(s(6), wall(6), true);
        assert_eq!(c.played(), s(2));
    }
}
