//! The daemon's side: [`ProcessProvider`], a [`LibraryProvider`] whose
//! answers come from a plugin process.
//!
//! The core calls it like any provider. Each call starts the plugin when it
//! is not running, sends one request, serves the plugin's `host.*` calls
//! through a [`GuardedHost`] (only what the manifest grants) and waits for
//! the answer. The daemon never waits without end and never dies with the
//! plugin:
//!
//! | The plugin | What happens |
//! |---|---|
//! | says nothing for [`Timing::quiet`] during a call | killed; the call fails with `provider.protocol` |
//! | is still busy when the call's time is up ([`Timing::short_call`], [`Timing::long_call`]) | the same |
//! | writes a line over [`Limits::max_line`], not UTF-8, not a JSON-RPC message, or an answer to another call | the same |
//! | ends (crashes) | the same |
//! | answers a call with an error | the error is the call's answer; the plugin keeps running |
//! | asks the host for more than it was granted | that host call is refused (`not_allowed`), the refusals are logged by kind |
//! | fails [`Timing::failures`] times within [`Timing::failure_window`] | not started again for [`Timing::rest`]; calls fail at once |
//! | gets no call for [`Timing::idle_stop`] | its input is closed (it ends); killed if it does not within [`Timing::grace`] |
//!
//! "Killed" means [`PluginChild::kill`]: the daemon's own process code
//! (`asobia-platform`, a Job Object on Windows) ends the plugin and
//! everything it started. This crate has no OS code: the program is
//! started by a [`Spawn`] the caller gives.
//!
//! One call at a time: a second caller waits for the first call to end.

use std::io::{self, BufReader, BufWriter, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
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
use asobia_rpc::codec::{FrameError, LineReader};
use asobia_rpc::error::codes as rpc_codes;
use asobia_rpc::message::{Message, Request, RequestId, Response};
use base64::engine::general_purpose::STANDARD as BASE64;
use base64::write::EncoderWriter;
use serde_json::{Map, Value};

use crate::guard::{Grants, GuardedHost, Refused};
use crate::manifest::PluginManifest;
use crate::protocol::{self, HostInfo, InitializeParams, InitializeResult, PROTOCOL, methods};

/// The longest line the daemon reads from a plugin: a scan of a library at
/// the provider's caps (20 000 copies, 256 accounts) is well under it.
pub const MAX_PLUGIN_LINE: usize = 64 * 1024 * 1024;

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
    /// Ends the plugin now, with everything it started. Harmless when it
    /// has ended already.
    fn kill(&mut self);
    /// Waits up to `within` for the plugin to end by itself; true if it did.
    fn wait(&mut self, within: Duration) -> bool;
}

/// The clocks of a plugin. See the module docs for what each one does.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// The longest silence of the plugin while a call is open.
    pub quiet: Duration,
    /// The time `initialize` may take.
    pub start: Duration,
    /// The time a quick call may take (health, launch plan, stamp).
    pub short_call: Duration,
    /// The time a scan, the accounts or the play time may take.
    pub long_call: Duration,
    /// A plugin without a call for this long is stopped.
    pub idle_stop: Duration,
    /// How long a stopped plugin may take to end by itself.
    pub grace: Duration,
    /// This many failures within `failure_window` ...
    pub failures: usize,
    pub failure_window: Duration,
    /// ... and the plugin is not started again for this long.
    pub rest: Duration,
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
            failure_window: Duration::from_secs(60),
            rest: Duration::from_secs(30),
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

struct Shared {
    setup: PluginSetup,
    state: Mutex<State>,
    /// Wakes the idle reaper: a call ended, or the provider is dropped.
    wake: Condvar,
}

struct State {
    running: Option<Running>,
    /// When the last failures happened, within the failure window.
    failures: Vec<Instant>,
    resting_until: Option<Instant>,
    last_used: Instant,
    closing: bool,
}

/// What the reader thread hands over.
enum Frame {
    Line(String),
    TooLarge,
    NotUtf8,
    End,
}

/// One started plugin process.
struct Running {
    child: Box<dyn PluginChild>,
    /// `None` once closed (the plugin then sees the end of its input).
    input: Option<BufWriter<Box<dyn Write + Send>>>,
    frames: Receiver<Frame>,
    next_id: u64,
    grants: Arc<Grants>,
}

/// Why a plugin was stopped in the middle of a call. Fixed texts for the
/// log: never anything the plugin wrote.
type Failure = &'static str;

impl Drop for Running {
    fn drop(&mut self) {
        self.input = None;
        self.child.kill();
    }
}

impl ProcessProvider {
    /// Nothing starts yet: the plugin starts with the first call.
    pub fn new(setup: PluginSetup) -> Self {
        let shared = Arc::new(Shared {
            setup,
            state: Mutex::new(State {
                running: None,
                failures: Vec::new(),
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
            .is_ok_and(|state| state.running.is_some())
    }

    /// Stops the plugin now if it runs; the next call starts it again.
    pub fn stop(&self) {
        let running = self
            .shared
            .state
            .lock()
            .ok()
            .and_then(|mut state| state.running.take());
        if let Some(running) = running {
            close(running, self.shared.setup.timing.grace);
        }
    }

    fn call(
        &self,
        host: &dyn HostApi,
        call: &ProviderCall,
    ) -> Result<ProviderReply, ProviderError> {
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
        let mut state = self.shared.lock()?;
        let outcome = self
            .shared
            .call_locked(&mut state, host, method, params, limit);
        state.last_used = Instant::now();
        drop(state);
        self.shared.wake.notify_all();
        match outcome? {
            Ok(result) => match protocol::provider_reply(call, result) {
                Ok(reply) => Ok(reply),
                Err(_) => {
                    // An answer of the wrong shape: the plugin and the
                    // daemon disagree on the protocol. Stop it.
                    let mut state = self.shared.lock()?;
                    self.shared.fail(&mut state, "an answer of the wrong shape");
                    Err(ProviderError::Protocol)
                }
            },
            Err(error) if error.code == rpc_codes::METHOD_NOT_FOUND.code => {
                Err(ProviderError::Unsupported)
            }
            Err(error) => Err(protocol::provider_error_from(&error)),
        }
    }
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

impl Shared {
    fn log(&self, what: &str) {
        (self.setup.log)(&format!("plugin {}: {what}", self.setup.manifest.id));
    }

    fn lock(&self) -> Result<MutexGuard<'_, State>, ProviderError> {
        self.state.lock().map_err(|_| ProviderError::Protocol)
    }

    /// One call: start the plugin if needed, send, serve its host calls,
    /// wait. `Err` when there was no answer (the plugin was stopped).
    fn call_locked(
        &self,
        state: &mut State,
        host: &dyn HostApi,
        method: &str,
        params: Map<String, Value>,
        limit: Duration,
    ) -> Result<Result<Value, RpcError>, ProviderError> {
        if let Some(until) = state.resting_until {
            if Instant::now() < until {
                return Err(ProviderError::Protocol);
            }
            state.resting_until = None;
        }
        if state.running.is_none() {
            match self.start(host) {
                Ok(running) => state.running = Some(running),
                Err(why) => {
                    self.fail(state, why);
                    return Err(ProviderError::Protocol);
                }
            }
        }
        let Some(running) = state.running.as_mut() else {
            return Err(ProviderError::Protocol);
        };
        let grants = Arc::clone(&running.grants);
        let guarded = GuardedHost::new(host, &grants);
        let deadline = Instant::now() + limit;
        let outcome = running.exchange(&guarded, method, params, deadline, &self.setup);
        self.log_refusals(&guarded.refusals());
        match outcome {
            Ok(answer) => Ok(answer),
            Err(why) => {
                self.fail(state, why);
                Err(ProviderError::Protocol)
            }
        }
    }

    /// Starts the program and shakes hands.
    fn start(&self, host: &dyn HostApi) -> Result<Running, Failure> {
        let setup = &self.setup;
        let spawned = setup
            .spawn
            .spawn()
            .map_err(|_| "could not start its program")?;
        let (sender, frames) = mpsc::sync_channel(1);
        let max_line = setup.limits.max_line;
        let output = spawned.output;
        thread::Builder::new()
            .name(format!("plugin {} output", setup.manifest.id))
            .spawn(move || read_frames(output, max_line, &sender))
            .map_err(|_| "could not start the thread that reads it")?;
        let mut running = Running {
            child: spawned.child,
            input: Some(BufWriter::new(spawned.input)),
            frames,
            next_id: 0,
            grants: Arc::new(Grants::resolve(&setup.manifest.permissions, host)),
        };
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
        let deadline = Instant::now() + setup.timing.start;
        let answer = running.exchange(&guarded, methods::INITIALIZE, params, deadline, setup)?;
        let result: InitializeResult = answer.map_err(|_| "refused to start").and_then(|v| {
            serde_json::from_value(v).map_err(|_| "a handshake of the wrong shape")
        })?;
        if result.protocol.major != PROTOCOL.major {
            return Err("speaks another major version of the protocol");
        }
        setup
            .manifest
            .check(&result.descriptor)
            .map_err(|_| "claims more than its manifest")?;
        self.log("started");
        Ok(running)
    }

    /// Stops the running plugin after a failure and counts the failure.
    fn fail(&self, state: &mut State, why: Failure) {
        if let Some(running) = state.running.take() {
            drop(running); // kills it
        }
        self.log(&format!("{why}; stopped"));
        let now = Instant::now();
        let timing = self.setup.timing;
        state
            .failures
            .retain(|at| now.saturating_duration_since(*at) < timing.failure_window);
        state.failures.push(now);
        if state.failures.len() >= timing.failures {
            state.failures.clear();
            state.resting_until = Some(now + timing.rest);
            self.log(&format!(
                "failed {} times within {} s; not started again for {} s",
                timing.failures,
                timing.failure_window.as_secs(),
                timing.rest.as_secs()
            ));
        }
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
    fn write_line(&mut self, line: &str) -> Result<(), Failure> {
        let input = self.input.as_mut().ok_or("its input is closed")?;
        input
            .write_all(line.as_bytes())
            .and_then(|()| input.write_all(b"\n"))
            .and_then(|()| input.flush())
            .map_err(|_| "its input broke (it ended)")
    }

    /// Sends one request and serves the plugin until its answer comes.
    fn exchange(
        &mut self,
        host: &GuardedHost<'_>,
        method: &str,
        params: Map<String, Value>,
        deadline: Instant,
        setup: &PluginSetup,
    ) -> Result<Result<Value, RpcError>, Failure> {
        self.next_id += 1;
        let id = RequestId::Number(i128::from(self.next_id));
        let request = Message::Request(Request {
            id: id.clone(),
            method: method.to_owned(),
            params,
        });
        self.write_line(&request.to_line())?;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err("the call took too long");
            }
            let wait = setup.timing.quiet.min(deadline - now);
            let line = match self.frames.recv_timeout(wait) {
                Ok(Frame::Line(line)) => line,
                Ok(Frame::TooLarge) => return Err("a line over the limit"),
                Ok(Frame::NotUtf8) => return Err("a line that is not UTF-8"),
                Ok(Frame::End) | Err(RecvTimeoutError::Disconnected) => {
                    return Err("it ended in the middle of a call");
                }
                Err(RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    return Err("the call took too long");
                }
                Err(RecvTimeoutError::Timeout) => return Err("silent in the middle of a call"),
            };
            match Message::parse(&line) {
                Ok(Message::Response(Response {
                    id: Some(got),
                    outcome,
                })) if got == id => {
                    return Ok(outcome);
                }
                Ok(Message::Request(request)) => self.serve_host(host, request)?,
                // The protocol has no notifications from the plugin yet;
                // a newer plugin's are ignored.
                Ok(Message::Notification(_)) => {}
                Ok(Message::Response(_)) => return Err("an answer to another call"),
                Err(_) => return Err("a line that is not a protocol message"),
            }
        }
    }

    /// Answers one `host.*` request of the plugin.
    fn serve_host(&mut self, host: &GuardedHost<'_>, request: Request) -> Result<(), Failure> {
        let call = match protocol::host_call(&request.method, &request.params) {
            Ok(call) => call,
            Err(error) => {
                let response = Message::Response(Response {
                    id: Some(request.id),
                    outcome: Err(error.to_rpc(&request.method)),
                });
                return self.write_line(&response.to_line());
            }
        };
        if let HostCall::ReadFile { path, max_bytes } = &call {
            return match host.read_file(path, *max_bytes) {
                Ok(bytes) => self.write_file_answer(&request.id, &bytes),
                Err(error) => self.answer(request.id, Err(protocol::host_error(error))),
            };
        }
        let outcome = match serve_host_call(host, &call) {
            Ok(reply) => Ok(protocol::host_result(&reply)),
            Err(error) => Err(protocol::host_error(error)),
        };
        self.answer(request.id, outcome)
    }

    fn answer(&mut self, id: RequestId, outcome: Result<Value, RpcError>) -> Result<(), Failure> {
        let response = Message::Response(Response {
            id: Some(id),
            outcome,
        });
        self.write_line(&response.to_line())
    }

    /// The answer to `host.read_file`, written straight into the pipe: the
    /// file's base64 never sits whole in the daemon's memory.
    fn write_file_answer(&mut self, id: &RequestId, bytes: &[u8]) -> Result<(), Failure> {
        let input = self.input.as_mut().ok_or("its input is closed")?;
        write_file_answer(input, id, bytes).map_err(|_| "its input broke (it ended)")
    }
}

/// `{"jsonrpc":"2.0","id":<id>,"result":"<base64>"}` and a line break.
/// The same line `protocol::host_result` would make, without holding the
/// whole base64 text.
pub fn write_file_answer(out: &mut impl Write, id: &RequestId, bytes: &[u8]) -> io::Result<()> {
    let id = match id {
        RequestId::Number(n) => n.to_string(),
        RequestId::Text(text) => serde_json::to_string(text).map_err(io::Error::other)?,
    };
    write!(out, r#"{{"jsonrpc":"2.0","id":{id},"result":""#)?;
    {
        let mut encoder = EncoderWriter::new(&mut *out, &BASE64);
        encoder.write_all(bytes)?;
        encoder.finish()?;
    }
    out.write_all(b"\"}\n")?;
    out.flush()
}

/// The reader thread: lines from the plugin's output, until it ends or the
/// daemon stops listening.
fn read_frames(output: Box<dyn Read + Send>, max_line: usize, sender: &SyncSender<Frame>) {
    let mut reader = LineReader::new(BufReader::new(output), max_line);
    loop {
        let (frame, last) = match reader.read_frame() {
            Ok(Some(line)) => (Frame::Line(line), false),
            Ok(None) => (Frame::End, true),
            Err(FrameError::TooLarge { .. }) => (Frame::TooLarge, true),
            Err(FrameError::NotUtf8) => (Frame::NotUtf8, true),
            Err(_) => (Frame::End, true),
        };
        if sender.send(frame).is_err() || last {
            return;
        }
    }
}

/// Closes the plugin's input (it ends by itself), then kills it if it did
/// not within `grace`.
fn close(mut running: Running, grace: Duration) {
    running.input = None;
    if !running.child.wait(grace) {
        running.child.kill();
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
        let idle = state.last_used.elapsed();
        let stop_after = shared.setup.timing.idle_stop;
        if state.running.is_some() && idle >= stop_after {
            let running = state.running.take();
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
        let wait = if state.running.is_some() {
            stop_after.saturating_sub(idle)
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
        let running = match self.shared.state.lock() {
            Ok(mut state) => {
                state.closing = true;
                state.running.take()
            }
            Err(_) => None,
        };
        self.shared.wake.notify_all();
        if let Some(reaper) = self.reaper.take() {
            let _ = reaper.join();
        }
        if let Some(running) = running {
            close(running, self.shared.setup.timing.grace);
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
