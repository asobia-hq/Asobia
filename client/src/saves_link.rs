//! The Saves page's door to the daemon (protocol 1.6, feature `saves`), without Qt.
//!
//! ```text
//! Saves.qml -> backend.savesRequest(tag, method, params JSON)
//!   -> request(link, method, params): one of METHODS, params checked by their own type
//!   -> savesAnswer(tag, result JSON, "") or (tag, "", error kind)
//! events thread: job.progress (saves.restore, saves.undo, saves.snapshot, final)
//!   -> News::SavesJob (with `waiting_for_steam` of a restore's result)
//! ```
//!
//! Only the methods in [`METHODS`] go out; anything else is refused here (`link.unsupported`),
//! so the page cannot turn into a way to call the rest of the protocol. Answers go to QML as
//! the protocol's own JSON (placeholder rules, ids, numbers); every kind is a machine word
//! the window translates, never text from the daemon.

use asobia_rpc::error::looks_like_method_name;
use asobia_rpc::method::Method;
use asobia_rpc::methods::events::{JobProgressEvent, JobState};
use asobia_rpc::methods::saves::{
    SavesList, SavesLocations, SavesOverview, SavesPin, SavesRestore, SavesRestorePlan,
    SavesSnapshot, SavesUndo,
};
use asobia_rpc::{CallError, Notification};
use serde_json::Value;

use crate::daemon_link::{Link, LinkError, supports_since};
use crate::launch_link::News;

/// The hello feature of a daemon that answers the 1.6 `saves.*` methods.
pub const FEATURE_SAVES: &str = "saves";

/// The methods the page may call.
pub const METHODS: &[&str] = &[
    SavesOverview::NAME,
    SavesList::NAME,
    SavesLocations::NAME,
    SavesPin::NAME,
    SavesRestorePlan::NAME,
    SavesRestore::NAME,
    SavesUndo::NAME,
    SavesSnapshot::NAME,
];

/// Whether the daemon answers the page (minor 6 and the feature).
pub fn can_saves(link: &Link) -> bool {
    supports_since(link, 6, FEATURE_SAVES)
}

/// Why a request got no answer: a machine word.
fn kind_of(error: &LinkError) -> String {
    match error {
        LinkError::Call(CallError::Rpc(e)) if looks_like_method_name(&e.kind) => e.kind.clone(),
        LinkError::Call(CallError::Rpc(_)) => "rpc.bad_kind".to_owned(),
        other => other.kind(),
    }
}

/// One call: the result as JSON, or the error's kind.
fn call<M: Method>(link: &Link, params: Value) -> Result<Value, String> {
    let params: M::Params =
        serde_json::from_value(params).map_err(|_| "rpc.invalid_params".to_owned())?;
    let result = link
        .client
        .call::<M>(&params)
        .map_err(|e| kind_of(&LinkError::Call(e)))?;
    serde_json::to_value(result).map_err(|_| "link.protocol".to_owned())
}

/// `method` with `params` (a JSON object), if it is one of [`METHODS`].
pub fn request(link: &Link, method: &str, params: Value) -> Result<Value, String> {
    if !METHODS.contains(&method) {
        return Err("link.unsupported".to_owned());
    }
    match method {
        m if m == SavesOverview::NAME => call::<SavesOverview>(link, params),
        m if m == SavesList::NAME => call::<SavesList>(link, params),
        m if m == SavesLocations::NAME => call::<SavesLocations>(link, params),
        m if m == SavesPin::NAME => call::<SavesPin>(link, params),
        m if m == SavesRestorePlan::NAME => call::<SavesRestorePlan>(link, params),
        m if m == SavesRestore::NAME => call::<SavesRestore>(link, params),
        m if m == SavesUndo::NAME => call::<SavesUndo>(link, params),
        m if m == SavesSnapshot::NAME => call::<SavesSnapshot>(link, params),
        _ => Err("link.unsupported".to_owned()),
    }
}

/// The end of a restore, an undo or a copy on request, from `job.progress`; `None` for
/// anything else.
pub fn news(event: &Notification) -> Option<News> {
    let progress = event.event::<JobProgressEvent>()?.ok()?.payload;
    if ![SavesRestore::NAME, SavesUndo::NAME, SavesSnapshot::NAME]
        .contains(&progress.operation.as_str())
    {
        return None;
    }
    let state = match progress.state {
        JobState::Done => "done",
        JobState::Failed => "failed",
        JobState::Cancelled => "cancelled",
        _ => return None,
    };
    let error_kind = progress
        .error
        .as_ref()
        .map(|e| {
            if looks_like_method_name(&e.kind) {
                e.kind.clone()
            } else {
                "rpc.bad_kind".to_owned()
            }
        })
        .unwrap_or_default();
    // Files of Steam Cloud's folder left as they are while Steam runs (D27).
    let waiting = progress
        .result
        .as_ref()
        .and_then(|r| r.get("waiting_for_steam"))
        .and_then(serde_json::Value::as_u64)
        .unwrap_or(0);
    let partial = progress
        .result
        .as_ref()
        .and_then(|r| r.get("partial"))
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    // A copy on request that found nothing changed: `{snapshot: null}`.
    let unchanged = progress.operation == SavesSnapshot::NAME
        && progress
            .result
            .as_ref()
            .and_then(|r| r.get("snapshot"))
            .is_some_and(serde_json::Value::is_null);
    Some(News::SavesJob {
        game: progress.game?.0,
        operation: progress.operation,
        state,
        error_kind,
        waiting,
        partial,
        unchanged,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daemon_link::connect_over;
    use crate::fake_daemon;

    fn link() -> Link {
        let transport = fake_daemon::start_in(fake_daemon::Mode::Normal).unwrap().0;
        connect_over(transport).unwrap()
    }

    #[test]
    fn only_the_pages_methods_go_out() {
        let link = link();
        assert!(can_saves(&link));
        assert_eq!(
            request(&link, "library.list", serde_json::json!({})),
            Err("link.unsupported".to_owned())
        );
        assert_eq!(
            request(&link, "saves.list", serde_json::json!({"game": 5})),
            Err("rpc.invalid_params".to_owned())
        );
        let overview = request(&link, "saves.overview", serde_json::json!({})).unwrap();
        assert!(overview["games"].as_array().is_some_and(|g| !g.is_empty()));
    }

    #[test]
    fn restore_ends_are_news_and_other_jobs_are_not() {
        let note = |operation: &str, state: &str| {
            let serde_json::Value::Object(params) = serde_json::json!({
                "seq": 3, "job": "j", "operation": operation, "game": "steam-1",
                "state": state, "done": 0,
                "error": {"code": 2002, "message": "saves.plan_changed",
                    "data": {"kind": "saves.plan_changed", "retryable": false, "params": {}}}
            }) else {
                panic!("not an object");
            };
            Notification {
                method: "job.progress".into(),
                params,
            }
        };
        match news(&note("saves.restore", "failed")) {
            Some(News::SavesJob {
                state, error_kind, ..
            }) => assert_eq!(
                (state, error_kind.as_str()),
                ("failed", "saves.plan_changed")
            ),
            other => panic!("{other:?}"),
        }
        // A restore while Steam runs says how many cloud files wait.
        let mut done = note("saves.restore", "done");
        done.params.remove("error");
        done.params.insert(
            "result".into(),
            serde_json::json!({"undo": "u", "waiting_for_steam": 2, "partial": true}),
        );
        match news(&done) {
            Some(News::SavesJob {
                state,
                waiting,
                partial,
                ..
            }) => {
                assert_eq!((state, waiting, partial), ("done", 2, true))
            }
            other => panic!("{other:?}"),
        }
        let mut same = note("saves.snapshot", "done");
        same.params.remove("error");
        same.params
            .insert("result".into(), serde_json::json!({"snapshot": null}));
        match news(&same) {
            Some(News::SavesJob { unchanged, .. }) => assert!(unchanged),
            other => panic!("{other:?}"),
        }
        assert_eq!(news(&note("game.launch", "failed")), None);
        assert_eq!(news(&note("saves.undo", "running")), None);
    }
}
