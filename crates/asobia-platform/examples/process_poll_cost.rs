//! Measures what watching processes costs (spike S6). Prints numbers and
//! exe names, never paths.
//!
//! ```text
//! cargo run --release -p asobia-platform --example process_poll_cost -- cost 200
//! cargo run --release -p asobia-platform --example process_poll_cost -- idle 2000 120
//! ```
//!
//! `cost N` times N full snapshots and N back-to-back polls of a warm poller, and counts
//! processes whose image path cannot be read. `idle MS SECONDS` polls every
//! MS milliseconds for SECONDS seconds and then exits, so that its CPU time
//! and memory can be read from outside (Task Manager, `Get-Process`).

use std::collections::BTreeMap;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use asobia_platform::processes::{ProcessPoller, current_session, snapshot};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let number =
        |i: usize, default: u64| args.get(i).and_then(|a| a.parse().ok()).unwrap_or(default);
    match args.first().map(String::as_str) {
        Some("cost") => cost(number(1, 200)),
        Some("idle") => idle(Duration::from_millis(number(1, 2000)), number(2, 60)),
        _ => {
            eprintln!("usage: process_poll_cost cost [N] | idle [MS] [SECONDS]");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

fn cost(runs: u64) {
    let mut full = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let _ = snapshot();
        full.push(start.elapsed());
    }
    let mut poller = ProcessPoller::new();
    let _ = poller.poll();
    let mut warm = Vec::new();
    for _ in 0..runs {
        let start = Instant::now();
        let _ = poller.poll();
        warm.push(start.elapsed());
    }
    report("full snapshot", &mut full);
    report("warm poll", &mut warm);
    println!(
        "warm polls that took the full list: {} of {runs}",
        poller.full_lists() - 1
    );

    let list = snapshot().unwrap_or_default();
    let hidden: Vec<_> = list.iter().filter(|p| p.image.is_none()).collect();
    let no_start = list.iter().filter(|p| p.started.is_none()).count();
    println!("processes: {}", list.len());
    println!("image unreadable: {}", hidden.len());
    println!("start time unknown: {no_start}");
    let ours = current_session();
    let no_session = hidden.iter().filter(|p| p.session.is_none()).count();
    println!("hidden with unknown session: {no_session}");
    let mut names: BTreeMap<String, usize> = BTreeMap::new();
    for process in hidden {
        let mark = if process.session == ours {
            " (our session)"
        } else {
            ""
        };
        let name = process.exe_name.to_string_lossy();
        *names.entry(format!("{name}{mark}")).or_default() += 1;
    }
    for (name, count) in names {
        println!("  hidden: {name} x{count}");
    }
}

fn report(what: &str, times: &mut [Duration]) {
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let total: Duration = times.iter().sum();
    let count = u32::try_from(times.len()).unwrap_or(u32::MAX).max(1);
    let median = times.get(times.len() / 2).copied().unwrap_or_default();
    let p95 = times
        .get(times.len() * 95 / 100)
        .copied()
        .unwrap_or_default();
    let min = times.first().copied().unwrap_or_default();
    println!(
        "{what}: min {:.3} ms, median {:.3} ms, p95 {:.3} ms, mean {:.3} ms",
        ms(min),
        ms(median),
        ms(p95),
        ms(total / count)
    );
}

fn idle(interval: Duration, seconds: u64) {
    let mut poller = ProcessPoller::new();
    let end = Instant::now() + Duration::from_secs(seconds);
    let mut polls = 0_u64;
    while Instant::now() < end {
        let _ = poller.poll();
        polls += 1;
        thread::sleep(interval);
    }
    println!("polls: {polls}, full lists: {}", poller.full_lists());
}
