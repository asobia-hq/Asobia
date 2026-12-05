//! Starting Asobia's own helper programs in the background: the window
//! starts the daemon this way.
//!
//! A background process gets no console window, no "app starting" cursor
//! (Windows: `STARTF_FORCEOFFFEEDBACK`; a program with no window would
//! otherwise show it for seconds), no focus, no inherited handles, and
//! input and output connected to nothing. It runs in a process group of
//! its own, so a Ctrl+C in the terminal that started the window does not
//! reach it, and on Windows it leaves the starter's job object when the job
//! allows that (`CREATE_BREAKAWAY_FROM_JOB`, tried first, then without).
//! Dropping the [`Background`] leaves it running.
//!
//! For games use `processes::TrackedTree`: it follows a whole process tree.

use std::ffi::OsString;
use std::io;
use std::path::Path;
use std::time::Duration;

/// Appends one argument to a Windows command line, quoted as the C runtime
/// reads it back. Shared with the plugin processes (`processes::plugin`).
#[cfg(windows)]
pub(crate) fn push_windows_arg(line: &mut Vec<u16>, arg: &std::ffi::OsStr) {
    os::push_arg(line, arg);
}

/// A process started by [`spawn_background`].
pub struct Background {
    inner: os::Child,
}

/// Starts `program` (an absolute path) with `args` in `current_dir` (or
/// this process's folder). Its environment is this process's.
pub fn spawn_background(
    program: &Path,
    args: &[OsString],
    current_dir: Option<&Path>,
) -> io::Result<Background> {
    if !program.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    os::spawn(program, args, current_dir).map(|inner| Background { inner })
}

impl Background {
    pub fn id(&self) -> u32 {
        self.inner.id()
    }

    /// Waits up to `timeout` for the process to end; its exit code, or
    /// `None` if it still runs.
    pub fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
        self.inner.wait_timeout(timeout)
    }

    /// Ends this process (not the processes it started).
    pub fn kill(&mut self) -> io::Result<()> {
        self.inner.kill()
    }
}

#[cfg(windows)]
mod os {
    use std::ffi::{OsStr, OsString};
    use std::io;
    use std::iter;
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::Path;
    use std::ptr;
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, WAIT_OBJECT_0, WAIT_TIMEOUT};
    use windows_sys::Win32::System::Threading::{
        CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
        CREATE_UNICODE_ENVIRONMENT, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION,
        STARTF_FORCEOFFFEEDBACK, STARTUPINFOW, TerminateProcess, WaitForSingleObject,
    };

    pub(super) struct Child {
        process: OwnedHandle,
        pid: u32,
    }

    fn wide(text: &OsStr) -> Vec<u16> {
        text.encode_wide().chain(Some(0)).collect()
    }

    /// Appends one argument quoted as the C runtime parses it back
    /// (`CommandLineToArgvW` rules).
    pub(super) fn push_arg(line: &mut Vec<u16>, arg: &OsStr) {
        const QUOTE: u16 = b'"' as u16;
        const BACKSLASH: u16 = b'\\' as u16;
        let units: Vec<u16> = arg.encode_wide().collect();
        let plain = !units.is_empty()
            && !units
                .iter()
                .any(|&u| u == b' ' as u16 || u == b'\t' as u16 || u == QUOTE);
        if plain {
            line.extend(units);
            return;
        }
        line.push(QUOTE);
        let mut backslashes = 0;
        for u in units {
            if u == BACKSLASH {
                backslashes += 1;
                continue;
            }
            let run = if u == QUOTE {
                backslashes * 2 + 1
            } else {
                backslashes
            };
            line.extend(iter::repeat_n(BACKSLASH, run));
            backslashes = 0;
            line.push(u);
        }
        line.extend(iter::repeat_n(BACKSLASH, backslashes * 2));
        line.push(QUOTE);
    }

    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
        current_dir: Option<&Path>,
    ) -> io::Result<Child> {
        let application = wide(program.as_os_str());
        // argv[0]: the program in quotes (a Windows path holds no quote).
        let mut line: Vec<u16> = Vec::new();
        line.push(b'"' as u16);
        line.extend(program.as_os_str().encode_wide());
        line.push(b'"' as u16);
        for arg in args {
            line.push(b' ' as u16);
            push_arg(&mut line, arg);
        }
        line.push(0);
        let dir = current_dir.map(|d| wide(d.as_os_str()));
        let startup = STARTUPINFOW {
            cb: size_of::<STARTUPINFOW>() as u32,
            dwFlags: STARTF_FORCEOFFFEEDBACK,
            ..STARTUPINFOW::default()
        };
        let base = CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT;
        let mut info = PROCESS_INFORMATION::default();
        // Out of this process's job when the job allows it, so the helper
        // is not ended with a terminal or tool that started the window;
        // a job that does not allow it refuses the first try.
        for flags in [base | CREATE_BREAKAWAY_FROM_JOB, base] {
            // SAFETY: every string is NUL-terminated and lives for the call;
            // the command line buffer is mutable as CreateProcessW wants; no
            // handles are inherited; the two handles returned are ours.
            let ok = unsafe {
                CreateProcessW(
                    application.as_ptr(),
                    line.as_mut_ptr(),
                    ptr::null(),
                    ptr::null(),
                    0,
                    flags,
                    ptr::null(),
                    dir.as_ref().map_or(ptr::null(), |d| d.as_ptr()),
                    &startup,
                    &mut info,
                )
            };
            if ok != 0 {
                break;
            }
            let error = io::Error::last_os_error();
            if flags == base || error.raw_os_error() != Some(ERROR_ACCESS_DENIED as i32) {
                return Err(error);
            }
        }
        // SAFETY: both handles are fresh and ours; the thread handle is
        // not needed and closes right here.
        let process = unsafe { OwnedHandle::from_raw_handle(info.hProcess) };
        drop(unsafe { OwnedHandle::from_raw_handle(info.hThread) });
        Ok(Child {
            process,
            pid: info.dwProcessId,
        })
    }

    impl Child {
        pub(super) fn id(&self) -> u32 {
            self.pid
        }

        pub(super) fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
            let ms = u32::try_from(timeout.as_millis())
                .unwrap_or(u32::MAX - 1)
                .min(u32::MAX - 1);
            // SAFETY: a valid process handle we own.
            match unsafe { WaitForSingleObject(self.process.as_raw_handle(), ms) } {
                WAIT_OBJECT_0 => {}
                WAIT_TIMEOUT => return Ok(None),
                _ => return Err(io::Error::last_os_error()),
            }
            let mut code = 0u32;
            // SAFETY: a valid process handle; `code` receives the exit code.
            if unsafe { GetExitCodeProcess(self.process.as_raw_handle(), &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(code as i32))
        }

        pub(super) fn kill(&mut self) -> io::Result<()> {
            // SAFETY: a valid process handle we own; ends only that process.
            if unsafe { TerminateProcess(self.process.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
    }
}

#[cfg(not(windows))]
mod os {
    use std::ffi::OsString;
    use std::io;
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    pub(super) struct Child(Option<std::process::Child>);

    pub(super) fn spawn(
        program: &Path,
        args: &[OsString],
        current_dir: Option<&Path>,
    ) -> io::Result<Child> {
        let mut command = Command::new(program);
        command
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .process_group(0);
        if let Some(dir) = current_dir {
            command.current_dir(dir);
        }
        command.spawn().map(|child| Child(Some(child)))
    }

    impl Child {
        pub(super) fn id(&self) -> u32 {
            self.0.as_ref().map_or(0, std::process::Child::id)
        }

        pub(super) fn wait_timeout(&mut self, timeout: Duration) -> io::Result<Option<i32>> {
            let Some(child) = self.0.as_mut() else {
                return Err(io::ErrorKind::NotFound.into());
            };
            let deadline = Instant::now() + timeout;
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok(Some(status.code().unwrap_or(-1)));
                }
                if Instant::now() >= deadline {
                    return Ok(None);
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        }

        pub(super) fn kill(&mut self) -> io::Result<()> {
            match self.0.as_mut() {
                Some(child) => child.kill(),
                None => Ok(()),
            }
        }
    }

    impl Drop for Child {
        fn drop(&mut self) {
            // Reaped when it ends, so it does not linger as a zombie.
            if let Some(mut child) = self.0.take() {
                let _ = std::thread::Builder::new()
                    .name("background reaper".into())
                    .spawn(move || child.wait());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn arguments_are_quoted_as_the_c_runtime_reads_them() {
        use std::ffi::OsStr;
        let quoted = |arg: &str| {
            let mut line = Vec::new();
            os::push_arg(&mut line, OsStr::new(arg));
            String::from_utf16(&line).unwrap()
        };
        assert_eq!(quoted("plain"), "plain");
        assert_eq!(quoted(""), "\"\"");
        assert_eq!(quoted("two words"), "\"two words\"");
        assert_eq!(quoted(r"C:\a dir\"), r#""C:\a dir\\""#);
        assert_eq!(quoted(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quoted(r#"a\"b"#), r#""a\\\"b""#);
    }

    #[test]
    fn a_started_program_runs_and_its_exit_code_is_read() {
        #[cfg(windows)]
        let (shell, args) = (
            std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap())
                .join(r"System32\cmd.exe"),
            vec![OsString::from("/c"), OsString::from("exit 7")],
        );
        #[cfg(not(windows))]
        let (shell, args) = (
            std::path::PathBuf::from("/bin/sh"),
            vec![OsString::from("-c"), OsString::from("exit 7")],
        );
        let mut child = spawn_background(&shell, &args, None).unwrap();
        assert!(child.id() > 0);
        assert_eq!(
            child.wait_timeout(Duration::from_secs(20)).unwrap(),
            Some(7)
        );
    }

    #[test]
    fn a_relative_program_is_refused() {
        assert!(spawn_background(Path::new("relative"), &[], None).is_err());
    }
}
