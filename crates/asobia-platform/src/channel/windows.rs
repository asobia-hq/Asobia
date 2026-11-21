//! The channel as a Windows named pipe, with overlapped I/O so that every
//! wait can also end because the connection was closed or the listener
//! stopped.
//!
//! - The pipe is created with a security descriptor from SDDL
//!   `O:<user>D:P(A;;GA;;;<user>)`: the user owns it, the user alone may
//!   open it (no inherited entries), so other users, and app containers
//!   (they would need an entry of their own), are refused by the system.
//!   Low integrity processes of the user are refused by the default
//!   mandatory label (no write up).
//! - Every instance has `PIPE_REJECT_REMOTE_CLIENTS`; the first one has
//!   `FILE_FLAG_FIRST_PIPE_INSTANCE`, so a second daemon cannot join (or
//!   take over) a name that is in use. The listener always keeps one
//!   instance waiting, so the name never lapses while the daemon runs.
//! - A client opens the pipe with `SECURITY_IDENTIFICATION` (the server
//!   cannot act as the client) and checks that the pipe's owner is its own
//!   user before it sends anything: anyone may create a pipe of any name
//!   first, but only the user can make it owned by the user.
//! - A client that connected and left before `ConnectNamedPipe` saw it
//!   (`ERROR_NO_DATA`, the "dead pipe") is disconnected and the instance
//!   waits again.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::ptr;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_BROKEN_PIPE, ERROR_FILE_NOT_FOUND, ERROR_INSUFFICIENT_BUFFER,
    ERROR_IO_PENDING, ERROR_NO_DATA, ERROR_OPERATION_ABORTED, ERROR_PIPE_BUSY,
    ERROR_PIPE_CONNECTED, ERROR_PIPE_NOT_CONNECTED, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE,
    GetLastError, HANDLE, INVALID_HANDLE_VALUE, LocalFree, WAIT_OBJECT_0, WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED, FILE_SHARE_NONE,
    OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile, SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT,
    WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, PIPE_READMODE_BYTE,
    PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
    WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcessToken, ResetEvent, SetEvent,
    WaitForMultipleObjects, WaitForSingleObject,
};

use super::{ChannelError, WRITE_STALL_TIMEOUT};

/// Bytes the system buffers in each direction of an instance.
const PIPE_BUFFER: u32 = 64 * 1024;

/// The most one write call hands to the system, so a stall is noticed per
/// chunk rather than per message (a library page can be megabytes).
const WRITE_CHUNK: usize = 64 * 1024;

pub(super) fn default_name() -> Result<String, ChannelError> {
    let user = UserSid::current().map_err(ChannelError::Io)?;
    let sid = user.to_sddl().map_err(ChannelError::Io)?;
    Ok(format!("asobia-{:016x}-v1", fnv1a(sid.as_bytes())))
}

/// FNV-1a, 64 bits: a short, stable hash for the pipe name. Not a
/// security measure (the owner check is).
fn fnv1a(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn pipe_path(name: &str) -> Vec<u16> {
    wide(&format!(r"\\.\pipe\{name}"))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(Some(0)).collect()
}

fn last_error() -> u32 {
    // SAFETY: reads the calling thread's last-error value; no arguments.
    unsafe { GetLastError() }
}

fn os_error(code: u32) -> io::Error {
    io::Error::from_raw_os_error(code as i32)
}

/// A manual-reset event.
struct Event(OwnedHandle);

impl Event {
    fn new() -> io::Result<Self> {
        // SAFETY: no security attributes, manual reset, not signalled, no
        // name; the handle returned is ours to close.
        let handle = unsafe { CreateEventW(ptr::null(), 1, 0, ptr::null()) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh, valid handle nobody else owns.
        Ok(Self(unsafe { OwnedHandle::from_raw_handle(handle) }))
    }

    fn raw(&self) -> HANDLE {
        self.0.as_raw_handle()
    }

    fn set(&self) {
        // SAFETY: a valid event handle owned by `self`.
        unsafe { SetEvent(self.raw()) };
    }

    fn reset(&self) {
        // SAFETY: a valid event handle owned by `self`.
        unsafe { ResetEvent(self.raw()) };
    }

    fn is_set(&self) -> bool {
        // SAFETY: a valid event handle; a zero timeout never blocks.
        unsafe { WaitForSingleObject(self.raw(), 0) == WAIT_OBJECT_0 }
    }
}

/// The SID of the user this process runs as.
struct UserSid {
    /// The `TOKEN_USER` the SID lives in; `u64` for its alignment.
    buffer: Vec<u64>,
}

impl UserSid {
    fn current() -> io::Result<Self> {
        let mut token: HANDLE = ptr::null_mut();
        // SAFETY: the pseudo handle of this process needs no closing;
        // `token` receives a handle we own.
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: a fresh token handle nobody else owns.
        let token = unsafe { OwnedHandle::from_raw_handle(token) };
        let mut needed = 0u32;
        // SAFETY: a null buffer of length 0 only asks for the size.
        unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                ptr::null_mut(),
                0,
                &mut needed,
            )
        };
        if last_error() != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
            return Err(io::Error::last_os_error());
        }
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8)];
        let len = u32::try_from(buffer.len() * 8).map_err(|_| io::ErrorKind::InvalidData)?;
        // SAFETY: `buffer` has room for `len` bytes, at least `needed`.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenUser,
                buffer.as_mut_ptr().cast(),
                len,
                &mut needed,
            )
        };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { buffer })
    }

    /// Points into `self.buffer`; valid while `self` lives.
    fn psid(&self) -> PSID {
        // SAFETY: the buffer holds the TOKEN_USER the system wrote, aligned
        // for it (u64 elements), and its SID pointer points into the buffer.
        unsafe { (*self.buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid }
    }

    /// The SID as text, `S-1-5-21-...`.
    fn to_sddl(&self) -> io::Result<String> {
        let mut text: *mut u16 = ptr::null_mut();
        // SAFETY: a valid SID; the string the system allocates is freed
        // with LocalFree below.
        if unsafe { ConvertSidToStringSidW(self.psid(), &mut text) } == 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: on success `text` is a NUL-terminated UTF-16 string.
        let out = unsafe { from_wide_nul(text) };
        // SAFETY: allocated by ConvertSidToStringSidW with LocalAlloc.
        unsafe { LocalFree(text.cast()) };
        Ok(out)
    }

    fn is(&self, other: PSID) -> bool {
        // SAFETY: both point to valid SIDs for the duration of the call.
        unsafe { EqualSid(self.psid(), other) != 0 }
    }
}

/// Copies a NUL-terminated UTF-16 string.
///
/// # Safety
///
/// `text` must point to a readable UTF-16 string that ends with a NUL.
unsafe fn from_wide_nul(text: *const u16) -> String {
    let mut len = 0;
    // SAFETY: the caller promises a NUL before the end of the string.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: the `len` units before the NUL were just read.
    String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(text, len) })
}

/// The security descriptor every instance of the pipe gets.
struct Descriptor(PSECURITY_DESCRIPTOR);

// SAFETY: the descriptor is an immutable block of memory once made; it is
// only read by CreateNamedPipeW and freed once, on drop.
unsafe impl Send for Descriptor {}

impl Descriptor {
    fn for_user(user: &UserSid) -> io::Result<Self> {
        let sid = user.to_sddl()?;
        // Owner: the user. DACL, protected (no inherited entries): one
        // entry, everything for the user. Nobody else is named.
        let sddl = wide(&format!("O:{sid}D:P(A;;GA;;;{sid})"));
        let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `sddl` is NUL-terminated; the descriptor the system
        // allocates is freed with LocalFree on drop.
        let ok = unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                sddl.as_ptr(),
                SDDL_REVISION_1,
                &mut descriptor,
                ptr::null_mut(),
            )
        };
        if ok == 0 || descriptor.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(descriptor))
    }
}

impl Drop for Descriptor {
    fn drop(&mut self) {
        // SAFETY: allocated by ConvertStringSecurityDescriptorToSecurity-
        // DescriptorW with LocalAlloc, freed once.
        unsafe { LocalFree(self.0) };
    }
}

pub(super) struct Listener {
    path: Vec<u16>,
    user: UserSid,
    descriptor: Descriptor,
    /// The instance that waits for the next client.
    waiting: Option<OwnedHandle>,
    connected: Event,
    stop: Arc<Event>,
}

/// What waiting for a client on one instance ended with.
enum Connect {
    Connected,
    /// The client left before we saw it; the instance can wait again
    /// after a disconnect.
    Gone,
    Stopped,
}

impl Listener {
    pub(super) fn bind(name: &str) -> Result<Self, ChannelError> {
        let user = UserSid::current().map_err(ChannelError::Io)?;
        let descriptor = Descriptor::for_user(&user).map_err(ChannelError::Io)?;
        let path = pipe_path(name);
        let first = match create_instance(&path, &descriptor, true) {
            Ok(handle) => handle,
            // FILE_FLAG_FIRST_PIPE_INSTANCE fails with "access denied" when
            // the name is in use, whoever made it.
            Err(e) if is_code(&e, ERROR_ACCESS_DENIED) || is_code(&e, ERROR_PIPE_BUSY) => {
                return Err(ChannelError::Taken);
            }
            Err(e) => return Err(ChannelError::Io(e)),
        };
        Ok(Self {
            path,
            user,
            descriptor,
            waiting: Some(first),
            connected: Event::new().map_err(ChannelError::Io)?,
            stop: Arc::new(Event::new().map_err(ChannelError::Io)?),
        })
    }

    pub(super) fn accept(&mut self) -> Result<super::Stream, ChannelError> {
        loop {
            if self.stop.is_set() {
                return Err(ChannelError::Stopped);
            }
            let instance = match self.waiting.take() {
                Some(handle) => handle,
                None => self.next_instance()?,
            };
            match self.wait_for_client(&instance).map_err(ChannelError::Io)? {
                Connect::Connected => {
                    // The next instance waits before this one is handed out,
                    // so the name stays ours. If it cannot be made now, the
                    // next accept tries again.
                    self.waiting = self.next_instance().ok();
                    let stream = Stream::new(instance, true).map_err(ChannelError::Io)?;
                    return Ok(super::Stream { inner: stream });
                }
                Connect::Gone => {
                    // SAFETY: a valid server instance handle.
                    unsafe { DisconnectNamedPipe(instance.as_raw_handle()) };
                    self.waiting = Some(instance);
                }
                Connect::Stopped => {
                    self.waiting = Some(instance);
                    return Err(ChannelError::Stopped);
                }
            }
        }
    }

    /// One more instance of our pipe. Made without the first-instance flag
    /// (ours exist), so its owner is checked: had all of ours closed and
    /// someone else made a pipe of the name meanwhile, letting us in, this
    /// instance would belong to theirs. It is refused instead.
    fn next_instance(&self) -> Result<OwnedHandle, ChannelError> {
        let instance =
            create_instance(&self.path, &self.descriptor, false).map_err(ChannelError::Io)?;
        if owned_by(&instance, &self.user).map_err(ChannelError::Io)? {
            Ok(instance)
        } else {
            Err(ChannelError::NotOurs)
        }
    }

    fn wait_for_client(&self, instance: &OwnedHandle) -> io::Result<Connect> {
        let pipe = instance.as_raw_handle();
        self.connected.reset();
        let mut ov = OVERLAPPED {
            hEvent: self.connected.raw(),
            ..OVERLAPPED::default()
        };
        // SAFETY: `ov` lives on this stack frame until the operation has
        // ended (we wait for it below in every case).
        if unsafe { ConnectNamedPipe(pipe, &mut ov) } != 0 {
            return Ok(Connect::Connected);
        }
        match last_error() {
            ERROR_PIPE_CONNECTED => return Ok(Connect::Connected),
            ERROR_NO_DATA => return Ok(Connect::Gone),
            ERROR_IO_PENDING => {}
            code => return Err(os_error(code)),
        }
        let handles = [self.connected.raw(), self.stop.raw()];
        // SAFETY: two valid event handles.
        let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, INFINITE) };
        let stopped = woke != WAIT_OBJECT_0;
        if stopped {
            // SAFETY: cancels only this operation of this handle.
            unsafe { CancelIoEx(pipe, &ov) };
        }
        let mut ignored = 0u32;
        // SAFETY: waits for the operation `ov` describes to end.
        let ok = unsafe { GetOverlappedResult(pipe, &ov, &mut ignored, 1) } != 0;
        if stopped {
            return Ok(Connect::Stopped);
        }
        if ok {
            return Ok(Connect::Connected);
        }
        match last_error() {
            ERROR_NO_DATA | ERROR_BROKEN_PIPE | ERROR_PIPE_NOT_CONNECTED => Ok(Connect::Gone),
            code => Err(os_error(code)),
        }
    }

    pub(super) fn stopper(&self) -> ListenerStopper {
        ListenerStopper(Arc::clone(&self.stop))
    }
}

fn create_instance(path: &[u16], descriptor: &Descriptor, first: bool) -> io::Result<OwnedHandle> {
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let mut open_mode = PIPE_ACCESS_DUPLEX | FILE_FLAG_OVERLAPPED;
    if first {
        open_mode |= FILE_FLAG_FIRST_PIPE_INSTANCE;
    }
    let pipe_mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    // SAFETY: `path` is NUL-terminated, `attributes` and the descriptor it
    // points to live for the call; the handle returned is ours.
    let handle = unsafe {
        CreateNamedPipeW(
            path.as_ptr(),
            open_mode,
            pipe_mode,
            PIPE_UNLIMITED_INSTANCES,
            PIPE_BUFFER,
            PIPE_BUFFER,
            0,
            &attributes,
        )
    };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a fresh, valid handle nobody else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn is_code(error: &io::Error, code: u32) -> bool {
    error.raw_os_error() == Some(code as i32)
}

#[derive(Clone)]
pub(super) struct ListenerStopper(Arc<Event>);

impl ListenerStopper {
    pub(super) fn stop(&self) {
        self.0.set();
    }
}

/// One connection's handle and its "closed" signal, shared by both halves
/// and every closer.
///
/// Each operation holds the lock for reading while it runs; closing sets
/// the event (which ends every running operation at once), then takes the
/// lock for writing and closes the handle, so the other side sees the end
/// even while this process still holds a half.
struct Shared {
    pipe: RwLock<Option<OwnedHandle>>,
    closed: Event,
    /// The daemon's end: closing also disconnects the client first.
    server: bool,
}

impl Shared {
    fn close(&self) {
        self.closed.set();
        // The running operations end quickly once the event is set, so this
        // waits for microseconds at most.
        let Ok(mut pipe) = self.pipe.write() else {
            return;
        };
        if let Some(handle) = pipe.take()
            && self.server
        {
            // SAFETY: a valid server instance handle, closed right after.
            unsafe { DisconnectNamedPipe(handle.as_raw_handle()) };
        }
    }
}

/// How one overlapped operation ended.
enum Ended {
    Bytes(u32),
    Closed,
    Stalled,
}

/// Runs one read or write to its end: done, closed by a closer, or (with a
/// timeout) stalled. The OVERLAPPED lives on this frame and the function
/// never returns before the operation has ended, so the system never
/// writes into freed memory; the read lock keeps the handle open as long.
fn run_io(
    shared: &Shared,
    event: &Event,
    timeout_ms: u32,
    start: impl FnOnce(HANDLE, *mut OVERLAPPED) -> i32,
) -> io::Result<Ended> {
    let Ok(guard) = shared.pipe.read() else {
        return Ok(Ended::Closed);
    };
    let Some(pipe) = guard.as_ref() else {
        return Ok(Ended::Closed);
    };
    let pipe = pipe.as_raw_handle();
    if shared.closed.is_set() {
        return Ok(Ended::Closed);
    }
    event.reset();
    let mut ov = OVERLAPPED {
        hEvent: event.raw(),
        ..OVERLAPPED::default()
    };
    let mut interrupted = None;
    if start(pipe, &mut ov) == 0 {
        let code = last_error();
        if code != ERROR_IO_PENDING {
            return Err(os_error(code));
        }
        let handles = [event.raw(), shared.closed.raw()];
        // SAFETY: two valid event handles.
        let woke = unsafe { WaitForMultipleObjects(2, handles.as_ptr(), 0, timeout_ms) };
        interrupted = match woke {
            WAIT_OBJECT_0 => None,
            WAIT_TIMEOUT => Some(Ended::Stalled),
            _ => Some(Ended::Closed),
        };
        if interrupted.is_some() {
            // SAFETY: cancels only this operation of this handle.
            unsafe { CancelIoEx(pipe, &ov) };
        }
    }
    let mut bytes = 0u32;
    // SAFETY: waits for the operation `ov` describes to end.
    if unsafe { GetOverlappedResult(pipe, &ov, &mut bytes, 1) } != 0 {
        // It finished before the cancel took: keep what it moved.
        return Ok(Ended::Bytes(bytes));
    }
    match (last_error(), interrupted) {
        (ERROR_OPERATION_ABORTED, Some(why)) => Ok(why),
        (code, _) => Err(os_error(code)),
    }
}

fn is_disconnect(error: &io::Error) -> bool {
    [ERROR_BROKEN_PIPE, ERROR_PIPE_NOT_CONNECTED, ERROR_NO_DATA]
        .iter()
        .any(|&code| is_code(error, code))
}

pub(super) struct Stream {
    shared: Arc<Shared>,
    read_event: Event,
    write_event: Event,
}

impl Stream {
    fn new(pipe: OwnedHandle, server: bool) -> io::Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                pipe: RwLock::new(Some(pipe)),
                closed: Event::new()?,
                server,
            }),
            read_event: Event::new()?,
            write_event: Event::new()?,
        })
    }

    pub(super) fn connect(name: &str, timeout: Duration) -> Result<Self, ChannelError> {
        let path = pipe_path(name);
        let me = UserSid::current().map_err(ChannelError::Io)?;
        let deadline = Instant::now() + timeout;
        loop {
            // SAFETY: `path` is NUL-terminated; the handle returned is ours.
            let handle = unsafe {
                CreateFileW(
                    path.as_ptr(),
                    GENERIC_READ | GENERIC_WRITE,
                    FILE_SHARE_NONE,
                    ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION,
                    ptr::null_mut(),
                )
            };
            if handle != INVALID_HANDLE_VALUE && !handle.is_null() {
                // SAFETY: a fresh, valid handle nobody else owns.
                let pipe = unsafe { OwnedHandle::from_raw_handle(handle) };
                if !owned_by(&pipe, &me).map_err(ChannelError::Io)? {
                    return Err(ChannelError::NotOurs);
                }
                return Stream::new(pipe, false).map_err(ChannelError::Io);
            }
            match last_error() {
                ERROR_FILE_NOT_FOUND => return Err(ChannelError::NotRunning),
                ERROR_ACCESS_DENIED => return Err(ChannelError::NotOurs),
                ERROR_PIPE_BUSY => {
                    let left = deadline.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Err(ChannelError::Busy);
                    }
                    let ms = u32::try_from(left.as_millis()).unwrap_or(u32::MAX).max(1);
                    // SAFETY: `path` is NUL-terminated. A false answer
                    // (timeout, or the pipe is gone) is seen by the next try.
                    unsafe { WaitNamedPipeW(path.as_ptr(), ms) };
                }
                code => return Err(ChannelError::Io(os_error(code))),
            }
        }
    }

    pub(super) fn into_parts(self) -> (Reader, Writer, Closer) {
        (
            Reader {
                shared: Arc::clone(&self.shared),
                event: self.read_event,
            },
            Writer {
                shared: Arc::clone(&self.shared),
                event: self.write_event,
            },
            Closer(self.shared),
        )
    }
}

/// Whether the pipe's owner is `user`.
fn owned_by(pipe: &OwnedHandle, user: &UserSid) -> io::Result<bool> {
    let mut owner: PSID = ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: a valid handle opened with read access (READ_CONTROL);
    // `owner` points into `descriptor`, which the system allocates and we
    // free with LocalFree below.
    let code = unsafe {
        GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            OWNER_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            ptr::null_mut(),
            ptr::null_mut(),
            &mut descriptor,
        )
    };
    if code != ERROR_SUCCESS {
        return Err(os_error(code));
    }
    let ours = !owner.is_null() && user.is(owner);
    // SAFETY: allocated by GetSecurityInfo with LocalAlloc, freed once.
    unsafe { LocalFree(descriptor) };
    Ok(ours)
}

pub(super) struct Reader {
    shared: Arc<Shared>,
    event: Event,
}

impl Reader {
    pub(super) fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = u32::try_from(buf.len()).unwrap_or(u32::MAX);
        let data = buf.as_mut_ptr();
        // SAFETY: `buf` stays borrowed until run_io returns, which is after
        // the read has ended.
        let ended = run_io(&self.shared, &self.event, INFINITE, |pipe, ov| unsafe {
            ReadFile(pipe, data, len, ptr::null_mut(), ov)
        });
        match ended {
            Ok(Ended::Bytes(n)) => Ok(n as usize),
            Ok(Ended::Closed | Ended::Stalled) => Ok(0),
            Err(e) if is_disconnect(&e) => Ok(0),
            Err(e) => Err(e),
        }
    }
}

pub(super) struct Writer {
    shared: Arc<Shared>,
    event: Event,
}

impl Writer {
    pub(super) fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        let len = buf.len().min(WRITE_CHUNK) as u32;
        let data = buf.as_ptr();
        let timeout = u32::try_from(WRITE_STALL_TIMEOUT.as_millis()).unwrap_or(u32::MAX);
        // SAFETY: `buf` stays borrowed until run_io returns, which is after
        // the write has ended.
        let ended = run_io(&self.shared, &self.event, timeout, |pipe, ov| unsafe {
            WriteFile(pipe, data, len, ptr::null_mut(), ov)
        });
        match ended {
            Ok(Ended::Bytes(n)) => Ok(n as usize),
            Ok(Ended::Closed) => Err(io::ErrorKind::BrokenPipe.into()),
            Ok(Ended::Stalled) => {
                self.shared.close();
                Err(io::ErrorKind::TimedOut.into())
            }
            Err(e) if is_disconnect(&e) => Err(io::ErrorKind::BrokenPipe.into()),
            Err(e) => Err(e),
        }
    }

    pub(super) fn close(&self) {
        self.shared.close();
    }
}

#[derive(Clone)]
pub(super) struct Closer(Arc<Shared>);

impl Closer {
    pub(super) fn close(&self) {
        self.0.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_name_is_stable_and_per_user() {
        let a = default_name().unwrap();
        assert_eq!(a, default_name().unwrap());
        assert!(a.starts_with("asobia-") && a.ends_with("-v1"), "{a}");
        assert_eq!(a.len(), "asobia-".len() + 16 + "-v1".len());
        assert_ne!(fnv1a(b"S-1-5-21-1"), fnv1a(b"S-1-5-21-2"));
    }

    #[test]
    fn the_pipe_is_owned_by_this_user() {
        let name = super::super::tests::unique_name("owner");
        let mut listener = Listener::bind(name.as_str()).unwrap();
        let stop = listener.stopper();
        let server = std::thread::spawn(move || {
            let accepted = listener.accept();
            stop.stop();
            // The instance made for the next client passed the same check.
            let next_is_ours = listener
                .waiting
                .as_ref()
                .map(|next| owned_by(next, &listener.user).unwrap());
            (accepted.is_ok(), next_is_ours)
        });
        let client = Stream::connect(name.as_str(), Duration::from_secs(2)).unwrap();
        let me = UserSid::current().unwrap();
        let pipe = client.shared.pipe.read().unwrap();
        assert!(owned_by(pipe.as_ref().unwrap(), &me).unwrap());
        drop(pipe);
        assert_eq!(server.join().unwrap(), (true, Some(true)));
    }
}
