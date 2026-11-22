//! The local channel between the daemon and its clients: a named pipe on
//! Windows, a Unix socket elsewhere. Bytes only; the protocol on top
//! (`asobia-rpc`, `docs/spec/ipc.md`) wraps the halves of a [`Stream`] in
//! its `StreamTransport`.
//!
//! ```text
//! daemon:  let mut listener = Listener::bind(&name, 17)?;  // the first one owns the name
//!          let stream = listener.accept()?;                 // one per client
//! client:  let stream = Stream::connect(&name, timeout)?;   // NotRunning: nobody listens
//! both:    let (reader, writer, closer) = stream.into_parts();
//! ```
//!
//! What the channel promises, on both systems:
//!
//! - **One name per user.** [`ChannelName::for_current_user`] is the
//!   daemon's name; tests use names of their own, so they never meet the
//!   real daemon.
//! - **Only the current user.** Windows: the pipe's security descriptor
//!   names the user as owner and grants access to the user alone, remote
//!   clients are refused (`PIPE_REJECT_REMOTE_CLIENTS`). Unix: the socket
//!   lives in a folder of mode `0700` that belongs to the user (checked
//!   before binding and before connecting), the socket file has mode
//!   `0600`. There is no network listener.
//! - **Only the daemon at the other end.** Before a client sends a byte, it
//!   checks the server process: this user, the daemon's program (the same
//!   file), and on Windows a pipe owned by the user, integrity medium or
//!   higher, no restricted or app container token ([`Stream::connect`]).
//! - **The pipe is always full** (Windows): all instances are made at bind
//!   and reused, so nobody can add one ([`Listener::bind`]).
//! - **The first instance owns the name.** A second listener on the same
//!   name fails with [`ChannelError::Taken`] instead of taking over:
//!   `FILE_FLAG_FIRST_PIPE_INSTANCE` on Windows, a lock file next to the
//!   socket on Unix (a socket left behind by a crash is replaced only by
//!   the holder of the lock).
//! - **Closing unblocks.** [`Closer::close`] ends the connection: a read
//!   blocked on another thread returns end of stream, a blocked write fails.
//!   Dropping the [`Writer`] closes the connection too (there is no half
//!   close), so the other side sees the end as soon as one side is done
//!   writing.
//! - **A stuck write gives up.** A write that makes no progress for
//!   [`WRITE_STALL_TIMEOUT`] (the other side stopped reading) fails and
//!   closes the connection, so a client that never reads cannot hold a
//!   writer thread forever.
//!
//! Errors never hold the channel's path: on Windows it holds a hash of the
//! user's SID, on Unix the runtime folder holds the user id.

use std::io;
use std::path::Path;
use std::time::Duration;

#[cfg(not(windows))]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(not(windows))]
use unix as os;
#[cfg(windows)]
use windows as os;

#[cfg(test)]
mod tests;

/// How long a write may make no progress before it fails and the
/// connection is closed.
pub const WRITE_STALL_TIMEOUT: Duration = Duration::from_secs(10);

/// The most clients one listener serves at once (Windows: pipe instances;
/// one wait covers them all).
pub const MAX_CONNECTIONS: usize = 62;

/// The longest channel name.
pub const MAX_NAME_LEN: usize = 64;

/// A channel name: 1 to [`MAX_NAME_LEN`] characters of `a-z`, `0-9` and
/// `-`, not starting or ending with `-`. On Windows the pipe is
/// `\\.\pipe\<name>`; on Unix the socket is `<runtime folder>/asobia/<name>.sock`.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ChannelName(String);

impl ChannelName {
    /// A name of one's own (tests, a second daemon for development).
    pub fn new(name: &str) -> Result<Self, ChannelError> {
        let ok = !name.is_empty()
            && name.len() <= MAX_NAME_LEN
            && name
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            && !name.starts_with('-')
            && !name.ends_with('-');
        if ok {
            Ok(Self(name.to_owned()))
        } else {
            Err(ChannelError::InvalidName)
        }
    }

    /// The daemon's channel for the user this process runs as. Windows:
    /// `asobia-<hash of the user's SID>-v1`; Unix: `daemon` (the folder is
    /// already the user's own).
    pub fn for_current_user() -> Result<Self, ChannelError> {
        os::default_name().map(Self)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl ChannelName {
    /// A fresh name next to this one, `<name>-<8 random hex digits>` (the
    /// name cut to fit), for a daemon whose channel someone else holds.
    pub fn alternative(&self) -> ChannelName {
        use std::hash::{BuildHasher, Hasher};
        // Seeded from the system's randomness, new for every call.
        let random = std::collections::hash_map::RandomState::new()
            .build_hasher()
            .finish() as u32;
        let base: String = self.0.chars().take(MAX_NAME_LEN - 9).collect();
        ChannelName(format!("{}-{random:08x}", base.trim_end_matches('-')))
    }
}

/// The file in the data folder that tells clients where the daemon went
/// when someone else held its channel (see [`write_redirect`]).
pub const REDIRECT_FILE: &str = "daemon-channel";

/// Records that the daemon of `base` listens on `actual` instead: the file
/// [`REDIRECT_FILE`] in `data_dir`, two lines, written whole (a draft
/// renamed over the old file). The data folder is the user's own; the file
/// holds no secret and is no trust anchor (a client checks every server it
/// meets the same way), so a forged one can only send a client to a
/// channel it then refuses.
pub fn write_redirect(data_dir: &Path, base: &ChannelName, actual: &ChannelName) -> io::Result<()> {
    let draft = data_dir.join(format!("{REDIRECT_FILE}.draft"));
    std::fs::write(&draft, format!("{}\n{}\n", base.0, actual.0))?;
    std::fs::rename(&draft, data_dir.join(REDIRECT_FILE))
}

/// The channel recorded for `base` by [`write_redirect`], if any (and if
/// it is a valid name).
pub fn read_redirect(data_dir: &Path, base: &ChannelName) -> Option<ChannelName> {
    let text = std::fs::read_to_string(data_dir.join(REDIRECT_FILE)).ok()?;
    let mut lines = text.lines();
    if lines.next()? != base.0 {
        return None;
    }
    ChannelName::new(lines.next()?).ok()
}

// The name is no secret (any user can work it out from the SID), but it is
// a user identifier: shown only by its length, like paths.
impl std::fmt::Debug for ChannelName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ChannelName(<{} chars>)", self.0.len())
    }
}

/// Why the channel could not be opened or used. Never holds a path.
#[derive(Debug, thiserror::Error)]
pub enum ChannelError {
    #[error("not a valid channel name")]
    InvalidName,
    /// Nobody listens on the channel (no daemon runs).
    #[error("nobody listens on the channel")]
    NotRunning,
    /// Another listener owns the name already (a daemon runs).
    #[error("another process already listens on the channel")]
    Taken,
    /// The channel exists but belongs to another user, or this user may
    /// not open it. Nothing was sent.
    #[error("the channel belongs to someone else")]
    NotOurs,
    /// Every instance of the channel stayed busy until the timeout.
    #[error("the channel stayed busy")]
    Busy,
    /// The folder of the socket is not private to this user.
    #[error("the channel's folder is not private to this user")]
    UnsafeFolder,
    /// The listener was stopped ([`ListenerStopper::stop`]).
    #[error("the listener was stopped")]
    Stopped,
    /// This system cannot tell where the channel lives.
    #[error("this system does not say where the channel lives")]
    NoPlace,
    #[error("channel input or output failed")]
    Io(#[source] io::Error),
}

impl ChannelError {
    /// A stable machine key, for logs and for the window to translate.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::InvalidName => "channel.invalid_name",
            Self::NotRunning => "channel.not_running",
            Self::Taken => "channel.taken",
            Self::NotOurs => "channel.not_ours",
            Self::Busy => "channel.busy",
            Self::UnsafeFolder => "channel.unsafe_folder",
            Self::Stopped => "channel.stopped",
            Self::NoPlace => "channel.no_place",
            Self::Io(_) => "channel.io",
        }
    }
}

/// The daemon's end: owns the channel name and hands out one [`Stream`]
/// per client.
pub struct Listener {
    inner: os::Listener,
}

impl Listener {
    /// Starts listening for up to `connections` clients at once (at most
    /// [`MAX_CONNECTIONS`]). [`ChannelError::Taken`] if another listener
    /// owns the name; that listener is left alone.
    ///
    /// Windows: the pipe gets exactly `connections` instances, all made
    /// now and none closed while the listener lives (an ended connection's
    /// instance waits again), so the pipe is always full and nobody can add
    /// an instance of their own. Unix: the socket takes any number; the
    /// daemon counts its connections itself.
    pub fn bind(name: &ChannelName, connections: usize) -> Result<Self, ChannelError> {
        os::Listener::bind(name.as_str(), connections).map(|inner| Self { inner })
    }

    /// Waits for the next client. [`ChannelError::Stopped`] once
    /// [`ListenerStopper::stop`] was called (also when it was called
    /// before). A client that connected and hung up before it was accepted
    /// never blocks the next one: Windows skips it, Unix hands it over as
    /// a connection that ends at once.
    pub fn accept(&mut self) -> Result<Stream, ChannelError> {
        self.inner.accept()
    }

    /// A handle that stops [`Listener::accept`] from another thread.
    pub fn stopper(&self) -> ListenerStopper {
        ListenerStopper(self.inner.stopper())
    }
}

/// Stops a [`Listener`] from any thread. Cheap to clone.
#[derive(Clone)]
pub struct ListenerStopper(os::ListenerStopper);

impl ListenerStopper {
    /// Makes the waiting and every later [`Listener::accept`] return
    /// [`ChannelError::Stopped`]. Never blocks.
    pub fn stop(&self) {
        self.0.stop();
    }
}

/// One open connection, either end.
pub struct Stream {
    inner: os::Stream,
}

impl Stream {
    /// Opens the channel as a client. [`ChannelError::NotRunning`] at once
    /// when nobody listens; while every instance is busy, waits up to
    /// `timeout` for one.
    ///
    /// Before anything is sent, the server is checked; anything else is
    /// [`ChannelError::NotOurs`]. It must be a process of this user running
    /// the program `server` (compared as files, not by name); on Windows
    /// also at medium integrity or above, with a token that is neither
    /// restricted nor an app container's, behind a pipe the user owns. Any
    /// process of the user may create a pipe of the name first, even at low
    /// integrity, or add an instance to the daemon's pipe; only the daemon
    /// itself passes.
    pub fn connect(
        name: &ChannelName,
        timeout: Duration,
        server: &Path,
    ) -> Result<Self, ChannelError> {
        os::Stream::connect(name.as_str(), timeout, server).map(|inner| Self { inner })
    }

    /// The reading half, the writing half and a handle that closes both.
    pub fn into_parts(self) -> (Reader, Writer, Closer) {
        let (reader, writer, closer) = self.inner.into_parts();
        (Reader(reader), Writer(writer), Closer(closer))
    }
}

/// The reading half of a [`Stream`]. Returns end of stream (`Ok(0)`) when
/// the other side or a [`Closer`] closed the connection.
pub struct Reader(os::Reader);

impl io::Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }
}

/// The writing half of a [`Stream`]. Dropping it closes the connection.
pub struct Writer(os::Writer);

impl io::Write for Writer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Writer {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// Closes a connection from any thread. Cheap to clone.
#[derive(Clone)]
pub struct Closer(os::Closer);

impl Closer {
    /// Ends the connection: blocked reads return end of stream, blocked
    /// and later writes fail. Never blocks; calling it again does nothing.
    pub fn close(&self) {
        self.0.close();
    }
}
