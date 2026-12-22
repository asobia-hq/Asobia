//! Epic accounts (protocol 1.17, feature `epic_accounts`), without Qt: the methods and the
//! event as the settings page needs them (`docs/spec/legendary.md`).
//!
//! ```text
//! settings open, a load -> state(link) -> to_json -> Backend.epicState
//! events thread: epic.changed -> news() -> to_json -> Backend.epicState (the whole state)
//! Add -> legendary missing? the window asks first -> sign_in(get_tool, way) -> {} at once
//! the dialog follows signIn.state: downloading, waiting | waiting_code, reading, done,
//!     failed, cancelled
//! the browser way: the player pastes -> sign_in_code(text) -> {} or epic.code_bad
//! Sign out -> sign_out(account)
//! ```
//!
//! Two ways to sign in (protocol 1.18, feature `epic_sign_in_ways`):
//!
//! | Way | What the player sees | Phase while it waits |
//! |---|---|---|
//! | `window` | Asobia's own sign-in window with Epic's page in it | `waiting` |
//! | `browser` | Epic's page in the system browser; the code is pasted into the dialog | `waiting_code` |
//!
//! A daemon without the feature knows only the window way, and `way` is then left out of
//! the call, as a 1.17 window sent it.
//!
//! Every word it passes on is a short machine word the window translates. The account's
//! name is the daemon's plain text, cleaned here (no control characters, at most 64
//! characters); the source link is passed on only when it is legendary's own on GitHub, the
//! sign-in page only when it is a plain `https:` address.
//!
//! The pasted text is a secret for a few minutes: [`sign_in_code`] takes it by value, sends
//! it and wipes its own copy. It never reaches a log, a property of the window or an error.

use asobia_rpc::error::{codes, looks_like_method_name};
use asobia_rpc::method::NoParams;
use asobia_rpc::methods::epic::{
    EPIC_CODE_TEXT_MAX_BYTES, EpicAccountRef, EpicAccounts, EpicChangedEvent, EpicSignIn,
    EpicSignInCancel, EpicSignInCode, EpicSignInCodeParams, EpicSignInParams, EpicSignInPhase,
    EpicSignInWay, EpicSignOut, EpicState, EpicToolState,
};
use asobia_rpc::{CallError, Notification, RpcError};
use serde_json::json;

use crate::daemon_link::{Link, LinkError, supports_since};

/// The hello feature of Epic accounts.
pub const FEATURE_EPIC_ACCOUNTS: &str = "epic_accounts";
/// Their minor version (1.17).
pub const EPIC_MINOR: u32 = 16;
/// The hello feature of the two ways to sign in (the browser way and `epic.sign_in_code`).
pub const FEATURE_EPIC_SIGN_IN_WAYS: &str = "epic_sign_in_ways";
/// Their minor version (1.18).
pub const EPIC_WAYS_MINOR: u32 = 18;
/// The longest sign-in page address passed on to the window.
const MAX_BROWSER_URL: usize = 1024;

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

/// Whether the daemon also signs in through the browser with a pasted code.
pub fn can_sign_in_ways(link: &Link) -> bool {
    can_epic(link) && supports_since(link, EPIC_WAYS_MINOR, FEATURE_EPIC_SIGN_IN_WAYS)
}

/// The way the window asks for, from its word: `"browser"`, or anything else for the
/// window way (the default).
pub fn way_of(word: &str) -> EpicSignInWay {
    if word == "browser" {
        EpicSignInWay::Browser
    } else {
        EpicSignInWay::Window
    }
}

pub fn state(link: &Link) -> Result<EpicState, LinkError> {
    link.client
        .call::<EpicAccounts>(&NoParams {})
        .map_err(LinkError::Call)
}

/// Starts a sign-in: `get_tool` once the user agreed to download legendary; `account`
/// signs an account in again ("" for a new one); `way` is how the code is got. The window
/// way is sent as no `way` at all, so a 1.17 daemon takes it too.
pub fn sign_in(
    link: &Link,
    get_tool: bool,
    account: &str,
    way: EpicSignInWay,
) -> Result<(), LinkError> {
    let params = EpicSignInParams {
        get_tool,
        account: (!account.is_empty()).then(|| account.to_owned()),
        way: (way == EpicSignInWay::Browser).then_some(way),
    };
    link.client
        .call::<EpicSignIn>(&params)
        .map(|_| ())
        .map_err(LinkError::Call)
}

/// Hands what the player pasted (the code, the address it is in, or Epic's whole page) to
/// the sign-in that waits for it (`epic.sign_in_code`). Text longer than the daemon reads is
/// refused here as `epic.code_bad`, unsent. The text is wiped once sent, whatever the answer.
pub fn sign_in_code(link: &Link, text: String) -> Result<(), LinkError> {
    let mut params = EpicSignInCodeParams { text };
    let answer = if params.text.trim().is_empty() || params.text.len() > EPIC_CODE_TEXT_MAX_BYTES {
        Err(LinkError::Call(CallError::Rpc(RpcError::new(
            codes::EPIC_CODE_BAD,
        ))))
    } else {
        link.client
            .call::<EpicSignInCode>(&params)
            .map(|_| ())
            .map_err(LinkError::Call)
    };
    wipe(&mut params.text);
    answer
}

/// Overwrites a secret's bytes before it is dropped (best effort: copies made on the way,
/// such as the request's line, are not reached).
fn wipe(secret: &mut String) {
    let mut bytes = std::mem::take(secret).into_bytes();
    bytes.fill(0);
    drop(std::hint::black_box(bytes));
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

/// An older daemon can still sign in and out, but cannot associate a profile with games.
/// A malformed key must not hide another store's games.
fn library_key(account: &asobia_rpc::methods::epic::EpicAccount) -> Option<&str> {
    account.library_key.as_deref().filter(|key| {
        key.starts_with("epic-") && asobia_rpc::methods::settings::is_account_key(key)
    })
}

/// All profiles, including those that own no game known to this library. A missing
/// key makes the fallback for games without a known owner inapplicable.
pub fn library_keys(state: &EpicState) -> Vec<String> {
    state
        .accounts
        .iter()
        .take(MAX_ACCOUNTS)
        .map(|a| library_key(a).map(str::to_owned))
        .collect::<Option<_>>()
        .unwrap_or_default()
}

/// The state as the window reads it:
///
/// ```text
/// {tool: {state, version, license, source, size},
///  accounts: [{account, libraryKey, name, signedIn, games, installed}],
///  signIn: {state, account, already, error, done, browserUrl} | null}
/// ```
///
/// Counts are -1 when unknown or too large for the signed count used by Qt translations.
/// `browserUrl` is the page the browser way opens (with `waiting_code`), or "" when the
/// daemon sent none or one that is not a plain `https:` address.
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
                "libraryKey": library_key(a).unwrap_or_default(),
                "name": a.name.as_deref().map(clean_name).unwrap_or_default(),
                "signedIn": a.signed_in,
                "games": a.games.and_then(|n| i32::try_from(n).ok()).unwrap_or(-1),
                "installed": i32::try_from(a.installed).unwrap_or(-1),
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
            "browserUrl": s.browser_url.as_deref().map(browser_url).unwrap_or_default(),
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

/// The sign-in page as the window may open it: a plain `https:` address (printable ASCII,
/// no spaces, at most [`MAX_BROWSER_URL`] characters), else "".
fn browser_url(url: &str) -> String {
    let plain = url.len() <= MAX_BROWSER_URL && url.chars().all(|c| c.is_ascii_graphic());
    let host = url.strip_prefix("https://").unwrap_or_default();
    if plain && !host.is_empty() && !host.starts_with('/') {
        url.to_owned()
    } else {
        String::new()
    }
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
                library_key: Some("epic-0123456789".into()),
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
        assert_eq!(value["accounts"][0]["libraryKey"], "epic-0123456789");
        assert_eq!(library_keys(&state()), ["epic-0123456789"]);
        assert_eq!(value["accounts"][0]["games"], -1);
        assert_eq!(value["signIn"]["state"], "failed");
        assert_eq!(value["signIn"]["error"], "epic.tool_bad");
    }

    #[test]
    fn older_daemons_and_foreign_keys_cannot_offer_a_visibility_switch() {
        let mut state = state();
        for key in [
            None,
            Some("steam-0123456789"),
            Some("epic-abc"),
            Some("epic-0123456789-0123456789"),
        ] {
            state.accounts[0].library_key = key.map(str::to_owned);
            assert!(library_keys(&state).is_empty());
            let value: serde_json::Value =
                serde_json::from_str(&to_json(&state)).unwrap_or_default();
            assert_eq!(value["accounts"][0]["libraryKey"], "");
            assert_eq!(value["accounts"][0]["account"], "0123456789abcdef");
        }
    }

    #[test]
    fn a_hostile_state_is_cut_down_to_what_the_window_can_show() {
        let mut hostile = state();
        hostile.tool.source = "https://evil.example/legendary".into();
        hostile.tool.version = "<b>1</b> \n".into();
        hostile.accounts[0].name = Some("x".repeat(5000));
        hostile.accounts[0].games = Some(u32::MAX);
        hostile.accounts[0].installed = u32::MAX;
        hostile.accounts.push(EpicAccount {
            account: "has space".into(),
            library_key: None,
            name: None,
            signed_in: false,
            games: Some(1),
            installed: 0,
        });
        let value: serde_json::Value = serde_json::from_str(&to_json(&hostile)).unwrap_or_default();
        assert_eq!(value["tool"]["source"], "");
        assert_eq!(value["tool"]["version"], "");
        assert_eq!(value["accounts"][0]["games"], -1);
        assert_eq!(value["accounts"][0]["installed"], -1);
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

    /// The browser way's page reaches the window only as a plain `https:` address.
    #[test]
    fn the_sign_in_page_is_passed_on_only_as_a_plain_https_address() {
        let mut waiting = state();
        if let Some(s) = waiting.sign_in.as_mut() {
            s.state = EpicSignInPhase::WaitingCode;
            s.error = None;
            s.browser_url = Some("https://www.epicgames.com/id/login?x=1".into());
        }
        let value: serde_json::Value = serde_json::from_str(&to_json(&waiting)).unwrap_or_default();
        assert_eq!(value["signIn"]["state"], "waiting_code");
        assert_eq!(
            value["signIn"]["browserUrl"],
            "https://www.epicgames.com/id/login?x=1"
        );
        for bad in [
            "http://www.epicgames.com/id/login",
            "javascript:alert(1)",
            "file:///c:/x",
            "https://",
            "https:///path",
            "https://a b",
            "https://\u{202e}x",
        ] {
            assert_eq!(browser_url(bad), "", "{bad}");
        }
        assert_eq!(browser_url(&format!("https://x/{}", "a".repeat(2000))), "");
        // No page with the other phases: an empty word, never null.
        let value: serde_json::Value = serde_json::from_str(&to_json(&state())).unwrap_or_default();
        assert_eq!(value["signIn"]["browserUrl"], "");
    }

    #[test]
    fn only_the_word_browser_asks_for_the_browser_way() {
        assert_eq!(way_of("browser"), EpicSignInWay::Browser);
        assert_eq!(way_of("window"), EpicSignInWay::Window);
        assert_eq!(way_of(""), EpicSignInWay::Window);
        assert_eq!(way_of("Browser"), EpicSignInWay::Window);
    }

    /// A reading of the state asked before an event is older than the event: dropped.
    #[test]
    fn a_reading_older_than_an_event_is_dropped() {
        assert!(reading_is_current(3, 3));
        assert!(!reading_is_current(3, 4));
    }
}
