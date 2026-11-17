//! When a game counts as exited.

use std::time::{Duration, Instant};

/// Where a game is, as far as polling can tell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Presence {
    /// No matching process has been seen yet. Not an exit: the store
    /// client may still be starting the game. The caller decides how long
    /// to wait.
    NotSeenYet,
    /// At least one matching process runs.
    Running,
    /// Nothing matches right now, but for less than the grace period. The
    /// game may be restarting itself (a launcher that relaunches, a game
    /// that restarts after changing settings).
    Exiting { gone_for: Duration },
    /// Nothing has matched for the whole grace period. Final: a later
    /// sighting is a new session, not this one.
    Exited,
}

/// Turns "does something run now" answers into [`Presence`].
///
/// The caller polls (every 2 s while a game runs is the plan; see
/// `docs/spec/processes.md`) and reports each answer with the time it was
/// taken. The detector keeps no clock of its own, so tests drive it with
/// made-up instants.
#[derive(Debug, Clone)]
pub struct ExitDetector {
    grace: Duration,
    seen: bool,
    gone_since: Option<Instant>,
    exited: bool,
}

impl ExitDetector {
    /// The grace period the launch pipeline uses unless told otherwise:
    /// long enough for a self-restart, short enough that the "after"
    /// snapshot follows the exit closely.
    pub const DEFAULT_GRACE: Duration = Duration::from_secs(4);

    pub fn new(grace: Duration) -> Self {
        Self {
            grace,
            seen: false,
            gone_since: None,
            exited: false,
        }
    }

    /// Feeds one poll result taken at `now`.
    pub fn observe(&mut self, running: bool, now: Instant) -> Presence {
        if self.exited {
            return Presence::Exited;
        }
        if running {
            self.seen = true;
            self.gone_since = None;
            return Presence::Running;
        }
        if !self.seen {
            return Presence::NotSeenYet;
        }
        let since = *self.gone_since.get_or_insert(now);
        let gone_for = now.saturating_duration_since(since);
        if gone_for >= self.grace {
            self.exited = true;
            Presence::Exited
        } else {
            Presence::Exiting { gone_for }
        }
    }
}

impl Default for ExitDetector {
    fn default() -> Self {
        Self::new(Self::DEFAULT_GRACE)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    #[test]
    fn nothing_seen_is_not_an_exit() {
        let start = Instant::now();
        let mut d = ExitDetector::new(secs(4));
        assert_eq!(d.observe(false, start), Presence::NotSeenYet);
        assert_eq!(d.observe(false, start + secs(60)), Presence::NotSeenYet);
    }

    #[test]
    fn exit_comes_after_the_grace_period() {
        let t = Instant::now();
        let mut d = ExitDetector::new(secs(4));
        assert_eq!(d.observe(true, t), Presence::Running);
        assert_eq!(
            d.observe(false, t + secs(2)),
            Presence::Exiting { gone_for: secs(0) }
        );
        assert_eq!(
            d.observe(false, t + secs(4)),
            Presence::Exiting { gone_for: secs(2) }
        );
        assert_eq!(d.observe(false, t + secs(6)), Presence::Exited);
    }

    #[test]
    fn a_quick_restart_keeps_the_session() {
        let t = Instant::now();
        let mut d = ExitDetector::new(secs(4));
        d.observe(true, t);
        d.observe(false, t + secs(2));
        assert_eq!(d.observe(true, t + secs(4)), Presence::Running);
        // The gap starts again from zero after the restart.
        d.observe(false, t + secs(6));
        assert_eq!(
            d.observe(false, t + secs(8)),
            Presence::Exiting { gone_for: secs(2) }
        );
    }

    #[test]
    fn exited_is_final() {
        let t = Instant::now();
        let mut d = ExitDetector::new(secs(1));
        d.observe(true, t);
        d.observe(false, t + secs(1));
        assert_eq!(d.observe(false, t + secs(2)), Presence::Exited);
        assert_eq!(d.observe(true, t + secs(3)), Presence::Exited);
    }

    #[test]
    fn a_zero_grace_exits_on_the_first_empty_poll() {
        let t = Instant::now();
        let mut d = ExitDetector::new(Duration::ZERO);
        d.observe(true, t);
        assert_eq!(d.observe(false, t + secs(2)), Presence::Exited);
    }
}
