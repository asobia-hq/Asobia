//! The caller side of a connection: the window, the command line.
//!
//! A [`Client`] is cheap to clone and can be used from many threads. One
//! background thread reads everything the server sends: an answer wakes
//! the caller waiting for that id (answers may come in any order), and an
//! event goes to the [`EventStream`].
//!
//! What the client sends goes through the same outgoing queue as on the
//! server (`bus.rs`): one writer thread owns the writing side, so a daemon
//! that stops reading never blocks a call, `close` or a drop. A call that is
//! never answered ends with its timeout.
//!
//! The connection closes when the last `Client` handle is dropped (or on
//! [`Client::close`]): the queue is closed, the writer thread drops the
//! writing side, the server sees the end of the stream and hangs up too, and
//! the reader thread ends. The reader thread never keeps the writing side
//! alive.
//!
//! ```
//! use asobia_rpc::methods::library::{LibraryList, LibraryListParams};
//! use asobia_rpc::{Client, Limits, Router, Server, ServerInfo, loopback};
//!
//! let (server_side, client_side) = loopback(Limits::default());
//! let router = Router::new().method::<LibraryList, _>(|_, ctx| {
//!     let state_seq = ctx.events().state_seq();
//!     Ok(asobia_rpc::methods::library::LibraryListResult { games: vec![], state_seq, next_cursor: None })
//! });
//! let info = ServerInfo { name: "test".into(), version: "0".into(), features: vec![] };
//! let connection = Server::new(router, info).connection(server_side);
//! std::thread::spawn(move || connection.run());
//!
//! let (client, _events) = Client::new(client_side).unwrap();
//! client.hello("doc-test", "0.0.0").unwrap();
//! let list = client.call::<LibraryList>(&LibraryListParams::default()).unwrap();
//! assert!(list.games.is_empty());
//! ```

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError, TrySendError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::bus::{LOG_OVERFLOW, LogFn, Outbox, PushError, stderr_log};
use crate::codec::{FrameError, Limits};
use crate::error::RpcError;
use crate::message::{Message, Notification, Request, RequestId, Response};
use crate::method::Method;
use crate::methods::PROTOCOL_VERSION;
use crate::methods::handshake::{Hello, HelloParams, HelloResult, PeerInfo};
use crate::server::CANCEL_METHOD;
use crate::transport::{FrameSource, Transport};

/// How long [`Client::call`] waits by default. Long operations are jobs
/// and answer at once, so a call that takes this long is stuck.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, thiserror::Error)]
pub enum CallError {
    /// The server answered with an error.
    #[error(transparent)]
    Rpc(#[from] RpcError),
    /// No answer in time. The client has sent `rpc.cancel` for it.
    #[error("no answer within {0:?}")]
    Timeout(Duration),
    /// The connection is closed; nothing more will be answered.
    #[error("the connection is closed")]
    Disconnected,
    #[error("the params could not be encoded as a JSON object")]
    Encode,
    /// The answer does not have the shape of the method's result.
    #[error("the answer has an unexpected shape: {0}")]
    Decode(serde_json::Error),
    #[error("sending failed: {0}")]
    Send(#[from] FrameError),
}

type Outcome = Result<Value, RpcError>;

/// Callers waiting for an answer, by request id. `None` once the connection
/// is closed: then no new call may wait. Shared with the reader thread.
type Pending = Mutex<Option<HashMap<RequestId, mpsc::Sender<Outcome>>>>;

/// The parts of a client the handles share. Dropping it (the last handle)
/// closes the connection.
struct Inner {
    pending: Arc<Pending>,
    /// The writing side, behind its queue and writer thread.
    outbox: Arc<Outbox>,
    next_id: AtomicI64,
    max_frame: usize,
    log: LogFn,
}

impl Inner {
    /// Queues one message; never blocks.
    fn send(&self, message: &Message) -> Result<(), CallError> {
        match self.outbox.push(message.to_line()) {
            Ok(()) => Ok(()),
            Err(PushError::TooLarge) => Err(CallError::Send(FrameError::TooLarge {
                limit: self.max_frame,
            })),
            Err(PushError::Overflow) => {
                (self.log)(LOG_OVERFLOW);
                fail_all(&self.pending, None);
                Err(CallError::Disconnected)
            }
            Err(PushError::Closed) => Err(CallError::Disconnected),
        }
    }

    /// Never blocks, even when the writer thread is stuck in a write.
    fn close(&self) {
        self.outbox.close();
        fail_all(&self.pending, None);
    }
}

impl Drop for Inner {
    fn drop(&mut self) {
        self.close();
    }
}

#[derive(Clone)]
pub struct Client {
    inner: Arc<Inner>,
}

/// Notifications from the server (events), in arrival order.
///
/// Bounded: at most `Limits::max_queued_events` (at least 1) wait here. When
/// the program does not take them in time, newer events are dropped and
/// counted: [`EventStream::missed`] tells the program to read the state
/// again (a gap in `seq` would not show drops at the end of a burst). Drop
/// the stream if the program does not use events at all. The stream reports
/// "disconnected" once the connection is closed.
pub struct EventStream {
    rx: mpsc::Receiver<Notification>,
    missed: Arc<AtomicU64>,
}

impl EventStream {
    /// How many events were dropped since the last call (and resets the
    /// count). Not zero: read the state again.
    pub fn missed(&self) -> u64 {
        self.missed.swap(0, Ordering::AcqRel)
    }

    pub fn recv_timeout(&self, timeout: Duration) -> Result<Notification, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    /// Everything that has arrived so far, without waiting.
    pub fn try_iter(&self) -> impl Iterator<Item = Notification> + '_ {
        self.rx.try_iter()
    }
}

impl Client {
    /// Starts the reader thread, with the default limits. The connection is
    /// not usable for real calls until [`Client::hello`] succeeded.
    pub fn new<T: Transport>(transport: T) -> std::io::Result<(Self, EventStream)> {
        Self::with_limits(transport, Limits::default())
    }

    /// Like [`Client::new`], with `limits.max_queued_events` for the event
    /// stream.
    pub fn with_limits<T: Transport>(
        transport: T,
        limits: Limits,
    ) -> std::io::Result<(Self, EventStream)> {
        let (source, sink) = transport.split();
        let log = stderr_log();
        let pending: Arc<Pending> = Arc::new(Mutex::new(Some(HashMap::new())));
        // A queue of 0 would be a rendezvous channel that drops every event.
        let (events_tx, events_rx) = mpsc::sync_channel(limits.max_queued_events.max(1));
        let missed = Arc::new(AtomicU64::new(0));
        let reader = Reader {
            pending: Arc::clone(&pending),
            events: events_tx,
            missed: Arc::clone(&missed),
        };
        std::thread::Builder::new()
            .name("rpc client reader".into())
            .spawn(move || reader.run(source))?;
        let inner = Inner {
            pending,
            outbox: Outbox::start(sink, limits, Arc::clone(&log)),
            next_id: AtomicI64::new(1),
            max_frame: limits.max_frame_bytes,
            log,
        };
        Ok((
            Self {
                inner: Arc::new(inner),
            },
            EventStream {
                rx: events_rx,
                missed,
            },
        ))
    }

    /// The handshake: sends this program's name and version and the
    /// protocol version of this crate.
    pub fn hello(&self, name: &str, version: &str) -> Result<HelloResult, CallError> {
        let params = HelloParams {
            client: PeerInfo {
                name: name.to_string(),
                version: version.to_string(),
            },
            protocol: PROTOCOL_VERSION,
        };
        self.call::<Hello>(&params)
    }

    /// Calls `M` and waits up to [`DEFAULT_TIMEOUT`] for the answer.
    pub fn call<M: Method>(&self, params: &M::Params) -> Result<M::Result, CallError> {
        self.start::<M>(params)?.wait(DEFAULT_TIMEOUT)
    }

    /// Sends a call and returns at once; wait for the answer with
    /// [`PendingCall::wait`]. Several calls can be pending at once.
    pub fn start<M: Method>(&self, params: &M::Params) -> Result<PendingCall<M>, CallError> {
        let Ok(Value::Object(params)) = serde_json::to_value(params) else {
            return Err(CallError::Encode);
        };
        let n = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let id = RequestId::Number(i128::from(n));
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = self
                .inner
                .pending
                .lock()
                .map_err(|_| CallError::Disconnected)?;
            let Some(pending) = pending.as_mut() else {
                return Err(CallError::Disconnected);
            };
            pending.insert(id.clone(), tx);
        }
        let call = PendingCall {
            client: self.clone(),
            id: id.clone(),
            rx,
            method: PhantomData,
        };
        let request = Request {
            id,
            method: M::NAME.to_string(),
            params,
        };
        self.inner.send(&Message::Request(request))?;
        Ok(call)
    }

    /// Asks the server to cancel a running call. Best effort: the call may
    /// already be answered (then the server ignores the cancel).
    pub fn cancel(&self, id: &RequestId) {
        let mut params = Map::new();
        params.insert("id".into(), id.to_json());
        let note = Notification {
            method: CANCEL_METHOD.to_string(),
            params,
        };
        let _ = self.inner.send(&Message::Notification(note));
    }

    /// Closes the connection now: pending calls fail with
    /// `Disconnected`, later calls too. Dropping the last handle does the
    /// same.
    pub fn close(&self) {
        self.inner.close();
    }

    /// True once the connection is closed (by either side) or broke.
    pub fn is_closed(&self) -> bool {
        self.inner.pending.lock().map_or(true, |p| p.is_none())
    }

    fn forget(&self, id: &RequestId) {
        if let Ok(mut pending) = self.inner.pending.lock()
            && let Some(pending) = pending.as_mut()
        {
            pending.remove(id);
        }
    }
}

/// A call that was sent and waits for its answer.
pub struct PendingCall<M: Method> {
    client: Client,
    id: RequestId,
    rx: mpsc::Receiver<Outcome>,
    method: PhantomData<fn() -> M>,
}

impl<M: Method> PendingCall<M> {
    pub fn id(&self) -> &RequestId {
        &self.id
    }

    /// Sends `rpc.cancel` for this call. Still [`wait`](Self::wait) for it:
    /// the answer is `rpc.cancelled` if the handler stopped, or its normal
    /// result if it finished anyway.
    pub fn cancel(&self) {
        self.client.cancel(&self.id);
    }

    /// Waits for the answer. On timeout the call is cancelled.
    pub fn wait(self, timeout: Duration) -> Result<M::Result, CallError> {
        match self.rx.recv_timeout(timeout) {
            Ok(Ok(value)) => serde_json::from_value(value).map_err(CallError::Decode),
            Ok(Err(err)) => Err(CallError::Rpc(err)),
            Err(RecvTimeoutError::Timeout) => {
                self.client.forget(&self.id);
                self.client.cancel(&self.id);
                Err(CallError::Timeout(timeout))
            }
            Err(RecvTimeoutError::Disconnected) => Err(CallError::Disconnected),
        }
    }
}

impl<M: Method> Drop for PendingCall<M> {
    fn drop(&mut self) {
        self.client.forget(&self.id);
    }
}

/// Fails every waiting call: with `error` when given, else (the connection
/// is closed) by dropping the waiters, which reads as `Disconnected`, and
/// refusing new calls.
fn fail_all(pending: &Pending, error: Option<RpcError>) {
    let Ok(mut pending) = pending.lock() else {
        return;
    };
    match error {
        Some(error) => {
            if let Some(waiters) = pending.as_mut() {
                for (_, waiter) in waiters.drain() {
                    let _ = waiter.send(Err(error.clone()));
                }
            }
        }
        None => *pending = None,
    }
}

/// What the reader thread holds: the waiting calls and the event queue,
/// never the writing side.
struct Reader {
    pending: Arc<Pending>,
    events: mpsc::SyncSender<Notification>,
    missed: Arc<AtomicU64>,
}

impl Reader {
    /// Routes answers to their callers and events to the stream, until the
    /// connection ends.
    fn run(self, source: impl FrameSource) {
        read_loop(source, &self.pending, &self.events, &self.missed);
    }
}

fn read_loop(
    mut source: impl FrameSource,
    pending: &Pending,
    events: &mpsc::SyncSender<Notification>,
    missed: &AtomicU64,
) {
    loop {
        let frame = match source.recv() {
            Ok(Some(frame)) => frame,
            Err(e) if e.is_recoverable() => continue,
            Ok(None) | Err(_) => break,
        };
        match Message::parse(&frame) {
            Ok(Message::Response(Response {
                id: Some(id),
                outcome,
            })) => {
                let waiter = pending
                    .lock()
                    .ok()
                    .and_then(|mut p| p.as_mut().and_then(|p| p.remove(&id)));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(outcome);
                }
            }
            // An error with id `null`: the server could not read one of our
            // lines, and cannot say which. This client never sends such
            // lines, so something is badly wrong: every waiting call fails
            // with that error now, instead of each waiting for its timeout.
            Ok(Message::Response(Response {
                id: None,
                outcome: Err(error),
            })) => fail_all(pending, Some(error)),
            Ok(Message::Notification(note)) => match events.try_send(note) {
                // Full: the event is dropped and counted (`missed`).
                Err(TrySendError::Full(_)) => {
                    missed.fetch_add(1, Ordering::AcqRel);
                }
                // Disconnected: nobody listens for events.
                Ok(()) | Err(TrySendError::Disconnected(_)) => {}
            },
            // The server sends no requests in protocol v1; broken lines
            // and results without id are dropped.
            Ok(Message::Request(_) | Message::Response(_)) | Err(_) => {}
        }
    }
    // Closed: wake every waiter (dropping its sender) and refuse new calls.
    fail_all(pending, None);
}
