//! The error a failed call answers with.
//!
//! On the wire it is the JSON-RPC error object with Asobia's `data`:
//!
//! ```json
//! {"code": 2002, "message": "saves.plan_changed",
//!  "data": {"kind": "saves.plan_changed", "retryable": false, "params": {}}}
//! ```
//!
//! `kind` is a stable machine key. It is also the key the window translates;
//! the daemon never sends text for people. `message` repeats `kind`, so a
//! generic JSON-RPC tool still shows something useful.
//!
//! **No absolute paths in `params`, ever.** They carry the user's name and
//! end up in logs and bug reports. A path is a placeholder root plus a
//! relative path (`{"root": "winAppData", "path": "Game/slot1.sav"}`).
//! For the same reason the built-in errors below never echo raw input back.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// Error codes and their kinds. Ranges: negative numbers are JSON-RPC's
/// own; 1xxx protocol and core, 2xxx saves, 3xxx launch, 4xxx providers,
/// 5xxx plugins. A code never changes meaning once released.
pub mod codes {
    // ----- JSON-RPC 2.0 -------------------------------------------------------
    /// The line is not JSON, not UTF-8, or too long.
    pub const PARSE_ERROR: (i64, &str) = (-32700, "rpc.parse_error");
    /// Valid JSON, but not a valid message (no `jsonrpc: "2.0"`, a batch, ...).
    pub const INVALID_REQUEST: (i64, &str) = (-32600, "rpc.invalid_request");
    pub const METHOD_NOT_FOUND: (i64, &str) = (-32601, "rpc.method_not_found");
    /// `params` does not have the shape the method expects.
    pub const INVALID_PARAMS: (i64, &str) = (-32602, "rpc.invalid_params");
    /// A bug or a broken invariant on the server. Never retryable.
    pub const INTERNAL: (i64, &str) = (-32603, "rpc.internal");
    /// The caller cancelled the request (`rpc.cancel`); same number as in LSP.
    pub const CANCELLED: (i64, &str) = (-32800, "rpc.cancelled");

    // ----- 1xxx: protocol and core --------------------------------------------
    /// A request came before `core.hello`.
    pub const HELLO_REQUIRED: (i64, &str) = (1001, "protocol.hello_required");
    /// The two sides speak different major versions.
    pub const VERSION_MISMATCH: (i64, &str) = (1002, "protocol.version_mismatch");
    /// A line was longer than the limit; it was dropped unread.
    pub const FRAME_TOO_LARGE: (i64, &str) = (1003, "protocol.frame_too_large");
    /// Too many requests of this connection are running. Retryable.
    pub const BUSY: (i64, &str) = (1004, "protocol.busy");
    /// The id is already used by a request that is still running.
    pub const DUPLICATE_ID: (i64, &str) = (1005, "protocol.duplicate_id");
    /// `core.hello` was sent twice on one connection.
    pub const HELLO_REPEATED: (i64, &str) = (1006, "protocol.hello_repeated");
    /// No game with this id in the library.
    pub const UNKNOWN_GAME: (i64, &str) = (1101, "library.unknown_game");
    /// No running job with this id (finished jobs are forgotten).
    pub const UNKNOWN_JOB: (i64, &str) = (1201, "jobs.unknown_job");

    // ----- 2xxx: saves --------------------------------------------------------
    pub const UNKNOWN_SNAPSHOT: (i64, &str) = (2001, "saves.unknown_snapshot");
    /// The files changed since `saves.restore.plan`; plan again.
    pub const PLAN_CHANGED: (i64, &str) = (2002, "saves.plan_changed");
    /// No restore of this game that ran and can be taken back.
    pub const NOTHING_TO_UNDO: (i64, &str) = (2003, "saves.nothing_to_undo");
    /// The game is running; snapshots and restores wait until it exits.
    pub const GAME_RUNNING: (i64, &str) = (2004, "saves.game_running");
    /// Another save operation of this game is running. Retryable.
    pub const GAME_BUSY: (i64, &str) = (2005, "saves.game_busy");
    /// The save engine does not know where this game keeps its saves.
    pub const UNKNOWN_PATHS: (i64, &str) = (2006, "saves.unknown_paths");
}

/// A failed call, as Rust code sees it. Serializes to and from the JSON-RPC
/// error object (see the module docs).
#[derive(Debug, Clone, PartialEq, thiserror::Error, Serialize, Deserialize)]
#[serde(into = "ErrorObject", from = "ErrorObject")]
#[error("{kind} (code {code})")]
pub struct RpcError {
    pub code: i64,
    /// Stable machine key, such as `saves.plan_changed`.
    pub kind: String,
    /// True when the same call may succeed if simply sent again later.
    pub retryable: bool,
    /// Values for the translated message. Never absolute paths.
    pub params: Map<String, Value>,
}

impl RpcError {
    /// An error from one of the [`codes`] pairs, not retryable, no params.
    pub fn new((code, kind): (i64, &str)) -> Self {
        Self {
            code,
            kind: kind.to_string(),
            retryable: false,
            params: Map::new(),
        }
    }

    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }

    /// Adds one value for the translated message.
    pub fn with(mut self, name: &str, value: impl Into<Value>) -> Self {
        self.params.insert(name.to_string(), value.into());
        self
    }

    /// Unknown method. The name is echoed only when it looks like a method
    /// name, so a hostile or broken peer cannot make us log arbitrary text.
    pub fn method_not_found(method: &str) -> Self {
        let err = Self::new(codes::METHOD_NOT_FOUND);
        if looks_like_method_name(method) {
            err.with("method", method)
        } else {
            err
        }
    }

    pub fn internal() -> Self {
        Self::new(codes::INTERNAL)
    }

    pub fn cancelled() -> Self {
        Self::new(codes::CANCELLED)
    }
}

/// `a-z`, `A-Z`, `0-9`, `.` and `_`, 1 to 64 characters.
pub fn looks_like_method_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
}

/// The JSON-RPC error object exactly as it travels.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorObject {
    pub code: i64,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<ErrorData>,
}

/// Asobia's `data` member of the error object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ErrorData {
    pub kind: String,
    #[serde(default)]
    pub retryable: bool,
    #[serde(default)]
    pub params: Map<String, Value>,
}

impl From<RpcError> for ErrorObject {
    fn from(err: RpcError) -> Self {
        Self {
            code: err.code,
            message: err.kind.clone(),
            data: Some(ErrorData {
                kind: err.kind,
                retryable: err.retryable,
                params: err.params,
            }),
        }
    }
}

impl From<ErrorObject> for RpcError {
    /// A peer that sends no `data` still gives a usable error: its
    /// `message` becomes the kind.
    fn from(obj: ErrorObject) -> Self {
        match obj.data {
            Some(data) => Self {
                code: obj.code,
                kind: data.kind,
                retryable: data.retryable,
                params: data.params,
            },
            None => Self {
                code: obj.code,
                kind: obj.message,
                retryable: false,
                params: Map::new(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn wire_shape_repeats_kind_as_message() {
        let err = RpcError::new(codes::GAME_BUSY)
            .retryable()
            .with("game", "local-x");
        let wire = serde_json::to_value(&err).unwrap();
        assert_eq!(
            wire,
            json!({"code": 2005, "message": "saves.game_busy",
                   "data": {"kind": "saves.game_busy", "retryable": true, "params": {"game": "local-x"}}})
        );
        let back: RpcError = serde_json::from_value(wire).unwrap();
        assert_eq!(back, err);
    }

    #[test]
    fn foreign_error_without_data_is_still_readable() {
        let err: RpcError =
            serde_json::from_value(json!({"code": -32000, "message": "oops"})).unwrap();
        assert_eq!(err.kind, "oops");
        assert!(!err.retryable);
    }

    #[test]
    fn method_name_is_echoed_only_when_it_looks_like_one() {
        assert_eq!(
            RpcError::method_not_found("library.lst").params["method"],
            "library.lst"
        );
        let hostile = ["C:", "\\", "x"].concat();
        assert!(RpcError::method_not_found(&hostile).params.is_empty());
        assert!(
            RpcError::method_not_found(&"a".repeat(65))
                .params
                .is_empty()
        );
    }
}
