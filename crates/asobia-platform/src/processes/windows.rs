//! The Windows side: Toolhelp for the list, `OpenProcess` with the least
//! access for details, a Job Object for the processes we start.

use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::ptr;
use std::time::{Duration, SystemTime};

use windows_sys::Win32::Foundation::{
    ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, INVALID_HANDLE_VALUE,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
#[cfg(test)]
use windows_sys::Win32::System::JobObjects::TerminateJobObject;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
    JobObjectBasicAccountingInformation, QueryInformationJobObject,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, GetProcessTimes, OpenProcess, OpenThread, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW, ResumeThread,
    THREAD_SUSPEND_RESUME,
};

use super::{ProcessError, ProcessInfo};

/// One line of the Toolhelp list. Also what the poller compares to decide
/// that a process is the same as last time.
#[derive(PartialEq, Eq)]
pub(super) struct RawProcess {
    pub(super) pid: u32,
    parent_pid: u32,
    exe_name: OsString,
}

/// The bare pid list: much cheaper than [`list`], which also walks every
/// thread of the system.
pub(super) fn pids() -> io::Result<Vec<u32>> {
    let mut capacity = 1024_usize;
    loop {
        let mut pids = vec![0_u32; capacity];
        let size = u32::try_from(capacity * size_of::<u32>()).unwrap_or(u32::MAX);
        let mut written = 0_u32;
        // SAFETY: `pids` is writable for `size` bytes, and `written` is a
        // valid place for the number of bytes written back.
        let ok = unsafe { K32EnumProcesses(pids.as_mut_ptr(), size, &mut written) } != 0;
        if !ok {
            return Err(io::Error::last_os_error());
        }
        // A full buffer may mean the list was cut: try again, bigger.
        if written < size || capacity >= 1 << 20 {
            pids.truncate(written as usize / size_of::<u32>());
            return Ok(pids);
        }
        capacity *= 4;
    }
}

/// All processes, without opening any of them.
pub(super) fn list() -> io::Result<Vec<RawProcess>> {
    let snapshot = toolhelp_snapshot(TH32CS_SNAPPROCESS)?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..PROCESSENTRY32W::default()
    };
    let mut out = Vec::with_capacity(512);
    // SAFETY: the snapshot handle is open, and `entry` is a writable
    // PROCESSENTRY32W whose `dwSize` says how big it is.
    let mut more = unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } != 0;
    if !more {
        // The list always holds at least the System process. An empty
        // answer is a failure, not "nothing runs": taking it as such would
        // end every game session at once.
        return Err(io::Error::last_os_error());
    }
    while more {
        out.push(RawProcess {
            pid: entry.th32ProcessID,
            parent_pid: entry.th32ParentProcessID,
            exe_name: from_wide_until_nul(&entry.szExeFile),
        });
        // SAFETY: as for `Process32FirstW` above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    // The loop ends with ERROR_NO_MORE_FILES. Toolhelp reports no other
    // error once the snapshot exists, so there is nothing more to check.
    Ok(out)
}

/// Reads what the list does not have: image path and start time. Opens
/// the process with the least access there is, which also works for most
/// elevated processes of the same user. When even that is refused (system
/// processes, other users), the details stay unknown.
pub(super) fn details(raw: &RawProcess) -> ProcessInfo {
    let process = open_for_query(raw.pid);
    ProcessInfo {
        pid: raw.pid,
        parent_pid: raw.parent_pid,
        exe_name: raw.exe_name.clone(),
        image: process.as_ref().and_then(image_path),
        started: process.as_ref().and_then(start_time),
    }
}

fn open_for_query(pid: u32) -> Option<OwnedHandle> {
    // SAFETY: a plain call with a valid access mask; no handle inheritance.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    // SAFETY: a non-null result is a fresh process handle that we own.
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The full Win32 path of the program file of an open process.
fn image_path(process: &OwnedHandle) -> Option<PathBuf> {
    // Most paths fit in the first buffer; long paths (up to 32767 units)
    // get one bigger try.
    for capacity in [512_usize, 32_768] {
        let mut buffer = vec![0_u16; capacity];
        let mut len = capacity as u32;
        // SAFETY: the handle is open with PROCESS_QUERY_LIMITED_INFORMATION,
        // `buffer` has room for `len` units, and `len` is a valid place for
        // the length written back.
        let ok = unsafe {
            QueryFullProcessImageNameW(
                process.as_raw_handle(),
                PROCESS_NAME_WIN32,
                buffer.as_mut_ptr(),
                &mut len,
            )
        } != 0;
        if ok {
            buffer.truncate(len as usize);
            return Some(PathBuf::from(OsString::from_wide(&buffer)));
        }
        if io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32) {
            return None;
        }
    }
    None
}

/// When an open process started.
fn start_time(process: &OwnedHandle) -> Option<SystemTime> {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    // SAFETY: the handle is open with PROCESS_QUERY_LIMITED_INFORMATION,
    // which this call needs, and the four pointers are writable FILETIMEs.
    let ok = unsafe {
        GetProcessTimes(
            process.as_raw_handle(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    } != 0;
    ok.then(|| filetime_to_system_time(created)).flatten()
}

/// A FILETIME counts 100 ns steps since 1601-01-01 UTC.
fn filetime_to_system_time(time: FILETIME) -> Option<SystemTime> {
    const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    let since_1601 = Duration::from_nanos(ticks.checked_mul(100)?);
    let since_1970 = since_1601.checked_sub(Duration::from_secs(SECONDS_FROM_1601_TO_1970))?;
    SystemTime::UNIX_EPOCH.checked_add(since_1970)
}

/// A process tree we started: a Job Object holding the first process and,
/// by inheritance, everything it starts.
///
/// The job is created without `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so
/// when Asobia closes the job handle (or exits or crashes), the processes
/// in it keep running: closing the launcher never kills the game. The job
/// also has no breakaway limits, and no other limits at all: it only
/// counts.
pub(super) struct Tree {
    job: OwnedHandle,
}

/// Starts the command suspended, puts it into a new job, then lets it run.
/// Starting suspended matters: a process cannot start a child before it is
/// in the job, so nothing escapes the count.
pub(super) fn spawn_tracked(command: &mut Command) -> Result<(Child, Tree), ProcessError> {
    let job = new_job().map_err(ProcessError::Job)?;
    let mut child = command
        .creation_flags(CREATE_SUSPENDED)
        .spawn()
        .map_err(ProcessError::Spawn)?;
    let started = assign_to_job(&job, &child)
        .map_err(ProcessError::Job)
        .and_then(|()| resume_first_thread(child.id()).map_err(ProcessError::Resume));
    if let Err(error) = started {
        // The process never ran a single instruction; it is ours to end.
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    Ok((child, Tree { job }))
}

impl Tree {
    /// How many processes of the tree are alive now.
    pub(super) fn live_count(&self, _root: &mut Child) -> Result<usize, ProcessError> {
        let mut info = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
        // SAFETY: the job handle is open (with all access, as created), and
        // `info` is a writable struct of exactly the size passed.
        let ok = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectBasicAccountingInformation,
                (&raw mut info).cast(),
                size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                ptr::null_mut(),
            )
        } != 0;
        if ok {
            Ok(info.ActiveProcesses as usize)
        } else {
            Err(ProcessError::Query(io::Error::last_os_error()))
        }
    }

    /// Ends every process of the tree. Only for tests: they clean up the
    /// harmless children they started when an assertion fails.
    #[cfg(test)]
    pub(super) fn terminate(&self) {
        // SAFETY: the job handle is open with all access; the processes in
        // it are the test's own children.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }
}

fn new_job() -> io::Result<OwnedHandle> {
    // SAFETY: null attributes mean the default security and no
    // inheritance; a null name makes an unnamed job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh job handle that we own.
    Ok(unsafe { OwnedHandle::from_raw_handle(job) })
}

fn assign_to_job(job: &OwnedHandle, child: &Child) -> io::Result<()> {
    // SAFETY: both handles are open: the job with all access, the child's
    // process handle with all access as `CreateProcessW` returns it.
    let ok = unsafe { AssignProcessToJobObject(job.as_raw_handle(), child.as_raw_handle()) };
    if ok != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Resumes a process started with `CREATE_SUSPENDED`. Such a process has
/// exactly one thread, so the first thread found for its pid is the one.
///
/// `std::process::Child` keeps the thread handle `CreateProcessW` returns
/// to itself, so the thread is found again through Toolhelp.
fn resume_first_thread(pid: u32) -> io::Result<()> {
    let thread_id = first_thread_of(pid)?;
    // SAFETY: a plain call with a valid access mask; no inheritance.
    let thread = unsafe { OpenThread(THREAD_SUSPEND_RESUME, 0, thread_id) };
    if thread.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh thread handle that we own.
    let thread = unsafe { OwnedHandle::from_raw_handle(thread) };
    // SAFETY: the handle is open with THREAD_SUSPEND_RESUME.
    let previous_count = unsafe { ResumeThread(thread.as_raw_handle()) };
    if previous_count == u32::MAX {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn first_thread_of(pid: u32) -> io::Result<u32> {
    let snapshot = toolhelp_snapshot(TH32CS_SNAPTHREAD)?;
    let mut entry = THREADENTRY32 {
        dwSize: size_of::<THREADENTRY32>() as u32,
        ..THREADENTRY32::default()
    };
    // SAFETY: the snapshot handle is open, and `entry` is a writable
    // THREADENTRY32 whose `dwSize` says how big it is.
    let mut more = unsafe { Thread32First(snapshot.as_raw_handle(), &mut entry) } != 0;
    while more {
        if entry.th32OwnerProcessID == pid {
            return Ok(entry.th32ThreadID);
        }
        // SAFETY: as for `Thread32First` above.
        more = unsafe { Thread32Next(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "the started process has no thread",
    ))
}

fn toolhelp_snapshot(what: u32) -> io::Result<OwnedHandle> {
    // SAFETY: a plain call; pid 0 means "the whole system" for both the
    // process and the thread list.
    let handle: HANDLE = unsafe { CreateToolhelp32Snapshot(what, 0) };
    if handle == INVALID_HANDLE_VALUE || handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a valid result is a fresh snapshot handle that we own.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The text before the first NUL of a fixed-size UTF-16 field.
fn from_wide_until_nul(field: &[u16]) -> OsString {
    let len = field
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(field.len());
    OsString::from_wide(&field[..len])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filetime_converts_to_unix_time() {
        // 2000-01-01 00:00:00 UTC is 946684800 s after 1970.
        let ticks: u64 = (946_684_800 + 11_644_473_600) * 10_000_000;
        let time = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let unix = filetime_to_system_time(time)
            .and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
        assert_eq!(unix, Some(Duration::from_secs(946_684_800)));
        assert_eq!(filetime_to_system_time(FILETIME::default()), None);
    }

    #[test]
    fn a_fixed_field_stops_at_the_first_nul() {
        let field = [u16::from(b'a'), u16::from(b'b'), 0, u16::from(b'c')];
        assert_eq!(from_wide_until_nul(&field), "ab");
        assert_eq!(from_wide_until_nul(&field[..2]), "ab");
    }
}
