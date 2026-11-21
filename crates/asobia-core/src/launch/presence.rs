//! Is the game running? Turns process [`Sample`]s into what the session
//! should do, with the grace period, the start timeout and the launcher
//! stub rule. Pure: no clock of its own, the caller passes the time.
//!
//! - **Present:** a process of the tree we started that is not excluded,
//!   or a process from the watched folders. Both always count, whatever the
//!   plan's tracking kind says (a `Spawn` step followed by its folder still
//!   counts its own tree).
//! - **Launcher stub:** if the process we started exits within
//!   `stub_window` and leaves no counted process in its tree, it handed
//!   over to something else. Tracking switches to the install folder for
//!   good, and the game is "not seen yet" again until it shows up there.
//!   While anything at all still lives in our tree, even an excluded
//!   program such as `steam.exe` booting for the stub, the hand-over is
//!   still going on and its clock does not run. Once the tree is really
//!   empty, the folders are watched for `handoff_wait` (about a minute)
//!   before the program counts as having exited without handing over.
//!   That exit is not a sure one: the game may still come.
//! - **Exit:** nothing present for the whole grace period. Final. A game
//!   that restarts itself with a gap longer than the grace period looks
//!   exited too (see `docs/spec/launch.md`).

use std::time::Duration;

use super::journal::Tracking;
use super::ports::Sample;

/// What one look means for the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Seen {
    /// The game runs.
    Running,
    /// Nothing has shown up yet, within the start timeout or the wait for
    /// a hand-over.
    NotSeenYet,
    /// Nothing runs now, for less than the grace period.
    Exiting,
    /// Take the "after" snapshot. `sure` is false when the pipeline only
    /// stopped waiting (a hand-over that never showed up, a program of
    /// ours that left nothing to follow): the game may still come.
    Exited { sure: bool },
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
    /// stub's hand-over); `None` once it showed up.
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
            return (Seen::Exited { sure: true }, false);
        }
        let tree_live = sample.tree.map_or(0, |t| t.live);
        let tree_any = sample.tree.map_or(0, |t| t.all_live.max(t.live));
        let mut switched_now = false;
        let stub_left = sample.tree.is_some_and(|t| t.root_exited && t.live == 0);
        let quick = now.saturating_sub(self.started_at) <= self.rules.stub_window;
        if stub_left && quick && !self.switched {
            self.tracking = Tracking::InstallDir;
            self.switched = true;
            switched_now = true;
            // Wait for the handed-over game afresh.
            self.waiting_since = Some(now);
            self.gone_since = None;
        }
        if tree_live > 0 || sample.in_dirs > 0 {
            self.waiting_since = None;
            self.gone_since = None;
            return (Seen::Running, switched_now);
        }
        if let Some(since) = self.waiting_since {
            if self.switched && tree_any > 0 {
                // Our tree still holds something (a store client the stub
                // started): the hand-over goes on, its clock does not run.
                self.waiting_since = Some(now);
                return (Seen::NotSeenYet, switched_now);
            }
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
                Seen::Exited { sure: false }
            } else {
                Seen::NeverShowedUp
            };
            return (seen, switched_now);
        }
        let since = *self.gone_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.rules.grace {
            self.exited = true;
            (Seen::Exited { sure: true }, switched_now)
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
            handoff_wait: s(60),
        }
    }

    /// A tree with `live` counted processes and as many in all.
    fn tree(live: usize, root_exited: bool, in_dirs: usize) -> Sample {
        tree_with(live, live, root_exited, in_dirs)
    }

    /// A tree with `live` counted and `all_live` processes in all.
    fn tree_with(live: usize, all_live: usize, root_exited: bool, in_dirs: usize) -> Sample {
        Sample {
            tree: Some(TreeSample {
                live,
                all_live,
                root_exited,
            }),
            in_dirs,
        }
    }

    fn dirs(n: usize) -> Sample {
        Sample {
            tree: None,
            in_dirs: n,
        }
    }

    const SURE: Seen = Seen::Exited { sure: true };
    const UNSURE: Seen = Seen::Exited { sure: false };

    #[test]
    fn a_tree_runs_until_it_is_empty_for_the_grace() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(1, false, 0), s(0)).0, Seen::Running);
        assert_eq!(p.observe(&tree(1, false, 0), s(30)).0, Seen::Running);
        assert_eq!(p.observe(&tree(0, true, 0), s(32)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(34)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(36)).0, SURE);
        // Final.
        assert_eq!(p.observe(&tree(1, false, 0), s(38)).0, SURE);
    }

    #[test]
    fn a_restart_within_the_grace_is_the_same_session() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(20));
        assert_eq!(p.observe(&tree(0, true, 0), s(22)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 1), s(24)).0, Seen::Running);
        assert_eq!(p.observe(&tree(0, true, 0), s(26)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(28)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(30)).0, SURE);
    }

    #[test]
    fn a_stub_that_hands_over_switches_to_the_folder() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(1, false, 0), s(0)).0, Seen::Running);
        // The stub exits at 2 s; the game is not in the folder yet.
        assert_eq!(p.observe(&tree(0, true, 0), s(2)), (Seen::NotSeenYet, true));
        assert_eq!(p.tracking(), Tracking::InstallDir);
        assert_eq!(p.observe(&tree(0, true, 0), s(50)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 1), s(51)), (Seen::Running, false));
        assert_eq!(p.observe(&tree(0, true, 0), s(54)).0, Seen::Exiting);
        assert_eq!(p.observe(&tree(0, true, 0), s(58)).0, SURE);
    }

    /// Red team M3: the stub exits at 1 s, the game shows up at 15 s.
    #[test]
    fn m3_a_slow_hand_over_is_not_an_exit() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(0));
        for t in (1..15).step_by(2) {
            assert_eq!(
                p.observe(&tree(0, true, 0), s(t)).0,
                Seen::NotSeenYet,
                "{t}"
            );
        }
        assert_eq!(p.observe(&tree(0, true, 1), s(15)).0, Seen::Running);
    }

    /// Red team M3: Steam boots inside our tree for minutes (excluded, so
    /// not counted), then brings the game up.
    #[test]
    fn m3_a_store_client_booting_in_our_tree_keeps_the_hand_over_open() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(0));
        assert_eq!(
            p.observe(&tree_with(0, 1, true, 0), s(2)),
            (Seen::NotSeenYet, true)
        );
        for t in (4..600).step_by(2) {
            assert_eq!(
                p.observe(&tree_with(0, 1, true, 0), s(t)).0,
                Seen::NotSeenYet
            );
        }
        assert_eq!(
            p.observe(&tree_with(0, 1, true, 1), s(600)).0,
            Seen::Running
        );
        // The game exits; steam.exe stays in our tree for hours: that is
        // an exit, a sure one.
        assert_eq!(
            p.observe(&tree_with(0, 1, true, 0), s(900)).0,
            Seen::Exiting
        );
        assert_eq!(p.observe(&tree_with(0, 1, true, 0), s(904)).0, SURE);
    }

    #[test]
    fn the_hand_over_wait_starts_when_the_tree_is_really_empty() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        p.observe(&tree(1, false, 0), s(0));
        p.observe(&tree_with(0, 1, true, 0), s(2));
        p.observe(&tree_with(0, 1, true, 0), s(100));
        // Last seen holding something at 100 s, empty from then on: 60 s
        // more of waiting, then an unsure exit.
        assert_eq!(p.observe(&tree(0, true, 0), s(102)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(159)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(160)).0, UNSURE);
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
    fn a_program_that_left_nothing_gets_an_unsure_exit_after_the_wait() {
        let mut p = Presence::new(rules(), Tracking::ProcessTree, true, s(0));
        assert_eq!(p.observe(&tree(0, true, 0), s(0)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(59)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&tree(0, true, 0), s(60)).0, UNSURE);
    }

    /// Red team M4: a `Spawn` step followed by its folder still counts its
    /// own live tree.
    #[test]
    fn m4_a_spawned_tree_counts_under_folder_tracking() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, true, s(0));
        // The game runs from elsewhere (not in the folder), in our tree.
        for t in (0..300).step_by(2) {
            assert_eq!(p.observe(&tree(1, false, 0), s(t)).0, Seen::Running, "{t}");
        }
        assert_eq!(p.observe(&tree(0, true, 0), s(300)).0, Seen::Exiting);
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
        assert_eq!(p.observe(&dirs(0), s(94)).0, SURE);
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
        assert_eq!(p.observe(&dirs(0), s(12)).0, SURE);
    }
}
