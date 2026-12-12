//! Epic accounts in the fake daemon (protocol 1.17, feature `epic_accounts`): a made-up
//! legendary that is "downloaded" and "signs in" in a few made-up steps, without any
//! program, window or network.
//!
//! - legendary starts `missing`: Add asks the user first, then `epic.sign_in {get_tool}`
//!   "downloads" it (`downloading` in four steps), then `waiting` (as if legendary's window
//!   were open), `reading`, `done`. Each new account gets the next made-up name ("Fake
//!   Player", "Second Player", ...), 12 games and none installed.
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
    EpicAccount, EpicAccountRef, EpicAccounts, EpicChangedEvent, EpicSignIn, EpicSignInCancel,
    EpicSignInParams, EpicSignInPhase, EpicSignInState, EpicSignOut, EpicState, EpicTool,
    EpicToolState,
};
use asobia_rpc::{EventBus, Router, RpcError};

use crate::fake_daemon::Mode;

/// The names new accounts get, in turn.
const NAMES: [&str; 3] = ["Fake Player", "Second Player", "Third Player"];

/// The made-up size of legendary.
const TOOL_BYTES: u64 = 17_654_404;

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

    fn sign_in(self: &Arc<Self>, params: &EpicSignInParams) -> Result<(), RpcError> {
        let again = params.account.clone();
        let (cancel, download) = {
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
            inner.running = true;
            inner.cancel = Arc::new(AtomicBool::new(false));
            if download {
                inner.tool = EpicToolState::Downloading;
            }
            (Arc::clone(&inner.cancel), download)
        };
        self.set(
            if download {
                EpicSignInPhase::Downloading
            } else {
                EpicSignInPhase::Waiting
            },
            download.then_some(0),
        );
        let me = Arc::clone(self);
        std::thread::Builder::new()
            .name("fake epic sign-in".into())
            .spawn(move || me.run(again, download, &cancel))
            .map(|_| ())
            .map_err(|_| RpcError::internal())
    }

    fn run(&self, again: Option<String>, download: bool, cancel: &AtomicBool) {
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
            self.set(EpicSignInPhase::Waiting, None);
        }
        if stopped(step() * 3) {
            return self.end(view(EpicSignInPhase::Cancelled, None));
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
    let (getter, signer, canceller, leaver) = (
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
                features: vec!["epic_accounts".into()],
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
    }
}
