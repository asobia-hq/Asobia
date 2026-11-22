//! The daemon side of one connection.
//!
//! ```text
//! let server = Server::new(router, info);
//! let events = server.events();          // the daemon's EventBus
//! server.connection(transport).run()?;   // until the client hangs up
//! ```
//!
//! What [`Connection::run`] does with each line:
//!
//! 1. Frame errors (too long, not UTF-8) and unparsable lines are answered
//!    with an error (id `null` when the id could not be read), and reading
//!    goes on. Only an I/O error, the end of the stream or a closed
//!    outgoing queue (see `bus.rs`) end the connection.
//! 2. `core.hello` is answered right away and must come first; any other
//!    request before it gets `protocol.hello_required`. After it, the
//!    connection gets events.
//! 3. Every other request runs on its own worker thread, so answers can
//!    come back in any order and a slow call does not block the others.
//!    At most `Limits::max_in_flight` run at once (more: `protocol.busy`).
//! 4. The notification `rpc.cancel {"id": ...}` sets the cancel flag of a
//!    running request (unknown ids are ignored). The handler decides: it
//!    stops early with `rpc.cancelled`, or finishes and its real answer is
//!    sent. Other notifications are ignored, as JSON-RPC requires.
//! 5. When the client hangs up, every running request is cancelled; `run`
//!    waits up to [`DETACH_AFTER`] for them and then returns, leaving any
//!    handler that ignores the flag to finish on its own.
//!
//! Nothing a peer sends ends up in a thread name, a log line or a panic.
//! Each line is handled under `catch_unwind`, so even a bug in this file
//! answers `rpc.internal` instead of killing the connection.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::bus::{EventBus, LogFn, Outbox, stderr_log};
use crate::codec::{FrameError, Limits};
use crate::error::{RpcError, codes};
use crate::message::{Message, Notification, Request, RequestId};
use crate::methods::PROTOCOL_VERSION;
use crate::methods::handshake::{Hello, HelloParams, HelloResult, PeerInfo};
use crate::router::{CallContext, Router};
use crate::transport::{FrameSource, Transport};
use crate::{Method, methods};

/// The notification a client sends to cancel one of its running requests.
pub const CANCEL_METHOD: &str = "rpc.cancel";

/// How long [`Connection::run`] waits, after the client hung up, for the
/// cancelled requests to end before it returns without them.
pub const DETACH_AFTER: Duration = Duration::from_secs(2);

/// What the server says about itself in `core.hello`.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub features: Vec<String>,
}

/// The methods, settings and event bus shared by all connections of a
/// daemon.
pub struct Server {
    router: Arc<Router>,
    info: ServerInfo,
    limits: Limits,
    events: EventBus,
    log: LogFn,
}

impl Server {
    pub fn new(router: Router, info: ServerInfo) -> Self {
        Self {
            router: Arc::new(router),
            info,
            limits: Limits::default(),
            events: EventBus::new(),
            log: stderr_log(),
        }
    }

    /// Sets `max_in_flight`, `max_queued_bytes` and the frame limit for
    /// sending. The frame limit for reading is applied where the bytes are
    /// read, so it is given to the transport too
    /// ([`StreamTransport::new`](crate::StreamTransport::new)).
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Where the server reports closed connections and dropped events
    /// (never with data from the peer). Default: stderr.
    pub fn with_log(mut self, log: LogFn) -> Self {
        self.events = EventBus::with_log(Arc::clone(&log));
        self.log = log;
        self
    }

    /// The daemon's events: emit on it from anywhere; every greeted
    /// connection gets them.
    pub fn events(&self) -> EventBus {
        self.events.clone()
    }

    /// Takes a new connection and starts its writer thread. Nothing is read
    /// until [`Connection::run`].
    pub fn connection<T: Transport>(&self, transport: T) -> Connection<T::Source> {
        let (source, sink) = transport.split();
        Connection {
            source,
            outbox: Outbox::start(sink, self.limits, Arc::clone(&self.log)),
            router: Arc::clone(&self.router),
            info: self.info.clone(),
            events: self.events.clone(),
            max_in_flight: self.limits.max_in_flight,
            greeted: false,
            greeted_flag: Arc::new(AtomicBool::new(false)),
            in_flight: Arc::new(InFlight::default()),
        }
    }
}

/// One client connection on the daemon side.
pub struct Connection<S> {
    source: S,
    outbox: Arc<Outbox>,
    router: Arc<Router>,
    info: ServerInfo,
    events: EventBus,
    max_in_flight: usize,
    greeted: bool,
    /// The same as `greeted`, for whoever watches the connection from
    /// outside (see [`Connection::greeted_flag`]).
    greeted_flag: Arc<AtomicBool>,
    in_flight: Arc<InFlight>,
}

impl<S> Connection<S> {
    /// Becomes true once the client's `core.hello` was answered. The daemon
    /// watches it to close a connection that does not greet in time: only
    /// closing the transport frees a reader that waits for a silent
    /// client, and the transport is not this crate's.
    pub fn greeted_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.greeted_flag)
    }
}

impl<S: FrameSource> Connection<S> {
    /// Serves the connection until the client closes it, then cancels what
    /// still runs (see the module docs, point 5).
    pub fn run(mut self) -> Result<(), FrameError> {
        let result = self.read_loop();
        self.in_flight.cancel_all();
        self.in_flight.wait_until_empty(DETACH_AFTER);
        self.outbox.close();
        result
    }

    fn read_loop(&mut self) -> Result<(), FrameError> {
        while !self.outbox.is_closed() {
            let frame = match self.source.recv() {
                Ok(Some(frame)) => frame,
                Ok(None) | Err(FrameError::Truncated) => return Ok(()),
                Err(FrameError::TooLarge { limit }) => {
                    let err = RpcError::new(codes::FRAME_TOO_LARGE).with("limit", limit);
                    self.outbox.answer(None, Err(err));
                    continue;
                }
                Err(FrameError::NotUtf8) => {
                    self.outbox
                        .answer(None, Err(RpcError::new(codes::PARSE_ERROR)));
                    continue;
                }
                Err(e) => return Err(e),
            };
            self.on_frame(&frame);
        }
        Ok(())
    }

    /// Handles one line. Parsing comes first, so when handling then panics
    /// (a bug in this file), the answer carries the request's own id.
    fn on_frame(&mut self, frame: &str) {
        let parsed = guarded(&self.outbox, None, || Message::parse(frame));
        match parsed {
            None => {}
            Some(Err(invalid)) => self.outbox.answer(invalid.id, Err(invalid.error)),
            Some(Ok(Message::Request(request))) => {
                let id = request.id.clone();
                let outbox = Arc::clone(&self.outbox);
                guarded(&outbox, Some(id), || self.on_request(request));
            }
            Some(Ok(Message::Notification(note))) => {
                // A notification is never answered, not even after a panic.
                let _ = catch_unwind(AssertUnwindSafe(|| self.on_notification(&note)));
            }
            // The daemon sends no requests in protocol v1, so there is
            // nothing a response could answer.
            Some(Ok(Message::Response(_))) => {}
        }
    }

    fn on_request(&mut self, request: Request) {
        if request.method == Hello::NAME {
            let outcome = self.hello(request.params);
            self.outbox.answer(Some(request.id), outcome);
            return;
        }
        if !self.greeted {
            self.outbox
                .answer(Some(request.id), Err(RpcError::new(codes::HELLO_REQUIRED)));
            return;
        }
        match self.in_flight.start(&request.id, self.max_in_flight) {
            Ok(cancelled) => self.spawn_worker(request, cancelled),
            Err(err) => self.outbox.answer(Some(request.id), Err(err)),
        }
    }

    /// Runs one request on its own thread and sends its answer.
    fn spawn_worker(&self, request: Request, cancelled: Arc<AtomicBool>) {
        let router = Arc::clone(&self.router);
        let outbox = Arc::clone(&self.outbox);
        let in_flight = Arc::clone(&self.in_flight);
        let ctx = CallContext::new(Arc::clone(&cancelled), self.events.clone());
        let id = request.id.clone();
        // A fixed thread name: the method name comes from the peer.
        let spawned = std::thread::Builder::new()
            .name("rpc worker".into())
            .spawn(move || {
                let Request { id, method, params } = request;
                let outcome = if cancelled.load(Ordering::Acquire) {
                    // Cancelled before the handler got to run.
                    Err(RpcError::cancelled())
                } else {
                    catch_unwind(AssertUnwindSafe(|| router.handle(&method, params, &ctx)))
                        .unwrap_or_else(|_| Err(RpcError::internal()))
                };
                // Free the id first, then answer: a client that reuses the
                // id after the answer never meets `protocol.duplicate_id`.
                in_flight.finish(&id);
                outbox.answer(Some(id), outcome);
            });
        if spawned.is_err() {
            self.in_flight.finish(&id);
            self.outbox
                .answer(Some(id), Err(RpcError::new(codes::BUSY)));
        }
    }

    fn hello(&mut self, params: Map<String, Value>) -> Result<Value, RpcError> {
        if self.greeted {
            return Err(RpcError::new(codes::HELLO_REPEATED));
        }
        let params: HelloParams = serde_json::from_value(Value::Object(params))
            .map_err(|_| RpcError::new(codes::INVALID_PARAMS))?;
        if params.protocol.major != PROTOCOL_VERSION.major {
            return Err(RpcError::new(codes::VERSION_MISMATCH)
                .with("server_major", PROTOCOL_VERSION.major)
                .with("client_major", params.protocol.major));
        }
        let result = HelloResult {
            protocol: methods::PROTOCOL_VERSION,
            server: PeerInfo {
                name: self.info.name.clone(),
                version: self.info.version.clone(),
            },
            features: self.info.features.clone(),
        };
        let result = serde_json::to_value(result).map_err(|_| RpcError::internal())?;
        self.greeted = true;
        self.greeted_flag.store(true, Ordering::Release);
        self.events.subscribe(&self.outbox);
        Ok(result)
    }

    fn on_notification(&self, note: &Notification) {
        if note.method != CANCEL_METHOD {
            return;
        }
        if let Some(id) = note.params.get("id").and_then(RequestId::from_json) {
            self.in_flight.cancel(&id);
        }
    }
}

/// Runs `f`; if it panics, answers `rpc.internal` under `id` (`null` when
/// the id is not known yet) and returns `None`.
fn guarded<T>(outbox: &Outbox, id: Option<RequestId>, f: impl FnOnce() -> T) -> Option<T> {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(value) => Some(value),
        Err(_) => {
            outbox.answer(id, Err(RpcError::internal()));
            None
        }
    }
}

/// The requests of one connection that are running, with their cancel
/// flags.
#[derive(Default)]
struct InFlight {
    running: Mutex<HashMap<RequestId, Arc<AtomicBool>>>,
    /// Notified whenever a request finishes.
    finished: Condvar,
}

impl InFlight {
    fn start(&self, id: &RequestId, max: usize) -> Result<Arc<AtomicBool>, RpcError> {
        let mut running = self.running.lock().map_err(|_| RpcError::internal())?;
        if running.contains_key(id) {
            return Err(RpcError::new(codes::DUPLICATE_ID));
        }
        if running.len() >= max {
            return Err(RpcError::new(codes::BUSY));
        }
        let flag = Arc::new(AtomicBool::new(false));
        running.insert(id.clone(), Arc::clone(&flag));
        Ok(flag)
    }

    fn finish(&self, id: &RequestId) {
        if let Ok(mut running) = self.running.lock() {
            running.remove(id);
        }
        self.finished.notify_all();
    }

    fn cancel(&self, id: &RequestId) {
        if let Ok(running) = self.running.lock()
            && let Some(flag) = running.get(id)
        {
            flag.store(true, Ordering::Release);
        }
    }

    fn cancel_all(&self) {
        if let Ok(running) = self.running.lock() {
            for flag in running.values() {
                flag.store(true, Ordering::Release);
            }
        }
    }

    fn wait_until_empty(&self, timeout: Duration) {
        if let Ok(running) = self.running.lock() {
            let _ = self
                .finished
                .wait_timeout_while(running, timeout, |running| !running.is_empty());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::loopback;

    #[test]
    fn the_greeted_flag_follows_the_hello() {
        let server = Server::new(
            Router::new(),
            ServerInfo {
                name: "test".into(),
                version: "0".into(),
                features: Vec::new(),
            },
        );
        let (server_side, client_side) = loopback(Limits::default());
        let connection = server.connection(server_side);
        let greeted = connection.greeted_flag();
        let running = std::thread::spawn(move || connection.run());
        let (client, _events) = crate::Client::new(client_side).unwrap();
        assert!(!greeted.load(Ordering::Acquire));
        client.hello("test", "0").unwrap();
        assert!(greeted.load(Ordering::Acquire));
        client.close();
        running.join().unwrap().unwrap();
    }

    /// N4 of the second review: a panic while handling a request whose id
    /// was read answers under that id, not `null`.
    #[test]
    fn a_panic_after_the_id_was_read_answers_with_that_id() {
        let (server_side, client_side) = loopback(Limits::default());
        let (_server_source, server_sink) = server_side.split();
        let (mut client_source, _client_sink) = client_side.split();
        let outbox = Outbox::start(server_sink, Limits::default(), stderr_log());
        let result: Option<()> = guarded(&outbox, Some(RequestId::Number(7)), || {
            panic!("a bug while handling request 7")
        });
        assert_eq!(result, None);
        let line = client_source.recv().unwrap().unwrap();
        let Ok(Message::Response(answer)) = Message::parse(&line) else {
            panic!("not a response: {line}")
        };
        assert_eq!(answer.id, Some(RequestId::Number(7)));
        assert_eq!(answer.outcome.unwrap_err().kind, "rpc.internal");
    }
}
