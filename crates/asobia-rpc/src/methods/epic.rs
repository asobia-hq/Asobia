//! Epic accounts (protocol 1.17, feature `epic_accounts`): signing Epic accounts in and out
//! through legendary, the program Asobia downloads Epic games with (`docs/spec/legendary.md`).
//!
//! ```text
//! epic.accounts {}                          -> EpicState
//! epic.sign_in {get_tool?, account?, way?}  -> {} at once; the steps come as epic.changed:
//!     (downloading: legendary, once, after the user said yes)
//!     -> way "window" (default): waiting (Asobia's sign-in window is open)
//!        way "browser" (1.18):   waiting_code (browser_url: the page the window opens
//!                                in the system browser; the player pastes the code back)
//!     -> reading -> done | failed | cancelled
//! epic.sign_in_code {text}                  -> {} (1.18, only in waiting_code)
//! epic.sign_in_cancel {}                    -> {}
//! epic.sign_out {account}                   -> {}
//! epic.changed  EpicState, at every change
//! ```
//!
//! Two ways to get the sign-in code (1.18, feature `epic_sign_in_ways`):
//!
//! | Way | Who shows Epic's page | How the code reaches legendary |
//! |---|---|---|
//! | `window` | Asobia's own sign-in window (`asobia-signin`, not named after a store) | the window catches it from Epic's redirect |
//! | `browser` | the system browser, at `browser_url` | the player pastes it (or the whole page) with `epic.sign_in_code` |
//!
//! Either way the code passes through the daemon's memory only, then legendary's
//! `auth --code`; it never reaches a log, a file, the window's state or an error, and
//! [`EpicSignInCodeParams`] never prints it. Tokens never pass through Asobia at all.

use serde::{Deserialize, Serialize};

use crate::error::RpcError;
use crate::method::{Event, Method, NoParams, NoResult};

/// What Asobia knows of Epic accounts now.
pub struct EpicAccounts;

impl Method for EpicAccounts {
    const NAME: &'static str = "epic.accounts";
    type Params = NoParams;
    type Result = EpicState;
}

/// Starts a sign-in. Refused at once: `epic.unsupported` (no legendary for this system),
/// `epic.tool_missing` (legendary is not downloaded and `get_tool` is not set: the window
/// asks the user first), `epic.network_off`, `epic.busy` (a sign-in is on its way),
/// `epic.too_many`, `epic.unknown_account`, `rpc.invalid_params` (a `way` this daemon does
/// not know). (1.18) `epic.window_unavailable` comes at once or in `epic.changed` when the
/// window way cannot open its window: the window offers the browser way.
pub struct EpicSignIn;

impl Method for EpicSignIn {
    const NAME: &'static str = "epic.sign_in";
    type Params = EpicSignInParams;
    type Result = NoResult;
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicSignInParams {
    /// The user agreed to download legendary (the window showed its name, version, licence
    /// and source first).
    #[serde(default, skip_serializing_if = "is_false")]
    pub get_tool: bool,
    /// An account whose sign-in went, to sign in again; missing: a new account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// (1.18) How the code is got; missing: [`EpicSignInWay::Window`], as in 1.17.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub way: Option<EpicSignInWay>,
}

impl EpicSignInParams {
    /// The way asked for, missing read as the default.
    pub fn way(&self) -> EpicSignInWay {
        self.way.unwrap_or_default()
    }
}

/// (1.18) How a sign-in gets its code. A request, so there is no `unknown`: a way the
/// daemon does not know is refused (`rpc.invalid_params`) rather than guessed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpicSignInWay {
    /// Asobia's own sign-in window shows Epic's page and catches the code itself.
    #[default]
    Window,
    /// The system browser shows Epic's page (`browser_url`); the player pastes the code.
    Browser,
}

/// (1.18) The code (or the page it is on) the player pasted, for the sign-in that waits in
/// `waiting_code`. `{}`: a code was found and handed to legendary; what legendary makes of
/// it comes as `epic.changed` (`reading`, then `done` or `failed`). Refused at once:
/// `epic.not_waiting` (no sign-in waits for a code: none runs, it is in another phase, or
/// it goes the window way), `epic.code_bad` (no code in the text, or the text is longer than
/// [`EPIC_CODE_TEXT_MAX_BYTES`]; the sign-in keeps waiting, the player may paste again).
pub struct EpicSignInCode;

impl Method for EpicSignInCode {
    const NAME: &'static str = "epic.sign_in_code";
    type Params = EpicSignInCodeParams;
    type Result = NoResult;
}

/// The most `epic.sign_in_code` reads: a code, a redirect URL or Epic's JSON page fit with
/// room to spare. Longer text is `epic.code_bad`, unread.
pub const EPIC_CODE_TEXT_MAX_BYTES: usize = 4 * 1024;

/// What the player pasted: Epic's code alone, the URL it is in, or the whole JSON page.
/// It is a secret for a few minutes: `Debug` shows only its length, nothing logs it, and the
/// daemon drops it once legendary has it.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicSignInCodeParams {
    pub text: String,
}

/// Never prints the text (it may reach a log through `{:?}`).
impl std::fmt::Debug for EpicSignInCodeParams {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EpicSignInCodeParams")
            .field("text", &format_args!("<hidden, {} bytes>", self.text.len()))
            .finish()
    }
}

/// Cancels the sign-in on its way (Asobia's sign-in window closes, or the wait for a pasted
/// code ends). Nothing to cancel: `{}`.
pub struct EpicSignInCancel;

impl Method for EpicSignInCancel {
    const NAME: &'static str = "epic.sign_in_cancel";
    type Params = NoParams;
    type Result = NoResult;
}

/// Signs an account out. Refused: `epic.unknown_account`, `epic.account_busy` (a download
/// of its games runs).
pub struct EpicSignOut;

impl Method for EpicSignOut {
    const NAME: &'static str = "epic.sign_out";
    type Params = EpicAccountRef;
    type Result = NoResult;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicAccountRef {
    pub account: String,
}

/// The accounts or the sign-in changed.
pub struct EpicChangedEvent;

impl Event for EpicChangedEvent {
    const NAME: &'static str = "epic.changed";
    type Payload = EpicState;
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpicState {
    pub tool: EpicTool,
    /// Oldest first.
    pub accounts: Vec<EpicAccount>,
    /// The last sign-in, while the daemon runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<EpicSignInState>,
}

/// legendary, as the window names it before the user agrees to download it and in
/// "About".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicTool {
    pub state: EpicToolState,
    /// `legendary`.
    pub program: String,
    pub version: String,
    /// SPDX.
    pub license: String,
    /// The source of exactly this version.
    pub source: String,
    /// The download's size; 0 when nothing is pinned.
    #[serde(default)]
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpicToolState {
    /// Nothing is pinned for this system: Epic games are not downloaded here yet.
    Unsupported,
    /// Not downloaded yet.
    Missing,
    /// Being downloaded.
    Downloading,
    Ready,
    /// The file is not the pinned one: it never runs; a sign-in downloads it again.
    Bad,
    #[serde(other)]
    Unknown,
}

/// One account. The name is personal: the window shows it, nothing else keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EpicAccount {
    /// Asobia's own key of the account (`epic.sign_out`), never Epic's id.
    pub account: String,
    /// Opaque `GameAccount::key` used for library visibility. Absent on older daemons.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub library_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// legendary holds a sign-in for it. A signed-out account stays listed while games it
    /// installed are on the disk.
    pub signed_in: bool,
    /// Games it owns, as the last listing said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub games: Option<u32>,
    /// Games Asobia installed through it.
    #[serde(default)]
    pub installed: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EpicSignInState {
    pub state: EpicSignInPhase,
    /// With `done`: the account (the one it was, when it was there already).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// With `done`: the account was there already.
    #[serde(default, skip_serializing_if = "is_false")]
    pub already: bool,
    /// With `failed`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<RpcError>,
    /// While `downloading`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub done_bytes: Option<u64>,
    /// (1.18) With `waiting_code`: Epic's sign-in page, which the window opens in the
    /// system browser when the player presses its button. A public page, no secret in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpicSignInPhase {
    /// legendary is being downloaded.
    Downloading,
    /// Asobia's sign-in window is open (1.17: legendary's own window).
    Waiting,
    /// (1.18) The browser way: the sign-in waits for the player to paste the code
    /// (`epic.sign_in_code`); `browser_url` names the page. A window older than 1.18 reads
    /// it as `unknown`, but only a 1.18 window asks for this way.
    WaitingCode,
    /// Signed in; the account's name and games are read.
    Reading,
    Done,
    Failed,
    Cancelled,
    #[serde(other)]
    Unknown,
}

impl EpicSignInPhase {
    /// Over: nothing changes it again.
    pub fn is_final(self) -> bool {
        matches!(
            self,
            Self::Done | Self::Failed | Self::Cancelled | Self::Unknown
        )
    }
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_words_read_as_unknown_and_defaults_stay_off_the_wire() {
        let state: EpicState = serde_json::from_str(
            r#"{"tool":{"state":"patched","program":"legendary","version":"1","license":"x","source":"y"},
                "accounts":[{"account":"k","signed_in":true}],
                "sign_in":{"state":"thinking"}}"#,
        )
        .unwrap();
        assert_eq!(state.tool.state, EpicToolState::Unknown);
        assert_eq!(state.accounts[0].installed, 0);
        assert_eq!(
            state.sign_in.map(|s| s.state),
            Some(EpicSignInPhase::Unknown)
        );
        assert_eq!(
            serde_json::to_string(&EpicSignInParams::default()).unwrap(),
            "{}"
        );
        assert!(EpicSignInPhase::Cancelled.is_final() && !EpicSignInPhase::Waiting.is_final());
        assert!(!EpicSignInPhase::WaitingCode.is_final());
    }

    #[test]
    fn the_way_defaults_to_the_window_and_an_unknown_way_is_refused() {
        let old: EpicSignInParams = serde_json::from_str(r#"{"get_tool":true}"#).unwrap();
        assert_eq!(old.way, None);
        assert_eq!(old.way(), EpicSignInWay::Window);
        let browser: EpicSignInParams = serde_json::from_str(r#"{"way":"browser"}"#).unwrap();
        assert_eq!(browser.way(), EpicSignInWay::Browser);
        assert_eq!(
            serde_json::to_string(&browser).unwrap(),
            r#"{"way":"browser"}"#
        );
        let window = EpicSignInParams {
            way: Some(EpicSignInWay::Window),
            ..EpicSignInParams::default()
        };
        assert_eq!(
            serde_json::to_string(&window).unwrap(),
            r#"{"way":"window"}"#
        );
        // A request is never guessed: a way the daemon does not know fails to read, so the
        // router answers `rpc.invalid_params`.
        assert!(serde_json::from_str::<EpicSignInParams>(r#"{"way":"carrier_pigeon"}"#).is_err());
        assert!(serde_json::from_str::<EpicSignInParams>(r#"{"way":"Browser"}"#).is_err());
    }

    #[test]
    fn waiting_for_a_code_carries_the_browser_page_and_nothing_else_does() {
        let waiting: EpicSignInState = serde_json::from_str(
            r#"{"state":"waiting_code","browser_url":"https://www.epicgames.com/id/login"}"#,
        )
        .unwrap();
        assert_eq!(waiting.state, EpicSignInPhase::WaitingCode);
        assert_eq!(
            waiting.browser_url.as_deref(),
            Some("https://www.epicgames.com/id/login")
        );
        let back = serde_json::to_value(&waiting).unwrap();
        assert_eq!(back["state"], "waiting_code");
        let reading = EpicSignInState {
            state: EpicSignInPhase::Reading,
            account: None,
            already: false,
            error: None,
            done_bytes: None,
            browser_url: None,
        };
        assert_eq!(
            serde_json::to_string(&reading).unwrap(),
            r#"{"state":"reading"}"#
        );
    }

    #[test]
    fn a_pasted_code_reads_and_writes_but_never_prints() {
        let secret = "0123456789abcdef0123456789abcdef";
        let params: EpicSignInCodeParams =
            serde_json::from_str(&format!(r#"{{"text":"{secret}"}}"#)).unwrap();
        assert_eq!(params.text, secret);
        assert_eq!(
            serde_json::to_string(&params).unwrap(),
            format!(r#"{{"text":"{secret}"}}"#)
        );
        let debug = format!("{params:?}");
        assert!(!debug.contains(secret), "{debug}");
        assert!(!debug.contains("0123"), "{debug}");
        assert_eq!(debug, "EpicSignInCodeParams { text: <hidden, 32 bytes> }");
        let pretty = format!("{params:#?}");
        assert!(!pretty.contains("0123"), "{pretty}");
        assert_eq!(EpicSignInCode::NAME, "epic.sign_in_code");
        assert_eq!(EPIC_CODE_TEXT_MAX_BYTES, 4096);
    }

    #[test]
    fn the_router_refuses_odd_params_without_echoing_them() {
        use crate::router::{CallContext, Router};
        let router = Router::new()
            .method::<EpicSignIn, _>(|_, _| Ok(NoResult {}))
            .method::<EpicSignInCode, _>(|_, _| Ok(NoResult {}));
        let call = |method: &str, params: serde_json::Value| {
            let serde_json::Value::Object(params) = params else {
                panic!("params must be an object")
            };
            router.handle(method, params, &CallContext::detached())
        };
        let err = call("epic.sign_in", serde_json::json!({"way": "fax"})).unwrap_err();
        assert_eq!(err.kind, "rpc.invalid_params");
        // A paste of the wrong shape: the answer names the kind and nothing of the text.
        let secret = "fedcba9876543210fedcba9876543210";
        let err = call("epic.sign_in_code", serde_json::json!({"text": [secret]})).unwrap_err();
        assert_eq!(err.kind, "rpc.invalid_params");
        let wire = serde_json::to_string(&err).unwrap();
        assert!(!wire.contains("fedcba"), "{wire}");
        assert!(!format!("{err:?}").contains("fedcba"));
        assert!(call("epic.sign_in_code", serde_json::json!({"text": secret})).is_ok());
    }
}
