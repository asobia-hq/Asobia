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
//! - **The store client's words** ([`Presence::heard`]), while the game is
//!   not seen yet: any word starts the start timeout again (the client is
//!   at work: a cold start, an update, the cloud); a question in its own
//!   window holds the clock while it waits for the user, for at most
//!   `ask_hold` in all; once it says it started the game, the game has
//!   `after_started` to show up in the folders.

use std::time::Duration;

use asobia_api::ClientSays;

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
    /// `client_started`: the store client said it started the game.
    NeverShowedUp { client_started: bool },
}

/// The rules, with what the caller decided at the start.
#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub grace: Duration,
    pub start_timeout: Duration,
    pub stub_window: Duration,
    pub handoff_wait: Duration,
    /// How long the game may take to show up once the store client said it
    /// started it (never more than `start_timeout`).
    pub after_started: Duration,
    /// The most a question of the store client holds the start timeout, in
    /// all.
    pub ask_hold: Duration,
    /// The most the first wait for the game lasts from the step, whatever
    /// the store client says (its words and questions restart or hold the
    /// start timeout, never past this).
    pub start_ceiling: Duration,
}

/// What the store client says now, as the waiting sees it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Client {
    Quiet,
    /// Waiting for the user since this look (monotonic).
    Asking {
        since: Duration,
    },
    Started,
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
    client: Client,
    /// How long questions of the client held the clock so far.
    asked_for: Duration,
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
            client: Client::Quiet,
            asked_for: Duration::ZERO,
        }
    }

    /// Whether the game is still awaited for the first time (not seen yet,
    /// no hand-over): only then do the store client's words matter.
    pub fn awaiting_start(&self) -> bool {
        !self.exited && !self.switched && self.waiting_since.is_some()
    }

    /// Whether the store client waits for the user now.
    #[cfg(test)]
    pub fn client_asking(&self) -> bool {
        matches!(self.client, Client::Asking { .. })
    }

    /// A word of the store client at `now` (see the module docs). A
    /// refusal is the caller's: it ends the launch.
    pub fn heard(&mut self, said: ClientSays, now: Duration) {
        if !self.awaiting_start() {
            return;
        }
        self.hold_question(now);
        self.client = match said {
            ClientSays::Asking => Client::Asking { since: now },
            ClientSays::Started => Client::Started,
            _ => Client::Quiet,
        };
        // The client is at work: the wait starts again from its word.
        self.waiting_since = Some(now);
    }

    /// Ends a question's hold at `now`, adding it to the total.
    fn hold_question(&mut self, now: Duration) {
        if let Client::Asking { since } = self.client {
            self.asked_for += now.saturating_sub(since);
            self.client = Client::Quiet;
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
            self.hold_question(now);
            return (Seen::Running, switched_now);
        }
        if let Some(since) = self.waiting_since {
            let past_ceiling = now.saturating_sub(self.started_at) >= self.rules.start_ceiling;
            if past_ceiling {
                return (self.give_up(), switched_now);
            }
            if self.switched && tree_any > 0 {
                // Our tree still holds something (a store client the stub
                // started): the hand-over goes on, its clock does not run.
                self.waiting_since = Some(now);
                return (Seen::NotSeenYet, switched_now);
            }
            if let Client::Asking { since: asked } = self.client
                && self.asked_for + now.saturating_sub(asked) < self.rules.ask_hold
            {
                // The client waits for the user: its clock does not run.
                self.waiting_since = Some(now);
                return (Seen::NotSeenYet, switched_now);
            }
            let limit = if self.switched {
                self.rules.handoff_wait
            } else if self.client == Client::Started {
                self.rules.after_started.min(self.rules.start_timeout)
            } else {
                self.rules.start_timeout
            };
            if now.saturating_sub(since) < limit {
                return (Seen::NotSeenYet, switched_now);
            }
            return (self.give_up(), switched_now);
        }
        let since = *self.gone_since.get_or_insert(now);
        if now.saturating_sub(since) >= self.rules.grace {
            self.exited = true;
            (Seen::Exited { sure: true }, switched_now)
        } else {
            (Seen::Exiting, switched_now)
        }
    }

    /// The wait for the game is over without it.
    fn give_up(&mut self) -> Seen {
        self.exited = true;
        if self.something_ran {
            Seen::Exited { sure: false }
        } else {
            Seen::NeverShowedUp {
                client_started: self.client == Client::Started,
            }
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
            after_started: s(20),
            ask_hold: s(600),
            start_ceiling: s(3600),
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
        assert_eq!(p.observe(&dirs(0), s(60)).0, NEVER);
    }

    const NEVER: Seen = Seen::NeverShowedUp {
        client_started: false,
    };

    /// A cold store client: its words come late, and each starts the
    /// wait again.
    #[test]
    fn the_client_at_work_starts_the_wait_again() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        assert_eq!(p.observe(&dirs(0), s(50)).0, Seen::NotSeenYet);
        p.heard(ClientSays::Working, s(55));
        assert_eq!(p.observe(&dirs(0), s(100)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(0), s(114)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(0), s(115)).0, NEVER);
    }

    /// A client that keeps talking restarts the wait, but never past the
    /// ceiling (red team, 27.11.2026: the game's lock was held forever).
    #[test]
    fn a_chatty_client_never_holds_the_wait_past_the_ceiling() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        for t in (10..3600).step_by(10) {
            p.heard(ClientSays::Working, s(t));
            assert_eq!(p.observe(&dirs(0), s(t + 1)).0, Seen::NotSeenYet, "{t}");
        }
        p.heard(ClientSays::Working, s(3600));
        assert_eq!(p.observe(&dirs(0), s(3600)).0, NEVER);
    }

    /// A question in the client's window holds the clock, for at most
    /// `ask_hold` in all; an answer lets it run again.
    #[test]
    fn a_question_of_the_client_holds_the_wait() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        p.heard(ClientSays::Asking, s(2));
        assert!(p.client_asking());
        for t in (4..500).step_by(2) {
            assert_eq!(p.observe(&dirs(0), s(t)).0, Seen::NotSeenYet, "{t}");
        }
        p.heard(ClientSays::Working, s(500));
        assert!(!p.client_asking());
        assert_eq!(p.observe(&dirs(0), s(559)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(0), s(560)).0, NEVER);

        // A question nobody answers holds the clock 600 s, then the timeout runs.
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        p.heard(ClientSays::Asking, s(0));
        for t in (2..=600).step_by(2) {
            assert_eq!(p.observe(&dirs(0), s(t)).0, Seen::NotSeenYet, "{t}");
        }
        assert_eq!(p.observe(&dirs(0), s(657)).0, Seen::NotSeenYet);
        assert_eq!(p.observe(&dirs(0), s(660)).0, NEVER);
    }

    /// Once the client says it started the game, the game has
    /// `after_started` to show up in its folder.
    #[test]
    fn a_game_the_client_started_must_show_up_soon() {
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        p.heard(ClientSays::Started, s(10));
        assert_eq!(p.observe(&dirs(0), s(29)).0, Seen::NotSeenYet);
        assert_eq!(
            p.observe(&dirs(0), s(30)).0,
            Seen::NeverShowedUp {
                client_started: true
            }
        );
        // Seen in time: a game like any other, and later words change nothing.
        let mut p = Presence::new(rules(), Tracking::InstallDir, false, s(0));
        p.heard(ClientSays::Started, s(10));
        assert_eq!(p.observe(&dirs(1), s(12)).0, Seen::Running);
        assert!(!p.awaiting_start());
        p.heard(ClientSays::Asking, s(13));
        assert!(!p.client_asking());
        assert_eq!(p.observe(&dirs(0), s(14)).0, Seen::Exiting);
        assert_eq!(p.observe(&dirs(0), s(18)).0, SURE);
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
