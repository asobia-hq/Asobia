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

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, RwLock};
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
    EqualSid, GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, IsTokenRestricted,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES,
    TOKEN_INFORMATION_CLASS, TOKEN_MANDATORY_LABEL, TOKEN_QUERY, TOKEN_USER, TokenIntegrityLevel,
    TokenIsAppContainer, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CreateFileW, FILE_FLAG_FIRST_PIPE_INSTANCE, FILE_FLAG_OVERLAPPED,
    FILE_SHARE_NONE, GetFileInformationByHandle, OPEN_EXISTING, PIPE_ACCESS_DUPLEX, ReadFile,
    SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT, WriteFile,
};
use windows_sys::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeServerProcessId,
    PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, WaitNamedPipeW,
};
use windows_sys::Win32::System::Threading::{
    CreateEventW, GetCurrentProcess, INFINITE, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, ResetEvent, SetEvent,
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
        Self::of_token(&token)
    }

    fn of_token(token: &OwnedHandle) -> io::Result<Self> {
        Ok(Self {
            buffer: token_info(token, TokenUser)?,
        })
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

/// One kind of information about a token, in a buffer aligned for any of
/// the structures the system writes there.
fn token_info(token: &OwnedHandle, class: TOKEN_INFORMATION_CLASS) -> io::Result<Vec<u64>> {
    let mut needed = 0u32;
    // SAFETY: a null buffer of length 0 only asks for the size.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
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
            class,
            buffer.as_mut_ptr().cast(),
            len,
            &mut needed,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(buffer)
}

/// `SECURITY_MANDATORY_MEDIUM_RID`: the integrity of a normal program.
const MEDIUM_INTEGRITY: u32 = 0x2000;

/// Whether the process at the other end of `pipe` is one the client may
/// talk to: a process of this user, at medium integrity or above, with a
/// token that is neither restricted nor an app container's, running
/// `program` (compared as files: same volume, same file id). Anyone of
/// this user, even a low integrity process, can make a pipe owned by the
/// user; only the expected daemon passes all of this.
fn server_is_trusted(pipe: &OwnedHandle, me: &UserSid, program: &Path) -> io::Result<bool> {
    let mut pid = 0u32;
    // SAFETY: a valid client pipe handle; `pid` receives the server's id.
    if unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) } == 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: plain call; a null answer means no access (or no process).
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Ok(false);
    }
    // SAFETY: a fresh process handle nobody else owns.
    let process = unsafe { OwnedHandle::from_raw_handle(process) };
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: a valid process handle; `token` receives a handle we own.
    if unsafe { OpenProcessToken(process.as_raw_handle(), TOKEN_QUERY, &mut token) } == 0 {
        return Ok(false);
    }
    // SAFETY: a fresh token handle nobody else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    if !me.is(UserSid::of_token(&token)?.psid()) {
        return Ok(false);
    }
    let label = token_info(&token, TokenIntegrityLevel)?;
    // SAFETY: the buffer holds the TOKEN_MANDATORY_LABEL the system wrote,
    // aligned for it; its SID points into the buffer, which lives on.
    let rid = unsafe {
        let sid = (*label.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        if count == 0 {
            return Ok(false);
        }
        *GetSidSubAuthority(sid, u32::from(count) - 1)
    };
    if rid < MEDIUM_INTEGRITY {
        return Ok(false);
    }
    // SAFETY: a valid token handle.
    if unsafe { IsTokenRestricted(token.as_raw_handle()) } != 0 {
        return Ok(false);
    }
    let container = token_info(&token, TokenIsAppContainer)?;
    if container.first().is_some_and(|&v| v as u32 != 0) {
        return Ok(false);
    }
    let Some(image) = image_of(&process) else {
        return Ok(false);
    };
    Ok(same_file(&image, program))
}

/// The full path of a process's program.
fn image_of(process: &OwnedHandle) -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32 * 1024];
    let mut len = u32::try_from(buffer.len()).ok()?;
    // SAFETY: a valid process handle; `buffer` has room for `len` units.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            process.as_raw_handle(),
            PROCESS_NAME_WIN32,
            buffer.as_mut_ptr(),
            &mut len,
        )
    };
    if ok == 0 {
        return None;
    }
    buffer.truncate(len as usize);
    Some(PathBuf::from(OsString::from_wide(&buffer)))
}

/// Whether two paths name the same file (volume and file id), so case,
/// short names and other spellings do not matter.
fn same_file(a: &Path, b: &Path) -> bool {
    let id = |path: &Path| -> Option<(u32, u32, u32)> {
        let file = std::fs::File::open(path).ok()?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: a valid handle; `info` receives the information.
        if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
            return None;
        }
        Some((
            info.dwVolumeSerialNumber,
            info.nFileIndexHigh,
            info.nFileIndexLow,
        ))
    };
    matches!((id(a), id(b)), (Some(x), Some(y)) if x == y)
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

/// The most instances a listener can hold: one wait covers them all, and
/// `WaitForMultipleObjects` takes at most 64 handles (two are ours).
pub(super) const MAX_INSTANCES: usize = super::MAX_CONNECTIONS;

/// The daemon's end of the pipe: a fixed pool of instances.
///
/// All `instances` are created at bind, with `nMaxInstances` set to that
/// number, and none is ever closed while the listener lives: an instance
/// whose connection ended is disconnected and waits again. So the pipe is
/// always full, and nobody else (another process of the same user
/// included) can add an instance to intercept the next client.
pub(super) struct Listener {
    /// Instances waiting for a client (a `ConnectNamedPipe` may be pending).
    slots: Vec<Slot>,
    /// Instances of ended connections, coming back.
    pool: Arc<Pool>,
    stop: Arc<Event>,
}

/// One waiting instance. The OVERLAPPED is boxed: it stays where it is
/// while the system may still write to it.
struct Slot {
    /// `None` once handed out with its connection.
    pipe: Option<OwnedHandle>,
    event: Event,
    ov: Box<OVERLAPPED>,
    pending: bool,
}

// SAFETY: the OVERLAPPED's raw event handle belongs to the slot's own
// event; the slot is used by one thread at a time (the listener's).
unsafe impl Send for Slot {}

/// Where an instance goes back to when its connection ends.
pub(super) struct Pool {
    returned: Mutex<Vec<OwnedHandle>>,
    event: Event,
    /// False once the listener is gone: returned instances are closed.
    open: AtomicBool,
}

impl Pool {
    fn give_back(&self, pipe: OwnedHandle) {
        if !self.open.load(Ordering::Acquire) {
            return;
        }
        if let Ok(mut returned) = self.returned.lock() {
            returned.push(pipe);
        }
        self.event.set();
    }
}

impl Slot {
    fn raw(&self) -> HANDLE {
        self.pipe
            .as_ref()
            .map_or(ptr::null_mut(), AsRawHandle::as_raw_handle)
    }

    fn new(pipe: OwnedHandle) -> io::Result<Self> {
        Ok(Self {
            pipe: Some(pipe),
            event: Event::new()?,
            ov: Box::new(OVERLAPPED::default()),
            pending: false,
        })
    }

    /// Starts waiting for a client, unless it already waits. `true`: a
    /// client is connected already.
    fn listen(&mut self) -> io::Result<bool> {
        loop {
            if self.pending {
                return Ok(false);
            }
            self.event.reset();
            *self.ov = OVERLAPPED {
                hEvent: self.event.raw(),
                ..OVERLAPPED::default()
            };
            // SAFETY: the boxed OVERLAPPED stays put until the operation
            // has ended (`finish`, or the cancel in `Drop`).
            if unsafe { ConnectNamedPipe(self.raw(), &mut *self.ov) } != 0 {
                return Ok(true);
            }
            match last_error() {
                ERROR_PIPE_CONNECTED => return Ok(true),
                ERROR_IO_PENDING => self.pending = true,
                // The client left before we saw it (the "dead pipe").
                ERROR_NO_DATA => self.disconnect(),
                code => return Err(os_error(code)),
            }
        }
    }

    /// The pending wait ended (its event is set): whether a client is
    /// there now.
    fn finish(&mut self) -> bool {
        let mut ignored = 0u32;
        // SAFETY: the operation described by `ov` has ended (its event was
        // set), so this does not wait.
        let ok = unsafe { GetOverlappedResult(self.raw(), &*self.ov, &mut ignored, 1) } != 0;
        self.pending = false;
        if !ok {
            self.disconnect();
        }
        ok
    }

    fn disconnect(&self) {
        // SAFETY: a valid server instance handle.
        unsafe { DisconnectNamedPipe(self.raw()) };
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        if self.pending && self.pipe.is_some() {
            let pipe = self.raw();
            let mut ignored = 0u32;
            // SAFETY: cancels the slot's own operation and waits for it to
            // end before the OVERLAPPED is freed.
            unsafe {
                CancelIoEx(pipe, &*self.ov);
                GetOverlappedResult(pipe, &*self.ov, &mut ignored, 1);
            }
        }
    }
}

impl Listener {
    pub(super) fn bind(name: &str, instances: usize) -> Result<Self, ChannelError> {
        let instances = instances.clamp(1, MAX_INSTANCES);
        let user = UserSid::current().map_err(ChannelError::Io)?;
        let descriptor = Descriptor::for_user(&user).map_err(ChannelError::Io)?;
        let path = pipe_path(name);
        let max = u32::try_from(instances).unwrap_or(1);
        let first = match create_instance(&path, &descriptor, true, max) {
            Ok(handle) => handle,
            // FILE_FLAG_FIRST_PIPE_INSTANCE fails with "access denied" when
            // the name is in use, whoever made it.
            Err(e) if is_code(&e, ERROR_ACCESS_DENIED) || is_code(&e, ERROR_PIPE_BUSY) => {
                return Err(ChannelError::Taken);
            }
            Err(e) => return Err(ChannelError::Io(e)),
        };
        let mut slots = vec![Slot::new(first).map_err(ChannelError::Io)?];
        while slots.len() < instances {
            // Made without the first-instance flag, so its owner is checked:
            // had someone added instances in between, ours could not be
            // made (the pipe is full) or would not be ours.
            let pipe = match create_instance(&path, &descriptor, false, max) {
                Ok(pipe) => pipe,
                Err(e) if is_code(&e, ERROR_PIPE_BUSY) => return Err(ChannelError::NotOurs),
                Err(e) => return Err(ChannelError::Io(e)),
            };
            if !owned_by(&pipe, &user).map_err(ChannelError::Io)? {
                return Err(ChannelError::NotOurs);
            }
            slots.push(Slot::new(pipe).map_err(ChannelError::Io)?);
        }
        Ok(Self {
            slots,
            pool: Arc::new(Pool {
                returned: Mutex::new(Vec::new()),
                event: Event::new().map_err(ChannelError::Io)?,
                open: AtomicBool::new(true),
            }),
            stop: Arc::new(Event::new().map_err(ChannelError::Io)?),
        })
    }

    pub(super) fn accept(&mut self) -> Result<super::Stream, ChannelError> {
        loop {
            if self.stop.is_set() {
                return Err(ChannelError::Stopped);
            }
            self.take_back()?;
            for i in 0..self.slots.len() {
                if self.slots[i].listen().map_err(ChannelError::Io)? {
                    return self.hand_out(i);
                }
            }
            let mut handles: Vec<HANDLE> = self.slots.iter().map(|s| s.event.raw()).collect();
            handles.push(self.pool.event.raw());
            handles.push(self.stop.raw());
            let count = u32::try_from(handles.len()).map_err(|_| ChannelError::NotOurs)?;
            // SAFETY: at most 64 valid event handles.
            let woke = unsafe { WaitForMultipleObjects(count, handles.as_ptr(), 0, INFINITE) };
            let index = woke.wrapping_sub(WAIT_OBJECT_0) as usize;
            if index < self.slots.len() {
                if self.slots[index].finish() {
                    return self.hand_out(index);
                }
            } else if index >= handles.len() {
                return Err(ChannelError::Io(io::Error::last_os_error()));
            }
            // The pool's or the stop event: the loop looks at both.
        }
    }

    /// Instances of ended connections wait for clients again.
    fn take_back(&mut self) -> Result<(), ChannelError> {
        self.pool.event.reset();
        let returned: Vec<OwnedHandle> = match self.pool.returned.lock() {
            Ok(mut returned) => returned.drain(..).collect(),
            Err(_) => Vec::new(),
        };
        for pipe in returned {
            self.slots.push(Slot::new(pipe).map_err(ChannelError::Io)?);
        }
        Ok(())
    }

    fn hand_out(&mut self, index: usize) -> Result<super::Stream, ChannelError> {
        let mut slot = self.slots.swap_remove(index);
        // Not pending: the OVERLAPPED is free, and the handle goes.
        let pipe = slot.pipe.take().ok_or(ChannelError::NotOurs)?;
        let stream = Stream::new(pipe, Some(Arc::clone(&self.pool))).map_err(ChannelError::Io)?;
        Ok(super::Stream { inner: stream })
    }

    pub(super) fn stopper(&self) -> ListenerStopper {
        ListenerStopper(Arc::clone(&self.stop))
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        // Instances still in use close with their connections.
        self.pool.open.store(false, Ordering::Release);
    }
}

fn create_instance(
    path: &[u16],
    descriptor: &Descriptor,
    first: bool,
    max_instances: u32,
) -> io::Result<OwnedHandle> {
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
            max_instances,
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
    /// The daemon's end: closing disconnects the client and gives the
    /// instance back to the listener's pool (it is never closed while the
    /// listener lives).
    pool: Option<Arc<Pool>>,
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
            && let Some(pool) = &self.pool
        {
            // SAFETY: a valid server instance handle.
            unsafe { DisconnectNamedPipe(handle.as_raw_handle()) };
            pool.give_back(handle);
        }
    }
}

// A server instance dropped without a close (a stream never split, or the
// last half gone) still goes back to the pool.
impl Drop for Shared {
    fn drop(&mut self) {
        self.close();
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
    fn new(pipe: OwnedHandle, pool: Option<Arc<Pool>>) -> io::Result<Self> {
        Ok(Self {
            shared: Arc::new(Shared {
                pipe: RwLock::new(Some(pipe)),
                closed: Event::new()?,
                pool,
            }),
            read_event: Event::new()?,
            write_event: Event::new()?,
        })
    }

    pub(super) fn connect(
        name: &str,
        timeout: Duration,
        server: &Path,
    ) -> Result<Self, ChannelError> {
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
                if !owned_by(&pipe, &me).map_err(ChannelError::Io)?
                    || !server_is_trusted(&pipe, &me, server).map_err(ChannelError::Io)?
                {
                    return Err(ChannelError::NotOurs);
                }
                return Stream::new(pipe, None).map_err(ChannelError::Io);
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
        let mut listener = Listener::bind(name.as_str(), 3).unwrap();
        let stop = listener.stopper();
        let server = std::thread::spawn(move || {
            let accepted = listener.accept();
            stop.stop();
            // The listener goes, the connection stays.
            accepted
        });
        let program = std::env::current_exe().unwrap();
        let client = Stream::connect(name.as_str(), Duration::from_secs(2), &program).unwrap();
        let accepted = server.join().unwrap().unwrap();
        let me = UserSid::current().unwrap();
        let pipe = client.shared.pipe.read().unwrap();
        assert!(owned_by(pipe.as_ref().unwrap(), &me).unwrap());
        drop((pipe, accepted));
    }

    /// Red team M3: the pipe is full from the start (all instances made at
    /// bind, none ever closed), so nobody, the same user included, can add
    /// an instance to wait for the next client. (The server process id a
    /// client can ask for is the pipe's first creator for every instance,
    /// tested 22.11.2026, so a client could not tell such an instance
    /// apart.) And an instance of an ended connection waits again.
    #[test]
    fn nobody_can_add_an_instance_and_ended_connections_free_theirs() {
        let name = super::super::tests::unique_name("full");
        let mut listener = Listener::bind(name.as_str(), 2).unwrap();
        let user = UserSid::current().unwrap();
        let descriptor = Descriptor::for_user(&user).unwrap();
        let path = pipe_path(name.as_str());
        for max in [
            2,
            10,
            windows_sys::Win32::System::Pipes::PIPE_UNLIMITED_INSTANCES,
        ] {
            let extra = create_instance(&path, &descriptor, false, max);
            assert!(
                matches!(&extra, Err(e) if is_code(e, ERROR_PIPE_BUSY)),
                "an extra instance was made (max {max})"
            );
        }
        let program = std::env::current_exe().unwrap();
        let stop = listener.stopper();
        let server = std::thread::spawn(move || {
            let mut served = Vec::new();
            while let Ok(stream) = listener.accept() {
                served.push(stream);
                if served.len() == 2 {
                    // Ends the first connection: its instance waits again.
                    served.remove(0);
                }
            }
            served.len()
        });
        for _ in 0..5 {
            let client = Stream::connect(name.as_str(), Duration::from_secs(5), &program).unwrap();
            drop(client);
        }
        stop.stop();
        assert!(server.join().unwrap() <= 2);
    }

    use crate::background::{Background, spawn_background};

    /// Ends the helper if a test fails first (only our own child).
    struct Helper(Background);

    impl Drop for Helper {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    fn powershell() -> PathBuf {
        PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join(r"System32\WindowsPowerShell\v1.0\powershell.exe")
    }

    /// A PowerShell that listens on `name` (another instance of the pipe
    /// if it exists, the first one otherwise) and waits.
    fn rogue(program: &Path, name: &str) -> Helper {
        let script = format!(
            "$s = New-Object System.IO.Pipes.NamedPipeServerStream('{name}', 'InOut', 254, \
             'Byte', 'None'); $s.WaitForConnection(); Start-Sleep -Seconds 30"
        );
        let args: Vec<OsString> = ["-NoProfile", "-NonInteractive", "-Command", &script]
            .iter()
            .map(OsString::from)
            .collect();
        Helper(spawn_background(program, &args, None).unwrap())
    }

    /// Connects until something other than "not there yet" or "busy" comes.
    fn connect_when_up(name: &str, program: &Path) -> Result<Stream, ChannelError> {
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match Stream::connect(name, Duration::from_millis(500), program) {
                Err(ChannelError::NotRunning | ChannelError::Busy) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                other => return other,
            }
        }
    }

    /// Red team H1: a low integrity process of the user squats the name.
    /// Its pipe is owned by the user, and it even runs the program the
    /// client expects (a copy labelled low): the integrity check refuses it.
    #[test]
    fn a_low_integrity_squatter_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("powershell.exe");
        std::fs::copy(powershell(), &copy).unwrap();
        let icacls =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join(r"System32\icacls.exe");
        let labelled = std::process::Command::new(icacls)
            .arg(&copy)
            .args(["/setintegritylevel", "low"])
            .stdout(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(labelled.success(), "a user may lower the label of a file");
        let name = super::super::tests::unique_name("lowil");
        let _rogue = rogue(&copy, name.as_str());
        assert!(matches!(
            connect_when_up(name.as_str(), &copy),
            Err(ChannelError::NotOurs)
        ));
    }
}
