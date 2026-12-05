//! The plugin's side: serve a [`LibraryProvider`] over a pair of byte
//! streams (a plugin program passes its standard input and output).
//!
//! ```text
//! host --initialize--> serve(): make the provider from the settings
//! host --provider.scan--> serve_provider_call(provider, WireHost)
//!                           provider --host.read_file--> host
//!                           provider <--result (base64)-- host
//! host <--result (ScanReport)--
//! host --shutdown (or the end of the input)--> serve() returns
//! ```
//!
//! The host sends one request at a time and nothing else while it waits,
//! so the plugin's side is a plain loop: while a call is served, the next
//! line on the input must be the answer to the host call just sent. Any
//! other line breaks the connection (`serve` returns, the program exits).

use std::io::{BufRead, Write};
use std::sync::Mutex;

use asobia_api::wire::{HostCall, HostReply, serve_provider_call};
use asobia_api::{
    DirEntry, FsStat, HostApi, HostError, HostOs, HostPath, KnownDir, LibraryProvider, RegistryKey,
    RegistryValue,
};
use asobia_rpc::RpcError;
use asobia_rpc::codec::{FrameError, LineReader, LineWriter};
use asobia_rpc::message::{Message, Request, RequestId, Response};
use serde_json::Value;

use crate::protocol::{self, InitializeParams, InitializeResult, PROTOCOL, codes, methods};

/// The longest line the plugin reads. The host's answer to a file read of
/// 512 MiB (its cap) is about 683 MiB of base64; the rest is small.
pub const MAX_INPUT_LINE: usize = 1024 * 1024 * 1024;

/// The longest line the plugin writes: the host drops longer ones (and the
/// plugin with them), so a bigger answer becomes an error instead.
pub const MAX_OUTPUT_LINE: usize = crate::host::MAX_PLUGIN_LINE;

/// The plugin cannot start with what `initialize` gave it; the host is
/// answered `plugin.refused`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the plugin cannot start with these settings")]
pub struct StartRefused;

/// How a plugin's run ended.
#[derive(Debug, PartialEq, Eq)]
pub enum GuestEnd {
    /// `shutdown`, or the input ended between calls: a normal end.
    Done,
    /// The input broke, or the host sent something the protocol does not
    /// allow. The program should exit with an error code.
    Broken(&'static str),
}

/// Why a line was not written.
enum Unsent {
    /// Over the line limit: nothing was written, the stream is fine.
    TooLarge,
    /// The output is gone.
    Broken,
}

/// The plugin's input and output, shared by the serving loop and the host
/// calls the provider makes in between.
struct Io<'a> {
    reader: LineReader<Box<dyn BufRead + Send + 'a>>,
    writer: LineWriter<Box<dyn Write + Send + 'a>>,
    /// Ids of the plugin's own requests (host calls), counted from 1.
    next_id: u64,
    /// Set once the stream cannot be trusted any more.
    broken: Option<&'static str>,
}

impl Io<'_> {
    /// The next message, skipping nothing: a line that is not a message
    /// breaks the stream.
    fn next(&mut self) -> Result<Option<Message>, &'static str> {
        match self.reader.read_frame() {
            Ok(None) => Ok(None),
            Ok(Some(line)) => Message::parse(&line)
                .map(Some)
                .map_err(|_| "garbled message"),
            Err(FrameError::TooLarge { .. }) => Err("line too long"),
            Err(FrameError::NotUtf8) => Err("line not UTF-8"),
            Err(_) => Err("input broke"),
        }
    }

    fn send(&mut self, message: &Message) -> Result<(), Unsent> {
        let line = message.to_line();
        match self.writer.write_frame(&line) {
            Ok(()) => Ok(()),
            Err(FrameError::TooLarge { .. }) => Err(Unsent::TooLarge),
            Err(_) => Err(Unsent::Broken),
        }
    }

    /// Answers a request; an answer over the line limit becomes the error
    /// `plugin.result_too_large` instead.
    fn answer(
        &mut self,
        id: RequestId,
        outcome: Result<Value, RpcError>,
    ) -> Result<(), &'static str> {
        let response = Message::Response(Response {
            id: Some(id.clone()),
            outcome,
        });
        let sent = match self.send(&response) {
            Err(Unsent::TooLarge) => self.send(&Message::Response(Response {
                id: Some(id),
                outcome: Err(protocol::plugin_error(codes::RESULT_TOO_LARGE)),
            })),
            other => other,
        };
        sent.map_err(|_| "output broke")
    }
}

/// The [`HostApi`] a provider sees inside the plugin: every call is a
/// `host.*` request to the real host and a wait for its answer.
struct WireHost<'a, 'b> {
    io: &'b Mutex<Io<'a>>,
    os: HostOs,
}

impl WireHost<'_, '_> {
    fn call(&self, call: &HostCall) -> Result<HostReply, HostError> {
        let Some((method, params)) = protocol::host_request(call) else {
            return Ok(HostReply::Os(self.os));
        };
        let mut io = self.io.lock().map_err(|_| HostError::Protocol)?;
        if io.broken.is_some() {
            return Err(HostError::Protocol);
        }
        io.next_id += 1;
        let id = RequestId::Number(i128::from(io.next_id));
        let request = Message::Request(Request {
            id: id.clone(),
            method: method.to_owned(),
            params,
        });
        if io.send(&request).is_err() {
            io.broken = Some("output broke");
            return Err(HostError::Protocol);
        }
        let outcome = match io.next() {
            Ok(Some(Message::Response(r))) if r.id.as_ref() == Some(&id) => r.outcome,
            Ok(Some(_)) => {
                io.broken = Some("unexpected message while waiting for the host");
                return Err(HostError::Protocol);
            }
            Ok(None) => {
                io.broken = Some("input ended while waiting for the host");
                return Err(HostError::Protocol);
            }
            Err(why) => {
                io.broken = Some(why);
                return Err(HostError::Protocol);
            }
        };
        match outcome {
            Ok(result) => protocol::host_reply(call, result).map_err(|_| HostError::Protocol),
            Err(error) => Err(protocol::host_error_from(&error)),
        }
    }
}

impl HostApi for WireHost<'_, '_> {
    fn os(&self) -> HostOs {
        self.os
    }

    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        match self.call(&HostCall::KnownDir { which })? {
            HostReply::KnownDir(path) => Ok(path),
            _ => Err(HostError::Protocol),
        }
    }

    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        match self.call(&HostCall::Stat { path: path.clone() })? {
            HostReply::Stat(stat) => Ok(stat),
            _ => Err(HostError::Protocol),
        }
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let call = HostCall::ListDir {
            dir: dir.clone(),
            max_entries,
        };
        match self.call(&call)? {
            HostReply::ListDir(entries) => Ok(entries),
            _ => Err(HostError::Protocol),
        }
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        let call = HostCall::ReadFile {
            path: path.clone(),
            max_bytes,
        };
        match self.call(&call)? {
            HostReply::ReadFile(bytes) => Ok(bytes),
            _ => Err(HostError::Protocol),
        }
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        match self.call(&HostCall::ReadRegistry { key: key.clone() })? {
            HostReply::ReadRegistry(value) => Ok(value),
            _ => Err(HostError::Protocol),
        }
    }
}

/// Serves `make`'s provider over `input` and `output` until `shutdown` or
/// the end of the input.
///
/// `make` builds the provider from the handshake (its settings and grants);
/// an `Err` refuses the start (`plugin.refused`), and the host stops the
/// plugin.
pub fn serve<P, F>(input: impl BufRead + Send, output: impl Write + Send, make: F) -> GuestEnd
where
    P: LibraryProvider,
    F: FnOnce(&InitializeParams) -> Result<P, StartRefused>,
{
    let io = Mutex::new(Io {
        reader: LineReader::new(Box::new(input), MAX_INPUT_LINE),
        writer: LineWriter::new(Box::new(output), MAX_OUTPUT_LINE),
        next_id: 0,
        broken: None,
    });
    let mut make = Some(make);
    let mut provider: Option<(P, HostOs)> = None;
    loop {
        let message = {
            let Ok(mut guard) = io.lock() else {
                return GuestEnd::Broken("lock");
            };
            match guard.next() {
                Ok(Some(message)) => message,
                Ok(None) => return GuestEnd::Done,
                Err(why) => return GuestEnd::Broken(why),
            }
        };
        let request = match message {
            Message::Request(request) => request,
            // Nothing to answer, and nothing the host should send now.
            Message::Notification(_) => continue,
            Message::Response(_) => return GuestEnd::Broken("an answer nobody asked for"),
        };
        let outcome = match request.method.as_str() {
            methods::SHUTDOWN => {
                let _ = answer(&io, request.id, Ok(protocol::empty_result()));
                return GuestEnd::Done;
            }
            methods::INITIALIZE => initialize(&request, &mut make, &mut provider),
            method => match &provider {
                None => Err(protocol::plugin_error(codes::NOT_INITIALIZED)),
                Some((provider, os)) => match protocol::provider_call(method, &request.params) {
                    Err(e) => Err(e.to_rpc(method)),
                    Ok(call) => {
                        let host = WireHost { io: &io, os: *os };
                        match serve_provider_call(provider, &host, &call) {
                            Ok(reply) => Ok(protocol::provider_result(&reply)),
                            Err(error) => Err(protocol::provider_error(&error)),
                        }
                    }
                },
            },
        };
        if let Ok(guard) = io.lock()
            && let Some(why) = guard.broken
        {
            return GuestEnd::Broken(why);
        }
        if let Err(why) = answer(&io, request.id, outcome) {
            return GuestEnd::Broken(why);
        }
    }
}

fn answer(
    io: &Mutex<Io<'_>>,
    id: RequestId,
    outcome: Result<Value, RpcError>,
) -> Result<(), &'static str> {
    let mut guard = io.lock().map_err(|_| "lock")?;
    guard.answer(id, outcome)
}

fn initialize<P: LibraryProvider, F: FnOnce(&InitializeParams) -> Result<P, StartRefused>>(
    request: &Request,
    make: &mut Option<F>,
    provider: &mut Option<(P, HostOs)>,
) -> Result<Value, RpcError> {
    let params: InitializeParams = serde_json::from_value(Value::Object(request.params.clone()))
        .map_err(|_| RpcError::new(asobia_rpc::error::codes::INVALID_PARAMS))?;
    if params.protocol.major != PROTOCOL.major {
        return Err(protocol::plugin_error(codes::VERSION_MISMATCH));
    }
    // A second `initialize` is refused: the provider was made once.
    let make = make
        .take()
        .ok_or_else(|| protocol::plugin_error(codes::REFUSED))?;
    let made = make(&params).map_err(|StartRefused| protocol::plugin_error(codes::REFUSED))?;
    let result = InitializeResult {
        protocol: PROTOCOL,
        descriptor: made.descriptor(),
    };
    *provider = Some((made, params.host.os));
    serde_json::to_value(result).map_err(|_| RpcError::internal())
}
