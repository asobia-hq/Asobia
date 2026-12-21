//! Play through the daemon (protocol 1.4, feature `launch`), without Qt: `game.launch`,
//! and the daemon's events the window follows a launch by.
//!
//! ```text
//! Play -> launch(game, pre_snapshot) -> {job}, or a refusal (kind, what is missing)
//! events thread: game.state  -> News::State   (the card, the page, the play time)
//!                job.progress (game.launch, failed) -> News::Failed (the launch sheet)
//! ```
//!
//! The window applies a `game.state` only when it is newer than the listing it shows
//! (`seq > state_seq`, `docs/spec/ipc.md`, "Events"). Every kind it passes on is a short
//! machine word the window translates, never text from the daemon. Two kinds carry a
//! detail the window words differently (protocol 1.6), folded into the word:
//! `launch.store_refused.<reason>` (`not_owned`, `not_installed`, `other`) and
//! `launch.game_not_seen.client_started`.

use asobia_rpc::error::looks_like_method_name;
use asobia_rpc::methods::GameId;
use asobia_rpc::methods::events::{GameStateEvent, JobProgressEvent, JobState};
use asobia_rpc::methods::launch::{GameLaunch, GameLaunchParams, PreSnapshotPolicy};
use asobia_rpc::{CallError, Notification, RpcError};

use crate::daemon_link::{FEATURE_LAUNCH, Link, LinkError, supports_since};
use crate::library_rows::play_state_name;

/// The operation of a launch's jobs in `job.progress`.
const OPERATION: &str = "game.launch";

/// Whether the daemon launches (minor 4 and the feature).
pub fn can_launch(link: &Link) -> bool {
    supports_since(link, 4, FEATURE_LAUNCH)
}

/// Why a launch did not go: the kind the window words, and for an incomplete copy how
/// many items it would miss (`None` when the daemon did not say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub kind: String,
    pub missing: Option<u64>,
}

impl Refusal {
    fn of_rpc(error: &RpcError) -> Self {
        let kind = if looks_like_method_name(&error.kind) {
            error.kind.clone()
        } else {
            "rpc.bad_kind".to_owned()
        };
        let kind = match kind.as_str() {
            "launch.store_refused" => {
                let reason = error
                    .params
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .filter(|r| matches!(*r, "not_owned" | "not_installed"))
                    .unwrap_or("other");
                format!("{kind}.{reason}")
            }
            "launch.game_not_seen"
                if error.params.get("client_started").and_then(|v| v.as_bool()) == Some(true) =>
            {
                format!("{kind}.client_started")
            }
            _ => kind,
        };
        Self {
            kind,
            missing: error.params.get("missing").and_then(|v| v.as_u64()),
        }
    }

    fn of_link(error: &LinkError) -> Self {
        match error {
            LinkError::Call(CallError::Rpc(e)) => Self::of_rpc(e),
            other => Self {
                kind: other.kind(),
                missing: None,
            },
        }
    }
}

/// The window's words for the demand on the copy before the game starts: `required`,
/// `allow_incomplete`, `skip`. Anything else is the default demand, never a weaker one.
pub fn policy(word: &str) -> PreSnapshotPolicy {
    match word {
        "allow_incomplete" => PreSnapshotPolicy::AllowIncomplete,
        "skip" => PreSnapshotPolicy::Skip,
        _ => PreSnapshotPolicy::Required,
    }
}

/// `game.launch`: the job's id, or why the daemon refused at once.
pub fn launch(link: &Link, game: &str, pre_snapshot: PreSnapshotPolicy) -> Result<String, Refusal> {
    let params = GameLaunchParams {
        game: GameId(game.to_owned()),
        pre_snapshot,
    };
    link.client
        .call::<GameLaunch>(&params)
        .map(|ticket| ticket.job.0)
        .map_err(|e| Refusal::of_link(&LinkError::Call(e)))
}

/// What one event of the daemon means for the window.
#[derive(Debug, Clone, PartialEq)]
pub enum News {
    /// A game's play state (its wire name); with `idle` after a session the play time
    /// (seconds) and the last play (Unix seconds). `copy`: whether the launch takes copies
    /// of the saves (protocol 1.6; `None` from an older daemon, and with `idle`).
    State {
        seq: u64,
        game: String,
        state: &'static str,
        playtime_s: Option<u64>,
        last_played: Option<i64>,
        copy: Option<bool>,
    },
    /// A launch ended `failed`.
    Failed { game: String, refusal: Refusal },
    /// A restore, an undo or a copy made on request ended (`saves_link.rs`): `done`,
    /// `failed` or `cancelled`, the kind of a failure, and how many files of Steam Cloud's
    /// folder wait for Steam to close (a restore while Steam runs, D27).
    SavesJob {
        game: String,
        operation: String,
        state: &'static str,
        error_kind: String,
        waiting: u64,
        /// Files outside the current rules, left to the store or missing from the copy.
        partial: bool,
        /// A copy on request found nothing changed since the newest copy (none made).
        unchanged: bool,
    },
}

/// The news in one event; `None` for events the window does not follow, or that do not
/// have their shape.
pub fn news(event: &Notification) -> Option<News> {
    if let Some(state) = event.event::<GameStateEvent>() {
        let state = state.ok()?;
        return Some(News::State {
            seq: state.seq,
            game: state.payload.game.0,
            state: play_state_name(state.payload.state),
            playtime_s: state.payload.playtime_s,
            last_played: state.payload.last_played.map(|t| t.as_second()),
            copy: state.payload.copy,
        });
    }
    let progress = event.event::<JobProgressEvent>()?.ok()?.payload;
    if progress.operation != OPERATION || progress.state != JobState::Failed {
        return None;
    }
    let refusal = progress.error.as_ref().map_or_else(
        || Refusal {
            kind: "rpc.internal".to_owned(),
            missing: None,
        },
        Refusal::of_rpc,
    );
    Some(News::Failed {
        game: progress.game?.0,
        refusal,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon_link::connect_over;
    use crate::fake_daemon;
    use std::time::{Duration, Instant};

    fn notification(method: &str, params: serde_json::Value) -> Notification {
        let serde_json::Value::Object(params) = params else {
            panic!("not an object");
        };
        Notification {
            method: method.to_owned(),
            params,
        }
    }

    #[test]
    fn events_become_news_and_odd_ones_nothing() {
        let state = notification(
            "game.state",
            serde_json::json!({"seq": 7, "game": "steam-1", "state": "idle",
                               "since": "2026-11-26T12:00:00Z", "playtime_s": 90,
                               "last_played": "2026-11-26T12:00:00Z"}),
        );
        match news(&state) {
            Some(News::State {
                seq: 7,
                state: "idle",
                playtime_s: Some(90),
                last_played: Some(_),
                ..
            }) => {}
            other => panic!("{other:?}"),
        }
        let failed = notification(
            "job.progress",
            serde_json::json!({"seq": 8, "job": "j", "operation": "game.launch", "game": "steam-1",
                "state": "failed", "error": {"code": 3006, "message": "launch.pre_snapshot_incomplete",
                "data": {"kind": "launch.pre_snapshot_incomplete", "retryable": false,
                         "params": {"missing": 3}}}}),
        );
        assert_eq!(
            news(&failed),
            Some(News::Failed {
                game: "steam-1".into(),
                refusal: Refusal {
                    kind: "launch.pre_snapshot_incomplete".into(),
                    missing: Some(3)
                }
            })
        );
        // Another job's end, a state of a newer daemon, a broken shape.
        let other_job = notification(
            "job.progress",
            serde_json::json!({"seq": 9, "job": "j", "operation": "saves.snapshot", "state": "failed"}),
        );
        assert_eq!(news(&other_job), None);
        let newer = notification(
            "game.state",
            serde_json::json!({"seq": 10, "game": "g", "state": "paused", "since": "2026-11-26T12:00:00Z"}),
        );
        assert!(matches!(
            news(&newer),
            Some(News::State { state: "idle", .. })
        ));
        let broken = notification("game.state", serde_json::json!({"seq": "x"}));
        assert_eq!(news(&broken), None);
        // A refusal of the store's client and a game the client started but nobody saw
        // carry their detail in the word; an odd reason is "other".
        let refused = |reason: serde_json::Value| {
            notification(
                "job.progress",
                serde_json::json!({"seq": 12, "job": "j", "operation": "game.launch", "game": "g",
                    "state": "failed", "error": {"code": 3018, "message": "launch.store_refused",
                    "data": {"kind": "launch.store_refused", "retryable": true,
                             "params": {"reason": reason}}}}),
            )
        };
        let kind_of = |n: &Notification| match news(n) {
            Some(News::Failed { refusal, .. }) => refusal.kind,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            kind_of(&refused(serde_json::json!("not_owned"))),
            "launch.store_refused.not_owned"
        );
        assert_eq!(
            kind_of(&refused(serde_json::json!("<b>x</b>"))),
            "launch.store_refused.other"
        );
        let unseen = notification(
            "job.progress",
            serde_json::json!({"seq": 13, "job": "j", "operation": "game.launch", "game": "g",
                "state": "failed", "error": {"code": 3011, "message": "launch.game_not_seen",
                "data": {"kind": "launch.game_not_seen", "retryable": true,
                         "params": {"client_started": true}}}}),
        );
        assert_eq!(kind_of(&unseen), "launch.game_not_seen.client_started");
        let without_copy = notification(
            "game.state",
            serde_json::json!({"seq": 14, "game": "g", "state": "exiting",
                               "since": "2026-11-26T12:00:00Z", "copy": false}),
        );
        assert!(matches!(
            news(&without_copy),
            Some(News::State {
                state: "exiting",
                copy: Some(false),
                ..
            })
        ));
        // A kind that is not a machine word is never passed on.
        let hostile = notification(
            "job.progress",
            serde_json::json!({"seq": 11, "job": "j", "operation": "game.launch", "game": "g",
                "state": "failed", "error": {"code": 1, "message": "x",
                "data": {"kind": "<b>C:\\\\Users</b>", "retryable": false, "params": {}}}}),
        );
        assert!(
            matches!(news(&hostile), Some(News::Failed { refusal: Refusal { ref kind, .. }, .. }) if kind == "rpc.bad_kind")
        );
    }

    #[test]
    fn the_fake_daemon_asks_first_and_then_plays_a_session() {
        let link =
            connect_over(fake_daemon::start_in(fake_daemon::Mode::Normal).unwrap().0).unwrap();
        assert!(can_launch(&link));
        let events = crate::daemon_link::take_events(&link).unwrap();
        assert!(
            crate::daemon_link::take_events(&link).is_none(),
            "taken once"
        );
        // Quiet Orbit: nobody knows where its saves are.
        let refused = launch(&link, fake_daemon::NO_SAVES_ID, PreSnapshotPolicy::Required);
        assert_eq!(
            refused.map_err(|r| r.kind),
            Err("launch.unknown_save_paths".to_owned())
        );
        launch(&link, fake_daemon::NO_SAVES_ID, PreSnapshotPolicy::Skip).unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut seen = Vec::new();
        let mut playtime = None;
        while playtime.is_none() {
            assert!(
                Instant::now() < deadline,
                "the session never ended: {seen:?}"
            );
            let Ok(event) = events.recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            if let Some(News::State {
                state,
                playtime_s,
                copy,
                ..
            }) = news(&event)
            {
                // Nobody knows where its saves are: no state claims a copy.
                let expected = if state == "idle" { None } else { Some(false) };
                assert_eq!(copy, expected, "{state}");
                if seen.last() != Some(&state) {
                    seen.push(state);
                }
                if state == "idle" {
                    playtime = playtime_s;
                }
            }
        }
        assert_eq!(seen, ["launching", "running", "exiting", "idle"]);
        assert!(playtime.unwrap() > 3 * 3600, "the session's time was added");
        // Saltwind Harbor: the copy would miss files, which the job's end says.
        launch(
            &link,
            fake_daemon::INCOMPLETE_ID,
            PreSnapshotPolicy::Required,
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(20);
        let refusal = loop {
            assert!(Instant::now() < deadline, "the launch never failed");
            let Ok(event) = events.recv_timeout(Duration::from_millis(100)) else {
                continue;
            };
            if let Some(News::Failed { game, refusal }) = news(&event) {
                assert_eq!(game, fake_daemon::INCOMPLETE_ID);
                break refusal;
            }
        };
        assert_eq!(refusal.kind, "launch.pre_snapshot_incomplete");
        assert_eq!(refusal.missing, Some(fake_daemon::INCOMPLETE_MISSING));
    }
}
