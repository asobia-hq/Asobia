//! Is the game running? Turns process [`Sample`]s into what the session
//! should do, with the grace period, the start timeout and the launcher
//! stub rule. Pure: no clock of its own, the caller passes the time.
//!
//! - **Process tree** (a game we started): the game runs while its tree
//!   holds a process, or a process runs from its install folder.
//! - **Install folder** (a store client started it): the game runs while a
//!   process runs from its install folder.
//! - **Launcher stub:** if the process we started exits within
//!   `stub_window` and leaves nothing in its tree, it handed over to a
//!   program outside the tree. Tracking switches to the install folder for
//!   good, and the game is "not seen yet" again until it shows up there.
//!   A hand-over shows up within seconds, so this wait is the short
//!   `handoff_wait`, not the plan's start timeout; a program that simply
//!   exited (or crashed at once) then counts as exited.
//! - **Exit:** nothing runs for the whole grace period. Final.

use std::time::Duration;

use super::journal::Tracking;
use super::ports::Sample;

/// What one look means for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// The game runs.
    Running,
    /// Nothing has shown up yet, within the start timeout.
    NotSeenYet,
    /// Nothing runs now, for less than the grace period.
    Exiting,
    /// Nothing ran for the whole grace period, or a program we started
    /// left nothing behind within the start timeout. Take the "after"
    /// snapshot.
    Exited,
    /// Nothing ever showed up within the start timeout, and nothing we
    /// started ran: there is nothing to take an "after" snapshot of.
    NeverShowedUp,
}

/// The rules, with what the caller decided at the start.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub grace: Duration,
    pub start_timeout: Duration,
    pub stub_window: Duration,
    pub handoff_wait: Duration,
}

/// The game's presence over the session.
#[derive(Debug, Clone)]
pub struct Presence {
    rules: Rules,
    tracking: Tracking,
    /// When the step ran.
    started_at: Duration,
    /// Since when we wait for the game to show up (the start, or the
    /// stub's hand-off); `None` once it showed up.
    waiting_since: Option<Duration>,
    /// Something of ours ran (a spawned process): its exit is worth an
    /// "after" snapshot even if nothing else ever shows up.
    something_ran: bool,
    gone_since: Option<Duration>,
    switched: bool,
    exited: bool,
}

impl Presence {
    /// Starts following a step that ran at `now`. `spawned` is true when
    /// the step started a program itself (`Spawn`), so something of ours
    /// ran even if nothing is ever seen; false for a store client's
    /// command.
    pub fn new(rules: Rules, tracking: Tracking, spawned: bool, now: Duration) -> Self {
        Self {
            rules,
            tracking,
            started_at: now,
            waiting_since: Some(now),
            something_ran: spawned,
            gone_since: None,
            switched: false,
            exited: false,
        }
    }

    /// How the game is followed now.
    #[cfg(test)]
    pub fn tracking(&self) -> Tracking {
        self.tracking
    }

    /// Feeds one look taken at `now`. Returns what it means, and whether
    /// this look switched tracking to the install folder.
    pub fn observe(&mut self, sample: &Sample, now: Duration) -> (Seen, bool) {
        if self.exited {
            return (Seen::Exited, false);
        }
        let mut switched_now = false;
        let running = match self.tracking {
            Tracking::ProcessTree => {
                let tree_live = sample.tree.map_or(0, |t| t.live);
                let stub_left = sample.tree.is_some_and(|t| t.root_exited && t.live == 0);
                let quick = now.saturating_sub(self.started_at) <= self.rules.stub_window;
                if stub_left && quick && !self.switched {
                    self.tracking = Tracking::InstallDir;
                    self.switched = true;
                    switched_now = true;
                    // Wait for the handed-over game afresh.
                    self.waiting_since = Some(now);
                    self.gone_since = None;
                    sample.in_dirs > 0
                } else {
                    tree_live > 0 || sample.in_dirs > 0
                }
            }
            Tracking::InstallDir => sample.in_dirs > 0,
        };
        if running {
            self.waiting_since = None;
            self.gone_since = None;
            return (Seen::Running, switched_now);
        }
        if let Some(since) = self.waiting_since {
            let limit = if self.switched {
                self.rules.handoff_wait
            } else {
                self.rules.start_timeout
            };
            if now.saturating_sub(since) < limit {
                return (Seen::NotSeenYet, switched_now);
            }
            self.exited = true;
            let seen = if self.something_ran {
                Seen::Exited
            } else {
                Seen::NeverShowedUp
            };
            return (seen, switched_now);
        }
        let since = *self.gone_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.rules.grace {
            self.exited = true;
            (Seen::Exited, switched_now)
        } else {
            (Seen::Exiting, switched_now)
        }
    }

    /// A look that failed. Not an absence: the grace period does not run
    /// on failed looks, it starts again at the next good look.
    pub fn missed(&mut self) {
        self.gone_since = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launch::ports::TreeSample;

    fn s(secs: u64) -> Duration {
        Duration::from_secs(secs)
    }

    fn rules() -> Rules {
        Rules {
            grace: s(4),
            start_timeout: s(60),
            stub_window: s(10),
            handoff_wait: s(10),
        }
    }

    fn tree(live: usize, root_exited: bool, in_dirs: usize) -> Sample {
        Sample {
            tree: Some(TreeSample { live, root_exited }),
            in_dirs,
        }
    }

    fn dirs(n: usize) -> Sample {
        Sample {
            tree: None,
            in_dirs: n,
        }
    }

    #[test]
    fn a_tree_runs_until_it_is_empty_for_the_grace() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(1, false, 0), s(0)).0, Seen::Running);
        assert_eq!(p.observe(&tree(1, false, 0), s(30)).0, Seen::Running);
        assert_eq!(p.observe(&tree(0, true, 0), s(32)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(34)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(36)).0, Seen::Exited);
        // Final.
        assert_eq!(p.observe(&tree(1, false, 0), s(38)).0, Seen::Exited);
    }

    #[test]
    fn a_restart_within_the_grace_is_the_same_session() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(20));
        assert_eq!(p.observe(&tree(0, true, 0), s(22)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 1), s(24)).0, Seen::Running);
        assert_eq!(p.observe(&tree(0, true, 0), s(26)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(28)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(30)).0, Seen::Exited);
    }

    #[test]
    fn a_stub_that_hands_over_switches_to_the_folder() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(1, false, 0), s(0)).0, Seen::Running);
        // The stub exits at 2 s; the game is not in the folder yet.
        assert_eq!(p.observe(&tree(0, true, 0), s(2)), (Seen::NotSeenYet, true));
        assert_eq!(p.tracking(), Tracking::InstallDir);
        assert_eq!(p.observe(&tree(0, true, 0), s(11)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 1), s(11)), (Seen::Running, false));
        // From now on only the folder counts.
        assert_eq!(p.observe(&tree(0, true, 0), s(24)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(28)).0, Seen::Exited);
    }

    #[test]
    fn a_stub_whose_children_stay_in_the_tree_is_not_a_hand_over() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(1, true, 0), s(2)), (Seen::Running, false));
        assert_eq!(p.tracking(), Tracking::ProcessTree);
    }

    #[test]
    fn a_late_exit_is_an_exit_not_a_hand_over() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(0));
        assert_eq!(p.observe(&tree(0, true, 0), s(11)), (Seen::Exiting, false));
        assert_eq!(p.tracking(), Tracking::ProcessTree);
    }

    #[test]
    fn a_program_that_left_nothing_still_gets_its_after_snapshot() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(0, true, 0), s(0)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(9)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(10)).0, Seen::Exited);
    }

    #[test]
    fn a_store_game_that_never_shows_up_is_never_seen() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        assert_eq!(p.observe(&dirs(0), s(30)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(0), s(60)).0, Seen::NeverShowedUp);
    }

    #[test]
    fn a_store_game_is_followed_by_its_folder() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        assert_eq!(p.observe(&dirs(0), s(10)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(2), s(20)).0, Seen::Running);
        assert_eq!(p.observe(&dirs(0), s(90)).0, Seen::Exiting);
        assert_eq!(p.observe(&dirs(0), s(94)).0, Seen::Exited);
    }

    #[test]
    fn failed_looks_do_not_run_the_grace() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        p.observe(&dirs(1), s(0));
        assert_eq!(p.observe(&dirs(0), s(2)).0, Seen::Exiting);
        p.missed();
        p.missed();
        // The grace starts again at the next good look.
        assert_eq!(p.observe(&dirs(0), s(8)).0, Seen::Exiting);
        assert_eq!(p.observe(&dirs(0), s(12)).0, Seen::Exited);
    }
}
