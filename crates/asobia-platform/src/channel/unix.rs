//! The channel as a Unix socket in a folder only the user can enter.
//!
//! - The folder is `$XDG_RUNTIME_DIR/asobia` (or `<Asobia data folder>/run`
//!   when the variable is missing). It is created with mode `0700`; before
//!   binding and before connecting it must be a real folder (not a link),
//!   owned by this process's user, with no rights for anyone else.
//!   Otherwise: [`ChannelError::UnsafeFolder`], and nothing is opened.
//! - The socket file gets mode `0600`. Who may connect is decided by the
//!   folder: another user cannot reach the socket at all.
//! - `<name>.lock` next to the socket decides who owns the name: the
//!   listener holds an exclusive lock on it for as long as it lives. Only
//!   the holder removes a socket file a crashed daemon left behind, so a
//!   second daemon never takes the socket from a running one.

use std::fs::{self, DirBuilder, File, OpenOptions, TryLockError};
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use super::{ChannelError, WRITE_STALL_TIMEOUT};

/// `sun_path` holds 108 bytes on Linux, the closing NUL included.
const MAX_SOCKET_PATH: usize = 107;

pub(super) fn default_name() -> Result<String, ChannelError> {
    Ok("daemon".to_owned())
}

/// Where the socket lives (not checked yet).
fn folder() -> Result<PathBuf, ChannelError> {
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    {
        return Ok(runtime.join("asobia"));
    }
    crate::asobia_data_dir()
        .filter(|d| d.is_absolute())
        .map(|d| d.join("run"))
        .ok_or(ChannelError::NoPlace)
}

/// The folder, made if `create`, and checked to be private to this user.
fn private_folder(create: bool) -> Result<PathBuf, ChannelError> {
    let dir = folder()?;
    if create {
        match DirBuilder::new().recursive(true).mode(0o700).create(&dir) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(ChannelError::Io(e)),
        }
    }
    let meta = match fs::symlink_metadata(&dir) {
        Ok(meta) => meta,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ChannelError::NotRunning),
        Err(e) => return Err(ChannelError::Io(e)),
    };
    let me = effective_uid().map_err(ChannelError::Io)?;
    let private = meta.file_type().is_dir() && meta.uid() == me && meta.mode() & 0o077 == 0;
    if private {
        Ok(dir)
    } else {
        Err(ChannelError::UnsafeFolder)
    }
}

/// This process's effective user id.
fn effective_uid() -> io::Result<u32> {
    // SAFETY: geteuid has no preconditions and cannot fail.
    Ok(unsafe { libc::geteuid() })
}

/// Whether the process at the other end is the daemon: same user (by the
/// socket's peer credentials, `SO_PEERCRED`), running `program` (its
/// `/proc/<pid>/exe` is the same file). Linux only, as `SO_PEERCRED` and
/// `/proc` are.
fn server_is_trusted(stream: &UnixStream, program: &Path) -> io::Result<bool> {
    use std::os::unix::io::AsRawFd;
    let mut cred = libc::ucred {
        pid: 0,
        uid: u32::MAX,
        gid: u32::MAX,
    };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: a valid socket; `cred` and `len` describe a writable ucred.
    let rc = unsafe {
        libc::getsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_PEERCRED,
            (&raw mut cred).cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return Err(io::Error::last_os_error());
    }
    if cred.uid != effective_uid()? || cred.pid <= 0 {
        return Ok(false);
    }
    let id = |m: fs::Metadata| (m.dev(), m.ino());
    let exe = fs::metadata(format!("/proc/{}/exe", cred.pid)).map(id);
    let want = fs::metadata(program).map(id);
    Ok(matches!((exe, want), (Ok(a), Ok(b)) if a == b))
}

fn socket_paths(dir: &Path, name: &str) -> Result<(PathBuf, PathBuf), ChannelError> {
    let socket = dir.join(format!("{name}.sock"));
    if socket.as_os_str().len() > MAX_SOCKET_PATH {
        return Err(ChannelError::NoPlace);
    }
    Ok((socket, dir.join(format!("{name}.lock"))))
}

pub(super) struct Listener {
    listener: UnixListener,
    socket: PathBuf,
    /// Held locked for the listener's life: the name is ours while it is.
    _lock: File,
    stop: Arc<AtomicBool>,
}

impl Listener {
    pub(super) fn bind(name: &str, _connections: usize) -> Result<Self, ChannelError> {
        let dir = private_folder(true)?;
        let (socket, lock_path) = socket_paths(&dir, name)?;
        let lock = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(&lock_path)
            .map_err(ChannelError::Io)?;
        match lock.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => return Err(ChannelError::Taken),
            Err(TryLockError::Error(e)) => return Err(ChannelError::Io(e)),
        }
        // We hold the lock, so a socket file here is a leftover of a
        // listener that is gone.
        match fs::remove_file(&socket) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(ChannelError::Io(e)),
        }
        let listener = UnixListener::bind(&socket).map_err(ChannelError::Io)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))
            .map_err(ChannelError::Io)?;
        Ok(Self {
            listener,
            socket,
            _lock: lock,
            stop: Arc::new(AtomicBool::new(false)),
        })
    }

    pub(super) fn accept(&mut self) -> Result<super::Stream, ChannelError> {
        loop {
            if self.stop.load(Ordering::Acquire) {
                return Err(ChannelError::Stopped);
            }
            let stream = match self.listener.accept() {
                Ok((stream, _)) => stream,
                Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => continue,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(ChannelError::Io(e)),
            };
            if self.stop.load(Ordering::Acquire) {
                return Err(ChannelError::Stopped);
            }
            return Stream::new(stream)
                .map(|inner| super::Stream { inner })
                .map_err(ChannelError::Io);
        }
    }

    pub(super) fn stopper(&self) -> ListenerStopper {
        ListenerStopper {
            stop: Arc::clone(&self.stop),
            socket: self.socket.clone(),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Ours: we hold the lock.
        let _ = fs::remove_file(&self.socket);
    }
}

#[derive(Clone)]
pub(super) struct ListenerStopper {
    stop: Arc<AtomicBool>,
    socket: PathBuf,
}

impl ListenerStopper {
    pub(super) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        // Wakes a waiting accept, which then sees the flag.
        let _ = UnixStream::connect(&self.socket);
    }
}

pub(super) struct Stream {
    socket: Arc<UnixStream>,
}

impl Stream {
    fn new(socket: UnixStream) -> io::Result<Self> {
        socket.set_write_timeout(Some(WRITE_STALL_TIMEOUT))?;
        Ok(Self {
            socket: Arc::new(socket),
        })
    }

    pub(super) fn connect(
        name: &str,
        _timeout: Duration,
        server: &Path,
    ) -> Result<Self, ChannelError> {
        let dir = private_folder(false)?;
        let (socket, _) = socket_paths(&dir, name)?;
        match UnixStream::connect(&socket) {
            Ok(stream) => {
                if !server_is_trusted(&stream, server).map_err(ChannelError::Io)? {
                    return Err(ChannelError::NotOurs);
                }
                Stream::new(stream).map_err(ChannelError::Io)
            }
            Err(e) => Err(match e.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => {
                    ChannelError::NotRunning
                }
                io::ErrorKind::PermissionDenied => ChannelError::NotOurs,
                _ => ChannelError::Io(e),
            }),
        }
    }

    pub(super) fn into_parts(self) -> (Reader, Writer, Closer) {
        (
            Reader(Arc::clone(&self.socket)),
            Writer(Arc::clone(&self.socket)),
            Closer(self.socket),
        )
    }
}

fn shut(socket: &UnixStream) {
    // Wakes reads (end of stream) and writes (broken pipe) on every thread.
    // Fails only when the other side is gone already.
    let _ = socket.shutdown(Shutdown::Both);
}

pub(super) struct Reader(Arc<UnixStream>);

impl Reader {
    pub(super) fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        match (&*self.0).read(buf) {
            Err(e) if e.kind() == io::ErrorKind::ConnectionReset => Ok(0),
            other => other,
        }
    }
}

pub(super) struct Writer(Arc<UnixStream>);

impl Writer {
    pub(super) fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        match (&*self.0).write(buf) {
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                shut(&self.0);
                Err(io::ErrorKind::TimedOut.into())
            }
            other => other,
        }
    }

    pub(super) fn close(&self) {
        shut(&self.0);
    }
}

#[derive(Clone)]
pub(super) struct Closer(Arc<UnixStream>);

impl Closer {
    pub(super) fn close(&self) {
        shut(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_effective_uid_is_read() {
        assert!(effective_uid().is_ok());
    }

    #[test]
    fn the_socket_folder_is_private() {
        let dir = private_folder(true).unwrap();
        let meta = fs::symlink_metadata(&dir).unwrap();
        assert_eq!(meta.mode() & 0o777, 0o700);
    }
}
