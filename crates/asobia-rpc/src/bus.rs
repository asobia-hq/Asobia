//! Everything the daemon sends: one outgoing queue per connection, and the
//! event bus that numbers events and hands them to every greeted connection.
//!
//! ```text
//! worker answers ─┐
//! reader answers ─┼─> Outbox (queue, bounded in bytes) ─> writer thread ─> transport
//! EventBus::emit ─┘        one per connection             one per connection
//! ```
//!
//! Nobody but the writer thread ever touches the transport, so a slow or
//! stuck client never blocks a handler, the reader or another connection.
//! When a client stops reading and its queue fills up, that connection is
//! closed: its queue is dropped, it gets no more events or answers, and its
//! reader stops at the next line.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};

use serde_json::Value;

use crate::codec::Limits;
use crate::error::{RpcError, codes};
use crate::message::{Message, Notification, RequestId, Response};
use crate::method::{Event, EventEnvelope};
use crate::transport::FrameSink;

/// Where the protocol layer reports what it did to a connection (closing a
/// slow one, an event too large to send). Lines never contain data from
/// the peer. The daemon passes its logger; the default writes to stderr.
pub type LogFn = Arc<dyn Fn(&str) + Send + Sync>;

pub(crate) fn stderr_log() -> LogFn {
    Arc::new(|line| eprintln!("asobia-rpc: {line}"))
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PushError {
    /// The frame is longer than the frame limit; nothing was queued.
    TooLarge,
    /// The connection is closed (by the peer, a write error or an earlier
    /// overflow); nothing was queued.
    Closed,
    /// This frame did not fit in the queue: the connection is closed now.
    /// The caller logs it, outside any lock it holds (see `LOG_OVERFLOW`).
    Overflow,
}

/// What is logged when a connection is closed because its peer does not read.
pub(crate) const LOG_OVERFLOW: &str =
    "connection closed: the other side does not read what is sent to it";

/// The outgoing side of one connection.
pub(crate) struct Outbox {
    /// `None` once closed. Dropping the sender lets the writer thread end.
    tx: Mutex<Option<mpsc::Sender<String>>>,
    /// Bytes queued and not yet written.
    queued: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    max_frame: usize,
    max_queued: usize,
    log: LogFn,
}

impl Outbox {
    /// Starts the writer thread that owns `sink`.
    pub(crate) fn start(sink: impl FrameSink, limits: Limits, log: LogFn) -> Arc<Self> {
        let (tx, rx) = mpsc::channel::<String>();
        let queued = Arc::new(AtomicUsize::new(0));
        let closed = Arc::new(AtomicBool::new(false));
        let outbox = Arc::new(Self {
            tx: Mutex::new(Some(tx)),
            queued: Arc::clone(&queued),
            closed: Arc::clone(&closed),
            max_frame: limits.max_frame_bytes,
            max_queued: limits.max_queued_bytes,
            log,
        });
        let spawned = std::thread::Builder::new()
            .name("rpc writer".into())
            .spawn(move || write_loop(sink, &rx, &queued, &closed));
        if spawned.is_err() {
            (outbox.log)("could not start a writer thread; connection closed");
            outbox.close();
        }
        outbox
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire)
    }

    /// Stops sending: queued frames are dropped and the writer thread ends
    /// (after the write it may be blocked in).
    pub(crate) fn close(&self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(mut tx) = self.tx.lock() {
            tx.take();
        }
    }

    /// Queues one frame without ever blocking.
    pub(crate) fn push(&self, frame: String) -> Result<(), PushError> {
        if frame.len() > self.max_frame {
            return Err(PushError::TooLarge);
        }
        if self.is_closed() {
            return Err(PushError::Closed);
        }
        let len = frame.len();
        let before = self.queued.fetch_add(len, Ordering::AcqRel);
        if before.saturating_add(len) > self.max_queued {
            self.queued.fetch_sub(len, Ordering::AcqRel);
            self.close();
            return Err(PushError::Overflow);
        }
        let sent = self
            .tx
            .lock()
            .ok()
            .and_then(|tx| tx.as_ref().map(|tx| tx.send(frame).is_ok()));
        if sent == Some(true) {
            Ok(())
        } else {
            self.queued.fetch_sub(len, Ordering::AcqRel);
            Err(PushError::Closed)
        }
    }

    /// Queues the answer to a request. An answer longer than the frame
    /// limit becomes `protocol.result_too_large` with the same id, so the
    /// caller is never left waiting; if even that does not fit, the id is
    /// left out (`null`) rather than echoed.
    pub(crate) fn answer(&self, id: Option<RequestId>, outcome: Result<Value, RpcError>) {
        let line = Message::Response(Response {
            id: id.clone(),
            outcome,
        })
        .to_line();
        match self.push(line) {
            Err(PushError::TooLarge) => {}
            Err(PushError::Overflow) => return (self.log)(LOG_OVERFLOW),
            Ok(()) | Err(PushError::Closed) => return,
        }
        let too_large = RpcError::new(codes::RESULT_TOO_LARGE).with("limit", self.max_frame);
        let line = Message::Response(Response {
            id,
            outcome: Err(too_large.clone()),
        })
        .to_line();
        if self.push(line) == Err(PushError::TooLarge) {
            let line = Message::Response(Response {
                id: None,
                outcome: Err(too_large),
            })
            .to_line();
            // A closed connection or a tiny limit: nothing more can be done.
            if self.push(line) == Err(PushError::Overflow) {
                (self.log)(LOG_OVERFLOW);
            }
        }
    }
}

fn write_loop(
    mut sink: impl FrameSink,
    rx: &mpsc::Receiver<String>,
    queued: &AtomicUsize,
    closed: &AtomicBool,
) {
    for frame in rx {
        if closed.load(Ordering::Acquire) {
            break;
        }
        let len = frame.len();
        let result = sink.send(&frame);
        queued.fetch_sub(len, Ordering::AcqRel);
        if result.is_err() {
            closed.store(true, Ordering::Release);
            break;
        }
    }
    // Dropping the sink here closes our side of the transport.
}

#[derive(Debug, thiserror::Error)]
pub enum EmitError {
    #[error("the event payload is not a JSON object")]
    NotAnObject,
    #[error("the event payload could not be encoded: {0}")]
    Encode(#[from] serde_json::Error),
    /// A thread panicked while it held the bus; no more events can be sent.
    #[error("the event bus is broken by an earlier panic")]
    Poisoned,
}

/// The daemon's events. Cheap to clone; all clones are one bus.
///
/// Every event gets the next `seq`, assigned under the same lock that puts
/// it into each connection's queue, so on every connection events go out in
/// `seq` order. A connection gets every event from its `core.hello` on;
/// when one is missing (the connection was too slow, or the event too
/// large for it), the client sees a gap in `seq` and reads the state again.
#[derive(Clone)]
pub struct EventBus {
    inner: Arc<Mutex<BusState>>,
    log: LogFn,
}

struct BusState {
    seq: u64,
    connections: Vec<Weak<Outbox>>,
}

impl Default for EventBus {
    fn default() -> Self {
        Self::new()
    }
}

impl EventBus {
    pub fn new() -> Self {
        Self::with_log(stderr_log())
    }

    pub fn with_log(log: LogFn) -> Self {
        Self {
            inner: Arc::new(Mutex::new(BusState {
                seq: 0,
                connections: Vec::new(),
            })),
            log,
        }
    }

    /// The `seq` of the newest event. A handler that returns state reads
    /// this **before** it reads the state and returns it as `state_seq`: an
    /// event that lands in between is then applied again by the client
    /// (harmless, events carry new state), never missed.
    pub fn state_seq(&self) -> u64 {
        self.inner.lock().map_or(0, |state| state.seq)
    }

    /// Sends event `E` to every greeted connection; returns its `seq`.
    ///
    /// What there is to log is logged after the bus is unlocked, so a logger
    /// may itself emit events.
    pub fn emit<E: Event>(&self, payload: E::Payload) -> Result<u64, EmitError> {
        let mut to_log: Vec<&'static str> = Vec::new();
        let seq = self.emit_locked::<E>(payload, &mut to_log)?;
        for line in to_log {
            (self.log)(line);
        }
        Ok(seq)
    }

    fn emit_locked<E: Event>(
        &self,
        payload: E::Payload,
        to_log: &mut Vec<&'static str>,
    ) -> Result<u64, EmitError> {
        let mut state = self.inner.lock().map_err(|_| EmitError::Poisoned)?;
        let seq = state.seq + 1;
        let Value::Object(params) = serde_json::to_value(EventEnvelope { seq, payload })? else {
            return Err(EmitError::NotAnObject);
        };
        state.seq = seq;
        let line = Message::Notification(Notification {
            method: E::NAME.to_string(),
            params,
        })
        .to_line();
        state.connections.retain(|weak| {
            let Some(outbox) = weak.upgrade() else {
                return false;
            };
            match outbox.push(line.clone()) {
                Ok(()) => true,
                Err(PushError::TooLarge) => {
                    to_log.push("event longer than the frame limit was not sent");
                    true
                }
                Err(PushError::Overflow) => {
                    to_log.push(LOG_OVERFLOW);
                    false
                }
                Err(PushError::Closed) => false,
            }
        });
        Ok(seq)
    }

    /// Adds a connection that completed its hello.
    pub(crate) fn subscribe(&self, outbox: &Arc<Outbox>) {
        if let Ok(mut state) = self.inner.lock() {
            state.connections.push(Arc::downgrade(outbox));
        }
    }
}
