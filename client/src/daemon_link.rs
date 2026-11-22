//! The window's connection to the daemon, without Qt: connect (starting the daemon when it
//! does not run), greet, fetch.
//!
//! Which daemon (`ASOBIA_DAEMON`):
//!
//! | Value | Daemon |
//! |---|---|
//! | (unset) | the real one; but the fake when `ASOBIA_SMOKE` or `ASOBIA_FAKE` is set, so the smoke test never meets a real daemon or the real Steam |
//! | `real` | the real one, also in the smoke test (a look at a real library) |
//! | `fake` | the stand-in in this process (`fake_daemon`, its mode from `ASOBIA_FAKE`) |
//!
//! The real daemon listens on the user's channel, or on `ASOBIA_CHANNEL` (development and
//! tests, so they never meet the user's daemon). When nobody answers there, `asobia-daemon`
//! from the window's own folder is started in the background (no console, no focus, no busy
//! cursor; `asobia-platform`'s `spawn_background`) and the channel is tried again for up to
//! [`DAEMON_START_WAIT`]. Two windows starting at once each start one; the second daemon
//! finds the channel taken and exits, and both windows talk to the first.
//!
//! All calls here block, so the bridge runs them on a background thread.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use asobia_platform::background::spawn_background;
use asobia_platform::channel::{ChannelError, ChannelName, Stream};
use asobia_rpc::error::codes;
use asobia_rpc::methods::handshake::HelloResult;
use asobia_rpc::methods::library::{
    GameSummary, LibraryList, LibraryListParams, LibraryListResult,
};
use asobia_rpc::{CallError, Client, EventStream, Limits, StreamTransport, Transport};

use crate::fake_daemon;

/// The name the window gives in `core.hello`.
pub const CLIENT_NAME: &str = "asobia-ui";

/// How long the window waits for a daemon it started to open the channel.
pub const DAEMON_START_WAIT: Duration = Duration::from_secs(2);

/// How long a connect may wait while every instance of the channel is busy.
const CONNECT_WAIT: Duration = Duration::from_secs(1);

/// The daemon's program, next to the window's.
const DAEMON_PROGRAM: &str = "asobia-daemon";

#[derive(Debug)]
pub enum LinkError {
    /// The connection could not be opened (a thread could not start).
    Connect(std::io::Error),
    /// The channel could not be opened, or belongs to someone else.
    Channel(ChannelError),
    /// The daemon is not running and its program is not next to the window.
    NoDaemon,
    /// The daemon's program could not be started.
    Start(std::io::Error),
    /// The daemon was started but did not open the channel in time.
    StartTimeout,
    /// The daemon answered with an error, or the connection broke.
    Call(CallError),
}

impl std::error::Error for LinkError {}

impl std::fmt::Display for LinkError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(e) => write!(f, "cannot connect to the daemon: {e}"),
            Self::Channel(e) => write!(f, "cannot open the daemon's channel: {}", e.kind()),
            Self::NoDaemon => write!(f, "the daemon program is not next to the window"),
            Self::Start(e) => write!(f, "cannot start the daemon: {}", e.kind()),
            Self::StartTimeout => write!(f, "the daemon did not open its channel in time"),
            Self::Call(e) => write!(f, "daemon call failed: {e}"),
        }
    }
}

impl LinkError {
    /// The stable machine key for the window to translate (never free text). Every way of
    /// not reaching the daemon is one key for the window; [`LinkError::detail`] tells them
    /// apart in the log.
    pub fn kind(&self) -> String {
        match self {
            Self::Connect(_)
            | Self::Channel(_)
            | Self::NoDaemon
            | Self::Start(_)
            | Self::StartTimeout => "link.connect_failed".into(),
            Self::Call(CallError::Rpc(e)) => e.kind.clone(),
            Self::Call(CallError::Timeout(_)) => "link.timeout".into(),
            Self::Call(CallError::Disconnected) => "link.disconnected".into(),
            Self::Call(_) => "link.protocol".into(),
        }
    }

    /// A finer machine key for the log (`channel.not_ours`, `link.no_daemon`, ...).
    pub fn detail(&self) -> String {
        match self {
            Self::Channel(e) => e.kind().into(),
            Self::NoDaemon => "link.no_daemon".into(),
            Self::Start(_) => "link.start_failed".into(),
            Self::StartTimeout => "link.start_timeout".into(),
            other => other.kind(),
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

/// Where the window's daemon comes from; see the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Source {
    Fake,
    Real,
}

fn source(env: impl Fn(&str) -> Option<String>) -> Source {
    let set = |name: &str| env(name).is_some_and(|v| !v.is_empty());
    match env("ASOBIA_DAEMON").as_deref() {
        Some("fake") => Source::Fake,
        Some("real") => Source::Real,
        _ if set("ASOBIA_SMOKE") || set("ASOBIA_FAKE") => Source::Fake,
        _ => Source::Real,
    }
}

/// Opens the connection and does the handshake.
pub fn connect() -> Result<Link, LinkError> {
    match source(|name| std::env::var(name).ok()) {
        Source::Fake => connect_over(fake_daemon::start().map_err(LinkError::Connect)?),
        Source::Real => {
            let (channel, custom) = match std::env::var("ASOBIA_CHANNEL") {
                Ok(name) if !name.is_empty() => {
                    (ChannelName::new(&name).map_err(LinkError::Channel)?, true)
                }
                _ => (
                    ChannelName::for_current_user().map_err(LinkError::Channel)?,
                    false,
                ),
            };
            // A channel of one's own is passed on, so the daemon listens there.
            let args: Vec<OsString> = if custom {
                vec!["--channel".into(), channel.as_str().into()]
            } else {
                Vec::new()
            };
            connect_or_start(&channel, || start_daemon(&daemon_program()?, &args))
        }
    }
}

/// The daemon's program in the window's own folder.
fn daemon_program() -> Result<PathBuf, LinkError> {
    let exe = std::env::current_exe().map_err(LinkError::Start)?;
    let dir = exe.parent().ok_or(LinkError::NoDaemon)?;
    let program = dir.join(format!("{DAEMON_PROGRAM}{}", std::env::consts::EXE_SUFFIX));
    if program.is_file() {
        Ok(program)
    } else {
        Err(LinkError::NoDaemon)
    }
}

/// Starts the daemon in the background, in its own folder, and lets it run.
fn start_daemon(program: &Path, args: &[OsString]) -> Result<(), LinkError> {
    spawn_background(program, args, program.parent())
        .map(drop)
        .map_err(LinkError::Start)
}

/// Connects to `channel`; when nobody listens, calls `start` once and tries again for up
/// to [`DAEMON_START_WAIT`].
fn connect_or_start(
    channel: &ChannelName,
    start: impl FnOnce() -> Result<(), LinkError>,
) -> Result<Link, LinkError> {
    match Stream::connect(channel, CONNECT_WAIT) {
        Ok(stream) => return connect_stream(stream),
        Err(ChannelError::NotRunning) => {}
        Err(e) => return Err(LinkError::Channel(e)),
    }
    start()?;
    let deadline = Instant::now() + DAEMON_START_WAIT;
    loop {
        match Stream::connect(channel, CONNECT_WAIT) {
            Ok(stream) => return connect_stream(stream),
            Err(ChannelError::NotRunning) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(ChannelError::NotRunning) => return Err(LinkError::StartTimeout),
            Err(e) => return Err(LinkError::Channel(e)),
        }
    }
}

fn connect_stream(stream: Stream) -> Result<Link, LinkError> {
    // The closer is not needed: dropping the writer (with the client) closes the channel.
    let (reader, writer, _closer) = stream.into_parts();
    connect_over(StreamTransport::new(reader, writer, Limits::default()))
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

    fn fake() -> Link {
        connect_over(fake_daemon::start().unwrap()).unwrap()
    }

    #[test]
    fn the_smoke_test_and_fake_modes_never_reach_a_real_daemon() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| (*v).to_owned())
            }
        };
        assert_eq!(source(env(&[])), Source::Real);
        assert_eq!(source(env(&[("ASOBIA_SMOKE", "1")])), Source::Fake);
        assert_eq!(source(env(&[("ASOBIA_FAKE", "slow")])), Source::Fake);
        assert_eq!(source(env(&[("ASOBIA_FAKE", "")])), Source::Real);
        assert_eq!(source(env(&[("ASOBIA_DAEMON", "fake")])), Source::Fake);
        assert_eq!(
            source(env(&[("ASOBIA_SMOKE", "1"), ("ASOBIA_DAEMON", "real")])),
            Source::Real
        );
    }

    #[test]
    fn a_reused_link_keeps_one_connection_and_dropping_it_closes() {
        let link = fake();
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
        let link = fake();
        assert_eq!(link.hello.server.name, "asobia-fake-daemon");
        assert_eq!(link.hello.protocol.major, 1);
        assert!(!library(&link).unwrap().games.is_empty());
    }

    #[test]
    fn nobody_listening_and_nothing_started_is_a_start_timeout() {
        let channel = test_channel("none");
        let started = Instant::now();
        let err = connect_or_start(&channel, || Ok(())).err().unwrap();
        assert_eq!(err.detail(), "link.start_timeout");
        assert_eq!(err.kind(), "link.connect_failed");
        assert!(started.elapsed() >= DAEMON_START_WAIT);
        let err = connect_or_start(&channel, || Err(LinkError::NoDaemon))
            .err()
            .unwrap();
        assert_eq!(err.detail(), "link.no_daemon");
    }

    fn test_channel(tag: &str) -> ChannelName {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        ChannelName::new(&format!(
            "asobia-test-ui-{tag}-{}-{nanos}",
            std::process::id()
        ))
        .unwrap()
    }

    /// The real daemon, started by the link on a channel of its own (never the user's), with
    /// a data folder of its own and an empty Steam folder (so it never reads the real one).
    #[test]
    #[ignore = "needs a built asobia-daemon: set ASOBIA_TEST_DAEMON to its path (client/README.md)"]
    fn starts_the_real_daemon_and_lists_through_it() {
        let program = PathBuf::from(std::env::var_os("ASOBIA_TEST_DAEMON").unwrap());
        let channel = test_channel("real");
        let root = std::env::temp_dir().join(channel.as_str());
        let (data, steam) = (root.join("data"), root.join("no-steam"));
        std::fs::create_dir_all(&steam).unwrap();
        let args: Vec<OsString> = vec![
            "--channel".into(),
            channel.as_str().into(),
            "--data-dir".into(),
            data.clone().into(),
            "--steam-dir".into(),
            steam.into(),
            "--linger-ms".into(),
            "300".into(),
        ];
        let started = Instant::now();
        let link = connect_or_start(&channel, || start_daemon(&program, &args)).unwrap();
        assert!(started.elapsed() < DAEMON_START_WAIT + CONNECT_WAIT);
        assert_eq!(link.hello.server.name, "asobia-daemon");
        assert!(library(&link).unwrap().games.is_empty(), "no Steam there");
        // A second window finds the running daemon and starts nothing.
        let second = connect_or_start(&channel, || panic!("started a second daemon")).unwrap();
        library(&second).unwrap();
        drop((link, second));
        // Without clients it stops on its own and frees the channel.
        let deadline = Instant::now() + Duration::from_secs(10);
        // Each look is a connection of its own, so look less often than the daemon lingers.
        while Stream::connect(&channel, CONNECT_WAIT).is_ok() {
            assert!(Instant::now() < deadline, "the daemon did not stop");
            std::thread::sleep(Duration::from_millis(700));
        }
        let log = std::fs::read_to_string(data.join("logs/daemon.log")).unwrap();
        assert!(log.contains("stopped"), "{log}");
        std::fs::remove_dir_all(&root).unwrap();
    }
}
