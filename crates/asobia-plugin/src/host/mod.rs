//! The daemon's side: [`ProcessProvider`], a [`LibraryProvider`] whose
//! answers come from a plugin process.
//!
//! The core calls it like any provider. Each call takes the plugin (and
//! starts it when it is not running), sends one request, serves the
//! plugin's `host.*` calls through a [`GuardedHost`] (only what the
//! manifest grants) and waits for the answer.
//!
//! **Nothing waits without a deadline.** Every call has one, counted from
//! the moment it was asked (also while it waits for another call to end):
//! [`Timing::short_call`] or [`Timing::long_call`]. Lines to the plugin go
//! through a bounded queue and a writer thread ([`outbox`]), so a plugin
//! that stops reading cannot block the daemon; lines from it come through
//! a reader thread ([`reader`]) that gives up on an oversized line at once.
//! The plugin's process is killed through its own small lock, never through
//! the state's, so [`ProcessProvider::shutdown`] works while a call is
//! stuck, and a kill never waits for the process to end.
//!
//! | The plugin | What happens |
//! |---|---|
//! | sends no host call and no answer for [`Timing::quiet`] (notifications do not count) | killed; the call fails with `provider.protocol` |
//! | is still busy when the call's time is up | the same |
//! | does not read its input until the call's time is up | the same |
//! | writes a line over [`Limits::max_line`], not UTF-8, not a message of this protocol, or an answer to another call | the same |
//! | answers with a result of the wrong shape, or one over the budget of values ([`budget`]) | the same |
//! | ends (crashes) | the same |
//! | sends a host call over [`incoming::MAX_SMALL_LINE`], with unknown members or the wrong shape | that host call is answered `rpc.invalid_params`; the plugin keeps running |
//! | answers a call with an error | the error is the call's answer; the plugin keeps running |
//! | asks the host for more than it was granted | that host call is refused (`not_allowed`), the refusals are logged by kind |
//! | fails [`Timing::failures`] times in a row | not started again for [`Timing::rest`], doubling with each further failure up to [`Timing::max_rest`]; a good answer resets it |
//! | gets no call for [`Timing::idle_stop`] | its input is closed (it ends); killed if it does not within [`Timing::grace`] |
//!
//! "Killed" means [`PluginChild::kill`]: the daemon's own process code
//! (`asobia-platform`, a Job Object on Windows) ends the plugin and
//! everything it started. This crate has no OS code: the program is
//! started by a [`Spawn`] the caller gives.
//!
//! One call at a time: a second caller waits for the first call to end, but
//! never past its own deadline.

mod budget;
mod incoming;
mod outbox;
mod reader;

use std::io::{self, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use asobia_api::wire::{HostCall, ProviderCall, ProviderReply, serve_host_call};
use asobia_api::{
    AccountsReport, Capability, ClientCursor, ClientNews, CopyRecord, HealthState, HostApi,
    LaunchPlan, LibraryProvider, PlaytimeReport, ProviderDescriptor, ProviderError, ProviderHealth,
    ScanReport, ScanRequest,
};
use asobia_rpc::RpcError;
use asobia_rpc::error::codes as rpc_codes;
use asobia_rpc::message::{Message, Request, RequestId, Response};
use serde_json::{Map, Value};

pub use incoming::MAX_SMALL_LINE;
pub use outbox::write_file_answer;

use crate::guard::{Grants, GuardedHost, MAX_READ_BYTES, Refused};
use crate::manifest::PluginManifest;
use crate::protocol::{self, HostInfo, InitializeParams, InitializeResult, PROTOCOL, methods};
use incoming::Incoming;
use outbox::{Outbox, Outgoing};
use reader::Frame;

/// The longest line the daemon reads from a plugin: a scan of a library at
/// the provider's caps (20 000 copies, 256 accounts) is well under it.
/// Host calls and errors have their own, much smaller limit
/// ([`MAX_SMALL_LINE`]).
pub const MAX_PLUGIN_LINE: usize = 64 * 1024 * 1024;

/// How many bytes may wait to be written to one plugin: one file answer at
/// the read cap, and room for small lines beside it.
const OUTBOX_BYTES: usize = MAX_READ_BYTES as usize + 1024 * 1024;

/// A started plugin program: its input, its output and the process.
pub struct Spawned {
    /// The plugin's standard input: the daemon writes here.
    pub input: Box<dyn Write + Send>,
    /// The plugin's standard output: the daemon reads here.
    pub output: Box<dyn Read + Send>,
    pub child: Box<dyn PluginChild>,
}

/// Starts the plugin's program. The daemon's comes from `asobia-platform`;
/// tests start a thread.
pub trait Spawn: Send + Sync {
    fn spawn(&self) -> io::Result<Spawned>;
}

/// The running plugin process.
pub trait PluginChild: Send {
    /// Ends the plugin now, with everything it started. Must not wait for
    /// it to end (it is called while other threads wait). Harmless when it
    /// has ended already.
    fn kill(&mut self);
    /// Waits up to `within` for the plugin to end by itself; true if it did.
    fn wait(&mut self, within: Duration) -> bool;
}

/// The clocks of a plugin. See the module docs for what each one does.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// The longest time without a host call or an answer while a call is
    /// open. Notifications do not count.
    pub quiet: Duration,
    /// The time `initialize` may take.
    pub start: Duration,
    /// The time a quick call may take (health, launch plan, stamp), from
    /// the moment it was asked, waiting for another call included.
    pub short_call: Duration,
    /// The time a scan, the accounts or the play time may take.
    pub long_call: Duration,
    /// A plugin without a call for this long is stopped.
    pub idle_stop: Duration,
    /// How long a stopped plugin may take to end by itself.
    pub grace: Duration,
    /// After this many failures in a row ...
    pub failures: u32,
    /// ... the plugin is not started again for this long, doubling with
    /// each further failure ...
    pub rest: Duration,
    /// ... up to this long.
    pub max_rest: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            quiet: Duration::from_secs(20),
            start: Duration::from_secs(10),
            short_call: Duration::from_secs(60),
            long_call: Duration::from_secs(300),
            idle_stop: Duration::from_secs(60),
            grace: Duration::from_secs(1),
            failures: 3,
            rest: Duration::from_secs(30),
            max_rest: Duration::from_secs(600),
        }
    }
}

/// Size limits of what a plugin sends.
#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub max_line: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_line: MAX_PLUGIN_LINE,
        }
    }
}

/// Where the plugin host writes its lines (the daemon's log). Lines never
/// hold paths: only the plugin's id, kinds and counts.
pub type LogFn = Arc<dyn Fn(&str) + Send + Sync>;

/// Everything a [`ProcessProvider`] is made of.
pub struct PluginSetup {
    pub manifest: PluginManifest,
    /// The provider's settings, sent in `initialize`.
    pub settings: Map<String, Value>,
    /// The host's name and version, sent in `initialize`.
    pub host_name: String,
    pub host_version: String,
    pub spawn: Box<dyn Spawn>,
    pub log: LogFn,
    pub timing: Timing,
    pub limits: Limits,
}

/// A provider in its own process. See the module docs.
pub struct ProcessProvider {
    shared: Arc<Shared>,
    reaper: Option<JoinHandle<()>>,
}

/// The process behind its own lock: whoever must end it (a shutdown, the
/// end of a failed call) can, without the state's lock.
type ChildCell = Mutex<Box<dyn PluginChild>>;

fn kill(child: &ChildCell) {
    if let Ok(mut child) = child.lock() {
        child.kill();
    }
}

struct Shared {
    setup: PluginSetup,
    state: Mutex<State>,
    /// Wakes the waiting: a call ended, a shutdown, the idle watch.
    wake: Condvar,
}

struct State {
    /// The process between calls. A call takes it out and puts it back.
    idle: Option<Running>,
    /// A call is under way.
    busy: bool,
    /// The process of now (idle or in a call), to kill from outside.
    current: Option<(u64, Arc<ChildCell>)>,
    /// Counts the processes started; ties a kill to one of them.
    generation: u64,
    failures_in_a_row: u32,
    resting_until: Option<Instant>,
    last_used: Instant,
    /// Shut down: no call and no start any more.
    closing: bool,
}

/// One started plugin process.
struct Running {
    generation: u64,
    child: Arc<ChildCell>,
    outbox: Outbox,
    frames: Receiver<Frame>,
    next_id: u64,
    grants: Arc<Grants>,
}

impl Drop for Running {
    fn drop(&mut self) {
        self.outbox.close();
        kill(&self.child);
    }
}

/// Why a plugin was stopped. Fixed texts for the log: never anything the
/// plugin wrote.
type Failure = &'static str;

/// How one call went.
enum Outcome {
    /// The plugin answered (a result or its own error): it stays.
    Answered(Result<ProviderReply, ProviderError>),
    /// The plugin broke a rule or the clock: it is stopped.
    Failed(Failure),
}

impl ProcessProvider {
    /// Nothing starts yet: the plugin starts with the first call.
    pub fn new(setup: PluginSetup) -> Self {
        let shared = Arc::new(Shared {
            setup,
            state: Mutex::new(State {
                idle: None,
                busy: false,
                current: None,
                generation: 0,
                failures_in_a_row: 0,
                resting_until: None,
                last_used: Instant::now(),
                closing: false,
            }),
            wake: Condvar::new(),
        });
        let reaper_shared = Arc::clone(&shared);
        let reaper = thread::Builder::new()
            .name(format!("plugin {} idle", shared.setup.manifest.id))
            .spawn(move || reap_idle(&reaper_shared))
            .ok();
        if reaper.is_none() {
            shared.log("cannot start the idle watch; the plugin stops with the daemon only");
        }
        Self { shared, reaper }
    }

    /// Whether the plugin's process runs now (for tests and the log).
    pub fn is_running(&self) -> bool {
        self.shared
            .state
            .lock()
            .is_ok_and(|state| state.current.is_some())
    }

    /// Stops the plugin if it is idle; the next call starts it again.
    pub fn stop(&self) {
        let idle = self.shared.state.lock().ok().and_then(|mut state| {
            let running = state.idle.take()?;
            state.forget(running.generation);
            Some(running)
        });
        if let Some(running) = idle {
            close(running, self.shared.setup.timing.grace);
        }
    }

    /// The end, for the daemon's shutdown: kills the plugin now, also in the
    /// middle of a call (that call then fails at once), and starts none
    /// again. Never waits for the plugin.
    pub fn shutdown(&self) {
        let (idle, current) = match self.shared.state.lock() {
            Ok(mut state) => {
                state.closing = true;
                (state.idle.take(), state.current.take())
            }
            Err(_) => (None, None),
        };
        self.shared.wake.notify_all();
        if let Some((_, child)) = current {
            kill(&child);
        }
        drop(idle);
    }

    fn call(
        &self,
        host: &dyn HostApi,
        call: &ProviderCall,
    ) -> Result<ProviderReply, ProviderError> {
        let asked = Instant::now();
        let Some((method, params)) = protocol::provider_request(call) else {
            return Ok(ProviderReply::Descriptor(self.descriptor()));
        };
        if let Some(needed) = capability_of(call)
            && !self.shared.setup.manifest.capabilities.contains(&needed)
        {
            return Err(ProviderError::Unsupported);
        }
        let timing = self.shared.setup.timing;
        let limit = match call {
            ProviderCall::Scan(_) | ProviderCall::Accounts | ProviderCall::Playtime => {
                timing.long_call
            }
            _ => timing.short_call,
        };
        let deadline = asked + limit;
        let mut running = self.shared.take(host, deadline)?;
        let grants = Arc::clone(&running.grants);
        let guarded = GuardedHost::new(host, &grants);
        let outcome = match running.exchange(&guarded, method, params, deadline, &self.shared.setup)
        {
            Ok(Ok(line)) => match answer_of(call, &line) {
                Ok(reply) => Outcome::Answered(Ok(reply)),
                Err(why) => Outcome::Failed(why),
            },
            Ok(Err(error)) if error.code == rpc_codes::METHOD_NOT_FOUND.code => {
                Outcome::Answered(Err(ProviderError::Unsupported))
            }
            Ok(Err(error)) => Outcome::Answered(Err(protocol::provider_error_from(&error))),
            Err(why) => Outcome::Failed(why),
        };
        self.shared.log_refusals(&guarded.refusals());
        self.shared.give_back(running, &outcome);
        match outcome {
            Outcome::Answered(answer) => answer,
            Outcome::Failed(_) => Err(ProviderError::Protocol),
        }
    }
}

/// The provider's answer in `line` (a result answer, already matched to
/// its call), measured against the budget ([`budget`]) and then read
/// straight into its type.
fn answer_of(call: &ProviderCall, line: &str) -> Result<ProviderReply, Failure> {
    let Ok(Incoming::Answer {
        outcome: Ok(result),
        ..
    }) = incoming::parse(line)
    else {
        return Err("an answer of the wrong shape");
    };
    if !budget::fits(result.get()) {
        return Err("an answer over the budget (too many values, or a string too long)");
    }
    protocol::provider_reply_text(call, result.get()).map_err(|_| "an answer of the wrong shape")
}

/// The capability a call needs, if it is an optional one.
fn capability_of(call: &ProviderCall) -> Option<Capability> {
    match call {
        ProviderCall::Playtime => Some(Capability::Playtime),
        ProviderCall::LaunchPlan(_) | ProviderCall::LaunchNews { .. } => Some(Capability::Launch),
        ProviderCall::ChangeStamp => Some(Capability::ChangeStamp),
        _ => None,
    }
}

impl State {
    /// Forgets the process `generation` as the one of now (it was stopped).
    fn forget(&mut self, generation: u64) {
        if self.current.as_ref().is_some_and(|(g, _)| *g == generation) {
            self.current = None;
        }
    }
}

impl Shared {
    fn log(&self, what: &str) {
        (self.setup.log)(&format!("plugin {}: {what}", self.setup.manifest.id));
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, ProviderError> {
        self.state.lock().map_err(|_| ProviderError::Protocol)
    }

    /// The plugin for one call: the idle one, or a new one (started and
    /// greeted here). Waits for another call to end, but not past
    /// `deadline`.
    fn take(&self, host: &dyn HostApi, deadline: Instant) -> Result<Running, ProviderError> {
        let mut state = self.lock()?;
        while state.busy && !state.closing {
            let now = Instant::now();
            if now >= deadline {
                drop(state);
                self.log("a call gave up waiting for the one before it");
                return Err(ProviderError::Protocol);
            }
            state = self
                .wake
                .wait_timeout(state, deadline - now)
                .map_err(|_| ProviderError::Protocol)?
                .0;
        }
        if state.closing {
            return Err(ProviderError::Protocol);
        }
        if let Some(until) = state.resting_until {
            if Instant::now() < until {
                return Err(ProviderError::Protocol);
            }
            state.resting_until = None;
        }
        state.busy = true;
        state.last_used = Instant::now();
        if let Some(running) = state.idle.take() {
            return Ok(running);
        }
        // Started and greeted without the lock: a slow start (a scanner
        // looking at the new program) never holds up a shutdown. The slot is
        // ours meanwhile (`busy`); the shutdown learns of the process when it
        // is registered just below, or kills it there if it came first.
        state.generation += 1;
        let generation = state.generation;
        drop(state);
        let started = self.spawn(host, generation);
        let mut state = self.lock()?;
        let mut running = match started {
            Ok(running) if !state.closing => running,
            Ok(running) => {
                state.busy = false;
                drop(state);
                drop(running); // kills it
                self.wake.notify_all();
                return Err(ProviderError::Protocol);
            }
            Err(why) => {
                state.busy = false;
                let lines = self.fail(&mut state, why);
                drop(state);
                self.wake.notify_all();
                self.log_all(&lines);
                return Err(ProviderError::Protocol);
            }
        };
        state.current = Some((generation, Arc::clone(&running.child)));
        drop(state);
        let start_by = deadline.min(Instant::now() + self.setup.timing.start);
        match self.greet(host, &mut running, start_by) {
            Ok(()) => {
                self.log("started");
                Ok(running)
            }
            Err(why) => {
                let mut state = self.lock()?;
                state.busy = false;
                state.forget(generation);
                let lines = self.fail(&mut state, why);
                drop(state);
                drop(running); // kills it
                self.wake.notify_all();
                self.log_all(&lines);
                Err(ProviderError::Protocol)
            }
        }
    }

    /// Puts the plugin back after a call, or stops it after a failure.
    fn give_back(&self, running: Running, outcome: &Outcome) {
        let Ok(mut state) = self.state.lock() else {
            return;
        };
        let mut lines = Vec::new();
        state.busy = false;
        state.last_used = Instant::now();
        match outcome {
            Outcome::Answered(_) if !state.closing => {
                state.failures_in_a_row = 0;
                state.idle = Some(running);
            }
            Outcome::Answered(_) => {
                state.forget(running.generation);
                drop(running);
            }
            Outcome::Failed(why) => {
                state.forget(running.generation);
                drop(running); // kills it (no wait)
                if !state.closing {
                    lines = self.fail(&mut state, why);
                }
            }
        }
        drop(state);
        self.wake.notify_all();
        self.log_all(&lines);
    }

    /// Starts the program with its reader and writer threads.
    fn spawn(&self, host: &dyn HostApi, generation: u64) -> Result<Running, Failure> {
        let setup = &self.setup;
        let spawned = setup
            .spawn
            .spawn()
            .map_err(|_| "could not start its program")?;
        let child = Arc::new(Mutex::new(spawned.child));
        let (sender, frames) = mpsc::sync_channel(1);
        let max_line = setup.limits.max_line;
        let output = spawned.output;
        let reading = thread::Builder::new()
            .name(format!("plugin {} output", setup.manifest.id))
            .spawn(move || reader::read_frames(output, max_line, &sender));
        let outbox = Outbox::new(
            spawned.input,
            OUTBOX_BYTES,
            format!("plugin {} input", setup.manifest.id),
        );
        let (Ok(_), Some(outbox)) = (reading, outbox) else {
            kill(&child);
            return Err("could not start the threads that talk to it");
        };
        Ok(Running {
            generation,
            child,
            outbox,
            frames,
            next_id: 0,
            grants: Arc::new(Grants::resolve(&setup.manifest.permissions, host)),
        })
    }

    /// The handshake.
    fn greet(
        &self,
        host: &dyn HostApi,
        running: &mut Running,
        deadline: Instant,
    ) -> Result<(), Failure> {
        let setup = &self.setup;
        let params = InitializeParams {
            protocol: PROTOCOL,
            host: HostInfo {
                name: setup.host_name.clone(),
                version: setup.host_version.clone(),
                os: host.os(),
            },
            plugin_id: setup.manifest.id.clone(),
            granted: setup.manifest.permissions.clone(),
            settings: setup.settings.clone(),
        };
        let params = match serde_json::to_value(params) {
            Ok(Value::Object(map)) => map,
            _ => return Err("could not write the handshake"),
        };
        let grants = Arc::clone(&running.grants);
        let guarded = GuardedHost::new(host, &grants);
        let line = running
            .exchange(&guarded, methods::INITIALIZE, params, deadline, setup)?
            .map_err(|_| "refused to start")?;
        let Ok(Incoming::Answer {
            outcome: Ok(result),
            ..
        }) = incoming::parse(&line)
        else {
            return Err("a handshake of the wrong shape");
        };
        let result: InitializeResult =
            serde_json::from_str(result.get()).map_err(|_| "a handshake of the wrong shape")?;
        if result.protocol.major != PROTOCOL.major {
            return Err("speaks another major version of the protocol");
        }
        setup
            .manifest
            .check(&result.descriptor)
            .map_err(|_| "claims more than its manifest")
    }

    fn log_all(&self, lines: &[String]) {
        for line in lines {
            self.log(line);
        }
    }

    /// Counts a failure; after [`Timing::failures`] in a row the plugin
    /// rests, longer each time. Returns the log lines, for the caller to
    /// write once it let go of the state's lock.
    fn fail(&self, state: &mut State, why: Failure) -> Vec<String> {
        let mut lines = vec![format!("{why}; stopped")];
        let timing = self.setup.timing;
        state.failures_in_a_row = state.failures_in_a_row.saturating_add(1);
        if state.failures_in_a_row >= timing.failures {
            let doublings = (state.failures_in_a_row - timing.failures).min(16);
            let rest = timing
                .rest
                .saturating_mul(1 << doublings)
                .min(timing.max_rest);
            state.resting_until = Some(Instant::now() + rest);
            lines.push(format!(
                "failed {} times in a row; not started again for {} s",
                state.failures_in_a_row,
                rest.as_secs()
            ));
        }
        lines
    }

    fn log_refusals(&self, refusals: &[(Refused, usize)]) {
        if refusals.is_empty() {
            return;
        }
        let list: Vec<String> = refusals
            .iter()
            .map(|(kind, n)| {
                let kind = match kind {
                    Refused::KnownDir => "known folders",
                    Refused::Registry => "registry",
                    Refused::Path => "paths",
                };
                format!("{kind} {n}")
            })
            .collect();
        self.log(&format!(
            "host calls refused (not granted): {}",
            list.join(", ")
        ));
    }
}

impl Running {
    fn send(&self, item: Outgoing, deadline: Instant) -> Result<(), Failure> {
        self.outbox.push(item, deadline).map_err(|why| match why {
            outbox::Refused::Full => "it does not read its input",
            outbox::Refused::Broken => "its input broke (it ended)",
        })
    }

    /// Sends one request and serves the plugin until its answer comes. The
    /// answer is the whole line (a result: read it with
    /// [`incoming::parse`]) or the plugin's error.
    fn exchange(
        &mut self,
        host: &GuardedHost<'_>,
        method: &str,
        params: Map<String, Value>,
        deadline: Instant,
        setup: &PluginSetup,
    ) -> Result<Result<String, RpcError>, Failure> {
        self.next_id += 1;
        let id = RequestId::Number(i128::from(self.next_id));
        let request = Message::Request(Request {
            id: id.clone(),
            method: method.to_owned(),
            params,
        });
        self.send(Outgoing::Line(request.to_line()), deadline)?;
        // Only a host call or an answer is progress; notifications are not.
        let mut progress = Instant::now();
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err("the call took too long");
            }
            let quiet_end = progress + setup.timing.quiet;
            if now >= quiet_end {
                return Err("silent in the middle of a call");
            }
            let line = match self.frames.recv_timeout(deadline.min(quiet_end) - now) {
                Ok(Frame::Line(line)) => line,
                Ok(Frame::TooLarge) => return Err("a line over the limit"),
                Ok(Frame::NotUtf8) => return Err("a line that is not UTF-8"),
                Ok(Frame::End) | Err(RecvTimeoutError::Disconnected) => {
                    return Err("it ended in the middle of a call");
                }
                Err(RecvTimeoutError::Timeout) => continue,
            };
            let request = match incoming::parse(&line) {
                Ok(Incoming::Answer { id: got, outcome }) if got == id => {
                    return Ok(match outcome {
                        Ok(_) => Ok(line),
                        Err(error) => Err(error),
                    });
                }
                Ok(Incoming::Answer { .. }) => return Err("an answer to another call"),
                Ok(Incoming::Notification) => continue,
                Ok(Incoming::Request { id, method, params }) => {
                    let small = line.len() <= MAX_SMALL_LINE;
                    let call = if small {
                        protocol::host_call_text(&method, params.map_or("{}", |p| p.get()))
                            .map_err(|e| e.to_rpc(&method))
                    } else {
                        Err(RpcError::new(rpc_codes::INVALID_PARAMS).with("reason", "too_large"))
                    };
                    (id, call)
                }
                Err(()) => return Err("a line that is not a protocol message"),
            };
            drop(line);
            progress = Instant::now();
            let (id, call) = request;
            self.serve_host(host, id, call, deadline)?;
        }
    }

    /// Answers one `host.*` request of the plugin.
    fn serve_host(
        &self,
        host: &GuardedHost<'_>,
        id: RequestId,
        call: Result<HostCall, RpcError>,
        deadline: Instant,
    ) -> Result<(), Failure> {
        let outcome = match call {
            Ok(HostCall::ReadFile { path, max_bytes }) => {
                return match host.read_file(&path, max_bytes) {
                    Ok(bytes) => self.send(Outgoing::File { id, bytes }, deadline),
                    Err(error) => self.answer(id, Err(protocol::host_error(error)), deadline),
                };
            }
            Ok(call) => match serve_host_call(host, &call) {
                Ok(reply) => Ok(protocol::host_result(&reply)),
                Err(error) => Err(protocol::host_error(error)),
            },
            Err(error) => Err(error),
        };
        self.answer(id, outcome, deadline)
    }

    fn answer(
        &self,
        id: RequestId,
        outcome: Result<Value, RpcError>,
        deadline: Instant,
    ) -> Result<(), Failure> {
        let response = Message::Response(Response {
            id: Some(id),
            outcome,
        });
        self.send(Outgoing::Line(response.to_line()), deadline)
    }
}

/// Closes the plugin's input (it ends by itself), then kills it if it did
/// not within `grace`.
fn close(running: Running, grace: Duration) {
    running.outbox.close();
    let ended = running
        .child
        .lock()
        .map(|mut child| child.wait(grace))
        .unwrap_or(false);
    if !ended {
        kill(&running.child);
    }
}

/// The idle watch: stops the plugin once no call came for `idle_stop`.
fn reap_idle(shared: &Shared) {
    let Ok(mut state) = shared.state.lock() else {
        return;
    };
    loop {
        if state.closing {
            return;
        }
        let idle_for = state.last_used.elapsed();
        let stop_after = shared.setup.timing.idle_stop;
        if state.idle.is_some() && idle_for >= stop_after {
            let running = state.idle.take();
            if let Some(running) = &running {
                state.forget(running.generation);
            }
            drop(state);
            if let Some(running) = running {
                shared.log("stopped: no call for a while");
                close(running, shared.setup.timing.grace);
            }
            state = match shared.state.lock() {
                Ok(state) => state,
                Err(_) => return,
            };
            continue;
        }
        let wait = if state.idle.is_some() {
            stop_after.saturating_sub(idle_for)
        } else {
            // Nothing to stop: sleep until a call wakes us.
            Duration::from_secs(3600)
        };
        state = match shared
            .wake
            .wait_timeout(state, wait.max(Duration::from_millis(10)))
        {
            Ok((state, _)) => state,
            Err(_) => return,
        };
    }
}

impl Drop for ProcessProvider {
    fn drop(&mut self) {
        // A graceful end for an idle plugin, then the hard one.
        self.stop();
        self.shutdown();
        if let Some(reaper) = self.reaper.take() {
            let _ = reaper.join();
        }
    }
}

/// What a health call says when the plugin gave no answer.
fn no_answer_health() -> ProviderHealth {
    ProviderHealth {
        state: HealthState::Unavailable,
        issues: Vec::new(),
    }
}

impl LibraryProvider for ProcessProvider {
    /// From the manifest: the plugin is not started for it.
    fn descriptor(&self) -> ProviderDescriptor {
        self.shared.setup.manifest.descriptor()
    }

    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        match self.call(host, &ProviderCall::Health) {
            Ok(ProviderReply::Health(health)) => health,
            _ => no_answer_health(),
        }
    }

    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        match self.call(host, &ProviderCall::Accounts)? {
            ProviderReply::Accounts(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError> {
        match self.call(host, &ProviderCall::Scan(*request))? {
            ProviderReply::Scan(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn playtime(&self, host: &dyn HostApi) -> Result<PlaytimeReport, ProviderError> {
        match self.call(host, &ProviderCall::Playtime)? {
            ProviderReply::Playtime(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        match self.call(host, &ProviderCall::LaunchPlan(Box::new(copy.clone())))? {
            ProviderReply::LaunchPlan(plan) => Ok(plan),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn launch_news(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
        since: Option<ClientCursor>,
    ) -> Result<ClientNews, ProviderError> {
        let call = ProviderCall::LaunchNews {
            copy: Box::new(copy.clone()),
            since,
        };
        match self.call(host, &call)? {
            ProviderReply::LaunchNews(news) => Ok(news),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        match self.call(host, &ProviderCall::ChangeStamp)? {
            ProviderReply::ChangeStamp(stamp) => Ok(stamp),
            _ => Err(ProviderError::Protocol),
        }
    }
}
