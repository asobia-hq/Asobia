//! The Windows side: `EnumProcesses` and Toolhelp for the lists,
//! `OpenProcess` with the least access for details, a Job Object for the
//! processes we start.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::ptr;
use std::time::{Duration, SystemTime};

use windows_sys::Win32::Foundation::{
    ERROR_ACCESS_DENIED, ERROR_ELEVATION_REQUIRED, ERROR_INSUFFICIENT_BUFFER, ERROR_MORE_DATA,
    FILETIME, HANDLE, HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation, WAIT_FAILED,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
    TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, IsProcessInJob, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
    JOB_OBJECT_LIMIT_JOB_MEMORY, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_BASIC_LIMIT_INFORMATION,
    JOBOBJECT_BASIC_PROCESS_ID_LIST, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectBasicProcessIdList, JobObjectExtendedLimitInformation, QueryInformationJobObject,
    SetInformationJobObject, TerminateJobObject,
};
use windows_sys::Win32::System::ProcessStatus::K32EnumProcesses;
use windows_sys::Win32::System::RemoteDesktop::{
    ProcessIdToSessionId, WTS_CURRENT_SERVER_HANDLE, WTS_PROCESS_INFOW, WTSEnumerateProcessesW,
    WTSFreeMemory,
};
/// The most handles one `WaitForMultipleObjects` takes (`MAXIMUM_WAIT_OBJECTS`).
const MAXIMUM_WAIT_OBJECTS: u32 = 64;
use windows_sys::Win32::System::Threading::{
    CREATE_BREAKAWAY_FROM_JOB, CREATE_NO_WINDOW, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
    GetCurrentProcessId, GetExitCodeProcess, GetProcessTimes, InitializeProcThreadAttributeList,
    LPPROC_THREAD_ATTRIBUTE_LIST, OpenProcess, OpenThread, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_JOB_LIST, PROCESS_INFORMATION, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW,
    ResumeThread, STARTF_FORCEOFFFEEDBACK, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
    THREAD_SUSPEND_RESUME, UpdateProcThreadAttribute, WaitForMultipleObjects, WaitForSingleObject,
};

use super::{LaunchSpec, ListedProcess, ProcessError, ProcessInfo};

// ----- listing -------------------------------------------------------------

/// The bare pid list: much cheaper than [`list`], which also walks every
/// thread of the system.
pub(super) fn pids() -> io::Result<Vec<u32>> {
    pids_with_room_for(1024)
}

/// [`pids`], starting with room for `capacity` pids and growing until the
/// list fits. Separate so that tests can start small.
fn pids_with_room_for(mut capacity: usize) -> io::Result<Vec<u32>> {
    const MOST_PIDS_WE_ASK_FOR: usize = 1 << 20;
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
        if written < size || capacity >= MOST_PIDS_WE_ASK_FOR {
            pids.truncate(written as usize / size_of::<u32>());
            return Ok(pids);
        }
        capacity *= 4;
    }
}

/// All processes with parent and exe name, without opening any of them.
pub(super) fn list() -> io::Result<Vec<ListedProcess>> {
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
        out.push(ListedProcess {
            pid: entry.th32ProcessID,
            parent_pid: entry.th32ParentProcessID,
            name: from_wide_until_nul(&entry.szExeFile),
            image: None,
            started: None,
        });
        // SAFETY: as for `Process32FirstW` above.
        more = unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } != 0;
    }
    // The loop ends with ERROR_NO_MORE_FILES. Toolhelp reports no other
    // error once the snapshot exists, so there is nothing more to check.
    Ok(out)
}

/// Reads what the list does not have: image path, start time, session.
/// Opens the process with the least access there is. When even that is
/// refused (system processes, other users, elevated processes), image and
/// start time stay unknown.
pub(super) fn details(listed: &ListedProcess) -> ProcessInfo {
    let process = open_for_query(listed.pid);
    ProcessInfo {
        pid: listed.pid,
        parent_pid: listed.parent_pid,
        exe_name: listed.name.clone(),
        image: process.as_ref().and_then(|p| image_path(p, 512)),
        started: process.as_ref().and_then(start_time),
        session: session_of(listed.pid),
    }
}

pub(super) fn current_session() -> Option<u32> {
    // SAFETY: a plain call without arguments.
    session_of(unsafe { GetCurrentProcessId() })
}

/// The login session of one process. Cheap, but it needs the same access
/// as reading the image path, so it fails for the hidden processes;
/// [`sessions`] covers those.
fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0_u32;
    // SAFETY: `session` is a valid place for the answer.
    let ok = unsafe { ProcessIdToSessionId(pid, &mut session) } != 0;
    ok.then_some(session)
}

/// The login session of every process, hidden ones included, by pid. One
/// call to the terminal services (about 5 ms on the measured PC), so the
/// poller asks only when a process has no session yet. `None` if the call
/// fails.
pub(super) fn sessions() -> Option<HashMap<u32, u32>> {
    let mut info: *mut WTS_PROCESS_INFOW = ptr::null_mut();
    let mut count = 0_u32;
    // SAFETY: the current-server handle, reserved 0 and version 1 are what
    // the call requires; `info` and `count` are valid places for the
    // answer.
    let ok =
        unsafe { WTSEnumerateProcessesW(WTS_CURRENT_SERVER_HANDLE, 0, 1, &mut info, &mut count) }
            != 0;
    if !ok || info.is_null() {
        return None;
    }
    // SAFETY: on success `info` points to `count` entries allocated by the
    // call, valid until `WTSFreeMemory` below.
    let entries = unsafe { std::slice::from_raw_parts(info, count as usize) };
    let sessions = entries
        .iter()
        .map(|entry| (entry.ProcessId, entry.SessionId))
        .collect();
    // SAFETY: `info` came from `WTSEnumerateProcessesW` and is not used
    // after this.
    unsafe { WTSFreeMemory(info.cast()) };
    Some(sessions)
}

fn open_for_query(pid: u32) -> Option<OwnedHandle> {
    // SAFETY: a plain call with a valid access mask; no handle inheritance.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    // SAFETY: a non-null result is a fresh process handle that we own.
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// The full Win32 path of the program file of an open process. Starts with
/// room for `first_capacity` UTF-16 units; a longer path (up to 32767
/// units) gets one more try with the most room there can be.
fn image_path(process: &OwnedHandle, first_capacity: usize) -> Option<PathBuf> {
    for capacity in [first_capacity, 32_768] {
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

/// Waits up to `most` for one of `watched` (pid, start time) to end; true
/// when one did. Each pid is opened with `SYNCHRONIZE` only if it still
/// names the process that was listed (the same start time), so a pid
/// reused since the look is not waited for. At most 64 are watched (the
/// limit of one wait); a process that cannot be opened (another user's, a
/// protected one) is not, and with none left this simply sleeps.
pub(super) fn wait_for_exit(watched: &[(u32, Option<SystemTime>)], most: Duration) -> bool {
    let mut handles: Vec<OwnedHandle> = Vec::new();
    for &(pid, started) in watched {
        if handles.len() == MAXIMUM_WAIT_OBJECTS as usize {
            break;
        }
        // SAFETY: a plain call with a valid access mask; no handle inheritance.
        let handle = unsafe {
            OpenProcess(
                PROCESS_SYNCHRONIZE | PROCESS_QUERY_LIMITED_INFORMATION,
                0,
                pid,
            )
        };
        if handle.is_null() {
            continue;
        }
        // SAFETY: a non-null result is a fresh process handle that we own.
        let handle = unsafe { OwnedHandle::from_raw_handle(handle) };
        if started.is_some() && start_time(&handle) != started {
            continue;
        }
        handles.push(handle);
    }
    if handles.is_empty() {
        std::thread::sleep(most);
        return false;
    }
    let raw: Vec<HANDLE> = handles.iter().map(|h| h.as_raw_handle()).collect();
    // Below INFINITE (u32::MAX), which would wait for ever.
    let ms = u32::try_from(most.as_millis()).map_or(u32::MAX - 1, |ms| ms.min(u32::MAX - 1));
    // SAFETY: `raw` holds `raw.len()` (at most 64) open process handles,
    // which `handles` keeps open for the whole call.
    let woke = unsafe { WaitForMultipleObjects(raw.len() as u32, raw.as_ptr(), 0, ms) };
    if woke == WAIT_FAILED {
        std::thread::sleep(most);
        return false;
    }
    woke < WAIT_OBJECT_0 + raw.len() as u32
}

/// A FILETIME counts 100 ns steps since 1601-01-01 UTC.
pub(super) fn filetime_to_system_time(time: FILETIME) -> Option<SystemTime> {
    const SECONDS_FROM_1601_TO_1970: u64 = 11_644_473_600;
    let ticks = (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    let since_1601 = Duration::from_nanos(ticks.checked_mul(100)?);
    let since_1970 = since_1601.checked_sub(Duration::from_secs(SECONDS_FROM_1601_TO_1970))?;
    SystemTime::UNIX_EPOCH.checked_add(since_1970)
}

// ----- the tree of a process we start ---------------------------------------

/// A process tree we started: a Job Object holding the first process and,
/// by inheritance, everything it starts.
///
/// The job has exactly one limit, `JOB_OBJECT_LIMIT_BREAKAWAY_OK`: a
/// child may leave it on purpose (`CREATE_BREAKAWAY_FROM_JOB`, used by some
/// updaters and launchers), and is then no longer counted; the folder
/// match still sees it. Without that limit such a child fails to start.
///
/// There is no `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`: when Asobia closes the
/// job handle (or exits or crashes), the processes in it keep running.
/// Closing the launcher never kills the game through this job.
pub(super) struct Tree {
    job: OwnedHandle,
    outer_job_kills_game: bool,
}

/// Starts the command suspended, puts it into a new job, then lets it run.
/// Starting suspended matters: a process cannot start a child before it is
/// in the job, so nothing escapes the count.
pub(super) fn spawn_tracked(spec: &LaunchSpec) -> Result<(Child, Tree), ProcessError> {
    let job = new_job().map_err(ProcessError::Job)?;
    let plan = breakaway_plan(outer_job());
    let mut command = spec.to_command()?;
    let (mut child, outer_job_kills_game) = match start_suspended(&mut command, plan.break_away) {
        // A job further up may forbid what the nearest one allows. Then
        // the game stays in a job that kills it with Asobia; we do not try
        // to escape it, we report it.
        Err(error) if plan.break_away && is_access_denied(&error) => {
            let child = start_suspended(&mut command, false).map_err(spawn_error)?;
            (child, true)
        }
        started => (started.map_err(spawn_error)?, plan.game_dies_with_asobia),
    };
    let started = assign_to_job(&job, &child)
        .map_err(ProcessError::Job)
        .and_then(|()| resume_first_thread(child.id()).map_err(ProcessError::Resume));
    if let Err(error) = started {
        // The process never ran a single instruction; it is ours to end.
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let tree = Tree {
        job,
        outer_job_kills_game,
    };
    Ok((child, tree))
}

/// Whether a game started now would be ended by Windows when Asobia
/// exits; see `processes::outer_job_kills_games`.
pub(super) fn outer_job_kills_games() -> bool {
    breakaway_plan(outer_job()).game_dies_with_asobia
}

impl Tree {
    /// The pids of the processes of the tree that are alive now.
    pub(super) fn live_pids(&self, _root: &mut Child) -> Result<Vec<u32>, ProcessError> {
        self.live_pids_with_room_for(64)
    }

    /// [`Tree::live_pids`], starting with room for `room` pids and growing
    /// until the list fits. Separate so that tests can start small.
    fn live_pids_with_room_for(&self, mut room: usize) -> Result<Vec<u32>, ProcessError> {
        // The answer is a header of two u32 followed by an array of pids
        // stored as `usize`. A buffer of `usize` keeps it aligned.
        let header = std::mem::offset_of!(JOBOBJECT_BASIC_PROCESS_ID_LIST, ProcessIdList)
            / size_of::<usize>();
        loop {
            let mut buffer = vec![0_usize; header + room];
            let bytes = u32::try_from(buffer.len() * size_of::<usize>()).unwrap_or(u32::MAX);
            // SAFETY: the job handle is open with all access, and `buffer`
            // is writable for `bytes` bytes, aligned for the struct.
            let ok = unsafe {
                QueryInformationJobObject(
                    self.job.as_raw_handle(),
                    JobObjectBasicProcessIdList,
                    buffer.as_mut_ptr().cast(),
                    bytes,
                    ptr::null_mut(),
                )
            } != 0;
            let error = (!ok).then(io::Error::last_os_error);
            if let Some(error) = error
                && error.raw_os_error() != Some(ERROR_MORE_DATA as i32)
            {
                return Err(ProcessError::Query(error));
            }
            // SAFETY: the buffer is at least as large as the struct (header
            // plus one slot) and aligned for it; the OS filled the header.
            let list: JOBOBJECT_BASIC_PROCESS_ID_LIST =
                unsafe { ptr::read(buffer.as_ptr().cast()) };
            let listed = list.NumberOfProcessIdsInList as usize;
            if ok && listed >= list.NumberOfAssignedProcesses as usize {
                let ids = buffer.get(header..header + listed).unwrap_or_default();
                return Ok(ids.iter().map(|&id| id as u32).collect());
            }
            // The tree grew between the calls: ask again with more room.
            const MOST_PIDS_WE_ASK_FOR: usize = 1 << 16;
            if room >= MOST_PIDS_WE_ASK_FOR {
                return Err(ProcessError::Query(io::Error::other(
                    "the tree holds too many processes",
                )));
            }
            room = (list.NumberOfAssignedProcesses as usize + 16).max(room * 2);
        }
    }

    pub(super) fn outer_job_kills_game(&self) -> bool {
        self.outer_job_kills_game
    }

    /// The limit flags of the job. Only for tests.
    #[cfg(test)]
    pub(super) fn limit_flags(&self) -> u32 {
        job_limit_flags(self.job.as_raw_handle()).unwrap_or(0)
    }

    /// [`Tree::live_pids`] with almost no room at first. Only for tests.
    #[cfg(test)]
    pub(super) fn live_pids_starting_small(&self) -> Result<Vec<u32>, ProcessError> {
        self.live_pids_with_room_for(1)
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

// ----- plugins ----------------------------------------------------------------

/// A plugin process (`processes::plugin`) and the job it was created in.
pub(super) struct PluginChild {
    process: OwnedHandle,
    pid: u32,
    job: OwnedHandle,
}

impl PluginChild {
    pub(super) fn id(&self) -> u32 {
        self.pid
    }

    /// Ends every process of the job (the plugin is the only one). Does not
    /// wait: the job ends them on its own.
    pub(super) fn kill(&mut self) {
        // SAFETY: the job handle is open with all access; its only process
        // is the plugin Asobia started.
        unsafe { TerminateJobObject(self.job.as_raw_handle(), 1) };
    }

    /// Waits up to `within` for the plugin to end; true if it has.
    pub(super) fn wait(&mut self, within: Duration) -> bool {
        let ms = u32::try_from(within.as_millis())
            .unwrap_or(u32::MAX - 1)
            .min(u32::MAX - 1);
        // SAFETY: a valid process handle we own.
        unsafe { WaitForSingleObject(self.process.as_raw_handle(), ms) == WAIT_OBJECT_0 }
    }

    /// The exit code, once it ended (a tool's, `processes::tool`).
    pub(super) fn exit_code(&self) -> Option<i32> {
        let mut code = 0u32;
        // SAFETY: a valid process handle we own; `code` is a writable u32.
        let ok = unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } != 0;
        // STILL_ACTIVE (259) is only trusted after a wait said it ended.
        ok.then_some(code as i32)
    }
}

/// A list of process attributes for `CreateProcessW`, freed on drop.
struct Attributes {
    /// `usize` keeps the buffer aligned for the list.
    buffer: Vec<usize>,
}

impl Attributes {
    fn new(count: u32) -> io::Result<Self> {
        let mut size = 0usize;
        // SAFETY: asking for the size only (a null list); fails by design
        // with "insufficient buffer" and fills `size`.
        unsafe { InitializeProcThreadAttributeList(ptr::null_mut(), count, 0, &mut size) };
        let mut buffer = vec![0usize; size.div_ceil(size_of::<usize>()).max(1)];
        // SAFETY: `buffer` holds at least `size` writable bytes, aligned.
        let ok = unsafe {
            InitializeProcThreadAttributeList(buffer.as_mut_ptr().cast(), count, 0, &mut size)
        } != 0;
        if !ok {
            return Err(io::Error::last_os_error());
        }
        Ok(Self { buffer })
    }

    fn list(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr().cast()
    }

    /// Sets `attribute` to the handles in `value`. `value` must live until
    /// the process is created: the list keeps a pointer to it.
    fn set(&mut self, attribute: u32, value: &[HANDLE]) -> io::Result<()> {
        // SAFETY: the list was initialised; `value` is a readable array of
        // handles of exactly the size passed, and the caller keeps it alive
        // while the list is used.
        let ok = unsafe {
            UpdateProcThreadAttribute(
                self.list(),
                0,
                attribute as usize,
                value.as_ptr().cast(),
                size_of_val(value),
                ptr::null_mut(),
                ptr::null(),
            )
        } != 0;
        if ok {
            Ok(())
        } else {
            Err(io::Error::last_os_error())
        }
    }
}

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised by `new` and is freed once.
        unsafe { DeleteProcThreadAttributeList(self.list()) };
    }
}

fn inheritable(handle: HANDLE) -> io::Result<()> {
    // SAFETY: a valid handle we own; only its inheritance flag changes.
    let ok = unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) } != 0;
    if ok {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Starts a plugin without a console window, **created inside** its job
/// (`PROC_THREAD_ATTRIBUTE_JOB_LIST`): there is no moment in which it runs,
/// or waits suspended, outside the job. It inherits exactly two handles
/// (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`): the read end of its input and
/// the write end of its output; its error output is none. No "app
/// starting" cursor (`STARTF_FORCEOFFFEEDBACK`).
///
/// The two pipe ends are inheritable only between their making and this
/// call. A program the daemon starts with `std::process::Command` in that
/// moment (a game) could inherit them too; the plugin is still ended by
/// its job, and every wait on it has a deadline.
pub(super) fn spawn_plugin(
    program: &Path,
    args: &[OsString],
    current_dir: Option<&Path>,
    memory_limit: usize,
) -> Result<(PluginChild, io::PipeWriter, io::PipeReader), ProcessError> {
    let job = plugin_job(memory_limit).map_err(ProcessError::Job)?;
    // From the first inheritable handle to the closing of the parent's
    // copies: no other start may run (`processes::inherit_lock`).
    let _inheriting = super::inherit_lock();
    let (child_input, input) = io::pipe().map_err(ProcessError::Spawn)?;
    let (output, child_output) = io::pipe().map_err(ProcessError::Spawn)?;
    inheritable(child_input.as_raw_handle()).map_err(ProcessError::Spawn)?;
    inheritable(child_output.as_raw_handle()).map_err(ProcessError::Spawn)?;
    // Declared before the list: the list points at them until it is freed.
    let handles = [child_input.as_raw_handle(), child_output.as_raw_handle()];
    let jobs = [job.as_raw_handle()];
    let mut attributes = Attributes::new(2).map_err(ProcessError::Spawn)?;
    attributes
        .set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)
        .map_err(ProcessError::Spawn)?;
    attributes
        .set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)
        .map_err(ProcessError::Job)?;

    let application = wide(program.as_os_str());
    let mut line: Vec<u16> = Vec::new();
    line.push(u16::from(b'"'));
    line.extend(program.as_os_str().encode_wide());
    line.push(u16::from(b'"'));
    for arg in args {
        line.push(u16::from(b' '));
        crate::background::push_windows_arg(&mut line, arg);
    }
    line.push(0);
    let dir = current_dir.map(|d| wide(d.as_os_str()));
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES | STARTF_FORCEOFFFEEDBACK,
            hStdInput: child_input.as_raw_handle(),
            hStdOutput: child_output.as_raw_handle(),
            hStdError: ptr::null_mut(),
            ..STARTUPINFOW::default()
        },
        lpAttributeList: attributes.list(),
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every string is NUL-terminated and lives for the call; the
    // command line buffer is mutable as CreateProcessW wants; the startup
    // structure is a STARTUPINFOEXW with an initialised attribute list whose
    // values live until after the call; only the two listed handles are
    // inherited; the two handles returned are ours.
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW,
            ptr::null(),
            dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
            (&raw const startup).cast::<STARTUPINFOW>(),
            &mut info,
        )
    } != 0;
    if !ok {
        return Err(spawn_error(io::Error::last_os_error()));
    }
    // SAFETY: both handles are fresh and ours; the thread handle is not
    // needed and closes right here.
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
    drop(unsafe { OwnedHandle::from_raw_handle(info.hThread) });
    // The child's ends close here in the daemon: the plugin holds its own.
    drop(attributes);
    drop((child_input, child_output));
    let child = PluginChild {
        process,
        pid: info.dwProcessId,
        job,
    };
    Ok((child, input, output))
}

/// Starts an outside tool (`processes::tool`) **created inside** its job, as a
/// plugin is, without a console window: its environment is Asobia's with the
/// caller's changes (a Unicode block), and it inherits exactly the write ends
/// of its two output pipes; its input is none.
pub(super) fn spawn_tool(
    program: &Path,
    args: &[OsString],
    env: &[(OsString, Option<OsString>)],
    current_dir: Option<&Path>,
    processes: u32,
    memory_limit: usize,
) -> Result<(PluginChild, io::PipeReader, io::PipeReader), ProcessError> {
    let job = tool_job(processes, memory_limit).map_err(ProcessError::Job)?;
    let mut block: Vec<u16> = Vec::new();
    for (key, value) in super::tool::environment(env) {
        block.extend(key.encode_wide());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    if block.is_empty() {
        block.push(0);
    }
    block.push(0);
    // From the first inheritable handle to the closing of the parent's
    // copies: no other start may run (`processes::inherit_lock`).
    let _inheriting = super::inherit_lock();
    let (stdout, child_stdout) = io::pipe().map_err(ProcessError::Spawn)?;
    let (stderr, child_stderr) = io::pipe().map_err(ProcessError::Spawn)?;
    inheritable(child_stdout.as_raw_handle()).map_err(ProcessError::Spawn)?;
    inheritable(child_stderr.as_raw_handle()).map_err(ProcessError::Spawn)?;
    // Declared before the list: the list points at them until it is freed.
    let handles = [child_stdout.as_raw_handle(), child_stderr.as_raw_handle()];
    let jobs = [job.as_raw_handle()];
    let mut attributes = Attributes::new(2).map_err(ProcessError::Spawn)?;
    attributes
        .set(PROC_THREAD_ATTRIBUTE_HANDLE_LIST, &handles)
        .map_err(ProcessError::Spawn)?;
    attributes
        .set(PROC_THREAD_ATTRIBUTE_JOB_LIST, &jobs)
        .map_err(ProcessError::Job)?;

    let application = wide(program.as_os_str());
    let mut line: Vec<u16> = Vec::new();
    line.push(u16::from(b'"'));
    line.extend(program.as_os_str().encode_wide());
    line.push(u16::from(b'"'));
    for arg in args {
        line.push(u16::from(b' '));
        crate::background::push_windows_arg(&mut line, arg);
    }
    line.push(0);
    let dir = current_dir.map(|d| wide(d.as_os_str()));
    let startup = STARTUPINFOEXW {
        StartupInfo: STARTUPINFOW {
            cb: size_of::<STARTUPINFOEXW>() as u32,
            dwFlags: STARTF_USESTDHANDLES | STARTF_FORCEOFFFEEDBACK,
            hStdInput: ptr::null_mut(),
            hStdOutput: child_stdout.as_raw_handle(),
            hStdError: child_stderr.as_raw_handle(),
            ..STARTUPINFOW::default()
        },
        lpAttributeList: attributes.list(),
    };
    let mut info = PROCESS_INFORMATION::default();
    // SAFETY: every string and the environment block are NUL-terminated
    // (the block twice) and live for the call; the command line buffer is
    // mutable as CreateProcessW wants; the startup structure is a
    // STARTUPINFOEXW with an initialised attribute list whose values live
    // until after the call; only the two listed handles are inherited; the
    // two handles returned are ours.
    let ok = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            ptr::null(),
            ptr::null(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT,
            block.as_ptr().cast(),
            dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
            (&raw const startup).cast::<STARTUPINFOW>(),
            &mut info,
        )
    } != 0;
    if !ok {
        return Err(spawn_error(io::Error::last_os_error()));
    }
    // SAFETY: both handles are fresh and ours; the thread handle is not
    // needed and closes right here.
    let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
    drop(unsafe { OwnedHandle::from_raw_handle(info.hThread) });
    // The child's ends close here in the daemon: the tool holds its own.
    drop(attributes);
    drop((child_stdout, child_stderr));
    let child = PluginChild {
        process,
        pid: info.dwProcessId,
        job,
    };
    Ok((child, stdout, stderr))
}

/// A tool's job: ended with its handle, at most `processes` at once, its
/// memory capped, a crash ends at once.
fn tool_job(processes: u32, memory_limit: usize) -> io::Result<OwnedHandle> {
    // SAFETY: null attributes mean the default security and no
    // inheritance; a null name makes an unnamed job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh job handle that we own.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_JOB_MEMORY
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            ActiveProcessLimit: processes.max(1),
            ..JOBOBJECT_BASIC_LIMIT_INFORMATION::default()
        },
        JobMemoryLimit: memory_limit,
        ..JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default()
    };
    // SAFETY: the job handle is open with all access, and `limits` is a
    // readable struct of exactly the size passed.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } != 0;
    if !ok {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

fn wide(text: &std::ffi::OsStr) -> Vec<u16> {
    text.encode_wide().chain(Some(0)).collect()
}

fn plugin_job(memory_limit: usize) -> io::Result<OwnedHandle> {
    // SAFETY: null attributes mean the default security and no
    // inheritance; a null name makes an unnamed job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh job handle that we own.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
                | JOB_OBJECT_LIMIT_ACTIVE_PROCESS
                | JOB_OBJECT_LIMIT_JOB_MEMORY
                | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION,
            ActiveProcessLimit: 1,
            ..JOBOBJECT_BASIC_LIMIT_INFORMATION::default()
        },
        JobMemoryLimit: memory_limit,
        ..JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default()
    };
    // SAFETY: the job handle is open with all access, and `limits` is a
    // readable struct of exactly the size passed.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } != 0;
    if !ok {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// A new job with one limit: children may break away on purpose.
fn new_job() -> io::Result<OwnedHandle> {
    // SAFETY: null attributes mean the default security and no
    // inheritance; a null name makes an unnamed job.
    let job = unsafe { CreateJobObjectW(ptr::null(), ptr::null()) };
    if job.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh job handle that we own.
    let job = unsafe { OwnedHandle::from_raw_handle(job) };
    // The breakaway limit is only accepted in the extended structure.
    let limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
        BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
            LimitFlags: JOB_OBJECT_LIMIT_BREAKAWAY_OK,
            ..JOBOBJECT_BASIC_LIMIT_INFORMATION::default()
        },
        ..JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default()
    };
    // SAFETY: the job handle is open with all access, and `limits` is a
    // readable struct of exactly the size passed.
    let ok = unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&raw const limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        )
    } != 0;
    if !ok {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// The limit flags of a job; a null handle means the job of this process.
fn job_limit_flags(job: HANDLE) -> Option<u32> {
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    // SAFETY: `job` is an open job handle or null (the caller's own job),
    // and `limits` is a writable struct of exactly the size passed.
    let ok = unsafe {
        QueryInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&raw mut limits).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ptr::null_mut(),
        )
    } != 0;
    ok.then_some(limits.BasicLimitInformation.LimitFlags)
}

/// What the job that Asobia itself runs in allows. Some terminals, IDEs
/// and app containers start their programs in a job that kills them all
/// when it closes; a game started from there would die with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct OuterJob {
    kills_on_close: bool,
    breakaway_ok: bool,
    silent_breakaway_ok: bool,
}

/// The job this process runs in, or `None` if it runs in none. Only the
/// nearest job can be asked; jobs above it are not visible.
pub(super) fn outer_job() -> Option<OuterJob> {
    let mut inside = 0;
    // SAFETY: the pseudo handle of this process is always valid, a null
    // job means "any job", and `inside` is a valid place for the answer.
    let ok = unsafe { IsProcessInJob(GetCurrentProcess(), ptr::null_mut(), &mut inside) } != 0;
    if !ok || inside == 0 {
        return None;
    }
    // In a job whose limits cannot be read: assume the worst.
    let flags = job_limit_flags(ptr::null_mut()).unwrap_or(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE);
    Some(OuterJob::from_flags(flags))
}

impl OuterJob {
    fn from_flags(flags: u32) -> Self {
        Self {
            kills_on_close: flags & JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE != 0,
            breakaway_ok: flags & JOB_OBJECT_LIMIT_BREAKAWAY_OK != 0,
            silent_breakaway_ok: flags & JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK != 0,
        }
    }
}

/// How to start a game given the job Asobia runs in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct BreakawayPlan {
    /// Start with `CREATE_BREAKAWAY_FROM_JOB`.
    break_away: bool,
    /// The game stays in a job that ends it when Asobia exits.
    pub(super) game_dies_with_asobia: bool,
}

/// Only a job that kills its processes on close is a danger; harmless
/// jobs (the Program Compatibility Assistant puts programs in one) are
/// left alone, the game stays in them like any child would.
pub(super) fn breakaway_plan(outer: Option<OuterJob>) -> BreakawayPlan {
    let plan = |break_away, game_dies_with_asobia| BreakawayPlan {
        break_away,
        game_dies_with_asobia,
    };
    match outer {
        None => plan(false, false),
        Some(job) if !job.kills_on_close => plan(false, false),
        // Children of a job with silent breakaway are outside it anyway.
        Some(job) if job.silent_breakaway_ok => plan(false, false),
        Some(job) if job.breakaway_ok => plan(true, false),
        Some(_) => plan(false, true),
    }
}

/// Starts `command` suspended: its first thread waits until
/// [`resume_first_thread`]. Sets the command's creation flags.
pub(super) fn start_suspended(command: &mut Command, break_away: bool) -> io::Result<Child> {
    let breakaway_flag = if break_away {
        CREATE_BREAKAWAY_FROM_JOB
    } else {
        0
    };
    command.creation_flags(CREATE_SUSPENDED | breakaway_flag);
    // `Command` lets every inheritable handle through: not while a plugin's
    // pipe ends are inheritable (`processes::inherit_lock`).
    let _inheriting = super::inherit_lock();
    command.spawn()
}

fn is_access_denied(error: &io::Error) -> bool {
    error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32)
}

/// A program whose manifest asks for administrator rights cannot be started
/// by `CreateProcess` from a normal process; Windows answers 740.
fn spawn_error(error: io::Error) -> ProcessError {
    if error.raw_os_error() == Some(ERROR_ELEVATION_REQUIRED as i32) {
        ProcessError::NeedsElevation
    } else {
        ProcessError::Spawn(error)
    }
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
/// The thread must have been suspended exactly once (by us): any other
/// count means it is not the thread we think, and the start fails.
///
/// `std::process::Child` keeps the thread handle `CreateProcessW` returns
/// to itself, so the thread is found again through Toolhelp.
pub(super) fn resume_first_thread(pid: u32) -> io::Result<()> {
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
    match previous_count {
        1 => Ok(()),
        u32::MAX => Err(io::Error::last_os_error()),
        _ => Err(io::Error::other("the thread was not suspended once")),
    }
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

// ----- small helpers -----------------------------------------------------

fn toolhelp_snapshot(what: u32) -> io::Result<OwnedHandle> {
    // SAFETY: a plain call; pid 0 means "the whole system" for both the
    // process and the thread list.
    let handle: HANDLE = unsafe { CreateToolhelp32Snapshot(what, 0) };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: any other result is a fresh snapshot handle that we own.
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
    use std::collections::BTreeSet;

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
        // Both halves count: a time later than the low half alone.
        let high_only = FILETIME {
            dwLowDateTime: 0,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        assert_ne!(
            filetime_to_system_time(high_only),
            filetime_to_system_time(time)
        );
    }

    #[test]
    fn a_fixed_field_stops_at_the_first_nul() {
        let field = [u16::from(b'a'), u16::from(b'b'), 0, u16::from(b'c')];
        assert_eq!(from_wide_until_nul(&field), "ab");
        assert_eq!(from_wide_until_nul(&field[..2]), "ab");
    }

    /// The bare list and Toolhelp must agree, or the poller would take the
    /// full list on every poll. Processes come and go while the test runs,
    /// so it retries a few times before it calls them different.
    #[test]
    fn the_bare_pid_list_matches_toolhelp_and_grows_from_a_small_start() {
        let same = (0..20).any(|_| {
            let bare: BTreeSet<u32> = pids_with_room_for(4)
                .unwrap_or_default()
                .into_iter()
                .collect();
            let full: BTreeSet<u32> = list().unwrap_or_default().iter().map(|p| p.pid).collect();
            bare.len() > 4 && bare == full
        });
        assert!(same);
        assert!(pids().is_ok_and(|p| p.contains(&std::process::id())));
    }

    #[test]
    fn a_long_image_path_is_read_with_a_second_try() {
        let me = open_for_query(std::process::id());
        let short_try = me.as_ref().and_then(|p| image_path(p, 4));
        let normal = me.as_ref().and_then(|p| image_path(p, 512));
        assert!(short_try.is_some() && short_try == normal);
        let exe = std::env::current_exe().unwrap_or_default();
        let name = normal.as_deref().and_then(|path| path.file_name());
        assert!(name.is_some() && name == exe.file_name());
    }

    #[test]
    fn every_listed_process_has_a_session_in_the_list_of_all() {
        let all = sessions().unwrap_or_default();
        assert!(all.get(&std::process::id()).copied() == current_session());
        let listed = list().unwrap_or_default();
        let known = listed.iter().filter(|p| all.contains_key(&p.pid)).count();
        // Processes come and go between the two calls.
        assert!(known + 20 >= listed.len());
    }

    #[test]
    fn this_process_has_a_session() {
        assert!(current_session().is_some());
    }

    #[test]
    fn needing_administrator_rights_is_its_own_error() {
        let error = spawn_error(io::Error::from_raw_os_error(
            ERROR_ELEVATION_REQUIRED as i32,
        ));
        assert!(matches!(error, ProcessError::NeedsElevation));
        let other = spawn_error(io::Error::from_raw_os_error(2));
        assert!(matches!(other, ProcessError::Spawn(_)));
    }

    #[test]
    fn the_outer_job_is_read_from_its_flags() {
        let all = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
            | JOB_OBJECT_LIMIT_BREAKAWAY_OK
            | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        let job = |kills, ok, silent| OuterJob {
            kills_on_close: kills,
            breakaway_ok: ok,
            silent_breakaway_ok: silent,
        };
        assert_eq!(OuterJob::from_flags(0), job(false, false, false));
        assert_eq!(OuterJob::from_flags(all), job(true, true, true));
        let kills = OuterJob::from_flags(JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE);
        assert_eq!(kills, job(true, false, false));
        let ok = OuterJob::from_flags(JOB_OBJECT_LIMIT_BREAKAWAY_OK);
        assert_eq!(ok, job(false, true, false));
        let silent = OuterJob::from_flags(JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK);
        assert_eq!(silent, job(false, false, true));
    }

    /// Whether this test runs in a job depends on how it was started; the
    /// answer must agree with what the job itself says.
    #[test]
    fn the_job_of_this_process_is_found_when_there_is_one() {
        let flags = job_limit_flags(ptr::null_mut());
        assert_eq!(outer_job(), flags.map(OuterJob::from_flags));
    }

    #[test]
    fn access_denied_is_told_apart() {
        assert!(is_access_denied(&io::Error::from_raw_os_error(5)));
        assert!(!is_access_denied(&io::Error::from_raw_os_error(2)));
    }

    #[test]
    fn the_breakaway_plan_follows_the_outer_job() {
        let job = |kills, ok, silent| {
            Some(OuterJob {
                kills_on_close: kills,
                breakaway_ok: ok,
                silent_breakaway_ok: silent,
            })
        };
        let plan = |break_away, game_dies_with_asobia| BreakawayPlan {
            break_away,
            game_dies_with_asobia,
        };
        assert_eq!(breakaway_plan(None), plan(false, false));
        assert_eq!(breakaway_plan(job(true, true, false)), plan(true, false));
        assert_eq!(breakaway_plan(job(true, false, true)), plan(false, false));
        assert_eq!(breakaway_plan(job(true, false, false)), plan(false, true));
        // A harmless job is left alone, even when it would let us out.
        assert_eq!(breakaway_plan(job(false, true, false)), plan(false, false));
        assert_eq!(breakaway_plan(job(false, false, false)), plan(false, false));
    }
}
