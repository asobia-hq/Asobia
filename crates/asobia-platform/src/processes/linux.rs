//! The Linux side: everything comes from `/proc`, no system calls of our
//! own. A process group stands in for the Windows Job Object.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::{Duration, SystemTime};

use super::{ProcessError, ProcessInfo};

/// Clock ticks per second in `/proc/<pid>/stat`. The kernel fixes this
/// "USER_HZ" at 100 on every architecture Asobia targets; reading it
/// properly would need `sysconf` and with it a C library binding.
const TICKS_PER_SECOND: u64 = 100;

/// The kernel marks its own threads with this flag (`PF_KTHREAD`). They
/// have no program file and are never games, so the list skips them.
const KERNEL_THREAD_FLAG: u64 = 0x0020_0000;

/// One process as `/proc/<pid>/stat` describes it. Also what the poller
/// compares to decide that a process is the same as last time.
#[derive(PartialEq, Eq)]
pub(super) struct RawProcess {
    pub(super) pid: u32,
    parent_pid: u32,
    short_name: OsString,
    started: Option<SystemTime>,
}

/// The fields of `/proc/<pid>/stat` this module uses.
struct Stat {
    short_name: String,
    state: char,
    parent_pid: u32,
    group: u32,
    flags: u64,
    start_ticks: u64,
}

impl Stat {
    /// A zombie (exited, waiting for its parent to read the exit code) or
    /// a process being torn down.
    fn has_exited(&self) -> bool {
        matches!(self.state, 'Z' | 'X' | 'x')
    }
}

/// All user processes that have not exited. A process that exits while
/// being read is skipped.
pub(super) fn list() -> io::Result<Vec<RawProcess>> {
    let boot = boot_time();
    let mut out = Vec::with_capacity(512);
    for pid in pids()? {
        let Some(stat) = read_stat(pid) else { continue };
        if stat.flags & KERNEL_THREAD_FLAG != 0 || stat.has_exited() {
            continue;
        }
        out.push(RawProcess {
            pid,
            parent_pid: stat.parent_pid,
            short_name: OsString::from(stat.short_name),
            started: boot.and_then(|boot| {
                boot.checked_add(Duration::from_millis(
                    stat.start_ticks * 1000 / TICKS_PER_SECOND,
                ))
            }),
        });
    }
    Ok(out)
}

/// Reads the image path. `/proc/<pid>/exe` is a link the kernel fills in;
/// reading where it points is not following it. For processes of other
/// users the kernel refuses, and the path stays unknown.
pub(super) fn details(raw: &RawProcess) -> ProcessInfo {
    let image = fs::read_link(format!("/proc/{}/exe", raw.pid))
        .ok()
        .map(strip_deleted_mark);
    let exe_name = image
        .as_deref()
        .and_then(Path::file_name)
        .map_or_else(|| raw.short_name.clone(), OsString::from);
    ProcessInfo {
        pid: raw.pid,
        parent_pid: raw.parent_pid,
        exe_name,
        image,
        started: raw.started,
    }
}

/// When the program file was replaced or removed while the process runs
/// (a game updated in the background), the kernel adds " (deleted)" to
/// the path. The process still runs from that folder.
fn strip_deleted_mark(path: PathBuf) -> PathBuf {
    const MARK: &str = " (deleted)";
    match path.to_str().and_then(|text| text.strip_suffix(MARK)) {
        Some(stripped) => PathBuf::from(stripped),
        None => path,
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

pub(super) fn spawn_tracked(command: &mut Command) -> Result<(Child, Tree), ProcessError> {
    let child = command
        .process_group(0)
        .spawn()
        .map_err(ProcessError::Spawn)?;
    let group = child.id();
    Ok((child, Tree { group }))
}

impl Tree {
    /// How many processes of the group are alive now. Reaps the first
    /// process if it has exited, so that it does not linger as a zombie.
    pub(super) fn live_count(&self, root: &mut Child) -> Result<usize, ProcessError> {
        // Errors here only mean the child was already reaped.
        let _ = root.try_wait();
        let mut live = 0;
        for pid in pids().map_err(ProcessError::Query)? {
            let Some(stat) = read_stat(pid) else { continue };
            if stat.group == self.group && !stat.has_exited() {
                live += 1;
            }
        }
        Ok(live)
    }

    /// Ends every process of the group. Only for tests: they clean up the
    /// harmless children they started when an assertion fails.
    #[cfg(test)]
    pub(super) fn terminate(&self) {
        let _ = Command::new("kill")
            .args(["-KILL", "--", &format!("-{}", self.group)])
            .status();
    }
}

/// The numeric entries of `/proc`: every process and kernel thread,
/// zombies included. Only compared with itself between polls.
pub(super) fn pids() -> io::Result<Vec<u32>> {
    let mut out = Vec::with_capacity(512);
    for entry in fs::read_dir("/proc")? {
        let Ok(entry) = entry else { continue };
        if let Some(pid) = entry.file_name().to_str().and_then(|n| n.parse().ok()) {
            out.push(pid);
        }
    }
    Ok(out)
}

fn read_stat(pid: u32) -> Option<Stat> {
    parse_stat(&fs::read_to_string(format!("/proc/{pid}/stat")).ok()?)
}

/// Parses `/proc/<pid>/stat`: `pid (name) state ppid pgrp ...`. The name
/// may hold spaces and parentheses, so the fields after it are found from
/// the last `)`.
fn parse_stat(text: &str) -> Option<Stat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let short_name = text.get(open + 1..close)?.to_owned();
    let rest: Vec<&str> = text.get(close + 1..)?.split_whitespace().collect();
    // `rest[0]` is field 3 of the man page (state), so field N is at N - 3.
    let field = |n: usize| rest.get(n - 3).copied();
    Some(Stat {
        short_name,
        state: field(3)?.chars().next()?,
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

    #[test]
    fn stat_with_spaces_and_parentheses_in_the_name_parses() {
        let text = "4242 (my (odd) game) S 100 4242 4242 0 -1 4194560 0 0 0 0 1 2 0 0 \
                    20 0 3 0 123456 0 0";
        let stat = parse_stat(text);
        let stat = stat.as_ref();
        assert_eq!(stat.map(|s| s.short_name.as_str()), Some("my (odd) game"));
        assert_eq!(stat.map(|s| s.state), Some('S'));
        assert_eq!(stat.map(|s| s.parent_pid), Some(100));
        assert_eq!(stat.map(|s| s.group), Some(4242));
        assert_eq!(stat.map(|s| s.flags), Some(4_194_560));
        assert_eq!(stat.map(|s| s.start_ticks), Some(123_456));
    }

    #[test]
    fn a_cut_stat_line_is_refused() {
        assert!(parse_stat("4242 (game) S 100").is_none());
        assert!(parse_stat("").is_none());
    }

    #[test]
    fn the_deleted_mark_is_removed() {
        let path = PathBuf::from("/games/x/game (deleted)");
        assert_eq!(strip_deleted_mark(path), PathBuf::from("/games/x/game"));
        let plain = PathBuf::from("/games/x/game");
        assert_eq!(strip_deleted_mark(plain.clone()), plain);
    }

    #[test]
    fn this_computer_has_a_boot_time() {
        assert!(boot_time().is_some());
    }
}
