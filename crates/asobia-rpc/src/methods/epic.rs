//! Epic accounts (protocol 1.16, feature `epic_accounts`): signing Epic accounts in and out
//! through legendary, the program Asobia downloads Epic games with (`docs/spec/legendary.md`).
//!
//! ```text
//! epic.accounts {}                          -> EpicState
//! epic.sign_in {get_tool?, account?}        -> {} at once; the steps come as epic.changed:
//!     (downloading: legendary, once, after the user said yes) -> waiting (legendary's own
//!     sign-in window is open) -> reading -> done | failed | cancelled
//! epic.sign_in_cancel {}                    -> {}
//! epic.sign_out {account}                   -> {}
//! epic.changed  EpicState, at every change
//! ```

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
/// `epic.too_many`, `epic.unknown_account`.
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
}

/// Cancels the sign-in on its way (legendary's window closes). Nothing to cancel: `{}`.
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
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EpicSignInPhase {
    /// legendary is being downloaded.
    Downloading,
    /// legendary's sign-in window is open.
    Waiting,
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
    }
}
