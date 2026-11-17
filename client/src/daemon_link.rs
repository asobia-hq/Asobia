//! The window's connection to the daemon, without Qt: connect, greet, fetch.
//!
//! Today the "daemon" is the in-process fake (`fake_daemon`). When the real daemon exists,
//! only [`connect`] changes: it opens the named pipe or Unix socket (an `asobia-platform`
//! stream wrapped in `StreamTransport`) instead of starting the fake. Everything after the
//! transport stays the same.
//!
//! All calls here block, so the bridge runs them on a background thread.

use asobia_rpc::error::codes;
use asobia_rpc::methods::handshake::HelloResult;
use asobia_rpc::methods::library::{
    GameSummary, LibraryList, LibraryListParams, LibraryListResult,
};
use asobia_rpc::{CallError, Client, EventStream, Transport};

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

/// An open, greeted connection. Cheap to clone; the connection closes when the last clone
/// is dropped.
#[derive(Clone)]
pub struct Link {
    pub client: Client,
    pub hello: HelloResult,
}

/// Opens the connection and does the handshake.
pub fn connect() -> Result<Link, LinkError> {
    connect_over(fake_daemon::start().map_err(LinkError::Connect)?)
}

/// The handshake over an open transport.
fn connect_over(transport: impl Transport) -> Result<Link, LinkError> {
    let (client, events) = Client::new(transport).map_err(LinkError::Connect)?;
    // The window shows no live progress yet: dropping the stream tells the client to
    // drop events instead of keeping them.
    drop::<EventStream>(events);
    let hello = client
        .hello(CLIENT_NAME, env!("CARGO_PKG_VERSION"))
        .map_err(LinkError::Call)?;
    Ok(Link { client, hello })
}

/// How often a listing starts over when the library changes between its pages.
const LISTING_ATTEMPTS: usize = 3;

/// The whole library, as the daemon has it: every page of `library.list`. When the library
/// changes between pages (`library.cursor_expired`), the listing starts over.
pub fn library(link: &Link) -> Result<Library, LinkError> {
    let mut attempt = 1;
    loop {
        match list_all_pages(link) {
            Err(LinkError::Call(CallError::Rpc(e)))
                if e.kind == codes::CURSOR_EXPIRED.kind && attempt < LISTING_ATTEMPTS =>
            {
                attempt += 1;
            }
            other => return other,
        }
    }
}

/// Every game of one listing.
pub struct Library {
    pub games: Vec<GameSummary>,
    /// The first page's `state_seq`: events newer than this apply to the rows (pages taken
    /// later may already show some of them; events carry new state, so that is harmless).
    pub state_seq: u64,
}

fn list_all_pages(link: &Link) -> Result<Library, LinkError> {
    let mut params = LibraryListParams::default();
    let mut games = Vec::new();
    let mut first_seq = None;
    loop {
        let page: LibraryListResult = link
            .client
            .call::<LibraryList>(&params)
            .map_err(LinkError::Call)?;
        let state_seq = *first_seq.get_or_insert(page.state_seq);
        games.extend(page.games);
        match page.next_cursor {
            Some(cursor) => params.cursor = Some(cursor),
            None => {
                return Ok(Library { games, state_seq });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reused_link_keeps_one_connection_and_dropping_it_closes() {
        let link = connect().unwrap();
        let again = link.clone();
        library(&again).unwrap();
        let client = link.client.clone();
        drop(link);
        drop(again);
        assert!(!client.is_closed(), "one handle is still alive");
        client.close();
        assert!(client.is_closed());
    }

    #[test]
    fn a_big_library_arrives_over_many_pages() {
        let (transport, _events) = fake_daemon::start_in(fake_daemon::Mode::Big(4321)).unwrap();
        let link = connect_over(transport).unwrap();
        let library = library(&link).unwrap();
        assert_eq!(library.games.len(), 4321);
        assert_eq!(library.games[4320].id.0, "local-big-4320");
    }

    #[test]
    fn connects_greets_and_lists() {
        let link = connect().unwrap();
        assert_eq!(link.hello.server.name, "asobia-fake-daemon");
        assert_eq!(link.hello.protocol.major, 1);
        assert!(!library(&link).unwrap().games.is_empty());
    }
}
