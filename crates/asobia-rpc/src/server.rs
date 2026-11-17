//! The daemon side of one connection.
//!
//! ```text
//! let conn = server.connection(transport);
//! event_bus.add(conn.notifier());   // events for this client
//! conn.run()?;                      // until the client hangs up
//! ```
//!
//! What [`Connection::run`] does with each line:
//!
//! 1. Frame errors (too long, not UTF-8) and unparsable lines are answered
//!    with an error (id `null` when the id could not be read), and reading
//!    goes on. Only an I/O error ends the connection.
//! 2. `core.hello` is answered right away and must come first; any other
//!    request before it gets `protocol.hello_required`.
//! 3. Every other request runs on its own worker thread, so answers can
//!    come back in any order and a slow call does not block the others.
//!    At most `Limits::max_in_flight` run at once (more: `protocol.busy`).
//! 4. The notification `rpc.cancel {"id": ...}` marks a running request as
//!    cancelled; its answer becomes `rpc.cancelled`. Unknown notifications
//!    are ignored, as JSON-RPC requires.

use std::collections::HashMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use serde_json::{Map, Value};

use crate::codec::{FrameError, Limits};
use crate::error::{RpcError, codes};
use crate::message::{Message, Notification, Request, RequestId, Response};
use crate::method::{Event, EventEnvelope};
use crate::methods::PROTOCOL_VERSION;
use crate::methods::handshake::{Hello, HelloParams, HelloResult, PeerInfo};
use crate::router::{CallContext, Router};
use crate::transport::{FrameSink, FrameSource, Transport};
use crate::{Method, methods};

/// The notification a client sends to cancel one of its running requests.
pub const CANCEL_METHOD: &str = "rpc.cancel";

/// What the server says about itself in `core.hello`.
#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub name: String,
    pub version: String,
    pub features: Vec<String>,
}

/// The methods and settings shared by all connections of a daemon.
pub struct Server {
    router: Arc<Router>,
    info: ServerInfo,
    limits: Limits,
}

impl Server {
    pub fn new(router: Router, info: ServerInfo) -> Self {
        Self {
            router: Arc::new(router),
            info,
            limits: Limits::default(),
        }
    }

    /// Sets `max_in_flight`. The frame size limit is applied where the
    /// bytes are read, so it is given to the transport
    /// ([`StreamTransport::new`](crate::StreamTransport::new)).
    pub fn with_limits(mut self, limits: Limits) -> Self {
        self.limits = limits;
        self
    }

    /// Takes a new connection. Nothing is read until [`Connection::run`].
    pub fn connection<T: Transport>(&self, transport: T) -> Connection<T::Source> {
        let (source, sink) = transport.split();
        Connection {
            source,
            outbox: Notifier::new(sink),
            router: Arc::clone(&self.router),
            info: self.info.clone(),
            max_in_flight: self.limits.max_in_flight,
            greeted: false,
            in_flight: Arc::new(Mutex::new(HashMap::new())),
            workers: Vec::new(),
        }
    }
}

/// Cancel flags of the requests that are running, by id.
type InFlight = Arc<Mutex<HashMap<RequestId, Arc<AtomicBool>>>>;

/// One client connection on the daemon side.
pub struct Connection<S> {
    source: S,
    outbox: Notifier,
    router: Arc<Router>,
    info: ServerInfo,
    max_in_flight: usize,
    greeted: bool,
    in_flight: InFlight,
    workers: Vec<JoinHandle<()>>,
}

impl<S: FrameSource> Connection<S> {
    /// The handle to push events to this client. Keep a clone wherever
    /// events come from; it stops working when the client hangs up.
    pub fn notifier(&self) -> Notifier {
        self.outbox.clone()
    }

    /// Serves the connection until the client closes it. Returns after all
    /// running requests have finished.
    pub fn run(mut self) -> Result<(), FrameError> {
        let result = self.read_loop();
        for worker in self.workers.drain(..) {
            // A worker that panicked already answered `rpc.internal`
            // (see `spawn_worker`); nothing more to do here.
            let _ = worker.join();
        }
        result
    }

    fn read_loop(&mut self) -> Result<(), FrameError> {
        loop {
            let frame = match self.source.recv() {
                Ok(Some(frame)) => frame,
                Ok(None) | Err(FrameError::Truncated) => return Ok(()),
                Err(FrameError::TooLarge { limit }) => {
                    let err = RpcError::new(codes::FRAME_TOO_LARGE).with("limit", limit);
                    self.answer(None, Err(err));
                    continue;
                }
                Err(FrameError::NotUtf8) => {
                    self.answer(None, Err(RpcError::new(codes::PARSE_ERROR)));
                    continue;
                }
                Err(e) => return Err(e),
            };
            match Message::parse(&frame) {
                Err(invalid) => self.answer(invalid.id, Err(invalid.error)),
                Ok(Message::Request(request)) => self.on_request(request),
                Ok(Message::Notification(note)) => self.on_notification(&note),
                // The daemon sends no requests in protocol v1, so there is
                // nothing a response could answer.
                Ok(Message::Response(_)) => {}
            }
        }
    }

    fn on_request(&mut self, request: Request) {
        if request.method == Hello::NAME {
            let outcome = self.hello(request.params);
            self.answer(Some(request.id), outcome);
            return;
        }
        if !self.greeted {
            self.answer(Some(request.id), Err(RpcError::new(codes::HELLO_REQUIRED)));
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        let refusal = {
            let Ok(mut running) = self.in_flight.lock() else {
                self.answer(Some(request.id), Err(RpcError::internal()));
                return;
            };
            if running.contains_key(&request.id) {
                Some(RpcError::new(codes::DUPLICATE_ID))
            } else if running.len() >= self.max_in_flight {
                Some(RpcError::new(codes::BUSY).retryable())
            } else {
                running.insert(request.id.clone(), Arc::clone(&cancelled));
                None
            }
        };
        match refusal {
            Some(err) => self.answer(Some(request.id), Err(err)),
            None => self.spawn_worker(request, cancelled),
        }
    }

    /// Runs one request on its own thread and sends its answer.
    fn spawn_worker(&mut self, request: Request, cancelled: Arc<AtomicBool>) {
        self.workers.retain(|w| !w.is_finished());
        let router = Arc::clone(&self.router);
        let outbox = self.outbox.clone();
        let in_flight = Arc::clone(&self.in_flight);
        let id = request.id.clone();
        let ctx = CallContext::new(Arc::clone(&cancelled), self.outbox.clone());
        let spawned = std::thread::Builder::new()
            .name(format!("rpc {}", request.method))
            .spawn(move || {
                let Request { id, method, params } = request;
                let outcome =
                    catch_unwind(AssertUnwindSafe(|| router.handle(&method, params, &ctx)))
                        .unwrap_or_else(|_| Err(RpcError::internal()));
                if let Ok(mut running) = in_flight.lock() {
                    running.remove(&id);
                }
                let outcome = if cancelled.load(Ordering::Acquire) {
                    Err(RpcError::cancelled())
                } else {
                    outcome
                };
                // The client may be gone already; then nobody waits.
                let _ = outbox.send_message(&Message::Response(Response {
                    id: Some(id),
                    outcome,
                }));
            });
        match spawned {
            Ok(handle) => self.workers.push(handle),
            Err(_) => {
                if let Ok(mut running) = self.in_flight.lock() {
                    running.remove(&id);
                }
                self.answer(Some(id), Err(RpcError::new(codes::BUSY).retryable()));
            }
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
        self.greeted = true;
        self.outbox.events_open.store(true, Ordering::Release);
        let result = HelloResult {
            protocol: methods::PROTOCOL_VERSION,
            server: PeerInfo {
                name: self.info.name.clone(),
                version: self.info.version.clone(),
            },
            features: self.info.features.clone(),
        };
        serde_json::to_value(result).map_err(|_| RpcError::internal())
    }

    fn on_notification(&self, note: &Notification) {
        if note.method != CANCEL_METHOD {
            return;
        }
        let Some(id) = note.params.get("id").and_then(RequestId::from_json) else {
            return;
        };
        if let Ok(running) = self.in_flight.lock()
            && let Some(flag) = running.get(&id)
        {
            flag.store(true, Ordering::Release);
        }
    }

    fn answer(&self, id: Option<RequestId>, outcome: Result<Value, RpcError>) {
        // A failed send means the client is gone; the read loop will see
        // the end of the stream next.
        let _ = self
            .outbox
            .send_message(&Message::Response(Response { id, outcome }));
    }
}

/// Sends messages on one connection: answers from workers and events from
/// anywhere. Cheap to clone; all clones share one writer and lock it per
/// message, so lines never interleave.
///
/// Events flow only after the client's `core.hello` succeeded; earlier ones
/// are dropped (the client reads the state after its hello anyway).
#[derive(Clone)]
pub struct Notifier {
    sink: Option<Arc<Mutex<Box<dyn FrameSink>>>>,
    events_open: Arc<AtomicBool>,
}

#[derive(Debug, thiserror::Error)]
pub enum EmitError {
    #[error("the event payload is not a JSON object")]
    NotAnObject,
    #[error("the event payload could not be encoded: {0}")]
    Encode(#[from] serde_json::Error),
    #[error(transparent)]
    Send(#[from] FrameError),
}

impl Notifier {
    pub fn new(sink: impl FrameSink) -> Self {
        Self {
            sink: Some(Arc::new(Mutex::new(Box::new(sink)))),
            events_open: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A notifier that drops everything (see [`CallContext::detached`]).
    pub fn disconnected() -> Self {
        Self {
            sink: None,
            events_open: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Sends event `E` with the daemon's event number `seq`. Before the
    /// client's hello the event is dropped and `Ok` returned.
    pub fn emit<E: Event>(&self, seq: u64, payload: E::Payload) -> Result<(), EmitError> {
        if !self.events_open.load(Ordering::Acquire) {
            return Ok(());
        }
        let Value::Object(params) = serde_json::to_value(EventEnvelope { seq, payload })? else {
            return Err(EmitError::NotAnObject);
        };
        let note = Notification {
            method: E::NAME.to_string(),
            params,
        };
        Ok(self.send_message(&Message::Notification(note))?)
    }

    pub(crate) fn send_message(&self, message: &Message) -> Result<(), FrameError> {
        let Some(sink) = &self.sink else {
            return Ok(());
        };
        let mut sink = sink
            .lock()
            .map_err(|_| FrameError::Io(std::io::Error::other("writer lock poisoned")))?;
        sink.send(&message.to_line())
    }
}
