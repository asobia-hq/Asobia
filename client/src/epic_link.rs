//! Epic accounts (protocol 1.17, feature `epic_accounts`), without Qt: the methods and the
//! event as the settings page needs them (`docs/spec/legendary.md`).
//!
//! ```text
//! settings open, a load -> state(link) -> to_json -> Backend.epicState
//! events thread: epic.changed -> news() -> to_json -> Backend.epicState (the whole state)
//! Add -> legendary missing? the window asks first -> sign_in(get_tool) -> {} at once
//! the dialog follows signIn.state: downloading, waiting, reading, done, failed, cancelled
//! Sign out -> sign_out(account)
//! ```
//!
//! Every word it passes on is a short machine word the window translates. The account's
//! name is the daemon's plain text, cleaned here (no control characters, at most 64
//! characters); the source link is passed on only when it is legendary's own on GitHub.

use asobia_rpc::Notification;
use asobia_rpc::error::looks_like_method_name;
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::epic::{
    EpicAccountRef, EpicAccounts, EpicChangedEvent, EpicSignIn, EpicSignInCancel, EpicSignInParams,
    EpicSignInPhase, EpicSignOut, EpicState, EpicToolState,
};
use serde_json::json;

use crate::daemon_link::{Link, LinkError, supports_since};

/// The hello feature of Epic accounts.
pub const FEATURE_EPIC_ACCOUNTS: &str = "epic_accounts";
/// Their minor version (1.17).
pub const EPIC_MINOR: u32 = 16;

/// The longest name shown.
const MAX_NAME_CHARS: usize = 64;
/// The most accounts shown.
const MAX_ACCOUNTS: usize = 16;
/// The only source link passed on: legendary's own on GitHub.
const SOURCE_PREFIX: &str = "https://github.com/legendary-gl/legendary/";

/// Whether the daemon has Epic accounts.
pub fn can_epic(link: &Link) -> bool {
    supports_since(link, EPIC_MINOR, FEATURE_EPIC_ACCOUNTS)
}

pub fn state(link: &Link) -> Result<EpicState, LinkError> {
    link.client
        .call::<EpicAccounts>(&NoParams {})
        .map_err(LinkError::Call)
}

/// Starts a sign-in: `get_tool` once the user agreed to download legendary; `account`
/// signs an account in again ("" for a new one).
pub fn sign_in(link: &Link, get_tool: bool, account: &str) -> Result<(), LinkError> {
    let params = EpicSignInParams {
        get_tool,
        account: (!account.is_empty()).then(|| account.to_owned()),
        way: None,
    };
    link.client
        .call::<EpicSignIn>(&params)
        .map(|_| ())
        .map_err(LinkError::Call)
}

pub fn cancel(link: &Link) -> Result<(), LinkError> {
    link.client
        .call::<EpicSignInCancel>(&NoParams {})
        .map(|_| ())
        .map_err(LinkError::Call)
}

pub fn sign_out(link: &Link, account: &str) -> Result<(), LinkError> {
    link.client
        .call::<EpicSignOut>(&EpicAccountRef {
            account: account.to_owned(),
        })
        .map(|_| ())
        .map_err(LinkError::Call)
}

/// Whether a reading of `epic.accounts` asked when `asked` events had been applied may
/// still be shown now that `applied` have: only when no event came in between (an event
/// carries the whole state, as new as the reading or newer).
pub fn reading_is_current(asked: u64, applied: u64) -> bool {
    asked == applied
}

/// The state in one event: `epic.changed`.
pub fn news(event: &Notification) -> Option<EpicState> {
    event
        .event::<EpicChangedEvent>()?
        .ok()
        .map(|changed| changed.payload)
}

/// The state as the window reads it:
///
/// ```text
/// {tool: {state, version, license, source, size},
///  accounts: [{account, name, signedIn, games (-1: not known), installed}],
///  signIn: {state, account, already, error, done} | null}
/// ```
pub fn to_json(state: &EpicState) -> String {
    let plain =
        |s: &str| !s.is_empty() && s.len() <= 200 && s.chars().all(|c| c.is_ascii_graphic());
    let word = |w: &str| {
        if plain(w) {
            w.to_owned()
        } else {
            String::new()
        }
    };
    let tool = &state.tool;
    let tool_state = match tool.state {
        EpicToolState::Unsupported => "unsupported",
        EpicToolState::Missing => "missing",
        EpicToolState::Downloading => "downloading",
        EpicToolState::Ready => "ready",
        EpicToolState::Bad => "bad",
        EpicToolState::Unknown => "unknown",
    };
    let source = if plain(&tool.source) && tool.source.starts_with(SOURCE_PREFIX) {
        tool.source.clone()
    } else {
        String::new()
    };
    let accounts: Vec<serde_json::Value> = state
        .accounts
        .iter()
        .filter(|a| plain(&a.account))
        .take(MAX_ACCOUNTS)
        .map(|a| {
            json!({
                "account": a.account,
                "name": a.name.as_deref().map(clean_name).unwrap_or_default(),
                "signedIn": a.signed_in,
                "games": a.games.map_or(-1, i64::from),
                "installed": a.installed,
            })
        })
        .collect();
    let sign_in = state.sign_in.as_ref().map(|s| {
        let phase = match s.state {
            EpicSignInPhase::Downloading => "downloading",
            EpicSignInPhase::Waiting => "waiting",
            EpicSignInPhase::WaitingCode => "waiting_code",
            EpicSignInPhase::Reading => "reading",
            EpicSignInPhase::Done => "done",
            EpicSignInPhase::Failed => "failed",
            EpicSignInPhase::Cancelled => "cancelled",
            EpicSignInPhase::Unknown => "unknown",
        };
        let error = s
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
        json!({
            "state": phase,
            "account": s.account.as_deref().map(word).unwrap_or_default(),
            "already": s.already,
            "error": error,
            "done": s.done_bytes.unwrap_or(0),
        })
    });
    json!({
        "tool": {
            "state": tool_state,
            "version": word(&tool.version).chars().take(32).collect::<String>(),
            "license": word(&tool.license).chars().take(64).collect::<String>(),
            "source": source,
            "size": tool.size_bytes,
        },
        "accounts": accounts,
        "signIn": sign_in,
    })
    .to_string()
}

/// A name as the window shows it: no control characters and no marks that turn the
/// direction of the text (a name holding one would turn the words around it in "Sign out
/// of “%1”?"), at most [`MAX_NAME_CHARS`].
fn clean_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control() && !turns_direction(*c))
        .take(MAX_NAME_CHARS)
        .collect::<String>()
        .trim()
        .to_owned()
}

/// U+061C, U+200E, U+200F, U+202A to U+202E, U+2066 to U+2069.
fn turns_direction(c: char) -> bool {
    matches!(
        c,
        '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
    )
}

#[cfg(test)]
mod tests {
    use asobia_rpc::RpcError;
    use asobia_rpc::error::codes;
    use asobia_rpc::methods::epic::{EpicAccount, EpicSignInState, EpicTool};

    use super::*;

    fn state() -> EpicState {
        EpicState {
            tool: EpicTool {
                state: EpicToolState::Missing,
                program: "legendary".into(),
                version: "0.21.1".into(),
                license: "GPL-3.0-or-later".into(),
                source: "https://github.com/legendary-gl/legendary/tree/0.21.1".into(),
                size_bytes: 17_654_404,
            },
            accounts: vec![EpicAccount {
                account: "0123456789abcdef".into(),
                name: Some("Fake\u{7} Player".into()),
                signed_in: true,
                games: None,
                installed: 2,
            }],
            sign_in: Some(EpicSignInState {
                state: EpicSignInPhase::Failed,
                account: None,
                already: false,
                error: Some(RpcError::new(codes::EPIC_TOOL_BAD)),
                done_bytes: None,
                browser_url: None,
            }),
        }
    }

    #[test]
    fn the_window_gets_plain_words_a_clean_name_and_a_known_source() {
        let value: serde_json::Value = serde_json::from_str(&to_json(&state())).unwrap_or_default();
        assert_eq!(value["tool"]["state"], "missing");
        assert_eq!(
            value["tool"]["source"],
            "https://github.com/legendary-gl/legendary/tree/0.21.1"
        );
        assert_eq!(value["accounts"][0]["name"], "Fake Player");
        assert_eq!(value["accounts"][0]["games"], -1);
        assert_eq!(value["signIn"]["state"], "failed");
        assert_eq!(value["signIn"]["error"], "epic.tool_bad");
    }

    #[test]
    fn a_hostile_state_is_cut_down_to_what_the_window_can_show() {
        let mut hostile = state();
        hostile.tool.source = "https://evil.example/legendary".into();
        hostile.tool.version = "<b>1</b> \n".into();
        hostile.accounts[0].name = Some("x".repeat(5000));
        hostile.accounts.push(EpicAccount {
            account: "has space".into(),
            name: None,
            signed_in: false,
            games: Some(1),
            installed: 0,
        });
        let value: serde_json::Value = serde_json::from_str(&to_json(&hostile)).unwrap_or_default();
        assert_eq!(value["tool"]["source"], "");
        assert_eq!(value["tool"]["version"], "");
        assert_eq!(
            value["accounts"][0]["name"]
                .as_str()
                .map(|n| n.chars().count()),
            Some(64)
        );
        assert_eq!(value["accounts"].as_array().map(Vec::len), Some(1));
    }

    /// A mark that turns the direction of the text (the hostile fake daemon's name holds
    /// U+202E) never reaches the window.
    #[test]
    fn a_name_turns_no_text_around() {
        let mut turned = state();
        turned.accounts[0].name = Some("Evil\u{202e}reyalP\u{2066}x".into());
        let value: serde_json::Value = serde_json::from_str(&to_json(&turned)).unwrap_or_default();
        assert_eq!(value["accounts"][0]["name"], "EvilreyalPx");
    }

    /// A reading of the state asked before an event is older than the event: dropped.
    #[test]
    fn a_reading_older_than_an_event_is_dropped() {
        assert!(reading_is_current(3, 3));
        assert!(!reading_is_current(3, 4));
    }
}
