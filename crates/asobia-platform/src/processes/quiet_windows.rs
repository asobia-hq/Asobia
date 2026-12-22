//! Windows: EcoQoS (`ProcessPowerThrottling`), the priority class and the
//! memory priority of processes of this user, read first and put back as
//! they were.

use std::io;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::time::SystemTime;

use windows_sys::Win32::Foundation::{FILETIME, HANDLE};
use windows_sys::Win32::Security::{
    EqualSid, GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TOKEN_USER, TokenElevation,
    TokenUser,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Threading::{
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, GetCurrentProcess, GetPriorityClass,
    GetProcessInformation, GetProcessTimes, HIGH_PRIORITY_CLASS, MEMORY_PRIORITY_INFORMATION,
    MEMORY_PRIORITY_LOW, NORMAL_PRIORITY_CLASS, OpenProcess, OpenProcessToken,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_INFORMATION, PROCESS_SET_INFORMATION,
    ProcessMemoryPriority, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
};

use super::quiet::{QuietBackup, QuietError, QuietTarget};
use super::windows::{current_session, filetime_to_system_time, list};

/// Who we are: the user's `TOKEN_USER` (in a buffer that keeps the SID
/// pointer inside it valid) and the login session.
struct Identity {
    user: Vec<u64>,
    session: Option<u32>,
}

pub(super) fn find(exe_name: &str) -> Result<Vec<QuietTarget>, QuietError> {
    let listed = list().map_err(QuietError::List)?;
    // Without knowing who we are, nobody is "ours".
    let Some(me) = identity() else {
        return Ok(Vec::new());
    };
    let Some(my_session) = me.session else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    for process in listed {
        if !process
            .name
            .to_string_lossy()
            .eq_ignore_ascii_case(exe_name)
        {
            continue;
        }
        if session_of(process.pid) != Some(my_session) {
            continue;
        }
        // One that cannot be opened with this access (another user's, an
        // elevated one) is left alone.
        let Ok(handle) = open(process.pid) else {
            continue;
        };
        let Some(started) = start_of(&handle) else {
            continue;
        };
        if !is_ours(&handle, &me) {
            continue;
        }
        found.push(QuietTarget {
            pid: process.pid,
            started,
        });
    }
    Ok(found)
}

pub(super) fn quiet(target: &QuietTarget) -> Result<QuietBackup, QuietError> {
    let process = open_same(target)?;
    let raw = process.as_raw_handle();
    let mut backup = QuietBackup::default();
    let mut failure: Option<io::Error> = None;
    let mut note = |e: io::Error| failure = failure.take().or(Some(e));

    // Only ever lower a priority: a process already below stays as it is.
    // SAFETY: `raw` is an open process handle with query and set access.
    let class = unsafe { GetPriorityClass(raw) };
    if matches!(
        class,
        NORMAL_PRIORITY_CLASS | ABOVE_NORMAL_PRIORITY_CLASS | HIGH_PRIORITY_CLASS
    ) {
        // SAFETY: as above.
        if unsafe { SetPriorityClass(raw, BELOW_NORMAL_PRIORITY_CLASS) } != 0 {
            backup.priority_class = Some(class);
        } else {
            note(io::Error::last_os_error());
        }
    }

    match memory_priority(raw) {
        Ok(old) if old > MEMORY_PRIORITY_LOW => {
            match set_memory_priority(raw, MEMORY_PRIORITY_LOW) {
                Ok(()) => backup.memory_priority = Some(old),
                Err(e) => note(e),
            }
        }
        Ok(_) => {}
        Err(e) => note(e),
    }

    match throttling(raw) {
        Ok((control, state)) => {
            let speed = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
            if control & state & speed == 0 {
                match set_throttling(raw, speed, speed) {
                    // Only the speed bit is ours; other bits stay out of it.
                    Ok(()) => backup.throttling = Some((control & speed, state & speed)),
                    Err(e) => note(e),
                }
            }
        }
        Err(e) => note(e),
    }

    match failure {
        Some(e) if backup == QuietBackup::default() => Err(QuietError::Change(e)),
        _ => Ok(backup),
    }
}

/// Puts back what `quiet` changed, field by field, and only a field that still holds
/// what `quiet` set: a process that chose a new value meanwhile (Chromium moves its own
/// priority class and efficiency mode) keeps its choice.
pub(super) fn restore(target: &QuietTarget, backup: &QuietBackup) -> Result<(), QuietError> {
    let process = open_same(target)?;
    let raw = process.as_raw_handle();
    let mut failure: Option<io::Error> = None;
    let mut note = |e: io::Error| failure = failure.take().or(Some(e));
    if let Some(class) = backup.priority_class {
        // SAFETY: an open process handle with query and set access.
        let now = unsafe { GetPriorityClass(raw) };
        // SAFETY: as above.
        if now == BELOW_NORMAL_PRIORITY_CLASS && unsafe { SetPriorityClass(raw, class) } == 0 {
            note(io::Error::last_os_error());
        }
    }
    if let Some(old) = backup.memory_priority
        && memory_priority(raw).is_ok_and(|now| now == MEMORY_PRIORITY_LOW)
        && let Err(e) = set_memory_priority(raw, old)
    {
        note(e);
    }
    if let Some((control, state)) = backup.throttling
        && throttling(raw).is_ok_and(|(c, s)| speed_throttled(c, s))
        && let Err(e) = set_throttling(raw, control, state)
    {
        note(e);
    }
    failure.map_or(Ok(()), |e| Err(QuietError::Change(e)))
}

/// Is the execution speed throttling on, as `quiet` sets it?
fn speed_throttled(control: u32, state: u32) -> bool {
    control & state & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
}

/// Is the process still there? Only "no such process" or another start time says no;
/// a process that cannot be opened right now is still counted as alive.
pub(super) fn is_same(target: &QuietTarget) -> bool {
    /// `ERROR_INVALID_PARAMETER`: what `OpenProcess` says for a pid that is free.
    const NO_SUCH_PROCESS: i32 = 87;
    match open(target.pid) {
        Ok(handle) => start_of(&handle).is_none_or(|started| started == target.started),
        Err(e) => e.raw_os_error() != Some(NO_SUCH_PROCESS),
    }
}

// ----- reading and setting ---------------------------------------------------

fn memory_priority(process: HANDLE) -> io::Result<u32> {
    let mut info = MEMORY_PRIORITY_INFORMATION::default();
    // SAFETY: `info` is writable and its size is passed.
    let ok = unsafe {
        GetProcessInformation(
            process,
            ProcessMemoryPriority,
            (&raw mut info).cast(),
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    } != 0;
    if ok {
        Ok(info.MemoryPriority)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn set_memory_priority(process: HANDLE, value: u32) -> io::Result<()> {
    let info = MEMORY_PRIORITY_INFORMATION {
        MemoryPriority: value,
    };
    // SAFETY: `info` is readable and its size is passed.
    let ok = unsafe {
        SetProcessInformation(
            process,
            ProcessMemoryPriority,
            (&raw const info).cast(),
            size_of::<MEMORY_PRIORITY_INFORMATION>() as u32,
        )
    } != 0;
    ok.then_some(()).ok_or_else(io::Error::last_os_error)
}

/// `(control mask, state mask)` now.
fn throttling(process: HANDLE) -> io::Result<(u32, u32)> {
    let mut state = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: 0,
        StateMask: 0,
    };
    // SAFETY: `state` is writable and its size is passed.
    let ok = unsafe {
        GetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&raw mut state).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    } != 0;
    if ok {
        Ok((state.ControlMask, state.StateMask))
    } else {
        Err(io::Error::last_os_error())
    }
}

/// A control mask of 0 gives the choice back to the system, which is what
/// a process that was never touched has.
fn set_throttling(process: HANDLE, control: u32, state: u32) -> io::Result<()> {
    let wanted = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: control,
        StateMask: state,
    };
    // SAFETY: `wanted` is readable and its size is passed.
    let ok = unsafe {
        SetProcessInformation(
            process,
            ProcessPowerThrottling,
            (&raw const wanted).cast(),
            size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
        )
    } != 0;
    ok.then_some(()).ok_or_else(io::Error::last_os_error)
}

// ----- who a process is ------------------------------------------------------

fn open(pid: u32) -> io::Result<OwnedHandle> {
    // SAFETY: a plain call; no handle inheritance.
    let handle =
        unsafe { OpenProcess(PROCESS_QUERY_INFORMATION | PROCESS_SET_INFORMATION, 0, pid) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: a non-null result is a fresh process handle that we own.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}

/// Opens the same process, and checks that we are allowed to change it.
fn open_same(target: &QuietTarget) -> Result<OwnedHandle, QuietError> {
    let handle = open(target.pid).map_err(QuietError::Open)?;
    if start_of(&handle) != Some(target.started) {
        return Err(QuietError::Gone);
    }
    // Keep this handle through the identity check and the write. A saved or
    // caller-created target is only an identifier, not permission to change it.
    let allowed = identity().is_some_and(|me| {
        me.session.is_some() && session_of(target.pid) == me.session && is_ours(&handle, &me)
    });
    if !allowed {
        return Err(QuietError::Open(io::Error::from(
            io::ErrorKind::PermissionDenied,
        )));
    }
    Ok(handle)
}

fn start_of(process: &OwnedHandle) -> Option<SystemTime> {
    let (mut created, mut exited, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: an open process handle and four writable FILETIMEs.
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

fn session_of(pid: u32) -> Option<u32> {
    let mut session = 0_u32;
    // SAFETY: `session` is a valid place for the answer.
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

fn identity() -> Option<Identity> {
    // SAFETY: the pseudo handle of this process is always valid.
    let me = unsafe { GetCurrentProcess() };
    Some(Identity {
        user: token_user(me)?,
        session: current_session(),
    })
}

/// The `TOKEN_USER` of a process, in a buffer of `u64` (aligned for the
/// pointer inside it).
fn token_user(process: HANDLE) -> Option<Vec<u64>> {
    let token = open_token(process)?;
    let mut needed = 0_u32;
    // SAFETY: a size query: no buffer, `needed` receives the size.
    unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if needed == 0 || needed > 4096 {
        return None;
    }
    let mut buffer = vec![0_u64; (needed as usize).div_ceil(8)];
    // SAFETY: `buffer` has room for `needed` bytes.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenUser,
            buffer.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    } != 0;
    ok.then_some(buffer)
}

fn open_token(process: HANDLE) -> Option<OwnedHandle> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: `token` is a valid place for the handle.
    let ok = unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) } != 0;
    // SAFETY: a successful call gives a token handle that we own.
    (ok && !token.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(token) })
}

/// The same user as us, and not elevated.
fn is_ours(process: &OwnedHandle, me: &Identity) -> bool {
    let raw = process.as_raw_handle();
    let Some(user) = token_user(raw) else {
        return false;
    };
    // SAFETY: both buffers hold a `TOKEN_USER` whose SID pointer points into
    // the same buffer, which lives through the call.
    let same = unsafe {
        let a = &*user.as_ptr().cast::<TOKEN_USER>();
        let b = &*me.user.as_ptr().cast::<TOKEN_USER>();
        EqualSid(a.User.Sid, b.User.Sid) != 0
    };
    same && !is_elevated(raw)
}

fn is_elevated(process: HANDLE) -> bool {
    let Some(token) = open_token(process) else {
        // Unknown counts as elevated.
        return true;
    };
    let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut size = 0_u32;
    // SAFETY: `elevation` is writable and its size is passed.
    let ok = unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            TokenElevation,
            (&raw mut elevation).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut size,
        )
    } != 0;
    !ok || elevation.TokenIsElevated != 0
}

#[cfg(test)]
mod tests {
    use std::os::windows::process::CommandExt;
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    use windows_sys::Win32::Foundation::ERROR_INVALID_PARAMETER;
    use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, IDLE_PRIORITY_CLASS};

    use super::*;

    /// One child, blocked reading its input without spawning another process.
    struct Sleeper(Child);

    impl Sleeper {
        fn spawn() -> Self {
            Self(
                Command::new("cmd.exe")
                    .args(["/d", "/q", "/c", "set /p ASOBIA_TEST_INPUT="])
                    .stdin(Stdio::piped())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                    .unwrap(),
            )
        }

        fn pid(&self) -> u32 {
            self.0.id()
        }
    }

    impl Drop for Sleeper {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// Check the child's token directly so a query failure cannot look like elevation.
    fn child_is_elevated(process: &OwnedHandle) -> bool {
        let token = open_token(process.as_raw_handle()).expect("open the child's token");
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut size = 0;
        // SAFETY: the token is open and both output buffers are writable.
        let ok = unsafe {
            GetTokenInformation(
                token.as_raw_handle(),
                TokenElevation,
                (&raw mut elevation).cast(),
                size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
        };
        assert_ne!(ok, 0, "read the child's token elevation");
        elevation.TokenIsElevated != 0
    }

    /// Find the test's own child, or verify its exclusion when the runner is elevated.
    fn target_of(child: &Sleeper) -> Option<QuietTarget> {
        let pid = child.pid();
        let process = open(pid).unwrap();
        if child_is_elevated(&process) {
            let before = read_priorities(&process);
            let throttling_before = read_elevated_throttling(&process);
            assert!(
                list().unwrap().iter().any(|entry| {
                    entry.pid == pid && entry.name.eq_ignore_ascii_case("CMD.EXE")
                })
            );
            assert!(
                find("CMD.EXE")
                    .unwrap()
                    .iter()
                    .all(|target| target.pid != pid)
            );
            // Knowing the exact identity must still give no authority to change it.
            let target = QuietTarget {
                pid,
                started: start_of(&process).unwrap(),
            };
            assert!(is_same(&target));
            let denied = |error| {
                matches!(error, QuietError::Open(e)
                if e.kind() == io::ErrorKind::PermissionDenied)
            };
            assert!(quiet(&target).is_err_and(denied));
            assert!(restore(&target, &QuietBackup::default()).is_err_and(denied));
            assert_eq!(read_priorities(&process), before);
            assert_eq!(read_elevated_throttling(&process), throttling_before);
            return None;
        }
        for _ in 0..50 {
            if let Some(t) = find("CMD.EXE").unwrap().into_iter().find(|t| t.pid == pid) {
                return Some(t);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("the child was not found");
    }

    fn read_priorities(process: &OwnedHandle) -> (u32, u32) {
        let raw = process.as_raw_handle();
        // SAFETY: an open handle with query access.
        let class = unsafe { GetPriorityClass(raw) };
        assert_ne!(class, 0, "read the child's priority class");
        (class, memory_priority(raw).unwrap())
    }

    fn read_elevated_throttling(process: &OwnedHandle) -> Option<(u32, u32)> {
        match throttling(process.as_raw_handle()) {
            Ok(state) => Some(state),
            // The Windows Server 2022 runner rejects this power-throttling query.
            Err(error) if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) => None,
            Err(error) => panic!("read the elevated child's power throttling: {error}"),
        }
    }

    fn read(child: &Sleeper) -> (u32, u32, (u32, u32)) {
        let process = open(child.pid()).unwrap();
        let (class, memory) = read_priorities(&process);
        (class, memory, throttling(process.as_raw_handle()).unwrap())
    }

    #[test]
    fn a_child_is_made_quiet_and_put_back_exactly() {
        let child = Sleeper::spawn();
        let Some(target) = target_of(&child) else {
            return;
        };
        let before = read(&child);

        let backup = quiet(&target).unwrap();
        let during = read(&child);
        assert_eq!(during.0, BELOW_NORMAL_PRIORITY_CLASS);
        assert_eq!(during.1, MEMORY_PRIORITY_LOW);
        assert_ne!(during.2.1 & PROCESS_POWER_THROTTLING_EXECUTION_SPEED, 0);

        restore(&target, &backup).unwrap();
        assert_eq!(read(&child), before);

        // A pid with another start time is not the process.
        let other = QuietTarget {
            pid: target.pid,
            started: target.started + Duration::from_secs(5),
        };
        assert!(matches!(quiet(&other), Err(QuietError::Gone)));
    }

    #[test]
    fn a_value_the_process_changed_itself_meanwhile_is_not_put_back() {
        let child = Sleeper::spawn();
        let Some(target) = target_of(&child) else {
            return;
        };
        let before = read(&child);
        let backup = quiet(&target).unwrap();
        // The child (only ours is touched) picks its own class and efficiency mode.
        {
            let process = open(child.pid()).unwrap();
            let raw = process.as_raw_handle();
            // SAFETY: an open handle of the test's own child, with set access.
            assert_ne!(unsafe { SetPriorityClass(raw, IDLE_PRIORITY_CLASS) }, 0);
            set_throttling(raw, 0, 0).unwrap();
        }
        restore(&target, &backup).unwrap();
        let after = read(&child);
        assert_eq!(after.0, IDLE_PRIORITY_CLASS, "its own newer class stays");
        assert_eq!(after.2, (0, 0), "its own newer throttling stays");
        assert_eq!(after.1, before.1, "the untouched memory priority is back");
    }

    #[test]
    fn the_speed_bit_decides_whether_throttling_is_ours() {
        assert!(speed_throttled(1, 1));
        assert!(!speed_throttled(1, 0));
        assert!(!speed_throttled(0, 0));
    }

    #[test]
    fn only_processes_of_the_asked_name_are_found() {
        assert!(find("no-such-program.exe").unwrap().is_empty());
    }
}
