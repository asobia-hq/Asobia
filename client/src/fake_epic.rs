//! Epic accounts in the fake daemon (protocol 1.17, feature `epic_accounts`; 1.18, feature
//! `epic_sign_in_ways`): a made-up legendary that is "downloaded" and "signs in" in a few
//! made-up steps, without any program, window, browser or network.
//!
//! - legendary starts `missing`: Add asks the user first, then `epic.sign_in {get_tool}`
//!   "downloads" it (`downloading` in four steps), then the way asked for, `reading`, `done`.
//!   Each new account gets the next made-up name ("Fake Player", "Second Player", ...), 12
//!   games and none installed.
//!
//! | Way | What the fake does |
//! |---|---|
//! | `window` (the default) | `waiting` (as if Asobia's sign-in window were open) for three steps, then on |
//! | `browser` | `waiting_code` with [`FAKE_BROWSER_URL`] until `epic.sign_in_code` brings [`FAKE_CODE`] (alone, in a `code=` address or as the `authorizationCode` of a JSON page); any other text is `epic.code_bad` and it keeps waiting |
//!
//! - The window "cannot open" while the smoke test says so ([`set_window_available`]): the
//!   window way is refused at once with `epic.window_unavailable`, or, after a download of
//!   legendary, ends `failed` with it.
//! - `epic.sign_in_cancel` while it waits: `cancelled`.
//! - The `fail` mode: the first sign-in fails (`epic.sign_in_failed`); the next works.
//! - The `hostile` mode: an account is there already, signed out, with a 5000-character
//!   name full of markup and control characters, and the tool's source is another site.
//! - `epic.sign_out` drops the account.
//!
//! `ASOBIA_FAKE_EPIC_STEP_MS` sets the length of one step (default 400 ms; the smoke test's
//! own).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use asobia_rpc::error::codes;
use asobia_rpc::method::{NoParams, NoResult};
use asobia_rpc::methods::epic::{
    EPIC_CODE_TEXT_MAX_BYTES, EpicAccount, EpicAccountRef, EpicAccounts, EpicChangedEvent,
    EpicSignIn, EpicSignInCancel, EpicSignInCode, EpicSignInCodeParams, EpicSignInParams,
    EpicSignInPhase, EpicSignInState, EpicSignInWay, EpicSignOut, EpicState, EpicTool,
    EpicToolState,
};
use asobia_rpc::{EventBus, Router, RpcError};

use crate::fake_daemon::Mode;

/// The names new accounts get, in turn.
const NAMES: [&str; 3] = ["Fake Player", "Second Player", "Third Player"];

/// The made-up size of legendary.
const TOOL_BYTES: u64 = 17_654_404;

/// The page the browser way "opens": a name that never resolves (`.invalid`), so nothing is
/// ever reached even if a window opened it.
pub const FAKE_BROWSER_URL: &str = "https://example.invalid/sign-in";

/// The only code the fake takes: 32 hex digits, the shape of Epic's.
pub const FAKE_CODE: &str = "fa4ec0defa4ec0defa4ec0defa4ec0de";

/// How long the browser way waits for a code before it gives up, as the daemon's limit.
const CODE_WAIT: Duration = Duration::from_secs(10 * 60);

/// Whether the fake sign-in window can open (the smoke test turns it off and on again).
static WINDOW_AVAILABLE: AtomicBool = AtomicBool::new(true);

/// Lets the window way work (`true`, the default) or fail with `epic.window_unavailable`.
pub fn set_window_available(available: bool) {
    WINDOW_AVAILABLE.store(available, Ordering::Release);
}

fn window_available() -> bool {
    WINDOW_AVAILABLE.load(Ordering::Acquire)
}

/// Whether `text` holds [`FAKE_CODE`] the ways a player may paste it: the code alone, an
/// address with `code=<code>`, or Epic's JSON page with `"authorizationCode": "<code>"`.
fn holds_fake_code(text: &str) -> bool {
    let text = text.trim();
    if text == FAKE_CODE {
        return true;
    }
    if let Ok(serde_json::Value::Object(page)) = serde_json::from_str(text) {
        return page.get("authorizationCode").and_then(|c| c.as_str()) == Some(FAKE_CODE);
    }
    text.starts_with("https://")
        && text
            .split(['?', '&'])
            .any(|part| part.strip_prefix("code=") == Some(FAKE_CODE))
}

fn step() -> Duration {
    let ms = std::env::var("ASOBIA_FAKE_EPIC_STEP_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(400);
    Duration::from_millis(ms.min(5_000))
}

struct Inner {
    tool: EpicToolState,
    accounts: Vec<EpicAccount>,
    sign_in: Option<EpicSignInState>,
    running: bool,
    cancel: Arc<AtomicBool>,
    /// The browser way's code came (set by `epic.sign_in_code`, read by the sign-in's thread).
    code_given: Arc<AtomicBool>,
    made: usize,
    failed_once: bool,
}

/// The fake daemon's Epic accounts.
pub struct FakeEpic {
    mode: Mode,
    inner: Mutex<Inner>,
    events: OnceLock<EventBus>,
}

impl FakeEpic {
    pub fn new(mode: Mode) -> Arc<Self> {
        let accounts = if mode == Mode::Hostile {
            vec![EpicAccount {
                account: "00000000000000ff".into(),
                library_key: Some("epic-00000000ff".into()),
                name: Some(format!("<b>Evil</b>\u{0007}\u{202e}{}", "x".repeat(5000))),
                signed_in: false,
                games: Some(u32::MAX),
                installed: u32::MAX,
            }]
        } else {
            Vec::new()
        };
        Arc::new(Self {
            mode,
            inner: Mutex::new(Inner {
                tool: EpicToolState::Missing,
                accounts,
                sign_in: None,
                running: false,
                cancel: Arc::new(AtomicBool::new(false)),
                code_given: Arc::new(AtomicBool::new(false)),
                made: 0,
                failed_once: false,
            }),
            events: OnceLock::new(),
        })
    }

    pub fn set_events(&self, events: EventBus) {
        let _ = self.events.set(events);
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn state(&self) -> EpicState {
        let inner = self.inner();
        EpicState {
            tool: EpicTool {
                state: inner.tool,
                program: "legendary".into(),
                version: "0.21.1".into(),
                license: "GPL-3.0-or-later".into(),
                source: if self.mode == Mode::Hostile {
                    "https://evil.example/legendary".into()
                } else {
                    "https://github.com/legendary-gl/legendary/tree/0.21.1".into()
                },
                size_bytes: TOOL_BYTES,
            },
            accounts: inner.accounts.clone(),
            sign_in: inner.sign_in.clone(),
        }
    }

    fn emit(&self) {
        if let Some(bus) = self.events.get() {
            let _ = bus.emit::<EpicChangedEvent>(self.state());
        }
    }

    fn set(&self, phase: EpicSignInPhase, done: Option<u64>) {
        self.inner().sign_in = Some(view(phase, done));
        self.emit();
    }

    /// The phase that waits for the player: Asobia's window open, or the code from the
    /// browser (with the page to open).
    fn wait_for_player(&self, way: EpicSignInWay) {
        self.inner().sign_in = Some(match way {
            EpicSignInWay::Window => view(EpicSignInPhase::Waiting, None),
            EpicSignInWay::Browser => EpicSignInState {
                browser_url: Some(FAKE_BROWSER_URL.to_owned()),
                ..view(EpicSignInPhase::WaitingCode, None)
            },
        });
        self.emit();
    }

    fn sign_in(self: &Arc<Self>, params: &EpicSignInParams) -> Result<(), RpcError> {
        let again = params.account.clone();
        let way = params.way();
        let (cancel, code_given, download) = {
            let mut inner = self.inner();
            if let Some(key) = &again
                && !inner.accounts.iter().any(|a| &a.account == key)
            {
                return Err(RpcError::new(codes::EPIC_UNKNOWN_ACCOUNT));
            }
            let download = inner.tool != EpicToolState::Ready;
            if download && !params.get_tool {
                return Err(RpcError::new(codes::EPIC_TOOL_MISSING));
            }
            if inner.running {
                return Err(RpcError::new(codes::EPIC_BUSY));
            }
            // With legendary here the window's absence is known at once.
            if way == EpicSignInWay::Window && !download && !window_available() {
                return Err(RpcError::new(codes::EPIC_WINDOW_UNAVAILABLE));
            }
            inner.running = true;
            inner.cancel = Arc::new(AtomicBool::new(false));
            inner.code_given = Arc::new(AtomicBool::new(false));
            if download {
                inner.tool = EpicToolState::Downloading;
            }
            (
                Arc::clone(&inner.cancel),
                Arc::clone(&inner.code_given),
                download,
            )
        };
        if download {
            self.set(EpicSignInPhase::Downloading, Some(0));
        } else {
            self.wait_for_player(way);
        }
        let me = Arc::clone(self);
        std::thread::Builder::new()
            .name("fake epic sign-in".into())
            .spawn(move || me.run(again, way, download, &cancel, &code_given))
            .map(|_| ())
            .map_err(|_| RpcError::internal())
    }

    fn run(
        &self,
        again: Option<String>,
        way: EpicSignInWay,
        download: bool,
        cancel: &AtomicBool,
        code_given: &AtomicBool,
    ) {
        let stopped = |d: Duration| {
            let until = std::time::Instant::now() + d;
            while std::time::Instant::now() < until {
                if cancel.load(Ordering::Acquire) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            cancel.load(Ordering::Acquire)
        };
        if download {
            for quarter in 1..=4u64 {
                if stopped(step() / 2) {
                    self.inner().tool = EpicToolState::Missing;
                    return self.end(view(EpicSignInPhase::Cancelled, None));
                }
                self.set(EpicSignInPhase::Downloading, Some(TOOL_BYTES * quarter / 4));
            }
            self.inner().tool = EpicToolState::Ready;
            if way == EpicSignInWay::Window && !window_available() {
                return self.end(EpicSignInState {
                    error: Some(RpcError::new(codes::EPIC_WINDOW_UNAVAILABLE)),
                    ..view(EpicSignInPhase::Failed, None)
                });
            }
            self.wait_for_player(way);
        }
        match way {
            EpicSignInWay::Window => {
                if stopped(step() * 3) {
                    return self.end(view(EpicSignInPhase::Cancelled, None));
                }
            }
            EpicSignInWay::Browser => {
                let until = std::time::Instant::now() + CODE_WAIT;
                while !code_given.load(Ordering::Acquire) {
                    if std::time::Instant::now() > until {
                        return self.end(EpicSignInState {
                            error: Some(RpcError::new(codes::EPIC_SIGN_IN_FAILED)),
                            ..view(EpicSignInPhase::Failed, None)
                        });
                    }
                    if stopped(Duration::from_millis(50)) {
                        return self.end(view(EpicSignInPhase::Cancelled, None));
                    }
                }
            }
        }
        let fail = {
            let mut inner = self.inner();
            let fail = self.mode == Mode::Fail && !inner.failed_once;
            inner.failed_once |= fail;
            fail
        };
        if fail {
            return self.end(EpicSignInState {
                error: Some(RpcError::new(codes::EPIC_SIGN_IN_FAILED)),
                ..view(EpicSignInPhase::Failed, None)
            });
        }
        self.set(EpicSignInPhase::Reading, None);
        if stopped(step()) {
            return self.end(view(EpicSignInPhase::Cancelled, None));
        }
        let key = {
            let mut inner = self.inner();
            match again {
                Some(key) => {
                    if let Some(a) = inner.accounts.iter_mut().find(|a| a.account == key) {
                        a.signed_in = true;
                    }
                    key
                }
                None => {
                    let n = inner.made;
                    inner.made += 1;
                    let key = format!("{:016x}", 0xabc0 + n);
                    inner.accounts.push(EpicAccount {
                        account: key.clone(),
                        library_key: Some(format!("epic-{:010x}", 0xabc0 + n)),
                        name: Some(NAMES[n % NAMES.len()].to_owned()),
                        signed_in: true,
                        games: Some(12),
                        installed: 0,
                    });
                    key
                }
            }
        };
        self.end(EpicSignInState {
            account: Some(key),
            ..view(EpicSignInPhase::Done, None)
        });
    }

    fn end(&self, state: EpicSignInState) {
        {
            let mut inner = self.inner();
            inner.sign_in = Some(state);
            inner.running = false;
            if inner.tool == EpicToolState::Downloading {
                inner.tool = EpicToolState::Missing;
            }
        }
        self.emit();
    }

    /// `epic.sign_in_code`: takes [`FAKE_CODE`] for the sign-in that waits in
    /// `waiting_code`. The text is only compared, never kept.
    fn sign_in_code(&self, text: &str) -> Result<(), RpcError> {
        if text.len() > EPIC_CODE_TEXT_MAX_BYTES {
            return Err(RpcError::new(codes::EPIC_CODE_BAD));
        }
        let code_given = {
            let inner = self.inner();
            let waits = inner.running
                && inner
                    .sign_in
                    .as_ref()
                    .is_some_and(|s| s.state == EpicSignInPhase::WaitingCode);
            if !waits {
                return Err(RpcError::new(codes::EPIC_NOT_WAITING));
            }
            Arc::clone(&inner.code_given)
        };
        if !holds_fake_code(text) {
            return Err(RpcError::new(codes::EPIC_CODE_BAD));
        }
        code_given.store(true, Ordering::Release);
        Ok(())
    }

    fn sign_out(&self, account: &str) -> Result<(), RpcError> {
        {
            let mut inner = self.inner();
            let before = inner.accounts.len();
            inner.accounts.retain(|a| a.account != account);
            if inner.accounts.len() == before {
                return Err(RpcError::new(codes::EPIC_UNKNOWN_ACCOUNT));
            }
        }
        self.emit();
        Ok(())
    }
}

fn view(state: EpicSignInPhase, done: Option<u64>) -> EpicSignInState {
    EpicSignInState {
        state,
        account: None,
        already: false,
        error: None,
        done_bytes: done,
        browser_url: None,
    }
}

/// The `epic_accounts` methods over `epic`.
pub fn methods(router: Router, epic: Arc<FakeEpic>) -> Router {
    let (getter, signer, coder, canceller, leaver) = (
        Arc::clone(&epic),
        Arc::clone(&epic),
        Arc::clone(&epic),
        Arc::clone(&epic),
        epic,
    );
    router
        .method::<EpicAccounts, _>(move |_: NoParams, _| Ok(getter.state()))
        .method::<EpicSignIn, _>(move |params: EpicSignInParams, _| {
            signer.sign_in(&params).map(|()| NoResult {})
        })
        .method::<EpicSignInCode, _>(move |params: EpicSignInCodeParams, _| {
            coder.sign_in_code(&params.text).map(|()| NoResult {})
        })
        .method::<EpicSignInCancel, _>(move |_: NoParams, _| {
            canceller.inner().cancel.store(true, Ordering::Release);
            Ok(NoResult {})
        })
        .method::<EpicSignOut, _>(move |params: EpicAccountRef, _| {
            leaver.sign_out(&params.account).map(|()| NoResult {})
        })
}

#[cfg(test)]
mod tests {
    use asobia_rpc::{Client, Limits, Server, ServerInfo, loopback};

    use super::*;

    fn client(mode: Mode) -> (Client, asobia_rpc::EventStream) {
        let (daemon_side, window_side) = loopback(Limits::default());
        let epic = FakeEpic::new(mode);
        let server = Server::new(
            methods(Router::new(), Arc::clone(&epic)),
            ServerInfo {
                name: "fake".into(),
                version: "0".into(),
                features: vec!["epic_accounts".into(), "epic_sign_in_ways".into()],
            },
        );
        epic.set_events(server.events());
        let connection = server.connection(daemon_side);
        std::thread::spawn(move || connection.run());
        let (client, events) = Client::new(window_side).unwrap_or_else(|e| panic!("{e:?}"));
        client
            .hello("test", "0")
            .unwrap_or_else(|e| panic!("{e:?}"));
        (client, events)
    }

    fn end(events: &asobia_rpc::EventStream) -> EpicState {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            assert!(std::time::Instant::now() < deadline, "no end");
            let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let Some(Ok(changed)) = event.event::<EpicChangedEvent>() else {
                continue;
            };
            if changed
                .payload
                .sign_in
                .as_ref()
                .is_some_and(|s| s.state.is_final())
            {
                return changed.payload;
            }
        }
    }

    #[test]
    fn a_sign_in_downloads_legendary_first_then_adds_an_account() {
        let (client, events) = client(Mode::Normal);
        let missing = client.call::<EpicSignIn>(&EpicSignInParams::default());
        assert!(missing.is_err());
        client
            .call::<EpicSignIn>(&EpicSignInParams {
                get_tool: true,
                account: None,
                way: None,
            })
            .unwrap_or_else(|e| panic!("{e:?}"));
        let state = end(&events);
        assert_eq!(state.tool.state, EpicToolState::Ready);
        assert_eq!(state.accounts.len(), 1);
        assert_eq!(state.accounts[0].name.as_deref(), Some("Fake Player"));
        let key = state.accounts[0].account.clone();
        client
            .call::<EpicSignOut>(&EpicAccountRef { account: key })
            .unwrap_or_else(|e| panic!("{e:?}"));
        let after = client
            .call::<EpicAccounts>(&NoParams {})
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert!(after.accounts.is_empty());

        // The window that cannot open (one test only: the switch is the process's): with
        // legendary here the window way is refused at once, the browser way still starts.
        set_window_available(false);
        let refused = client.call::<EpicSignIn>(&EpicSignInParams::default());
        set_window_available(true);
        assert!(
            matches!(&refused, Err(asobia_rpc::CallError::Rpc(e)) if e.kind == "epic.window_unavailable"),
            "{refused:?}"
        );
    }

    fn waiting_code(events: &asobia_rpc::EventStream) -> EpicSignInState {
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        loop {
            assert!(std::time::Instant::now() < deadline, "no waiting_code");
            let Ok(event) = events.recv_timeout(Duration::from_millis(50)) else {
                continue;
            };
            let Some(Ok(changed)) = event.event::<EpicChangedEvent>() else {
                continue;
            };
            if let Some(s) = changed.payload.sign_in
                && s.state == EpicSignInPhase::WaitingCode
            {
                return s;
            }
        }
    }

    fn code(client: &Client, text: &str) -> Result<NoResult, asobia_rpc::CallError> {
        client.call::<EpicSignInCode>(&EpicSignInCodeParams { text: text.into() })
    }

    fn kind(answer: Result<NoResult, asobia_rpc::CallError>) -> String {
        match answer {
            Err(asobia_rpc::CallError::Rpc(e)) => e.kind,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn the_browser_way_waits_for_the_code_and_takes_it_from_a_pasted_page() {
        let (client, events) = client(Mode::Normal);
        assert_eq!(kind(code(&client, FAKE_CODE)), "epic.not_waiting");
        client
            .call::<EpicSignIn>(&EpicSignInParams {
                get_tool: true,
                account: None,
                way: Some(EpicSignInWay::Browser),
            })
            .unwrap_or_else(|e| panic!("{e:?}"));
        let waiting = waiting_code(&events);
        assert_eq!(waiting.browser_url.as_deref(), Some(FAKE_BROWSER_URL));
        // Wrong pastes are refused and the sign-in keeps waiting.
        assert_eq!(kind(code(&client, "hello")), "epic.code_bad");
        assert_eq!(
            kind(code(&client, &"a".repeat(EPIC_CODE_TEXT_MAX_BYTES + 1))),
            "epic.code_bad"
        );
        assert_eq!(
            kind(code(&client, r#"{"authorizationCode":"0000"}"#)),
            "epic.code_bad"
        );
        let still = client
            .call::<EpicAccounts>(&NoParams {})
            .unwrap_or_else(|e| panic!("{e:?}"));
        assert_eq!(
            still.sign_in.map(|s| s.state),
            Some(EpicSignInPhase::WaitingCode)
        );
        // Epic's whole page, as copied from the browser.
        let page = format!(
            r#"{{"warning":"Do not share this code","redirectUrl":"https://localhost/launcher/authorized?code={FAKE_CODE}","authorizationCode":"{FAKE_CODE}","sid":null}}"#
        );
        code(&client, &page).unwrap_or_else(|e| panic!("{e:?}"));
        let state = end(&events);
        assert_eq!(
            state.sign_in.as_ref().map(|s| s.state),
            Some(EpicSignInPhase::Done)
        );
        assert_eq!(state.accounts.len(), 1);
    }

    #[test]
    fn the_code_is_found_alone_in_an_address_or_in_a_page() {
        assert!(holds_fake_code(&format!("  {FAKE_CODE}\n")));
        assert!(holds_fake_code(&format!(
            "https://localhost/launcher/authorized?code={FAKE_CODE}"
        )));
        assert!(holds_fake_code(&format!(
            r#"{{"authorizationCode": "{FAKE_CODE}"}}"#
        )));
        assert!(!holds_fake_code(&format!("http://x/?code={FAKE_CODE}")));
        assert!(!holds_fake_code(&format!("{FAKE_CODE}0")));
        assert!(!holds_fake_code(""));
    }
}
