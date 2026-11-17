//! The caller side of a connection: the window, the command line.
//!
//! A [`Client`] is cheap to clone and can be used from many threads. One
//! background thread reads everything the server sends: an answer wakes
//! the caller waiting for that id (answers may come in any order), and an
//! event goes to the [`EventStream`].
//!
//! ```
//! use asobia_rpc::methods::library::LibraryList;
//! use asobia_rpc::{Client, Limits, NoParams, Router, Server, ServerInfo, loopback};
//!
//! let (server_side, client_side) = loopback(Limits::default());
//! let router = Router::new().method::<LibraryList, _>(|_, _| {
//!     Ok(asobia_rpc::methods::library::LibraryListResult { games: vec![], state_seq: 0 })
//! });
//! let info = ServerInfo { name: "test".into(), version: "0".into(), features: vec![] };
//! let connection = Server::new(router, info).connection(server_side);
//! std::thread::spawn(move || connection.run());
//!
//! let (client, _events) = Client::new(client_side).unwrap();
//! client.hello("doc-test", "0.0.0").unwrap();
//! let list = client.call::<LibraryList>(&NoParams {}).unwrap();
//! assert!(list.games.is_empty());
//! ```

use std::collections::HashMap;
use std::marker::PhantomData;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value};

use crate::codec::FrameError;
use crate::error::RpcError;
use crate::message::{Message, Notification, Request, RequestId};
use crate::method::Method;
use crate::methods::PROTOCOL_VERSION;
use crate::methods::handshake::{Hello, HelloParams, HelloResult, PeerInfo};
use crate::server::{CANCEL_METHOD, Notifier};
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

/// State shared by the client handles and the reader thread.
struct Shared {
    /// Callers waiting for an answer, by request id. `None` once the
    /// connection is closed: then no new call may wait.
    pending: Mutex<Option<HashMap<RequestId, mpsc::Sender<Outcome>>>>,
    next_id: AtomicI64,
    outbox: Notifier,
}

#[derive(Clone)]
pub struct Client {
    shared: Arc<Shared>,
}

/// Notifications from the server (events), in arrival order. Ends (the
/// receiving methods report "disconnected") when the connection closes.
pub struct EventStream {
    rx: mpsc::Receiver<Notification>,
}

impl EventStream {
    pub fn recv_timeout(&self, timeout: Duration) -> Result<Notification, RecvTimeoutError> {
        self.rx.recv_timeout(timeout)
    }

    /// Everything that has arrived so far, without waiting.
    pub fn try_iter(&self) -> impl Iterator<Item = Notification> + '_ {
        self.rx.try_iter()
    }
}

impl Client {
    /// Starts the reader thread. The connection is not usable for real
    /// calls until [`Client::hello`] succeeded.
    pub fn new<T: Transport>(transport: T) -> std::io::Result<(Self, EventStream)> {
        let (source, sink) = transport.split();
        let shared = Arc::new(Shared {
            pending: Mutex::new(Some(HashMap::new())),
            next_id: AtomicI64::new(1),
            outbox: Notifier::new(sink),
        });
        let (events_tx, events_rx) = mpsc::channel();
        let reader_shared = Arc::clone(&shared);
        std::thread::Builder::new()
            .name("rpc client reader".into())
            .spawn(move || read_loop(source, &reader_shared, &events_tx))?;
        Ok((Self { shared }, EventStream { rx: events_rx }))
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
        let id = RequestId::Number(self.shared.next_id.fetch_add(1, Ordering::Relaxed));
        let (tx, rx) = mpsc::channel();
        {
            let mut pending = self
                .shared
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
        self.shared
            .outbox
            .send_message(&Message::Request(request))?;
        Ok(call)
    }

    /// Asks the server to cancel a running call. Best effort: the call may
    /// already be answered.
    pub fn cancel(&self, id: &RequestId) {
        let mut params = Map::new();
        params.insert("id".into(), id.to_json());
        let note = Notification {
            method: CANCEL_METHOD.to_string(),
            params,
        };
        let _ = self
            .shared
            .outbox
            .send_message(&Message::Notification(note));
    }

    /// True once the server closed the connection or it broke.
    pub fn is_closed(&self) -> bool {
        self.shared.pending.lock().map_or(true, |p| p.is_none())
    }

    fn forget(&self, id: &RequestId) {
        if let Ok(mut pending) = self.shared.pending.lock()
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
    /// the answer will be `rpc.cancelled` or, if it was too late, the
    /// normal result.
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

/// The reader thread: routes answers to their callers and events to the
/// stream, until the connection ends.
fn read_loop(mut source: impl FrameSource, shared: &Shared, events: &mpsc::Sender<Notification>) {
    loop {
        let frame = match source.recv() {
            Ok(Some(frame)) => frame,
            Err(e) if e.is_recoverable() => continue,
            Ok(None) | Err(_) => break,
        };
        match Message::parse(&frame) {
            Ok(Message::Response(response)) => {
                // An answer without id (the server could not read one of
                // our lines) cannot be matched to a caller; that caller
                // times out.
                let Some(id) = response.id else { continue };
                let waiter = shared
                    .pending
                    .lock()
                    .ok()
                    .and_then(|mut p| p.as_mut().and_then(|p| p.remove(&id)));
                if let Some(waiter) = waiter {
                    let _ = waiter.send(response.outcome);
                }
            }
            Ok(Message::Notification(note)) => {
                let _ = events.send(note);
            }
            // The server sends no requests in protocol v1; broken lines
            // from the server are dropped.
            Ok(Message::Request(_)) | Err(_) => {}
        }
    }
    // Closed: wake every waiter (dropping its sender) and refuse new calls.
    if let Ok(mut pending) = shared.pending.lock() {
        *pending = None;
    }
}
