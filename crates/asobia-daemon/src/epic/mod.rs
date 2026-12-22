//! Epic accounts (protocol 1.17, feature `epic_accounts`; 1.18, feature
//! `epic_sign_in_ways`): `epic.accounts`, `epic.sign_in`, `epic.sign_in_code`,
//! `epic.sign_in_cancel`, `epic.sign_out` and the `epic.changed` event, over legendary
//! (`asobia-legendary`, `docs/spec/legendary.md`) and Asobia's sign-in window
//! (`asobia-signin`, `docs/spec/sign-in-window.md`).
//!
//! ```text
//! epic.sign_in {get_tool?, account?, way?} -> checks at once (pinned, network on, not
//!     busy, the account not busy, room, the window's program there for the window way,
//!     legendary there or get_tool), then a thread:
//!     legendary missing or not the pinned one -> downloading (GitHub, one pinned redirect,
//!         behind the network switch; size and SHA-256 checked)
//!     -> the code, one of two ways:
//!        window:  waiting (Asobia's sign-in window is open: window.rs) -> its line
//!        browser: waiting_code (browser_url) -> epic.sign_in_code {text}: no code in the
//!                 text -> epic.code_bad at once, still waiting; a code -> {}
//!     -> reading (auth --code, status, list) -> done | failed | cancelled
//!     each step: epic.changed (the whole state); done: the stores' Download worked out
//!     again (Installs::providers_changed) and library.changed
//!     the network switch turned off on the way: the window closes (or the wait for a
//!     paste ends), failed (epic.network_off)
//! a run of the engine changed an account (legendary signed it out, a game came or went):
//!     epic.changed; its sign-in went: the stores' Download worked out again
//! epic.sign_out {account} -> auth --delete, the token file deleted; epic.changed
//! ```
//!
//! The daemon's log gets the command's name, exit code and time of each legendary run
//! (`asobia-legendary`), and here the step a sign-in ended in. Never an account's name,
//! key, anything legendary printed, a code or a pasted text.

mod spawn;
mod window;

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime};

use asobia_legendary::PROVIDER;
use asobia_legendary::pin::{self, DOWNLOAD_HOST, REDIRECT_HOST};
use asobia_legendary::{
    AccountKey, BasePath, Code, CodeError, Legendary, LegendaryEngine, SignInError, SignInStep,
    Spawner, Tool, ToolError, ToolState,
};
use asobia_net::{Fetch, HttpsUrl};
use asobia_rpc::error::codes;
use asobia_rpc::methods::epic::{
    EPIC_CODE_TEXT_MAX_BYTES, EpicAccount, EpicChangedEvent, EpicSignInParams, EpicSignInPhase,
    EpicSignInState, EpicSignInWay, EpicState, EpicTool, EpicToolState,
};
use asobia_rpc::methods::library::GameAccount;
use asobia_rpc::{EventBus, RpcError};
use asobia_signin::recipe::EPIC;

pub use spawn::PlatformSpawner;
pub use window::{CODE_WAIT, SignInWindow};

use crate::install::Installs;
use crate::library::{EngineAccount, Library};
use crate::log::Log;

/// How the daemon gets legendary this run.
#[expect(
    clippy::large_enum_variant,
    reason = "made once per daemon run and taken apart at once: its size never matters"
)]
pub enum Tooling {
    /// None: no Epic accounts, no legendary engine (`EpicRuns::Off`, most tests).
    Off,
    /// The pinned program for this computer, started as a process.
    System,
    /// A given program and a given way to start it (tests: the fake legendary), and a
    /// given sign-in window (tests: the fake window, [`SignInWindow::given`]).
    Given {
        tool: Tool,
        spawner: Arc<dyn Spawner>,
        window: SignInWindow,
    },
}

/// What Epic's accounts need this run: legendary (the program, its accounts, the log) and
/// Asobia's sign-in window.
pub struct EpicTools {
    pub legendary: Arc<Legendary>,
    pub window: SignInWindow,
}

/// legendary and the sign-in window for this run, if any.
pub fn legendary(tooling: Tooling, data_dir: &Path, log: &Arc<Log>) -> Option<EpicTools> {
    let (tool, spawner, window): (Tool, Arc<dyn Spawner>, SignInWindow) = match tooling {
        Tooling::Off => return None,
        Tooling::System => (
            Tool::new(data_dir, pin::for_this_computer()),
            Arc::new(PlatformSpawner),
            SignInWindow::next_to_daemon(data_dir),
        ),
        Tooling::Given {
            tool,
            spawner,
            window,
        } => (tool, spawner, window),
    };
    // No run and no sign-in is on its way yet: what earlier ones left goes.
    tool.clean_temp();
    window::clean(data_dir);
    let sink = Arc::clone(log);
    let legendary = Arc::new(Legendary::new(
        data_dir,
        tool,
        spawner,
        Box::new(move |line| sink.line(line)),
    ));
    Some(EpicTools { legendary, window })
}

/// The folder Epic games go to: the configured one, else `Games` in the user's home.
pub fn games_folder(configured: Option<&Path>) -> Option<BasePath> {
    let folder = match configured {
        Some(dir) => dir.to_path_buf(),
        None => asobia_platform::known_folders().home?.join("Games"),
    };
    BasePath::new(&folder)
}

/// Whether new games may go to `games`: never inside one of Asobia's own folders (`ours`:
/// the data folder, the vault), nor around one (a games folder holding them). Compared by
/// spelling, case ignored, the way Windows names folders.
pub fn games_folder_allowed(games: &BasePath, ours: &[&Path]) -> bool {
    let key = |p: &Path| -> Vec<String> {
        p.components()
            .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
            .collect()
    };
    let games = key(games.as_path());
    ours.iter().all(|folder| {
        let folder = key(folder);
        !games.starts_with(&folder) && !folder.starts_with(&games)
    })
}

/// The engine of Epic games over `legendary`, behind the network switch `online`.
pub fn engine(
    legendary: &Arc<Legendary>,
    games: Option<BasePath>,
    online: Arc<dyn Fn() -> bool + Send + Sync>,
) -> LegendaryEngine {
    LegendaryEngine::new(Arc::clone(legendary), games, online)
}

/// The state of a run without Epic (`EpicRuns::Off`): nothing to sign in to.
pub fn unsupported() -> EpicState {
    EpicState {
        tool: EpicTool {
            state: EpicToolState::Unsupported,
            program: "legendary".to_owned(),
            version: pin::VERSION.to_owned(),
            license: pin::LICENSE.to_owned(),
            source: pin::SOURCE_URL.to_owned(),
            size_bytes: 0,
        },
        accounts: Vec::new(),
        sign_in: None,
    }
}

/// The sign-in slot: one at a time.
#[derive(Default)]
struct Slot {
    view: Option<EpicSignInState>,
    running: bool,
    downloading: bool,
    cancel: Arc<AtomicBool>,
    /// The browser way waits for a paste (`waiting_code`): `epic.sign_in_code` may hand a
    /// code now, once.
    accepting: bool,
    /// The code a paste gave, for the sign-in's thread to take.
    pasted: Option<Code>,
}

/// The tool's state as last checked, with what the file was like then: checked again
/// only when the file changed (a run checks it every time itself).
#[derive(Default)]
struct Checked {
    seen: Option<(u64, Option<SystemTime>)>,
    state: Option<ToolState>,
}

/// The Epic accounts of this run; see the module docs.
pub struct Epic {
    legendary: Arc<Legendary>,
    library: Arc<Library>,
    updating_owners: Mutex<()>,
    window: SignInWindow,
    /// Behind the network switch.
    fetch: Arc<dyn Fetch>,
    online: Arc<dyn Fn() -> bool + Send + Sync>,
    log: Arc<Log>,
    events: OnceLock<EventBus>,
    installs: OnceLock<Weak<Installs>>,
    slot: Mutex<Slot>,
    checked: Mutex<Checked>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Epic {
    pub fn new(
        tools: EpicTools,
        library: Arc<Library>,
        fetch: Arc<dyn Fetch>,
        online: Arc<dyn Fn() -> bool + Send + Sync>,
        log: Arc<Log>,
    ) -> Arc<Self> {
        let EpicTools { legendary, window } = tools;
        let epic = Arc::new(Self {
            legendary,
            library,
            updating_owners: Mutex::new(()),
            window,
            fetch,
            online,
            log,
            events: OnceLock::new(),
            installs: OnceLock::new(),
            slot: Mutex::new(Slot::default()),
            checked: Mutex::new(Checked::default()),
            thread: Mutex::new(None),
        });
        let me = Arc::downgrade(&epic);
        epic.legendary.set_on_change(Box::new(move |_| {
            if let Some(epic) = me.upgrade() {
                epic.emit();
                // Changes to installed games also change which profiles have a game.
                epic.providers_changed();
            }
        }));
        epic.update_owners();
        epic
    }

    pub fn set_events(&self, events: EventBus) {
        let _ = self.events.set(events);
    }

    /// The downloads, told when accounts change (which stores get Download).
    pub fn set_installs(&self, installs: &Arc<Installs>) {
        let _ = self.installs.set(Arc::downgrade(installs));
    }

    /// `epic.accounts`.
    pub fn state(&self) -> EpicState {
        let slot = self.slot();
        let downloading = slot.downloading;
        let sign_in = slot.view.clone();
        drop(slot);
        let pin = self.legendary.tool().pin();
        let state = if downloading {
            EpicToolState::Downloading
        } else {
            match self.tool_state() {
                ToolState::Unsupported => EpicToolState::Unsupported,
                ToolState::Missing => EpicToolState::Missing,
                ToolState::Ready => EpicToolState::Ready,
                ToolState::Bad => EpicToolState::Bad,
            }
        };
        let accounts = self.legendary.accounts();
        EpicState {
            tool: EpicTool {
                state,
                program: "legendary".to_owned(),
                version: pin.map_or_else(|| pin::VERSION.to_owned(), |p| p.version.clone()),
                license: pin::LICENSE.to_owned(),
                source: pin::SOURCE_URL.to_owned(),
                size_bytes: pin.map_or(0, |p| p.size),
            },
            accounts: accounts
                .list()
                .into_iter()
                .map(|a| EpicAccount {
                    library_key: Some(self.library.account_key(PROVIDER, a.key.as_str())),
                    signed_in: accounts.signed_in(&a.key),
                    installed: u32::try_from(accounts.installed(&a.key).map_or(0, |g| g.len()))
                        .unwrap_or(u32::MAX),
                    account: a.key.as_str().to_owned(),
                    name: a.name,
                    games: a.games,
                })
                .collect(),
            sign_in,
        }
    }

    /// `epic.sign_in`: the checks that answer at once, then the sign-in on a thread.
    pub fn sign_in(self: &Arc<Self>, params: &EpicSignInParams) -> Result<(), RpcError> {
        if self.legendary.tool().pin().is_none() {
            return Err(RpcError::new(codes::EPIC_UNSUPPORTED));
        }
        let again = match &params.account {
            Some(text) => {
                let key = AccountKey::new(text)
                    .filter(|k| self.legendary.accounts().get(k).is_some())
                    .ok_or_else(|| RpcError::new(codes::EPIC_UNKNOWN_ACCOUNT))?;
                Some(key)
            }
            None => None,
        };
        // A sign-in again is for a row that is signed out: sign it out first.
        if again
            .as_ref()
            .is_some_and(|k| self.legendary.accounts().signed_in(k))
        {
            return Err(RpcError::new(codes::EPIC_ALREADY_SIGNED_IN));
        }
        if again.is_none() && !self.legendary.accounts().has_room() {
            return Err(RpcError::new(codes::EPIC_TOO_MANY));
        }
        // A download, an update or a removal of the account is on its way: its sign-in
        // would run in the same folder.
        if again.as_ref().is_some_and(|k| self.legendary.is_busy(k)) {
            return Err(RpcError::new(codes::EPIC_ACCOUNT_BUSY));
        }
        if !(self.online)() {
            return Err(RpcError::new(codes::EPIC_NETWORK_OFF));
        }
        // The window way without the window's program: the window offers the browser way.
        let way = params.way();
        if way == EpicSignInWay::Window && !self.window.available() {
            self.log
                .line("epic: a sign-in was refused: the sign-in window's program is not there");
            return Err(RpcError::new(codes::EPIC_WINDOW_UNAVAILABLE));
        }
        let needs_tool = self.tool_state() != ToolState::Ready;
        if needs_tool && !params.get_tool {
            return Err(RpcError::new(codes::EPIC_TOOL_MISSING));
        }
        let cancel = {
            let mut slot = self.slot();
            if slot.running {
                return Err(RpcError::new(codes::EPIC_BUSY));
            }
            slot.running = true;
            slot.downloading = needs_tool;
            slot.cancel = Arc::new(AtomicBool::new(false));
            slot.pasted = None;
            slot.accepting = false;
            if needs_tool {
                slot.view = Some(phase(EpicSignInPhase::Downloading));
            } else {
                slot.wait_for_code(way);
            }
            Arc::clone(&slot.cancel)
        };
        self.emit();
        let me = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("epic sign-in".into())
            .spawn(move || {
                // Whatever happens on the way (even a panic), the slot is freed at the end.
                let _free = Ending {
                    epic: &me,
                    run: &cancel,
                };
                me.run_sign_in(again, needs_tool, way, &cancel);
            });
        match spawned {
            Ok(handle) => {
                // The one before has ended (only one sign-in runs at a time).
                let old = self.thread().replace(handle);
                if let Some(old) = old {
                    let _ = old.join();
                }
                Ok(())
            }
            Err(_) => {
                self.end(failed(&codes::EPIC_SIGN_IN_FAILED));
                Err(RpcError::internal())
            }
        }
    }

    /// `epic.sign_in_cancel`: Asobia's sign-in window closes (or the wait for a paste
    /// ends), the sign-in ends `cancelled`.
    pub fn cancel(&self) {
        self.slot().cancel.store(true, Ordering::Release);
    }

    /// `epic.sign_in_code`: the code in what the player pasted, handed to the sign-in that
    /// waits for one (the browser way). The text is read here and dropped: it never reaches
    /// a log, a file, an error or the window's state.
    pub fn sign_in_code(&self, text: &str) -> Result<(), RpcError> {
        let mut slot = self.slot();
        if !slot.accepting {
            return Err(RpcError::new(codes::EPIC_NOT_WAITING));
        }
        let code = (text.len() <= EPIC_CODE_TEXT_MAX_BYTES)
            .then(|| asobia_signin::code_from_paste(&EPIC, text))
            .flatten();
        let Some(code) = code else {
            drop(slot);
            self.log.line("epic: a pasted text held no code");
            return Err(RpcError::new(codes::EPIC_CODE_BAD));
        };
        slot.pasted = Some(code);
        slot.accepting = false;
        drop(slot);
        self.log.line("epic: a pasted code went to the sign-in");
        Ok(())
    }

    /// `epic.sign_out`.
    pub fn sign_out(&self, account: &str) -> Result<(), RpcError> {
        let key =
            AccountKey::new(account).ok_or_else(|| RpcError::new(codes::EPIC_UNKNOWN_ACCOUNT))?;
        // A download of an Epic game is on its way (paused, held, queued): the account's
        // folder stays, signed out, since legendary keeps what it needs to go on there.
        let keep = self
            .installs
            .get()
            .and_then(Weak::upgrade)
            .is_some_and(|installs| {
                installs.has_active(
                    asobia_legendary::PROVIDER,
                    Some(asobia_install::Verb::Install),
                )
            });
        let result = self.legendary.sign_out(&key, keep);
        match result {
            Ok(()) => {
                self.log.line("epic: an account signed out");
                self.emit();
                self.providers_changed();
                Ok(())
            }
            Err(asobia_legendary::SignOutError::Unknown) => {
                Err(RpcError::new(codes::EPIC_UNKNOWN_ACCOUNT))
            }
            Err(asobia_legendary::SignOutError::Busy) => {
                Err(RpcError::new(codes::EPIC_ACCOUNT_BUSY))
            }
            Err(asobia_legendary::SignOutError::Io) => {
                self.log
                    .line("epic: a sign-out could not delete the account's files");
                Err(RpcError::internal())
            }
        }
    }

    /// Whether a sign-in is on its way: the daemon stays meanwhile, window or not.
    pub fn busy(&self) -> bool {
        self.slot().running
    }

    /// The daemon stops: a sign-in on its way is cancelled and waited for.
    pub fn shutdown(&self) {
        self.cancel();
        let handle = self.thread().take();
        if let Some(handle) = handle {
            let _ = handle.join();
        }
    }

    // ----- inside -----------------------------------------------------------------

    fn run_sign_in(
        &self,
        again: Option<AccountKey>,
        needs_tool: bool,
        way: EpicSignInWay,
        cancel: &AtomicBool,
    ) {
        if needs_tool {
            if let Err(error) = self.download_tool(cancel) {
                self.end(*error);
                return;
            }
            let mut slot = self.slot();
            slot.downloading = false;
            slot.wait_for_code(way);
            drop(slot);
            self.emit();
        }
        // The network switch turned off ends the sign-in too: the store's sign-in page,
        // `auth --code` and the listing go online (`docs/spec/legendary.md`).
        let switched_off = || !(self.online)();
        let get_code = |stop: &dyn Fn() -> bool| match way {
            EpicSignInWay::Window => self.window.code(&self.log, stop),
            EpicSignInWay::Browser => self.wait_for_paste(stop),
        };
        let result = self.legendary.sign_in(
            again.as_ref(),
            &get_code,
            &|step| match step {
                SignInStep::Waiting => {
                    self.slot().wait_for_code(way);
                    self.emit();
                }
                SignInStep::Reading => self.set_phase(EpicSignInPhase::Reading),
            },
            &|| cancel.load(Ordering::Acquire) || switched_off(),
        );
        let view = match result {
            Ok(signed) => {
                self.log.line(if signed.already {
                    "epic: a sign-in found an account that was there already"
                } else {
                    "epic: an account signed in"
                });
                EpicSignInState {
                    state: EpicSignInPhase::Done,
                    account: Some(signed.key.as_str().to_owned()),
                    already: signed.already,
                    error: None,
                    done_bytes: None,
                    browser_url: None,
                }
            }
            Err(e) => {
                let (view, word) = match e {
                    SignInError::Cancelled if switched_off() && !cancel.load(Ordering::Acquire) => {
                        (failed(&codes::EPIC_NETWORK_OFF), "network off")
                    }
                    SignInError::Cancelled => (phase(EpicSignInPhase::Cancelled), "cancelled"),
                    SignInError::Busy => (failed(&codes::EPIC_ACCOUNT_BUSY), "account busy"),
                    SignInError::OtherAccount => {
                        (failed(&codes::EPIC_OTHER_ACCOUNT), "another account")
                    }
                    SignInError::Unreachable => (failed(&codes::EPIC_UNREACHABLE), "unreachable"),
                    SignInError::CodeUnavailable => (
                        failed(&codes::EPIC_WINDOW_UNAVAILABLE),
                        "window unavailable",
                    ),
                    SignInError::TooMany => (failed(&codes::EPIC_TOO_MANY), "too many"),
                    SignInError::Tool(ToolError::Bad) => {
                        (failed(&codes::EPIC_TOOL_BAD), "tool bad")
                    }
                    SignInError::Tool(_) => (failed(&codes::EPIC_TOOL_MISSING), "tool missing"),
                    SignInError::TimedOut => (failed(&codes::EPIC_SIGN_IN_FAILED), "timed out"),
                    SignInError::AlreadySignedIn => {
                        (failed(&codes::EPIC_ALREADY_SIGNED_IN), "signed in already")
                    }
                    SignInError::Failed | SignInError::Io => {
                        (failed(&codes::EPIC_SIGN_IN_FAILED), "failed")
                    }
                };
                self.log.line(&format!("epic: a sign-in ended: {word}"));
                view
            }
        };
        let done = view.state == EpicSignInPhase::Done;
        self.end(view);
        if done {
            self.providers_changed();
        }
    }

    /// Downloads legendary through the network switch: GitHub, one redirect to its file
    /// host, the pinned size and SHA-256. The error is the sign-in's end, boxed (a state is
    /// large next to `()`).
    fn download_tool(&self, cancel: &AtomicBool) -> Result<(), Box<EpicSignInState>> {
        let Some(pin) = self.legendary.tool().pin().cloned() else {
            return Err(Box::new(failed(&codes::EPIC_UNSUPPORTED)));
        };
        let Some(url) = HttpsUrl::new(&pin.url, &[DOWNLOAD_HOST]) else {
            return Err(Box::new(failed(&codes::EPIC_TOOL_DOWNLOAD_FAILED)));
        };
        self.log.line("epic: downloading legendary");
        let mut last = Instant::now();
        let result = self.legendary.tool().install(&mut |sink| {
            let mut counting = Progress {
                sink,
                done: 0,
                cancel,
                report: &mut |done| {
                    if last.elapsed() >= Duration::from_millis(250) {
                        last = Instant::now();
                        self.set_download(done);
                    }
                },
            };
            self.fetch
                .get_into_redirected(&url, &[REDIRECT_HOST], pin.size, &mut counting)
                .map_err(|e| e.key().to_owned())
        });
        self.forget_tool_check();
        match result {
            Ok(_) => {
                self.log.line("epic: legendary downloaded and checked");
                Ok(())
            }
            Err(e) => {
                self.log
                    .line(&format!("epic: legendary not downloaded: {}", e.key()));
                Err(Box::new(match e {
                    _ if cancel.load(Ordering::Acquire) => phase(EpicSignInPhase::Cancelled),
                    ToolError::Bad => failed(&codes::EPIC_TOOL_BAD),
                    ToolError::Download(key) if key == "net.switched_off" => {
                        failed(&codes::EPIC_NETWORK_OFF)
                    }
                    _ => failed(&codes::EPIC_TOOL_DOWNLOAD_FAILED),
                }))
            }
        }
    }

    /// The browser way: waits for `epic.sign_in_code` to hand a code, as long as the window
    /// way waits ([`CODE_WAIT`], [`SignInWindow::wait`]).
    fn wait_for_paste(&self, stop: &dyn Fn() -> bool) -> Result<Code, CodeError> {
        let wait = self.window.wait();
        let started = Instant::now();
        let outcome = loop {
            if let Some(code) = self.slot().pasted.take() {
                break Ok(code);
            }
            if stop() {
                break Err(CodeError::Cancelled);
            }
            if started.elapsed() > wait {
                break Err(CodeError::TimedOut);
            }
            std::thread::sleep(Duration::from_millis(50));
        };
        let mut slot = self.slot();
        slot.accepting = false;
        slot.pasted = None;
        outcome
    }

    fn tool_state(&self) -> ToolState {
        let tool = self.legendary.tool();
        let Some(program) = tool.program() else {
            return ToolState::Unsupported;
        };
        let seen = std::fs::metadata(program)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));
        let mut checked = self.checked.lock().unwrap_or_else(|p| p.into_inner());
        if let (Some(state), true) = (checked.state, checked.seen == seen) {
            return state;
        }
        let state = tool.state();
        checked.seen = seen;
        checked.state = Some(state);
        state
    }

    fn forget_tool_check(&self) {
        *self.checked.lock().unwrap_or_else(|p| p.into_inner()) = Checked::default();
    }

    fn set_phase(&self, state: EpicSignInPhase) {
        let mut slot = self.slot();
        slot.view = Some(phase(state));
        slot.accepting = false;
        drop(slot);
        self.emit();
    }

    fn set_download(&self, done: u64) {
        self.slot().view = Some(EpicSignInState {
            done_bytes: Some(done),
            ..phase(EpicSignInPhase::Downloading)
        });
        self.emit();
    }

    fn end(&self, view: EpicSignInState) {
        {
            let mut slot = self.slot();
            slot.view = Some(view);
            slot.running = false;
            slot.downloading = false;
            slot.accepting = false;
            slot.pasted = None;
        }
        self.emit();
    }

    fn emit(&self) {
        if let Some(bus) = self.events.get() {
            let _ = bus.emit::<EpicChangedEvent>(self.state());
        }
    }

    /// Gather the last successful listings and installations once per change. No
    /// extra call to legendary, including for a profile from before listings were kept.
    fn update_owners(&self) {
        let _turn = self
            .updating_owners
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        let accounts = self.legendary.accounts();
        let profiles = accounts
            .list()
            .into_iter()
            .map(|a| {
                let installed = accounts.installed(&a.key).unwrap_or_default();
                let apps = a
                    .apps
                    .iter()
                    .chain(&installed)
                    .map(|app| app.as_str().to_owned())
                    .collect();
                EngineAccount {
                    profile: GameAccount {
                        key: self.library.account_key(PROVIDER, a.key.as_str()),
                        name: a.name.as_deref().and_then(crate::accounts::account_name),
                        played: false,
                        playtime_s: 0,
                        last_played: None,
                        avatar: None,
                    },
                    apps,
                }
            })
            .collect();
        self.library.set_engine_accounts(PROVIDER, profiles);
    }

    fn providers_changed(&self) {
        self.update_owners();
        if let Some(installs) = self.installs.get().and_then(Weak::upgrade) {
            installs.providers_changed();
        }
    }

    fn slot(&self) -> MutexGuard<'_, Slot> {
        self.slot.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn thread(&self) -> MutexGuard<'_, Option<JoinHandle<()>>> {
        self.thread.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl Slot {
    /// The sign-in waits for its code: Asobia's window is open (`waiting`), or the browser
    /// way waits for a paste (`waiting_code`, with the page to open, and pastes taken).
    fn wait_for_code(&mut self, way: EpicSignInWay) {
        match way {
            EpicSignInWay::Window => self.view = Some(phase(EpicSignInPhase::Waiting)),
            EpicSignInWay::Browser => {
                self.view = Some(EpicSignInState {
                    browser_url: Some(EPIC.browser_url.to_owned()),
                    ..phase(EpicSignInPhase::WaitingCode)
                });
                // Once: a code already handed over (a paste that came early) is not
                // replaced by another.
                self.accepting = self.pasted.is_none();
            }
        }
    }
}

/// Frees the sign-in slot when the sign-in's thread ends, should it end without saying how
/// (a panic): a slot left taken would refuse every later sign-in (`epic.busy`) and keep the
/// daemon from ever counting as idle.
struct Ending<'a> {
    epic: &'a Epic,
    run: &'a Arc<AtomicBool>,
}

impl Drop for Ending<'_> {
    fn drop(&mut self) {
        // After Done the next sign-in can start while this thread still refreshes
        // the library. Each attempt has its own cancellation flag.
        let unfinished = {
            let slot = self.epic.slot();
            slot.running && Arc::ptr_eq(&slot.cancel, self.run)
        };
        if unfinished {
            self.epic.log.line("epic: a sign-in ended without a word");
            self.epic.end(failed(&codes::EPIC_SIGN_IN_FAILED));
        }
    }
}

fn phase(state: EpicSignInPhase) -> EpicSignInState {
    EpicSignInState {
        state,
        account: None,
        already: false,
        error: None,
        done_bytes: None,
        browser_url: None,
    }
}

fn failed(code: &asobia_rpc::error::Code) -> EpicSignInState {
    EpicSignInState {
        error: Some(RpcError::new(*code)),
        ..phase(EpicSignInPhase::Failed)
    }
}

/// A sink that counts what passes, says so, and stops when the sign-in is cancelled.
struct Progress<'a> {
    sink: &'a mut dyn std::io::Write,
    done: u64,
    cancel: &'a AtomicBool,
    report: &'a mut dyn FnMut(u64),
}

impl std::io::Write for Progress<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if self.cancel.load(Ordering::Acquire) {
            return Err(std::io::Error::other("cancelled"));
        }
        let n = self.sink.write(buf)?;
        self.done = self.done.saturating_add(n as u64);
        (self.report)(self.done);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.sink.flush()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn games_never_go_into_asobias_own_folders() {
        let root = std::env::temp_dir();
        let data = root.join("Asobia");
        let vault = root.join("Vault");
        let ours: [&Path; 2] = [&data, &vault];
        let folder = |p: std::path::PathBuf| BasePath::new(&p).unwrap_or_else(|| panic!("plain"));
        assert!(games_folder_allowed(&folder(root.join("Games")), &ours));
        assert!(!games_folder_allowed(&folder(data.join("Games")), &ours));
        assert!(!games_folder_allowed(
            &folder(root.join("VAULT").join("x")),
            &ours
        ));
        // A games folder around the data folder would hold it.
        assert!(!games_folder_allowed(&folder(root.clone()), &ours));
    }
}
