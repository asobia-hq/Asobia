//! The pipeline itself: one launch, stage by stage, with the shared
//! journal and an event per state change. The rules it keeps are in
//! `docs/spec/launch.md`; each has a test in `tests/`.

use std::time::Duration;

use asobia_api::{
    ClientCursor, ClientRefusal, ClientSays, CopyRecord, HostApi, LaunchExpectations, LaunchStep,
    LibraryProvider,
};
use jiff::Timestamp;
use uuid::Uuid;

use super::NEVER_THE_GAME;
use super::error::LaunchError;
use super::events::{EventKind, LaunchEvent};
use super::journal::{Comparison, Journal, Note, Tracking};
use super::plan_check::{Checked, check_plan};
use super::playtime::PlayCounter;
use super::ports::{
    Clock, Events, LastState, PlanGate, PortError, PortErrorKind, Processes, Saves, Sessions,
    SnapshotRequest, Taken, Tracker,
};
use super::presence::{Presence, Rules, Seen};
use super::types::{
    CancelFlag, GameId, LaunchOptions, LaunchReport, PreSnapshot, SessionState, SnapshotKind,
    SnapshotRef, Stage,
};

/// How many reads of the store client's words in a row may fail before
/// they are no longer asked for (red team 27.11.2026: one failure used to
/// end them for the whole launch).
const NEWS_TRIES: u32 = 5;

/// Everything the pipeline works through. The provider and its host give
/// the plan; the other ports are the outside world.
pub struct Ports<'a> {
    pub clock: &'a dyn Clock,
    pub processes: &'a mut dyn Processes,
    pub saves: &'a mut dyn Saves,
    pub sessions: &'a mut dyn Sessions,
    pub events: &'a mut dyn Events,
    pub provider: &'a dyn LibraryProvider,
    pub host: &'a dyn HostApi,
    /// Whether the plan's program may run (a plugin's plan is checked).
    pub plans: &'a dyn PlanGate,
}

/// One launch to run.
#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub game: GameId,
    /// The id of the play session, chosen by the caller (a UUIDv7). It is
    /// written into the session row and every snapshot of the launch.
    pub session: Uuid,
    /// The copy to launch, as its provider's scan returned it.
    pub copy: CopyRecord,
    pub options: LaunchOptions,
    /// Set it from anywhere to stop the launch (see "Cancelling" in the
    /// spec).
    pub cancel: CancelFlag,
}

/// Runs one launch to its end and says how it went. Never panics and
/// never ends a process it started; every way out gives the game's launch
/// lock back and closes the session row it opened.
pub fn launch(ports: Ports<'_>, request: LaunchRequest) -> LaunchReport {
    let mut run = Run::new(ports, request);
    run.announce_start();
    let game = run.request.game.clone();
    let end = match run.ports.sessions.lock_game(&game) {
        Err(e) if e.kind == PortErrorKind::Busy => Err(LaunchError::AlreadyRunning),
        Err(e) => Err(LaunchError::Preflight { message: e.message }),
        Ok(()) => {
            let end = run.locked();
            run.end_session();
            run.ports.sessions.unlock_game(&game);
            end
        }
    };
    run.finish(end)
}

/// How following the game ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrackEnd {
    /// The game exited: take the "after" snapshot. `sure` is false when
    /// the pipeline only stopped waiting for it (see `presence.rs`).
    Exited { sure: bool },
    /// The store client never brought the game up; `client_started`: it
    /// said it started it.
    NeverShowedUp { client_started: bool },
    /// The store client said it will not start the game.
    Refused(ClientRefusal),
    /// The user asked to stop while the game might run.
    Cancelled,
    /// Looking at processes kept failing.
    Lost,
}

/// The state of one launch while it runs.
struct Run<'a> {
    ports: Ports<'a>,
    request: LaunchRequest,
    /// Monotonic time when the launch began.
    began: Duration,
    stage: Stage,
    state: SessionState,
    journal: Journal,
    before: Option<SnapshotRef>,
    after: Option<SnapshotRef>,
    counter: PlayCounter,
    session_open: bool,
    session_was_opened: bool,
    game_may_still_run: bool,
    cancel_noted: bool,
}

impl<'a> Run<'a> {
    fn new(ports: Ports<'a>, request: LaunchRequest) -> Self {
        let timings = request.options.timings;
        let began = ports.clock.monotonic();
        Self {
            ports,
            request,
            began,
            stage: Stage::Preflight,
            state: SessionState::Preparing,
            journal: Journal::default(),
            before: None,
            after: None,
            counter: PlayCounter::new(timings.poll(), timings.sleep_slack),
            session_open: false,
            session_was_opened: false,
            game_may_still_run: false,
            cancel_noted: false,
        }
    }

    // ----- the stages ------------------------------------------------------

    /// Everything that runs while the game's launch lock is held.
    fn locked(&mut self) -> Result<SessionState, LaunchError> {
        let checked = self.preflight()?;
        if self.cancelled() {
            return Ok(SessionState::Cancelled);
        }

        self.stage = Stage::SavesPre;
        self.before = self.saves_pre()?;
        if self.cancelled() {
            return Ok(SessionState::Cancelled);
        }

        self.stage = Stage::Spawn;
        self.set_state(SessionState::Starting);
        self.open_session()?;
        // Where the store client's words end before it is asked (only a
        // client's command has a client to hear).
        let heard_from = match checked.step {
            LaunchStep::ClientCommand { .. } => self.client_news(None).map(|(cursor, _)| cursor),
            _ => None,
        };
        // The last thing before the start: what the step was admitted from still holds.
        // The store may have rewritten the game's files while the "before" copy was made
        // (minutes) or the client was heard. A refusal starts nothing; the session row
        // just written is closed by the caller (`end_session`, nothing played), so no
        // session is left open.
        self.ports
            .plans
            .still_holds(&self.request.copy)
            .map_err(|what| LaunchError::PlanChanged { what })?;
        let tracker = match self.ports.processes.start(&checked.step, &checked.watch) {
            Ok(tracker) => tracker,
            Err(e) if e.kind == PortErrorKind::NeedsElevation => {
                return Err(LaunchError::NeedsElevation);
            }
            Err(e) => return Err(LaunchError::SpawnFailed { message: e.message }),
        };
        self.note(Note::Started {
            tracking: checked.tracking,
        });
        self.set_state(SessionState::WaitingProcess);

        self.stage = Stage::Track;
        let spawned = matches!(checked.step, LaunchStep::Spawn { .. });
        let end = self.track(
            tracker,
            checked.tracking,
            spawned,
            &checked.expect,
            heard_from,
        );
        self.end_session();
        match end {
            TrackEnd::Exited { sure } => {
                // Not sure the game is gone: say so, and take the "after"
                // snapshot anyway (the game left nothing to follow).
                self.game_may_still_run |= !sure;
                self.stage = Stage::SavesPost;
                self.set_state(SessionState::Finalizing);
                self.saves_post()
            }
            TrackEnd::NeverShowedUp { client_started } => {
                // The client may still bring the game up after we stopped waiting.
                self.game_may_still_run = true;
                Err(LaunchError::GameNotSeen { client_started })
            }
            // The client said no: nothing started, nothing will.
            TrackEnd::Refused(reason) => Err(LaunchError::StoreRefused { reason }),
            TrackEnd::Cancelled => {
                self.game_may_still_run = true;
                Ok(SessionState::Cancelled)
            }
            TrackEnd::Lost => {
                self.game_may_still_run = true;
                Err(LaunchError::TrackingLost)
            }
        }
    }

    /// The plan, "is it running already", and sessions a dead launch left
    /// open.
    fn preflight(&mut self) -> Result<Checked, LaunchError> {
        let plan = self
            .ports
            .provider
            .launch_plan(self.ports.host, &self.request.copy)
            .map_err(|cause| LaunchError::NoPlan { cause })?;
        let mut checked = check_plan(
            &plan,
            &self.request.copy,
            self.ports.host.os(),
            self.ports.plans,
        )?;
        checked
            .watch
            .exclude
            .extend(NEVER_THE_GAME.iter().map(|name| (*name).to_owned()));

        match self.ports.processes.running_in(&checked.watch) {
            Ok(true) => return Err(LaunchError::AlreadyRunning),
            Ok(false) => {}
            Err(e) => return Err(LaunchError::Preflight { message: e.message }),
        }
        let game = self.request.game.clone();
        match self.ports.sessions.close_stale(&game) {
            Ok(0) => {}
            Ok(n) => self.note(Note::StaleSessionsClosed(n)),
            Err(e) => return Err(LaunchError::SessionStore { message: e.message }),
        }
        Ok(checked)
    }

    /// The "before" snapshot: `external_change` if the files changed
    /// without us since the last state we know, `pre_launch` otherwise.
    /// No snapshot, no launch, unless the user asked for that.
    fn saves_pre(&mut self) -> Result<Option<SnapshotRef>, LaunchError> {
        let policy = self.request.options.pre_snapshot;
        if policy == PreSnapshot::Skip {
            self.note(Note::PreSnapshotSkipped);
            return Ok(None);
        }
        let game = self.request.game.clone();
        let kind = match self.while_vault_busy(|saves| saves.compare_with_last(&game)) {
            Ok(LastState::NoRules) => return Err(LaunchError::UnknownSavePaths),
            Ok(LastState::NoSnapshot) => {
                self.note(Note::Compared(Comparison::NoSnapshot));
                SnapshotKind::PreLaunch
            }
            Ok(LastState::Same { .. }) => {
                self.note(Note::Compared(Comparison::Same));
                SnapshotKind::PreLaunch
            }
            Ok(LastState::Changed {
                changed,
                added,
                gone,
                ..
            }) => {
                self.note(Note::Compared(Comparison::Changed {
                    changed,
                    added,
                    gone,
                }));
                SnapshotKind::ExternalChange
            }
            // Cannot tell: take the plain "before" snapshot. A wrong label
            // costs nothing; a missing snapshot would.
            Ok(LastState::Unknown { why }) => {
                self.note(Note::CompareFailed { message: why });
                SnapshotKind::PreLaunch
            }
            Err(e) => {
                self.note(Note::CompareFailed { message: e.message });
                SnapshotKind::PreLaunch
            }
        };
        let request = SnapshotRequest {
            game,
            kind,
            session: self.request.session,
            allow_incomplete: policy == PreSnapshot::AllowIncomplete,
        };
        match self.while_vault_busy(|saves| saves.snapshot(&request)) {
            Err(e) => Err(LaunchError::PreSnapshotFailed { message: e.message }),
            Ok(Taken::NoRules) => Err(LaunchError::UnknownSavePaths),
            Ok(Taken::RefusedIncomplete) => {
                Err(LaunchError::PreSnapshotIncomplete { snapshot: None })
            }
            Ok(Taken::Snapshot(taken)) => {
                self.record_snapshot(taken);
                if !taken.complete && policy == PreSnapshot::Required {
                    return Err(LaunchError::PreSnapshotIncomplete {
                        snapshot: Some(taken.id),
                    });
                }
                Ok(Some(taken))
            }
        }
    }

    /// Opens the session row before anything starts: a launch whose
    /// session cannot be recorded does not start.
    fn open_session(&mut self) -> Result<(), LaunchError> {
        let (session, game, at) = (self.request.session, self.request.game.clone(), self.wall());
        self.ports
            .sessions
            .start(session, &game, at)
            .map_err(|e| LaunchError::SessionStore { message: e.message })?;
        self.session_open = true;
        self.session_was_opened = true;
        self.note(Note::SessionOpened);
        Ok(())
    }

    /// What the store client said since `since` (`None`: where its words
    /// end now). `None` when the provider cannot say: then only the
    /// processes and the start timeout decide.
    fn client_news(
        &mut self,
        since: Option<ClientCursor>,
    ) -> Option<(ClientCursor, Option<ClientSays>)> {
        self.ports
            .provider
            .launch_news(self.ports.host, &self.request.copy, since)
            .ok()
            .map(|news| (news.cursor, news.said))
    }

    /// Follows the game until it exits (or never shows up, or the user
    /// stops, or tracking is lost), counting play time and writing the
    /// heartbeat. `heard_from`: where to read the store client's words
    /// from while the game has not shown up.
    fn track(
        &mut self,
        mut tracker: Box<dyn Tracker>,
        tracking: Tracking,
        spawned: bool,
        expect: &LaunchExpectations,
        mut heard_from: Option<ClientCursor>,
    ) -> TrackEnd {
        let timings = self.request.options.timings;
        let rules = Rules {
            grace: timings.exit_grace(),
            start_timeout: Duration::from_secs(u64::from(expect.start_timeout_secs.max(1))),
            stub_window: timings.stub_window,
            handoff_wait: timings.handoff_wait,
            after_started: timings.after_client_started,
            ask_hold: timings.client_question_hold,
            start_ceiling: timings.start_ceiling,
        };
        let mut presence = Presence::new(rules, tracking, spawned, self.monotonic());
        let mut last_beat = self.monotonic();
        let mut failing_since: Option<Duration> = None;
        let mut last_word: Option<ClientSays> = None;
        let mut news_failures: u32 = 0;
        loop {
            if self.cancelled() {
                return TrackEnd::Cancelled;
            }
            let (now, wall) = (self.monotonic(), self.wall());
            let mut beat_now = false;
            if let Some(since) = heard_from.filter(|_| presence.awaiting_start()) {
                // A failed read is tried again from the same place; a
                // provider that keeps failing is not asked any more.
                let news = self.client_news(Some(since));
                news_failures = if news.is_some() { 0 } else { news_failures + 1 };
                if news.is_none() && news_failures >= NEWS_TRIES {
                    heard_from = None;
                }
                if let Some((cursor, said)) = news {
                    heard_from = Some(cursor);
                    if let Some(said) = said {
                        if let ClientSays::Refused { reason } = said {
                            self.note(Note::Client(said));
                            return TrackEnd::Refused(reason);
                        }
                        if last_word != Some(said) {
                            last_word = Some(said);
                            if said == ClientSays::Asking {
                                self.notice(Note::Client(said));
                            } else {
                                self.note(Note::Client(said));
                            }
                        }
                        presence.heard(said, now);
                    }
                }
            }
            match tracker.sample() {
                Err(e) => {
                    self.counter.missed(now, wall);
                    presence.missed();
                    let since = match failing_since {
                        Some(since) => since,
                        None => {
                            self.note(Note::PollFailed { message: e.message });
                            failing_since = Some(now);
                            now
                        }
                    };
                    if now.saturating_sub(since) >= timings.tracking_give_up {
                        return TrackEnd::Lost;
                    }
                }
                Ok(sample) => {
                    failing_since = None;
                    let (seen, switched) = presence.observe(&sample, now);
                    if switched {
                        self.notice(Note::SwitchedToInstallDir);
                    }
                    if let Some(gap) = self.counter.look(now, wall, seen == Seen::Running) {
                        self.note(Note::SleepGap {
                            monotonic: gap.monotonic,
                            wall_secs: gap.wall_secs,
                        });
                        beat_now = true;
                    }
                    match seen {
                        Seen::Running if self.state != SessionState::Running => {
                            if self.state == SessionState::Exiting {
                                self.note(Note::CameBack);
                            }
                            self.set_state(SessionState::Running);
                        }
                        Seen::NotSeenYet if self.state == SessionState::Running => {
                            self.set_state(SessionState::WaitingProcess);
                        }
                        Seen::Exiting if self.state == SessionState::Running => {
                            self.set_state(SessionState::Exiting);
                        }
                        Seen::Exited { sure } => {
                            self.note(if sure {
                                Note::Exited
                            } else {
                                Note::HandOverNotSeen
                            });
                            return TrackEnd::Exited { sure };
                        }
                        Seen::NeverShowedUp { client_started } => {
                            return TrackEnd::NeverShowedUp { client_started };
                        }
                        _ => {}
                    }
                }
            }
            if beat_now || now.saturating_sub(last_beat) >= timings.heartbeat {
                self.heartbeat(wall);
                last_beat = now;
            }
            match self.state {
                // Gone for less than the grace: look more often, so its end
                // (or its return) is told sooner.
                SessionState::Exiting => self.ports.clock.sleep(timings.exit_poll()),
                // Running: the tracker may wake up early when a process of
                // the game ends; the next look tells what that means.
                SessionState::Running => tracker.wait(self.ports.clock, timings.poll()),
                _ => self.ports.clock.sleep(timings.poll()),
            }
        }
    }

    /// Waits for the save files to stop changing (bounded), then takes the
    /// "after" snapshot. A snapshot that says it is incomplete is kept:
    /// half a backup beats none.
    fn saves_post(&mut self) -> Result<SessionState, LaunchError> {
        if !self.ports.saves.knows_paths(&self.request.game) {
            // Nothing to wait for and nothing to copy.
            self.note(Note::NoSavePaths);
            return Ok(SessionState::Finished);
        }
        self.settle();
        let request = SnapshotRequest {
            game: self.request.game.clone(),
            kind: SnapshotKind::PostExit,
            session: self.request.session,
            allow_incomplete: true,
        };
        match self.while_vault_busy(|saves| saves.snapshot(&request)) {
            Ok(Taken::Snapshot(taken)) => {
                self.after = Some(taken);
                self.record_snapshot(taken);
                Ok(SessionState::Finished)
            }
            Ok(Taken::NoRules) => {
                self.note(Note::NoSavePaths);
                Ok(SessionState::Finished)
            }
            Ok(Taken::RefusedIncomplete) => Err(LaunchError::PostSnapshotFailed {
                message: "the snapshot was refused as incomplete".to_owned(),
            }),
            Err(e) => Err(LaunchError::PostSnapshotFailed { message: e.message }),
        }
    }

    /// Looks at the save files every step until they stayed the same for
    /// the quiet time, or the limit is over. A request to stop only cuts
    /// this wait short: the game has exited, so the snapshot is safe to
    /// take, and it is taken.
    fn settle(&mut self) {
        let timings = self.request.options.timings;
        let game = self.request.game.clone();
        let start = self.monotonic();
        let mut last: Option<u64> = None;
        let mut same_since = start;
        loop {
            if self.request.cancel.is_cancelled() {
                self.note(Note::CancelAfterExit);
                return;
            }
            let now = self.monotonic();
            match self.ports.saves.fingerprint(&game) {
                Err(e) => {
                    self.note(Note::SettleFailed { message: e.message });
                    return;
                }
                Ok(print) if last == Some(print) => {
                    if now.saturating_sub(same_since) >= timings.settle_quiet {
                        self.note(Note::Settled);
                        return;
                    }
                }
                Ok(print) => {
                    last = Some(print);
                    same_since = now;
                }
            }
            if now.saturating_sub(start) >= timings.settle_max {
                self.note(Note::SettleTimedOut);
                return;
            }
            self.ports.clock.sleep(timings.settle_step());
        }
    }

    /// The final stage: the state, the play time totals, the report.
    fn finish(mut self, end: Result<SessionState, LaunchError>) -> LaunchReport {
        self.stage = Stage::Notify;
        let (state, error) = match end {
            Ok(state) => (state, None),
            Err(error) => {
                self.note(Note::Failed(error.clone()));
                (SessionState::Failed, Some(error))
            }
        };
        let playtime = if self.session_was_opened {
            let game = self.request.game.clone();
            match self.ports.sessions.playtime(&game) {
                Ok(playtime) => Some(playtime),
                Err(e) => {
                    self.note(Note::PlaytimeUnreadable { message: e.message });
                    None
                }
            }
        } else {
            None
        };
        self.set_state(state);
        LaunchReport {
            session: self.request.session,
            game: self.request.game.clone(),
            state,
            error,
            before: self.before,
            after: self.after,
            played: self.counter.played(),
            playtime,
            game_may_still_run: self.game_may_still_run,
            journal: self.journal.into_entries(),
        }
    }

    // ----- helpers ---------------------------------------------------------

    /// Calls `call` on the saves port, and while it answers "busy" (another
    /// `asobia` command holds the vault: a list, a GC, another game's
    /// snapshot, a restore), tries again with growing pauses for up to
    /// [`Timings::vault_busy_wait`](super::Timings). A busy vault is a
    /// moment, not a failure; only one that stays busy fails the call.
    fn while_vault_busy<T>(
        &mut self,
        mut call: impl FnMut(&mut dyn Saves) -> Result<T, PortError>,
    ) -> Result<T, PortError> {
        let limit = self.request.options.timings.vault_busy_wait;
        let start = self.monotonic();
        let mut pause = Duration::from_millis(500);
        let mut noted = false;
        loop {
            match call(&mut *self.ports.saves) {
                Err(e) if e.kind == PortErrorKind::Busy => {
                    let waited = self.monotonic().saturating_sub(start);
                    if waited >= limit {
                        return Err(PortError::new(
                            PortErrorKind::Busy,
                            format!("{}; still busy after {} s", e.message, waited.as_secs()),
                        ));
                    }
                    if !noted {
                        noted = true;
                        self.notice(Note::VaultBusy { message: e.message });
                    }
                    self.ports.clock.sleep(pause.min(limit - waited));
                    pause = (pause * 2).min(Duration::from_secs(10));
                }
                other => return other,
            }
        }
    }

    /// Closes the session row if it is open, with the play time counted.
    /// A failure is noted; the next launch closes the row at its last
    /// heartbeat.
    fn end_session(&mut self) {
        if !self.session_open {
            return;
        }
        self.session_open = false;
        let played_s = self.counter.played().as_secs();
        let (session, at) = (self.request.session, self.wall());
        match self.ports.sessions.end(session, at, played_s) {
            Ok(()) => self.note(Note::SessionEnded { played_s }),
            Err(e) => self.notice(Note::SessionEndFailed { message: e.message }),
        }
    }

    fn heartbeat(&mut self, at: Timestamp) {
        let played_s = self.counter.played().as_secs();
        if let Err(e) = self
            .ports
            .sessions
            .touch(self.request.session, at, played_s)
        {
            self.notice(Note::HeartbeatFailed { message: e.message });
        }
    }

    fn record_snapshot(&mut self, taken: SnapshotRef) {
        self.note(Note::SnapshotTaken(taken));
        self.emit(EventKind::Snapshot(taken));
        if !taken.complete {
            self.notice(Note::SnapshotIncomplete(taken));
        }
    }

    /// Whether the user asked to stop. Noted once.
    fn cancelled(&mut self) -> bool {
        let cancelled = self.request.cancel.is_cancelled();
        if cancelled && !self.cancel_noted {
            self.cancel_noted = true;
            self.note(Note::CancelRequested);
        }
        cancelled
    }

    fn announce_start(&mut self) {
        self.note(Note::State(SessionState::Preparing));
        self.emit(EventKind::State(SessionState::Preparing));
    }

    fn set_state(&mut self, next: SessionState) {
        debug_assert!(
            self.state.may_become(next),
            "{} -> {next} is not a move of the state machine",
            self.state
        );
        self.state = next;
        self.note(Note::State(next));
        self.emit(EventKind::State(next));
    }

    fn note(&mut self, note: Note) {
        let after = self.monotonic().saturating_sub(self.began);
        self.journal.push(self.stage, after, note);
    }

    /// A note the user should hear about now, too.
    fn notice(&mut self, note: Note) {
        self.note(note.clone());
        self.emit(EventKind::Notice(note));
    }

    fn emit(&mut self, kind: EventKind) {
        let event = LaunchEvent {
            session: self.request.session,
            game: self.request.game.clone(),
            at: self.wall(),
            kind,
        };
        self.ports.events.emit(&event);
    }

    fn monotonic(&self) -> Duration {
        self.ports.clock.monotonic()
    }

    fn wall(&self) -> Timestamp {
        self.ports.clock.wall()
    }
}
