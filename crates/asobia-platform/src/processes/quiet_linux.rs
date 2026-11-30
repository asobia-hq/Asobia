//! Linux: the idle I/O class of every thread of a process of this user,
//! and where the system allows it to be undone, the idle CPU policy.
//!
//! Why not simply `nice`: an unprivileged user may raise a nice value but
//! not lower it again (`RLIMIT_NICE`, usually 0), and the same holds for
//! going from `SCHED_IDLE` back to `SCHED_OTHER`: the kernel asks whether
//! the thread's own limit would allow its nice value (`can_nice`). So the
//! CPU part is only done for a thread whose limit allows the way back
//! (`20 - nice <= limit`, read from `/proc/<pid>/limits`); otherwise the
//! thread keeps its CPU policy and only the I/O class is changed, which is
//! always reversible (idle and best-effort need no privilege).
//!
//! Both settings belong to a thread, not a process, so every thread in
//! `/proc/<pid>/task` is read and changed on its own. A thread created
//! later from a quiet one is born quiet; `restore` finds those and gives
//! them the main thread's old values.

use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::MetadataExt;

use super::linux::{current_session, list, start_of};
use super::quiet::{QuietBackup, QuietError, QuietTarget, ThreadBackup};

/// `IOPRIO_WHO_PROCESS`: the id is a thread id.
const IOPRIO_WHO_PROCESS: libc::c_long = 1;
const IOPRIO_CLASS_SHIFT: u32 = 13;
const IOPRIO_CLASS_NONE: u32 = 0;
const IOPRIO_CLASS_BEST_EFFORT: u32 = 2;
const IOPRIO_CLASS_IDLE: u32 = 3;
/// The idle class with level 0.
const IOPRIO_IDLE: u32 = IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT;

/// The kernel cuts a program's short name (`comm`) to this many bytes.
const COMM_BYTES: usize = 15;

pub(super) fn find(exe_name: &str) -> Result<Vec<QuietTarget>, QuietError> {
    let listed = list().map_err(QuietError::List)?;
    let Some(me) = current_session() else {
        return Ok(Vec::new());
    };
    let wanted = exe_name.as_bytes();
    let wanted = wanted.get(..COMM_BYTES).unwrap_or(wanted);
    let mut found = Vec::new();
    for process in listed {
        if !process.name.as_bytes().eq_ignore_ascii_case(wanted) {
            continue;
        }
        let Some(started) = process.started else {
            continue;
        };
        // Another user's process cannot be changed anyway; do not try.
        let ours = fs::metadata(format!("/proc/{}", process.pid)).is_ok_and(|m| m.uid() == me);
        if ours {
            found.push(QuietTarget {
                pid: process.pid,
                started,
            });
        }
    }
    Ok(found)
}

pub(super) fn quiet(target: &QuietTarget) -> Result<QuietBackup, QuietError> {
    same_process(target)?;
    let limit = nice_limit(target.pid);
    let mut backup = QuietBackup::default();
    let mut changed = false;
    let mut failure: Option<io::Error> = None;
    for tid in thread_ids(target.pid)? {
        let mut thread = ThreadBackup {
            tid,
            ..ThreadBackup::default()
        };
        // I/O: only the two ordinary classes; real-time or already idle stays.
        if let Some(old) = io_priority(tid)
            && matches!(
                old >> IOPRIO_CLASS_SHIFT,
                IOPRIO_CLASS_NONE | IOPRIO_CLASS_BEST_EFFORT
            )
        {
            match set_io_priority(tid, IOPRIO_IDLE) {
                Ok(()) => thread.io_priority = Some(old),
                Err(e) => note(&mut failure, e),
            }
        }
        // CPU: only a plain thread whose limit lets it come back.
        if sched_policy(tid) == Some(libc::SCHED_OTHER)
            && let (Some(limit), Some(nice)) = (limit, thread_nice(target.pid, tid))
            && way_back_is_open(limit, nice)
        {
            match set_sched_policy(tid, libc::SCHED_IDLE) {
                Ok(()) => thread.sched_policy = Some(libc::SCHED_OTHER as u32),
                Err(e) => note(&mut failure, e),
            }
        }
        changed |= thread.io_priority.is_some() || thread.sched_policy.is_some();
        backup.threads.push(thread);
    }
    match failure {
        Some(e) if !changed => Err(QuietError::Change(e)),
        _ => Ok(backup),
    }
}

pub(super) fn restore(target: &QuietTarget, backup: &QuietBackup) -> Result<(), QuietError> {
    same_process(target)?;
    let mut failure: Option<io::Error> = None;
    for thread in &backup.threads {
        put_back(target.pid, thread, &mut failure);
    }
    // Threads born from a quiet one while it was quiet: they are idle too,
    // and were born from a thread of the process, so the main thread's old
    // values are the best answer.
    let leader = backup
        .threads
        .iter()
        .find(|t| t.tid == target.pid)
        .or(backup.threads.first());
    if let Some(leader) = leader {
        for tid in thread_ids(target.pid)? {
            if backup.threads.iter().any(|t| t.tid == tid) {
                continue;
            }
            let heir = ThreadBackup {
                tid,
                io_priority: leader
                    .io_priority
                    .filter(|_| io_priority(tid) == Some(IOPRIO_IDLE)),
                sched_policy: leader
                    .sched_policy
                    .filter(|_| sched_policy(tid) == Some(libc::SCHED_IDLE)),
            };
            put_back(target.pid, &heir, &mut failure);
        }
    }
    failure.map_or(Ok(()), |e| Err(QuietError::Change(e)))
}

/// Puts one thread back, but only when it is still ours to touch: thread ids are
/// global and reused, so the thread must still be listed under the helper's pid, and
/// each value is only put back when it is still the one `quiet` set (a newer choice
/// of the process itself stays). A thread that ended is not a failure.
fn put_back(pid: u32, thread: &ThreadBackup, failure: &mut Option<io::Error>) {
    let tid = thread.tid;
    if fs::metadata(format!("/proc/{pid}/task/{tid}")).is_err() {
        return;
    }
    if let Some(old) = thread.io_priority
        && io_priority(tid) == Some(IOPRIO_IDLE)
        && let Err(e) = set_io_priority(tid, old)
    {
        note(failure, e);
    }
    if let Some(policy) = thread.sched_policy
        && sched_policy(tid) == Some(libc::SCHED_IDLE)
        && let Err(e) = set_sched_policy(tid, policy as libc::c_int)
    {
        note(failure, e);
    }
}

/// Keeps the first real failure; a thread that is gone is no failure.
fn note(failure: &mut Option<io::Error>, error: io::Error) {
    if error.raw_os_error() != Some(libc::ESRCH) && failure.is_none() {
        *failure = Some(error);
    }
}

pub(super) fn is_same(target: &QuietTarget) -> bool {
    same_process(target).is_ok()
}

/// Is `target` still the process that was found? Its pid may be reused.
fn same_process(target: &QuietTarget) -> Result<(), QuietError> {
    match start_of(target.pid) {
        Some(started) if started == target.started => Ok(()),
        _ => Err(QuietError::Gone),
    }
}

/// The thread ids of a process, from `/proc/<pid>/task`.
fn thread_ids(pid: u32) -> Result<Vec<u32>, QuietError> {
    let dir = match fs::read_dir(format!("/proc/{pid}/task")) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(QuietError::Gone),
        Err(e) => return Err(QuietError::Open(e)),
    };
    let mut ids: Vec<u32> = dir
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    ids.sort_unstable();
    Ok(ids)
}

/// Can a thread with this nice value be put back from `SCHED_IDLE` when
/// its `RLIMIT_NICE` is `limit`? The kernel's rule: `20 - nice <= limit`.
fn way_back_is_open(limit: u64, nice: i32) -> bool {
    u64::try_from(20 - i64::from(nice)).is_ok_and(|needed| needed <= limit)
}

/// The soft `RLIMIT_NICE` of a process, from `/proc/<pid>/limits`.
fn nice_limit(pid: u32) -> Option<u64> {
    parse_nice_limit(&fs::read_to_string(format!("/proc/{pid}/limits")).ok()?)
}

fn parse_nice_limit(text: &str) -> Option<u64> {
    let line = text.lines().find(|l| l.starts_with("Max nice priority"))?;
    // "Max nice priority" is three words, then soft, hard, units.
    line.split_whitespace().nth(3)?.parse().ok()
}

/// The nice value of a thread: field 19 of its `stat` line, which is the
/// 16th after the closing bracket of the name.
fn thread_nice(pid: u32, tid: u32) -> Option<i32> {
    let text = fs::read_to_string(format!("/proc/{pid}/task/{tid}/stat")).ok()?;
    let after = text.get(text.rfind(')')? + 1..)?;
    after.split_whitespace().nth(16)?.parse().ok()
}

fn io_priority(tid: u32) -> Option<u32> {
    // SAFETY: a plain system call with two integers.
    let got = unsafe {
        libc::syscall(
            libc::SYS_ioprio_get,
            IOPRIO_WHO_PROCESS,
            libc::c_long::from(tid),
        )
    };
    u32::try_from(got).ok()
}

fn set_io_priority(tid: u32, value: u32) -> io::Result<()> {
    // SAFETY: a plain system call with three integers.
    let done = unsafe {
        libc::syscall(
            libc::SYS_ioprio_set,
            IOPRIO_WHO_PROCESS,
            libc::c_long::from(tid),
            libc::c_long::from(value),
        )
    };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

fn sched_policy(tid: u32) -> Option<libc::c_int> {
    // SAFETY: a plain system call with one integer.
    let got = unsafe { libc::sched_getscheduler(tid as libc::pid_t) };
    // A negative answer is an error; a policy with flags (reset on fork) is
    // not a plain one and compares unequal to the plain constants.
    (got >= 0).then_some(got)
}

fn set_sched_policy(tid: u32, policy: libc::c_int) -> io::Result<()> {
    let param = libc::sched_param { sched_priority: 0 };
    // SAFETY: `param` lives through the call.
    let done = unsafe { libc::sched_setscheduler(tid as libc::pid_t, policy, &param) };
    if done == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc;
    use std::thread;
    use std::time::SystemTime;

    use super::*;

    const BEST_EFFORT_4: u32 = (IOPRIO_CLASS_BEST_EFFORT << IOPRIO_CLASS_SHIFT) | 4;

    /// A quiet child process that is ours alone.
    fn sleeper() -> Child {
        Command::new("sleep")
            .arg("60")
            .stdout(Stdio::null())
            .spawn()
            .expect("sleep starts")
    }

    fn target_of(child: &Child) -> QuietTarget {
        let pid = child.id();
        // The child may not have exec'd yet, but the start time is the same.
        QuietTarget {
            pid,
            started: start_of(pid).expect("the child runs"),
        }
    }

    #[test]
    fn find_names_a_process_of_ours_by_its_program_name_and_nobody_else() {
        let mut child = sleeper();
        let target = target_of(&child);
        // `comm` changes at exec; wait until it is the new program's.
        let mut found = Vec::new();
        for _ in 0..100 {
            found = find("SLEEP").expect("the list reads");
            if found.contains(&target) {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(found.contains(&target), "the child is found, any case");
        assert!(find("no-such-program-here").expect("lists").is_empty());
        child.kill().expect("ends");
        child.wait().expect("reaped");
    }

    #[test]
    fn the_io_class_goes_idle_and_back_to_exactly_what_it_was() {
        for original in [0, BEST_EFFORT_4] {
            let mut child = sleeper();
            let target = target_of(&child);
            set_io_priority(target.pid, original).expect("set up");
            let backup = quiet(&target).expect("quiet");
            assert_eq!(io_priority(target.pid), Some(IOPRIO_IDLE));
            assert_eq!(backup.threads[0].io_priority, Some(original));
            restore(&target, &backup).expect("restore");
            assert_eq!(io_priority(target.pid), Some(original));
            child.kill().expect("ends");
            child.wait().expect("reaped");
        }
    }

    #[test]
    fn a_thread_that_is_idle_already_is_left_alone() {
        let mut child = sleeper();
        let target = target_of(&child);
        set_io_priority(target.pid, IOPRIO_IDLE).expect("set up");
        let backup = quiet(&target).expect("quiet");
        assert_eq!(backup.threads[0].io_priority, None);
        restore(&target, &backup).expect("restore");
        assert_eq!(io_priority(target.pid), Some(IOPRIO_IDLE));
        child.kill().expect("ends");
        child.wait().expect("reaped");
    }

    #[test]
    fn a_process_that_is_gone_or_replaced_is_not_touched() {
        let mut child = sleeper();
        let mut target = target_of(&child);
        // The same pid with another start time is another process.
        target.started += std::time::Duration::from_secs(5);
        assert!(matches!(quiet(&target), Err(QuietError::Gone)));
        child.kill().expect("ends");
        child.wait().expect("reaped");
        let gone = QuietTarget {
            pid: child.id(),
            started: SystemTime::now(),
        };
        assert!(matches!(quiet(&gone), Err(QuietError::Gone)));
    }

    fn gettid() -> u32 {
        // SAFETY: a system call without arguments.
        let tid = unsafe { libc::syscall(libc::SYS_gettid) };
        u32::try_from(tid).expect("a thread id fits")
    }

    /// Every thread is changed on its own and put back to its own old
    /// value, and a thread born from a quiet one while it was quiet is put
    /// back too. The process here is the test program itself (the helper
    /// threads end with the test; only their I/O class is touched).
    #[test]
    fn every_thread_comes_back_to_its_own_value_even_one_born_meanwhile() {
        let pid = std::process::id();
        let target = QuietTarget {
            pid,
            started: start_of(pid).expect("we run"),
        };
        let (tid_tx, tid_rx) = mpsc::channel();
        let (go_tx, go_rx) = mpsc::channel::<()>();
        let (born_tx, born_rx) = mpsc::channel();
        let (end_a, end_a_rx) = mpsc::channel::<()>();
        let (end_b, end_b_rx) = mpsc::channel::<()>();
        let tid_tx_b = tid_tx.clone();
        // `a` has best-effort 4 and, once told, starts a thread of its own.
        let a = thread::spawn(move || {
            set_io_priority(gettid(), BEST_EFFORT_4).expect("set up a");
            tid_tx.send(("a", gettid())).expect("sent");
            go_rx.recv().expect("told");
            let (end_c, end_c_rx) = mpsc::channel::<()>();
            let c = thread::spawn(move || {
                born_tx.send(gettid()).expect("sent");
                end_c_rx.recv().ok();
            });
            end_a_rx.recv().ok();
            end_c.send(()).ok();
            c.join().expect("c ends");
        });
        // `b` has no class set at all.
        let b = thread::spawn(move || {
            set_io_priority(gettid(), 0).expect("set up b");
            tid_tx_b.send(("b", gettid())).expect("sent");
            end_b_rx.recv().ok();
        });
        let mut tids = std::collections::HashMap::new();
        for _ in 0..2 {
            let (name, tid) = tid_rx.recv().expect("tid");
            tids.insert(name, tid);
        }
        let (a_tid, b_tid) = (tids["a"], tids["b"]);
        assert_eq!(io_priority(a_tid), Some(BEST_EFFORT_4));
        assert_eq!(io_priority(b_tid), Some(0));

        let backup = quiet(&target).expect("quiet");
        assert_eq!(io_priority(a_tid), Some(IOPRIO_IDLE));
        assert_eq!(io_priority(b_tid), Some(IOPRIO_IDLE));
        let of = |tid| backup.threads.iter().find(|t| t.tid == tid).copied();
        assert_eq!(of(a_tid).and_then(|t| t.io_priority), Some(BEST_EFFORT_4));
        assert_eq!(of(b_tid).and_then(|t| t.io_priority), Some(0));

        go_tx.send(()).expect("go");
        let born = born_rx.recv().expect("born");
        assert_eq!(io_priority(born), Some(IOPRIO_IDLE), "born quiet");

        restore(&target, &backup).expect("restore");
        assert_eq!(io_priority(a_tid), Some(BEST_EFFORT_4));
        assert_eq!(io_priority(b_tid), Some(0));
        // The leader (the test program's first thread) had no class either.
        assert_eq!(io_priority(born), of(pid).and_then(|t| t.io_priority));
        end_a.send(()).ok();
        end_b.send(()).ok();
        a.join().expect("a ends");
        b.join().expect("b ends");
    }

    #[test]
    fn the_cpu_part_needs_the_way_back_to_be_open() {
        // The usual limit of 0: no thread may go to SCHED_IDLE.
        assert!(!way_back_is_open(0, 0));
        assert!(!way_back_is_open(0, 19));
        // A limit of 20 reaches nice 0; a thread at nice 10 needs only 10.
        assert!(way_back_is_open(20, 0));
        assert!(!way_back_is_open(19, 0));
        assert!(way_back_is_open(10, 10));
        // A thread with a negative nice needs more than the limit can be.
        assert!(!way_back_is_open(20, -5));
    }

    #[test]
    fn the_nice_limit_is_read_from_the_limits_text() {
        let text = "Limit                     Soft Limit           Hard Limit           Units\n\
                    Max nice priority         20                   20\n\
                    Max realtime priority     0                    0\n";
        assert_eq!(parse_nice_limit(text), Some(20));
        assert_eq!(parse_nice_limit("Max open files 1 1 files\n"), None);
        assert!(nice_limit(std::process::id()).is_some());
    }
}
