//! The Linux side: everything comes from `/proc`, no system calls of our
//! own. A process group stands in for the Windows Job Object.

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, SystemTime};

use super::{LaunchSpec, ListedProcess, ProcessError, ProcessInfo};

/// Clock ticks per second in `/proc/<pid>/stat`. The kernel fixes this
/// "USER_HZ" at 100 on every architecture Asobia targets; reading it
/// properly would need `sysconf` and with it a C library binding.
const TICKS_PER_SECOND: u64 = 100;

/// The kernel marks its own threads with this flag (`PF_KTHREAD`). They
/// have no program file and are never games, so the lists skip them.
const KERNEL_THREAD_FLAG: u64 = 0x0020_0000;

/// The fields of `/proc/<pid>/stat` this module uses.
struct Stat {
    /// The kernel's short name of the program, cut to 15 bytes. Bytes, not
    /// text: the cut can split a UTF-8 character.
    short_name: Vec<u8>,
    state: u8,
    parent_pid: u32,
    group: u32,
    flags: u64,
    start_ticks: u64,
}

impl Stat {
    /// A zombie (exited, waiting for its parent to read the exit code) or
    /// a process being torn down.
    fn has_exited(&self) -> bool {
        matches!(self.state, b'Z' | b'X' | b'x')
    }

    /// A user process that has not exited: what the lists show.
    fn is_listed(&self) -> bool {
        self.flags & KERNEL_THREAD_FLAG == 0 && !self.has_exited()
    }
}

/// The pids of the processes [`list`] would show, without reading their
/// program files. Zombies are left out here too: a game that exited but
/// was not reaped yet must not look alive until the next full list.
pub(super) fn pids() -> io::Result<Vec<u32>> {
    Ok(listed_stats()?.into_iter().map(|(pid, _)| pid).collect())
}

/// All user processes that have not exited, with their program files. A
/// process that exits while being read is skipped.
pub(super) fn list() -> io::Result<Vec<ListedProcess>> {
    let boot = boot_time();
    let listed = listed_stats()?
        .into_iter()
        .map(|(pid, stat)| ListedProcess {
            pid,
            parent_pid: stat.parent_pid,
            name: OsString::from_vec(stat.short_name),
            // Read here and not in `details`: a process that runs another
            // program with `exec` keeps pid, parent, start time and often
            // its short name; only the program file shows the change.
            image: program_file(pid),
            started: boot.and_then(|boot| {
                boot.checked_add(Duration::from_millis(
                    stat.start_ticks * 1000 / TICKS_PER_SECOND,
                ))
            }),
        })
        .collect();
    Ok(listed)
}

/// The list already holds everything but the owner.
pub(super) fn details(listed: &ListedProcess) -> ProcessInfo {
    let exe_name = listed
        .image
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(|| listed.name.clone(), OsString::from);
    ProcessInfo {
        pid: listed.pid,
        parent_pid: listed.parent_pid,
        exe_name,
        image: listed.image.clone(),
        started: listed.started,
        session: owner_of(&format!("/proc/{}", listed.pid)),
    }
}

/// Every `/proc` entry tells its owner, so `details` always knows it and
/// there is nothing to fill in afterwards.
pub(super) fn sessions() -> Option<HashMap<u32, u32>> {
    Some(HashMap::new())
}

/// Waits `most`: no process handle is waited on here yet (`pidfd_open`
/// would do), so an exit is seen at the next look.
pub(super) fn wait_for_exit(
    _watched: &[(u32, Option<std::time::SystemTime>)],
    most: std::time::Duration,
) -> bool {
    std::thread::sleep(most);
    false
}

/// The user id of this process.
pub(super) fn current_session() -> Option<u32> {
    owner_of("/proc/self")
}

/// When the process started, in the same terms [`list`] reports; `None`
/// when it is gone. Used to tell a process from a later one with its pid.
pub(super) fn start_of(pid: u32) -> Option<SystemTime> {
    let stat = read_stat(pid)?;
    if stat.has_exited() {
        return None;
    }
    boot_time()?.checked_add(Duration::from_millis(
        stat.start_ticks * 1000 / TICKS_PER_SECOND,
    ))
}

/// The user who owns a `/proc` entry: the process's effective user.
fn owner_of(proc_dir: &str) -> Option<u32> {
    fs::metadata(proc_dir).ok().map(|meta| meta.uid())
}

/// Where `/proc/<pid>/exe` points. The kernel fills that link in; reading
/// where it points is not following it. For processes of other users the
/// kernel refuses, and the path stays unknown.
fn program_file(pid: u32) -> Option<PathBuf> {
    fs::read_link(format!("/proc/{pid}/exe"))
        .ok()
        .map(strip_deleted_mark)
}

/// When the program file was replaced or removed while the process runs
/// (a game updated in the background), the kernel adds " (deleted)" to
/// the path. The process still runs from that folder.
fn strip_deleted_mark(path: PathBuf) -> PathBuf {
    const MARK: &[u8] = b" (deleted)";
    let bytes = path.into_os_string().into_vec();
    match bytes.strip_suffix(MARK) {
        Some(stripped) => PathBuf::from(OsString::from_vec(stripped.to_vec())),
        None => PathBuf::from(OsString::from_vec(bytes)),
    }
}

/// A process tree we started: a new process group led by the first
/// process. Children stay in the group unless they leave it on purpose
/// (`setsid`, `setpgid`); daemons do that, games almost never.
///
/// Nothing kills the group when Asobia exits: the game keeps running.
pub(super) struct Tree {
    group: u32,
}

pub(super) fn spawn_tracked(spec: &LaunchSpec) -> Result<(Child, Tree), ProcessError> {
    let child = spec
        .to_command()?
        .process_group(0)
        .spawn()
        .map_err(ProcessError::Spawn)?;
    let group = child.id();
    Ok((child, Tree { group }))
}

/// A plugin process (`processes::plugin`): the leader of its own process
/// group, so killing the group ends the plugin and anything it started that
/// stayed in the group. No memory or process limits on Linux yet, and a
/// child that calls `setsid` leaves the group (`docs/spec/plugins.md`).
pub(super) struct PluginChild {
    /// `None` once handed to the reaper (on drop).
    child: Option<Child>,
    /// The reaper thread, started before the plugin (see [`reaper`]).
    reaper: std::sync::mpsc::Sender<Child>,
    group: i32,
    /// The leader was waited for: its pid, and with it the group id, may
    /// belong to someone else now. Nothing is killed by id any more.
    reaped: bool,
}

impl PluginChild {
    pub(super) fn id(&self) -> u32 {
        self.group.unsigned_abs()
    }

    /// Whether the leader has ended, **without** reaping it: a zombie leader
    /// keeps the group id reserved, so a later kill of the group cannot hit
    /// another program's group.
    fn leader_ended(&self) -> bool {
        if self.reaped {
            return true;
        }
        // SAFETY: a plain system call on our own child; `info` is a
        // writable siginfo; WNOWAIT leaves the child to be reaped later.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let pid = self.group as libc::id_t;
        let done = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        // SAFETY: `si_pid` is set by waitid for an exited child, 0 otherwise.
        done == 0 && unsafe { info.si_pid() } != 0
    }

    /// The exit code once the leader ended, **without** reaping it (see
    /// `leader_ended`): its own code, or 128 plus the signal that ended it.
    pub(super) fn exit_code(&self) -> Option<i32> {
        if self.reaped {
            return None;
        }
        // SAFETY: as in `leader_ended`.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let pid = self.group as libc::id_t;
        let done = unsafe {
            libc::waitid(
                libc::P_PID,
                pid,
                &mut info,
                libc::WEXITED | libc::WNOHANG | libc::WNOWAIT,
            )
        };
        // SAFETY: the fields are set by waitid for an exited child.
        if done != 0 || unsafe { info.si_pid() } == 0 {
            return None;
        }
        let status = unsafe { info.si_status() };
        Some(if info.si_code == libc::CLD_EXITED {
            status
        } else {
            128 + status
        })
    }

    /// Ends the group now. Does not wait (the process is reaped on drop).
    pub(super) fn kill(&mut self) {
        if self.reaped {
            return;
        }
        // SAFETY: a plain system call; a negative pid names the group, which
        // is ours while the leader is not reaped.
        unsafe {
            libc::kill(-self.group, libc::SIGKILL);
        }
    }

    /// Waits up to `within` for the leader to end; true if it has.
    pub(super) fn wait(&mut self, within: Duration) -> bool {
        let until = std::time::Instant::now() + within;
        loop {
            if self.leader_ended() {
                return true;
            }
            if std::time::Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

impl Drop for PluginChild {
    /// Kills what is left of the group, then hands the leader to the reaper,
    /// so a drop never waits and never leaves a zombie behind.
    fn drop(&mut self) {
        self.kill();
        self.reaped = true;
        let Some(mut child) = self.child.take() else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        let _ = self.reaper.send(child);
    }
}

/// The one thread that reaps killed plugins, started with the first plugin
/// (a plugin is not started without it, so a drop can always hand over).
/// It looks at what it holds every 100 ms and forgets what has ended. Only
/// a thread that started is kept: if the system refused one once, the next
/// plugin start tries again.
fn reaper() -> Option<std::sync::mpsc::Sender<Child>> {
    use std::sync::mpsc::{self, RecvTimeoutError};
    use std::sync::{Mutex, PoisonError};
    static REAPER: Mutex<Option<mpsc::Sender<Child>>> = Mutex::new(None);
    let mut kept = REAPER.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(sender) = kept.as_ref() {
        return Some(sender.clone());
    }
    let (sender, children) = mpsc::channel::<Child>();
    std::thread::Builder::new()
        .name("plugin reaper".into())
        .spawn(move || {
            let mut waiting: Vec<Child> = Vec::new();
            loop {
                let wait = if waiting.is_empty() {
                    Duration::from_secs(3600)
                } else {
                    Duration::from_millis(100)
                };
                match children.recv_timeout(wait) {
                    Ok(child) => waiting.push(child),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) if waiting.is_empty() => return,
                    Err(RecvTimeoutError::Disconnected) => {}
                }
                waiting.retain_mut(|child| matches!(child.try_wait(), Ok(None)));
            }
        })
        .ok()?;
    *kept = Some(sender.clone());
    Some(sender)
}

/// Starts a plugin as the leader of a new process group, its input and
/// output piped, its error output to nothing.
pub(super) fn spawn_plugin(
    program: &Path,
    args: &[OsString],
    current_dir: Option<&Path>,
    _memory_limit: usize,
) -> Result<
    (
        PluginChild,
        std::process::ChildStdin,
        std::process::ChildStdout,
    ),
    ProcessError,
> {
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .process_group(0);
    if let Some(dir) = current_dir {
        command.current_dir(dir);
    }
    let reaper = reaper().ok_or_else(|| {
        ProcessError::Spawn(io::Error::other(
            "the thread that reaps plugins could not start",
        ))
    })?;
    let mut child = {
        let _inheriting = super::inherit_lock();
        command.spawn().map_err(ProcessError::Spawn)?
    };
    let group = i32::try_from(child.id()).map_err(|_| {
        ProcessError::Spawn(io::Error::other("a process id beyond the system's range"))
    })?;
    let (Some(input), Some(output)) = (child.stdin.take(), child.stdout.take()) else {
        // Dropping it kills the group and reaps the leader.
        drop(PluginChild {
            child: Some(child),
            reaper,
            group,
            reaped: false,
        });
        return Err(ProcessError::Spawn(io::Error::other(
            "the plugin's pipes were not made",
        )));
    };
    let plugin = PluginChild {
        child: Some(child),
        reaper,
        group,
        reaped: false,
    };
    Ok((plugin, input, output))
}

/// Starts an outside tool (`processes::tool`) as the leader of its own
/// process group, with Asobia's environment and the caller's changes, its
/// input none and its two outputs piped. No limits on Linux yet.
pub(super) fn spawn_tool(
    program: &Path,
    args: &[OsString],
    env: &[(OsString, Option<OsString>)],
    current_dir: Option<&Path>,
    _processes: u32,
    _memory_limit: usize,
) -> Result<
    (
        PluginChild,
        std::process::ChildStdout,
        std::process::ChildStderr,
    ),
    ProcessError,
> {
    let mut command = std::process::Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(super::tool::environment(env))
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .process_group(0);
    if let Some(dir) = current_dir {
        command.current_dir(dir);
    }
    let reaper = reaper().ok_or_else(|| {
        ProcessError::Spawn(io::Error::other(
            "the thread that reaps tools could not start",
        ))
    })?;
    let mut child = {
        let _inheriting = super::inherit_lock();
        command.spawn().map_err(ProcessError::Spawn)?
    };
    let group = i32::try_from(child.id()).map_err(|_| {
        ProcessError::Spawn(io::Error::other("a process id beyond the system's range"))
    })?;
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        drop(PluginChild {
            child: Some(child),
            reaper,
            group,
            reaped: false,
        });
        return Err(ProcessError::Spawn(io::Error::other(
            "the tool's pipes were not made",
        )));
    };
    let tool = PluginChild {
        child: Some(child),
        reaper,
        group,
        reaped: false,
    };
    Ok((tool, stdout, stderr))
}

/// Linux has no jobs that end their processes when the launcher exits.
pub(super) fn outer_job_kills_games() -> bool {
    false
}

impl Tree {
    /// The pids of the group that are alive now. Reaps the first process
    /// if it has exited, so that it does not linger as a zombie.
    pub(super) fn live_pids(&self, root: &mut Child) -> Result<Vec<u32>, ProcessError> {
        // Errors here only mean the child was already reaped.
        let _ = root.try_wait();
        let stats = listed_stats().map_err(ProcessError::Query)?;
        Ok(stats
            .into_iter()
            .filter(|(_, stat)| stat.group == self.group)
            .map(|(pid, _)| pid)
            .collect())
    }

    pub(super) fn outer_job_kills_game(&self) -> bool {
        false
    }

    /// Ends every process of the group. Only for tests: they clean up the
    /// harmless children they started when an assertion fails.
    #[cfg(test)]
    pub(super) fn terminate(&self) {
        let _ = std::process::Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", self.group)])
            .status();
    }
}

/// Every user process that has not exited, with its stat line.
fn listed_stats() -> io::Result<Vec<(u32, Stat)>> {
    let mut out = Vec::with_capacity(512);
    for entry in fs::read_dir("/proc")? {
        let Ok(entry) = entry else { continue };
        let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) else {
            continue;
        };
        let Some(stat) = read_stat(pid) else { continue };
        if stat.is_listed() {
            out.push((pid, stat));
        }
    }
    Ok(out)
}

fn read_stat(pid: u32) -> Option<Stat> {
    parse_stat(&fs::read(format!("/proc/{pid}/stat")).ok()?)
}

/// Parses `/proc/<pid>/stat`: `pid (name) state ppid pgrp ...`. The name
/// may hold spaces, parentheses and broken UTF-8, so it is taken as bytes
/// between the first `(` and the last `)`, and the fields after it are
/// found from there.
fn parse_stat(bytes: &[u8]) -> Option<Stat> {
    let open = bytes.iter().position(|&b| b == b'(')?;
    let close = bytes.iter().rposition(|&b| b == b')')?;
    let short_name = bytes.get(open + 1..close)?.to_vec();
    let rest = std::str::from_utf8(bytes.get(close + 1..)?).ok()?;
    let rest: Vec<&str> = rest.split_whitespace().collect();
    // `rest[0]` is field 3 of the man page (state), so field N is at N - 3.
    let field = |n: usize| rest.get(n - 3).copied();
    Some(Stat {
        short_name,
        state: *field(3)?.as_bytes().first()?,
        parent_pid: field(4)?.parse().ok()?,
        group: field(5)?.parse().ok()?,
        flags: field(9)?.parse().ok()?,
        start_ticks: field(22)?.parse().ok()?,
    })
}

/// When the computer booted: the `btime` line of `/proc/stat`.
fn boot_time() -> Option<SystemTime> {
    let text = fs::read_to_string("/proc/stat").ok()?;
    let seconds: u64 = text
        .lines()
        .find_map(|line| line.strip_prefix("btime "))?
        .trim()
        .parse()
        .ok()?;
    SystemTime::UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: &[u8] = b" S 100 4242 4242 0 -1 4194560 0 0 0 0 1 2 0 0 20 0 3 0 123456 0 0";

    fn line(name: &[u8]) -> Vec<u8> {
        let mut out = b"4242 (".to_vec();
        out.extend_from_slice(name);
        out.push(b')');
        out.extend_from_slice(REST);
        out
    }

    #[test]
    fn stat_with_spaces_and_parentheses_in_the_name_parses() {
        let stat = parse_stat(&line(b"my (odd) game"));
        let stat = stat.as_ref();
        assert_eq!(
            stat.map(|s| s.short_name.as_slice()),
            Some(&b"my (odd) game"[..])
        );
        assert_eq!(stat.map(|s| s.state), Some(b'S'));
        assert_eq!(stat.map(|s| s.parent_pid), Some(100));
        assert_eq!(stat.map(|s| s.group), Some(4242));
        assert_eq!(stat.map(|s| s.flags), Some(4_194_560));
        assert_eq!(stat.map(|s| s.start_ticks), Some(123_456));
    }

    #[test]
    fn a_name_cut_inside_a_utf8_character_still_parses() {
        // "игра" cut after the first byte of its second letter.
        let cut = &"игра".as_bytes()[..3];
        assert!(std::str::from_utf8(cut).is_err());
        let stat = parse_stat(&line(cut));
        assert_eq!(stat.map(|s| s.short_name), Some(cut.to_vec()));
    }

    #[test]
    fn a_cut_stat_line_is_refused() {
        assert!(parse_stat(b"4242 (game) S 100").is_none());
        assert!(parse_stat(b"").is_none());
    }

    #[test]
    fn zombies_and_kernel_threads_are_not_listed() {
        let stat = |state: &str, flags: u64| {
            let text = format!("1 (x) {state} 0 1 1 0 -1 {flags} 0 0 0 0 0 0 0 0 0 0 1 0 5 0 0");
            parse_stat(text.as_bytes())
        };
        assert!(stat("S", 0).is_some_and(|s| s.is_listed()));
        assert!(stat("Z", 0).is_some_and(|s| !s.is_listed()));
        assert!(stat("X", 0).is_some_and(|s| !s.is_listed()));
        assert!(stat("S", KERNEL_THREAD_FLAG).is_some_and(|s| !s.is_listed()));
    }

    #[test]
    fn the_deleted_mark_is_removed() {
        let path = PathBuf::from("/games/x/game (deleted)");
        assert_eq!(strip_deleted_mark(path), PathBuf::from("/games/x/game"));
        let plain = PathBuf::from("/games/x/game");
        assert_eq!(strip_deleted_mark(plain.clone()), plain);
    }

    #[test]
    fn this_computer_has_a_boot_time_and_this_process_an_owner() {
        assert!(boot_time().is_some());
        assert!(current_session().is_some());
    }
}
