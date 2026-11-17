//! The protocol between the Asobia daemon and its clients (the window, the
//! command line, later plugins): JSON-RPC 2.0, one JSON message per line.
//!
//! The full protocol is described in `docs/spec/ipc.md`. This crate is the
//! code side of it and knows nothing about the OS: bytes come in and go out
//! through the [`Transport`] trait. A named pipe or a Unix socket only has
//! to hand over a byte stream ([`StreamTransport`]); tests use the
//! in-memory [`loopback`].
//!
//! # Map of the crate
//!
//! | Module | What it does |
//! |---|---|
//! | [`message`] | the four JSON-RPC message shapes and how a line becomes one |
//! | [`error`] | the error object every failed call answers with, and the error codes |
//! | [`codec`] | lines with a size limit: hostile input gives typed errors, never a panic |
//! | [`transport`] | the [`Transport`] trait, byte streams as transports, the in-memory loopback |
//! | [`method`] | the [`Method`] and [`Event`] traits that tie a name to its types |
//! | [`methods`] | protocol v1: the methods and events of Asobia v0.1 |
//! | [`router`] | method name to handler, without any transport |
//! | [`server`] | one connection on the daemon side: handshake, workers, cancel |
//! | [`bus`] | what the daemon sends: one bounded queue and writer per connection, the event bus |
//! | [`client`] | the caller side: ids, waiting for answers in any order, events |
//!
//! # A call, end to end
//!
//! ```text
//! Client::call::<LibraryList>(params)
//!   -> {"jsonrpc":"2.0","id":7,"method":"library.list","params":{}}\n
//!   -> Connection::run: LineReader, parse, Router::handle on a worker thread
//!   <- (Outbox: queue, writer thread) {"jsonrpc":"2.0","id":7,"result":{"games":[...],"state_seq":12}}\n
//!   <- the client's reader thread finds id 7 and wakes the caller
//! ```

#![forbid(unsafe_code)]

pub mod bus;
pub mod client;
pub mod codec;
pub mod error;
pub mod message;
pub mod method;
pub mod methods;
pub mod router;
pub mod server;
pub mod transport;

pub use bus::{EmitError, EventBus, LogFn};
pub use client::{CallError, Client, EventStream, PendingCall};
pub use codec::{FrameError, Limits};
pub use error::{ErrorObject, RpcError};
pub use message::{Message, Notification, Request, RequestId, Response};
pub use method::{Event, EventEnvelope, Method, NoParams};
pub use router::{CallContext, Router};
pub use server::{Connection, Server, ServerInfo};
pub use transport::{FrameSink, FrameSource, StreamTransport, Transport, loopback};
