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

/// One entry of the error code table.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code {
    pub code: i64,
    pub kind: &'static str,
    /// The default of [`RpcError::retryable`] for this code.
    pub retryable: bool,
}

const fn code(code: i64, kind: &'static str, retryable: bool) -> Code {
    Code {
        code,
        kind,
        retryable,
    }
}

/// Error codes, their kinds and whether they are retryable. This is the one
/// table: `docs/spec/ipc.md` shows the same rows, and a test compares them.
/// Ranges: negative numbers are JSON-RPC's own; 1xxx protocol and core (16xx: Asobia's
/// own downloads),
/// 2xxx saves, 3xxx launch, 4xxx providers, 5xxx plugins. A code never
/// changes meaning once released.
pub mod codes {
    use super::{Code, code};

    // ----- JSON-RPC 2.0 -------------------------------------------------------
    /// The line is not JSON or not UTF-8.
    pub const PARSE_ERROR: Code = code(-32700, "rpc.parse_error", false);
    /// Valid JSON, but not a valid message (no `jsonrpc: "2.0"`, a batch, ...).
    pub const INVALID_REQUEST: Code = code(-32600, "rpc.invalid_request", false);
    pub const METHOD_NOT_FOUND: Code = code(-32601, "rpc.method_not_found", false);
    /// `params` does not have the shape the method expects.
    pub const INVALID_PARAMS: Code = code(-32602, "rpc.invalid_params", false);
    /// A bug or a broken invariant on the server.
    pub const INTERNAL: Code = code(-32603, "rpc.internal", false);
    /// The handler stopped because the caller cancelled (`rpc.cancel`);
    /// same number as in LSP.
    pub const CANCELLED: Code = code(-32800, "rpc.cancelled", false);

    // ----- 1xxx: protocol and core --------------------------------------------
    /// A request came before `core.hello`.
    pub const HELLO_REQUIRED: Code = code(1001, "protocol.hello_required", false);
    /// The two sides speak different major versions.
    pub const VERSION_MISMATCH: Code = code(1002, "protocol.version_mismatch", false);
    /// A line was longer than the limit; it was dropped unread.
    pub const FRAME_TOO_LARGE: Code = code(1003, "protocol.frame_too_large", false);
    /// Too many requests of this connection are running.
    pub const BUSY: Code = code(1004, "protocol.busy", true);
    /// The id is already used by a request that is still running.
    pub const DUPLICATE_ID: Code = code(1005, "protocol.duplicate_id", false);
    /// `core.hello` was sent twice on one connection.
    pub const HELLO_REPEATED: Code = code(1006, "protocol.hello_repeated", false);
    /// The answer would be longer than the frame limit; it was not sent.
    pub const RESULT_TOO_LARGE: Code = code(1007, "protocol.result_too_large", false);
    /// No game with this id in the library.
    pub const UNKNOWN_GAME: Code = code(1101, "library.unknown_game", false);
    /// The library changed since the first page of a listing; list again.
    pub const CURSOR_EXPIRED: Code = code(1102, "library.cursor_expired", false);
    /// `game.install`: the game has no store copy Asobia can install from,
    /// or it is installed already.
    pub const NOT_INSTALLABLE: Code = code(1103, "library.not_installable", false);
    /// `game.install`: the store's client could not be opened.
    pub const STORE_UNAVAILABLE: Code = code(1104, "library.store_unavailable", true);
    /// 1.6: `game.set_hidden`, `game.set_no_saves`: the database could not be
    /// written just now.
    pub const LIBRARY_NOT_SAVED: Code = code(1105, "library.not_saved", true);
    /// 1.6: `game.remove`: the game was not added by hand (a store's game comes
    /// from the store).
    pub const NOT_MANUAL: Code = code(1106, "library.not_manual", false);
    /// 1.7: `game.open_folder`: the game has no installed copy, so no folder is known.
    pub const NOT_INSTALLED: Code = code(1107, "library.not_installed", false);
    /// 1.7: `game.open_folder`: the folder the copy names is not there any more.
    pub const FOLDER_MISSING: Code = code(1108, "library.folder_missing", false);
    /// 1.7: `game.open_folder`: the folder is not a plain folder (a link, a junction, a
    /// file, a path that is not absolute); Asobia never follows it.
    pub const FOLDER_REFUSED: Code = code(1109, "library.folder_refused", false);
    /// 1.7: `game.open_folder`: the system's file manager did not take the folder.
    pub const FOLDER_NOT_OPENED: Code = code(1110, "library.folder_not_opened", true);
    /// No running job with this id (finished jobs are forgotten).
    pub const UNKNOWN_JOB: Code = code(1201, "jobs.unknown_job", false);
    /// A network request failed (offline, a timeout, an odd answer), now or
    /// a moment ago (failures are remembered briefly).
    pub const NET_UNAVAILABLE: Code = code(1301, "net.unavailable", true);
    /// Asobia holds back so as not to go over the service's limit.
    pub const NET_RATE_LIMITED: Code = code(1302, "net.rate_limited", true);
    /// `settings.get`, `settings.set`: no setting with this key.
    pub const UNKNOWN_SETTING: Code = code(1401, "settings.unknown_key", false);
    /// `settings.set`: the value does not fit the key's type or choices.
    pub const INVALID_SETTING: Code = code(1402, "settings.invalid_value", false);
    /// `settings.set`: the database could not be written just now.
    pub const SETTING_NOT_SAVED: Code = code(1403, "settings.not_saved", true);
    /// `library.inspect`, `library.add`: not a program, a shortcut or a
    /// Steam link (`params.ext`: the file's extension, when it is a short
    /// plain one).
    pub const ADD_UNSUPPORTED_FILE: Code = code(1501, "add.unsupported_file", false);
    /// The file, or the shortcut's target, is not there.
    pub const ADD_NOT_FOUND: Code = code(1502, "add.not_found", false);
    /// A shortcut that does not say where it leads in a way Asobia reads.
    pub const ADD_BROKEN_SHORTCUT: Code = code(1503, "add.broken_shortcut", false);
    /// It says `.exe`, but it is not a Windows program.
    pub const ADD_NOT_A_PROGRAM: Code = code(1504, "add.not_a_program", false);
    /// A `.url` that is not a Steam game (a web page, another launcher).
    pub const ADD_OTHER_LINK: Code = code(1505, "add.other_link", false);
    /// Not on this computer's own drives (a network share, a link or a
    /// junction on the way).
    pub const ADD_NOT_LOCAL: Code = code(1506, "add.not_local", false);
    /// The file could not be read just now (no permission, a disk error).
    pub const ADD_UNREADABLE: Code = code(1507, "add.unreadable", true);
    /// `library.add`: the program is in the library already (`params.game`).
    pub const ADD_ALREADY_ADDED: Code = code(1508, "add.already_added", false);
    /// `library.add`: a Steam game; Steam's games come from Steam.
    pub const ADD_STEAM_GAME: Code = code(1509, "add.steam_game", false);
    /// `library.add`, 1.6 `game.remove`: the games file could not be read or
    /// written just now.
    pub const ADD_NOT_SAVED: Code = code(1510, "add.not_saved", true);
    // ----- 16xx: Asobia's own downloads (protocol 1.16) -------------------------
    /// `game.update`, `game.repair`, `game.uninstall`: no engine of Asobia installed the
    /// game (its store's own launcher did, or another engine): Asobia does not touch it.
    pub const INSTALL_NOT_OURS: Code = code(1601, "install.not_ours", false);
    /// The game has a job of another kind in the queue already (`params.job`).
    pub const INSTALL_GAME_BUSY: Code = code(1602, "install.game_busy", false);
    /// A job failed: not enough free space on the disk.
    pub const INSTALL_NO_SPACE: Code = code(1603, "install.no_space", false);
    /// A job failed: the folder cannot be written to.
    pub const INSTALL_CANNOT_WRITE: Code = code(1604, "install.cannot_write", false);
    /// A job failed: the store's servers did not answer.
    pub const INSTALL_UNREACHABLE: Code = code(1605, "install.unreachable", true);
    /// A job failed for another reason of its engine.
    pub const INSTALL_FAILED: Code = code(1606, "install.failed", true);
    /// `installs.pause`, `installs.cancel`: an uninstall whose files already go cannot be
    /// stopped; it ends by itself.
    pub const INSTALL_FILES_GOING: Code = code(1607, "install.files_going", false);
    /// The queue's file of an earlier run could be neither read nor put aside (or a newer
    /// Asobia wrote it): no new job this run, since its owner could not be kept.
    pub const INSTALL_QUEUE_UNAVAILABLE: Code = code(1608, "install.queue_unavailable", false);
    /// (1.17) A job failed: the store account the engine needs is signed out, or its
    /// sign-in no longer works (sign in again in the settings).
    pub const INSTALL_SIGNED_OUT: Code = code(1609, "install.signed_out", false);
    /// (1.17) A job failed: no signed-in account owns the game.
    pub const INSTALL_NOT_OWNED: Code = code(1610, "install.not_owned", false);
    /// (1.17) A job failed: the network switch is off (it may go on once it is on).
    pub const INSTALL_NETWORK_OFF: Code = code(1611, "install.network_off", true);
    /// (1.17) An uninstall could not delete all of the game's files: what stays is to be
    /// deleted by hand (its engine forgot the game all the same, so it is not installed).
    pub const INSTALL_FILES_LEFT: Code = code(1612, "install.files_left", false);
    pub const INSTALL_NOT_INSTALLED: Code = code(1613, "install.not_installed", false);
    pub const INSTALL_FILES_UNFINISHED: Code = code(1614, "install.files_unfinished", false);
    // ----- 17xx: Epic accounts (protocol 1.17; 1.18: the ways to sign in) --------
    /// No legendary is pinned for this system: Epic games are not downloaded here yet.
    pub const EPIC_UNSUPPORTED: Code = code(1701, "epic.unsupported", false);
    /// legendary is not downloaded: the window asks the user, then calls again with
    /// `get_tool`.
    pub const EPIC_TOOL_MISSING: Code = code(1702, "epic.tool_missing", false);
    /// A sign-in is on its way already.
    pub const EPIC_BUSY: Code = code(1703, "epic.busy", false);
    pub const EPIC_UNKNOWN_ACCOUNT: Code = code(1704, "epic.unknown_account", false);
    /// A download, an update or another run of the account's games is on its way.
    pub const EPIC_ACCOUNT_BUSY: Code = code(1705, "epic.account_busy", true);
    /// The network switch is off: a sign-in needs the network.
    pub const EPIC_NETWORK_OFF: Code = code(1706, "epic.network_off", false);
    /// No room for another account (8).
    pub const EPIC_TOO_MANY: Code = code(1707, "epic.too_many", false);
    /// A sign-in did not work (legendary refused the code, or it ran out of time).
    pub const EPIC_SIGN_IN_FAILED: Code = code(1708, "epic.sign_in_failed", true);
    /// Epic's servers did not answer during a sign-in.
    pub const EPIC_UNREACHABLE: Code = code(1709, "epic.unreachable", true);
    /// The downloaded legendary is not the pinned one: thrown away.
    pub const EPIC_TOOL_BAD: Code = code(1710, "epic.tool_bad", true);
    /// legendary could not be downloaded.
    pub const EPIC_TOOL_DOWNLOAD_FAILED: Code = code(1711, "epic.tool_download_failed", true);
    /// A sign-in again of an account whose row names another Epic account than the one
    /// signed in: refused (that account's games would pass to it), the sign-in forgotten.
    pub const EPIC_OTHER_ACCOUNT: Code = code(1712, "epic.other_account", true);
    pub const EPIC_ALREADY_SIGNED_IN: Code = code(1713, "epic.already_signed_in", false);
    /// (1.18) `epic.sign_in_code`: no code in the pasted text (or it is too long). The
    /// sign-in keeps waiting; the same text never works, another paste may.
    pub const EPIC_CODE_BAD: Code = code(1714, "epic.code_bad", false);
    /// (1.18) Asobia's sign-in window could not open (no WebView2 runtime, the helper
    /// missing): the window offers the browser way instead.
    pub const EPIC_WINDOW_UNAVAILABLE: Code = code(1715, "epic.window_unavailable", false);
    /// (1.18) `epic.sign_in_code`: no sign-in waits for a code (none runs, it is in another
    /// phase, or it goes the window way).
    pub const EPIC_NOT_WAITING: Code = code(1716, "epic.not_waiting", false);
    // ----- 2xxx: saves --------------------------------------------------------
    pub const UNKNOWN_SNAPSHOT: Code = code(2001, "saves.unknown_snapshot", false);
    /// The files changed since `saves.restore.plan`; plan again.
    pub const PLAN_CHANGED: Code = code(2002, "saves.plan_changed", false);
    /// No restore of this game that ran and can be taken back.
    pub const NOTHING_TO_UNDO: Code = code(2003, "saves.nothing_to_undo", false);
    /// The game is running; snapshots and restores wait until it exits.
    pub const GAME_RUNNING: Code = code(2004, "saves.game_running", false);
    /// Another save operation of this game is running.
    pub const GAME_BUSY: Code = code(2005, "saves.game_busy", true);
    /// The save engine does not know where this game keeps its saves.
    pub const UNKNOWN_PATHS: Code = code(2006, "saves.unknown_paths", false);
    /// 1.6: the scan of the current files missed some (a folder that could not be
    /// read, a drive not there): a restore could change files its undo copy lacks.
    pub const SCAN_INCOMPLETE: Code = code(2007, "saves.scan_incomplete", true);
    /// 1.6: the restore failed; the files are as they were.
    pub const RESTORE_FAILED: Code = code(2008, "saves.restore_failed", true);
    /// 1.6: the vault could not be opened or read just now.
    pub const VAULT_UNAVAILABLE: Code = code(2009, "saves.vault_unavailable", true);
    /// 1.7: `saves.snapshot` looked at every place the saves can be and found no file: no
    /// empty copy is made.
    pub const NO_SAVES_FOUND: Code = code(2010, "saves.no_saves_found", false);

    // ----- 3xxx: launch (protocol 1.4) ------------------------------------------
    // 3001 to 3014 and 3018 are the launch pipeline's own
    // (`asobia_core::launch::LaunchError`, the same numbers and keys; the daemon's tests
    // compare them); 3015 to 3017 are the daemon's refusals before the pipeline runs.
    /// The game runs already, or a launch of it is followed already.
    pub const LAUNCH_ALREADY_RUNNING: Code = code(3001, "launch.already_running", false);
    /// The provider gave no plan for another reason than the two below (`params.cause`).
    pub const LAUNCH_NO_PLAN: Code = code(3002, "launch.no_plan", false);
    pub const LAUNCH_UNSUPPORTED_PLAN: Code = code(3003, "launch.unsupported_plan", false);
    /// The lock or the process list could not be checked.
    pub const LAUNCH_PREFLIGHT_FAILED: Code = code(3004, "launch.preflight_failed", true);
    /// Nobody knows where the saves are; launch with `pre_snapshot: "skip"` to go on.
    pub const LAUNCH_UNKNOWN_SAVE_PATHS: Code = code(3005, "launch.unknown_save_paths", false);
    /// The copy before the launch would miss files (`params.missing`, `params.too_many`);
    /// `pre_snapshot: "allow_incomplete"` goes on.
    pub const LAUNCH_PRE_SNAPSHOT_INCOMPLETE: Code =
        code(3006, "launch.pre_snapshot_incomplete", false);
    pub const LAUNCH_PRE_SNAPSHOT_FAILED: Code = code(3007, "launch.pre_snapshot_failed", true);
    pub const LAUNCH_SESSION_STORE_FAILED: Code = code(3008, "launch.session_store_failed", true);
    pub const LAUNCH_SPAWN_FAILED: Code = code(3009, "launch.spawn_failed", false);
    pub const LAUNCH_NEEDS_ELEVATION: Code = code(3010, "launch.needs_elevation", false);
    /// The store's client never brought the game up (protocol 1.6: `params.client_started`
    /// true when the client said it started it).
    pub const LAUNCH_GAME_NOT_SEEN: Code = code(3011, "launch.game_not_seen", true);
    pub const LAUNCH_TRACKING_LOST: Code = code(3012, "launch.tracking_lost", false);
    pub const LAUNCH_POST_SNAPSHOT_FAILED: Code = code(3013, "launch.post_snapshot_failed", false);
    /// The plan names a path that cannot be used (`params.what`).
    pub const LAUNCH_PLAN_INVALID: Code = code(3014, "launch.plan_invalid", false);
    /// No installed copy of the game from a store this daemon launches.
    pub const LAUNCH_NOT_LAUNCHABLE: Code = code(3015, "launch.not_launchable", false);
    /// The store's client (Steam) is not on this computer.
    pub const LAUNCH_STORE_NOT_FOUND: Code = code(3016, "launch.store_not_found", false);
    /// Another Asobia program holds the game now (a restore, a launch from the command line).
    pub const LAUNCH_BUSY: Code = code(3017, "launch.busy", true);
    /// The store's client said it will not start the game (protocol 1.6): `params.reason`
    /// `not_owned` (the account signed in to it does not own the game), `not_installed`
    /// or `other`. Retryable: signed in to another account, the same call may go.
    pub const LAUNCH_STORE_REFUSED: Code = code(3018, "launch.store_refused", true);
    /// What the game's launch was checked against changed before the start (its store's
    /// files now name another command or folder): `params.what`. Nothing started;
    /// retryable, the next launch plans again.
    pub const LAUNCH_PLAN_CHANGED: Code = code(3019, "launch.plan_changed", true);

    /// Every code above, in table order.
    pub const ALL: &[Code] = &[
        PARSE_ERROR,
        INVALID_REQUEST,
        METHOD_NOT_FOUND,
        INVALID_PARAMS,
        INTERNAL,
        CANCELLED,
        HELLO_REQUIRED,
        VERSION_MISMATCH,
        FRAME_TOO_LARGE,
        BUSY,
        DUPLICATE_ID,
        HELLO_REPEATED,
        RESULT_TOO_LARGE,
        UNKNOWN_GAME,
        CURSOR_EXPIRED,
        NOT_INSTALLABLE,
        STORE_UNAVAILABLE,
        LIBRARY_NOT_SAVED,
        NOT_MANUAL,
        NOT_INSTALLED,
        FOLDER_MISSING,
        FOLDER_REFUSED,
        FOLDER_NOT_OPENED,
        UNKNOWN_JOB,
        NET_UNAVAILABLE,
        NET_RATE_LIMITED,
        UNKNOWN_SETTING,
        INVALID_SETTING,
        SETTING_NOT_SAVED,
        ADD_UNSUPPORTED_FILE,
        ADD_NOT_FOUND,
        ADD_BROKEN_SHORTCUT,
        ADD_NOT_A_PROGRAM,
        ADD_OTHER_LINK,
        ADD_NOT_LOCAL,
        ADD_UNREADABLE,
        ADD_ALREADY_ADDED,
        ADD_STEAM_GAME,
        ADD_NOT_SAVED,
        INSTALL_NOT_OURS,
        INSTALL_GAME_BUSY,
        INSTALL_NO_SPACE,
        INSTALL_CANNOT_WRITE,
        INSTALL_UNREACHABLE,
        INSTALL_FAILED,
        INSTALL_FILES_GOING,
        INSTALL_QUEUE_UNAVAILABLE,
        INSTALL_SIGNED_OUT,
        INSTALL_NOT_OWNED,
        INSTALL_NETWORK_OFF,
        INSTALL_FILES_LEFT,
        INSTALL_NOT_INSTALLED,
        INSTALL_FILES_UNFINISHED,
        EPIC_UNSUPPORTED,
        EPIC_TOOL_MISSING,
        EPIC_BUSY,
        EPIC_UNKNOWN_ACCOUNT,
        EPIC_ACCOUNT_BUSY,
        EPIC_NETWORK_OFF,
        EPIC_TOO_MANY,
        EPIC_SIGN_IN_FAILED,
        EPIC_UNREACHABLE,
        EPIC_TOOL_BAD,
        EPIC_TOOL_DOWNLOAD_FAILED,
        EPIC_OTHER_ACCOUNT,
        EPIC_ALREADY_SIGNED_IN,
        EPIC_CODE_BAD,
        EPIC_WINDOW_UNAVAILABLE,
        EPIC_NOT_WAITING,
        UNKNOWN_SNAPSHOT,
        PLAN_CHANGED,
        NOTHING_TO_UNDO,
        GAME_RUNNING,
        GAME_BUSY,
        UNKNOWN_PATHS,
        SCAN_INCOMPLETE,
        RESTORE_FAILED,
        VAULT_UNAVAILABLE,
        NO_SAVES_FOUND,
        LAUNCH_ALREADY_RUNNING,
        LAUNCH_NO_PLAN,
        LAUNCH_UNSUPPORTED_PLAN,
        LAUNCH_PREFLIGHT_FAILED,
        LAUNCH_UNKNOWN_SAVE_PATHS,
        LAUNCH_PRE_SNAPSHOT_INCOMPLETE,
        LAUNCH_PRE_SNAPSHOT_FAILED,
        LAUNCH_SESSION_STORE_FAILED,
        LAUNCH_SPAWN_FAILED,
        LAUNCH_NEEDS_ELEVATION,
        LAUNCH_GAME_NOT_SEEN,
        LAUNCH_TRACKING_LOST,
        LAUNCH_POST_SNAPSHOT_FAILED,
        LAUNCH_PLAN_INVALID,
        LAUNCH_NOT_LAUNCHABLE,
        LAUNCH_STORE_NOT_FOUND,
        LAUNCH_BUSY,
        LAUNCH_STORE_REFUSED,
        LAUNCH_PLAN_CHANGED,
    ];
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
    /// An error from the [`codes`] table, retryable as the table says, no
    /// params.
    pub fn new(code: Code) -> Self {
        Self {
            code: code.code,
            kind: code.kind.to_string(),
            retryable: code.retryable,
            params: Map::new(),
        }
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
        // GAME_BUSY is retryable by the table, without saying so here.
        let err = RpcError::new(codes::GAME_BUSY).with("game", "local-x");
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

    /// The error table of `docs/spec/ipc.md` and [`codes::ALL`] are the same
    /// rows: code, kind and retryable, in the same order.
    #[test]
    fn the_spec_table_matches_the_code_table() {
        let spec = include_str!("../../../docs/spec/ipc.md");
        let rows: Vec<(i64, String, bool)> = spec
            .lines()
            .filter_map(|line| {
                let cells: Vec<&str> = line.split('|').map(str::trim).collect();
                // | code | `kind` | retryable | meaning |
                let code = cells.get(1)?.parse::<i64>().ok()?;
                let kind = cells.get(2)?.trim_matches('`').to_string();
                let retryable = match *cells.get(3)? {
                    "yes" => true,
                    "no" => false,
                    _ => return None,
                };
                Some((code, kind, retryable))
            })
            .collect();
        let table: Vec<(i64, String, bool)> = codes::ALL
            .iter()
            .map(|c| (c.code, c.kind.to_string(), c.retryable))
            .collect();
        assert_eq!(rows, table);
    }

    #[test]
    fn codes_and_kinds_are_unique() {
        let mut codes: Vec<i64> = codes::ALL.iter().map(|c| c.code).collect();
        let mut kinds: Vec<&str> = codes::ALL.iter().map(|c| c.kind).collect();
        codes.sort_unstable();
        codes.dedup();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(codes.len(), codes::ALL.len());
        assert_eq!(kinds.len(), codes::ALL.len());
    }
}
