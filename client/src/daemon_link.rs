//! The window's connection to the daemon, without Qt: connect, greet, fetch.
//!
//! Today the "daemon" is the in-process fake (`fake_daemon`). When the real daemon exists,
//! only [`connect`] changes: it opens the named pipe or Unix socket (an `asobia-platform`
//! stream wrapped in `StreamTransport`) instead of starting the fake. Everything after the
//! transport stays the same.
//!
//! All calls here block, so the bridge runs them on a background thread.

use asobia_rpc::methods::handshake::HelloResult;
use asobia_rpc::methods::library::{LibraryList, LibraryListResult};
use asobia_rpc::{CallError, Client, EventStream, NoParams};

use crate::fake_daemon;

/// The name the window gives in `core.hello`.
pub const CLIENT_NAME: &str = "asobia-ui";

#[derive(Debug)]
pub enum LinkError {
    /// The connection could not be opened (no daemon, or a thread could not start).
    Connect(std::io::Error),
    /// The daemon answered with an error, or the connection broke.
    Call(CallError),
}

impl std::error::Error for LinkError {}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "cannot connect to the daemon: {e}"),
            Self::Call(e) => write!(f, "daemon call failed: {e}"),
        }
    }
}

impl LinkError {
    /// The stable machine key for the window to translate (never free text).
    pub fn kind(&self) -> String {
        match self {
            Self::Connect(_) => "link.connect_failed".into(),
            Self::Call(CallError::Rpc(e)) => e.kind.clone(),
            Self::Call(CallError::Timeout(_)) => "link.timeout".into(),
            Self::Call(CallError::Disconnected) => "link.disconnected".into(),
            Self::Call(_) => "link.protocol".into(),
        }
    }
}

/// An open, greeted connection.
pub struct Link {
    pub client: Client,
    /// Events from the daemon. Unused until the window shows live progress.
    #[expect(
        dead_code,
        reason = "kept open for the live progress the window shows next"
    )]
    pub events: EventStream,
    pub hello: HelloResult,
}

/// Opens the connection and does the handshake.
pub fn connect() -> Result<Link, LinkError> {
    let transport = fake_daemon::start().map_err(LinkError::Connect)?;
    let (client, events) = Client::new(transport).map_err(LinkError::Connect)?;
    let hello = client
        .hello(CLIENT_NAME, env!("CARGO_PKG_VERSION"))
        .map_err(LinkError::Call)?;
    Ok(Link {
        client,
        events,
        hello,
    })
}

/// The whole library, as the daemon has it.
pub fn library(link: &Link) -> Result<LibraryListResult, LinkError> {
    link.client
        .call::<LibraryList>(&NoParams {})
        .map_err(LinkError::Call)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connects_greets_and_lists() {
        let link = connect().unwrap();
        assert_eq!(link.hello.server.name, "asobia-fake-daemon");
        assert_eq!(link.hello.protocol.major, 1);
        assert!(!library(&link).unwrap().games.is_empty());
    }
}
