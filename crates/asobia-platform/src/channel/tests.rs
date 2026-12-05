//! Channel tests on names of their own (never the daemon's), so they never
//! meet a real daemon of this user.
//!
//! Not testable here: a client of another user (needs a second account)
//! and a remote client (needs a second computer). Those rest on the
//! security descriptor, `PIPE_REJECT_REMOTE_CLIENTS` and the folder mode;
//! the owner check that guards against a pipe made by someone else is
//! exercised by every connect.

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use super::*;

/// A fresh channel name for one test.
pub(super) fn unique_name(tag: &str) -> ChannelName {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    ChannelName::new(&format!(
        "asobia-test-{tag}-{}-{n}-{nanos}",
        std::process::id()
    ))
    .unwrap()
}

const WAIT: Duration = Duration::from_secs(5);

/// The listeners of these tests run in the test process, so the server
/// program a client accepts is the test program itself.
fn this_program() -> std::path::PathBuf {
    std::env::current_exe().unwrap()
}

fn connect(name: &ChannelName) -> Result<Stream, ChannelError> {
    Stream::connect(name, WAIT, &this_program())
}

/// A listener that echoes every line of every client, each on its own
/// thread, until stopped.
fn echo_server(name: &ChannelName) -> (ListenerStopper, thread::JoinHandle<usize>) {
    let mut listener = Listener::bind(name, 4).unwrap();
    let stopper = listener.stopper();
    let handle = thread::spawn(move || {
        let mut served = 0;
        while let Ok(stream) = listener.accept() {
            served += 1;
            thread::spawn(move || {
                let (reader, mut writer, _closer) = stream.into_parts();
                for line in BufReader::new(reader).lines() {
                    let Ok(line) = line else { break };
                    if writeln!(writer, "echo {line}").is_err() {
                        break;
                    }
                }
            });
        }
        served
    });
    (stopper, handle)
}

fn ask(reader: &mut BufReader<Reader>, writer: &mut Writer, line: &str) -> String {
    writeln!(writer, "{line}").unwrap();
    let mut answer = String::new();
    reader.read_line(&mut answer).unwrap();
    answer.trim_end().to_owned()
}

#[test]
fn a_line_goes_there_and_back() {
    let name = unique_name("trip");
    let (stop, server) = echo_server(&name);
    let (reader, mut writer, _closer) = connect(&name).unwrap().into_parts();
    let mut reader = BufReader::new(reader);
    assert_eq!(ask(&mut reader, &mut writer, "hello"), "echo hello");
    // A long line crosses the system's buffers in several pieces.
    let long = "x".repeat(300_000);
    assert_eq!(ask(&mut reader, &mut writer, &long), format!("echo {long}"));
    stop.stop();
    assert_eq!(server.join().unwrap(), 1);
}

#[test]
fn two_clients_talk_at_the_same_time() {
    let name = unique_name("two");
    let (stop, server) = echo_server(&name);
    let (a_in, mut a_out, _a) = connect(&name).unwrap().into_parts();
    let (b_in, mut b_out, _b) = connect(&name).unwrap().into_parts();
    let (mut a_in, mut b_in) = (BufReader::new(a_in), BufReader::new(b_in));
    assert_eq!(ask(&mut b_in, &mut b_out, "from b"), "echo from b");
    assert_eq!(ask(&mut a_in, &mut a_out, "from a"), "echo from a");
    stop.stop();
    assert_eq!(server.join().unwrap(), 2);
}

#[test]
fn a_second_listener_is_refused_and_the_first_keeps_the_name() {
    let name = unique_name("second");
    let first = Listener::bind(&name, 4).unwrap();
    assert!(matches!(Listener::bind(&name, 4), Err(ChannelError::Taken)));
    drop(first);
    // Once the first is gone, the name is free again.
    let (stop, server) = echo_server(&name);
    assert!(matches!(Listener::bind(&name, 4), Err(ChannelError::Taken)));
    let (reader, mut writer, _closer) = connect(&name).unwrap().into_parts();
    assert_eq!(
        ask(&mut BufReader::new(reader), &mut writer, "still"),
        "echo still"
    );
    stop.stop();
    server.join().unwrap();
}

#[test]
fn nobody_listening_is_told_at_once() {
    let name = unique_name("nobody");
    let started = Instant::now();
    assert!(matches!(connect(&name), Err(ChannelError::NotRunning)));
    assert!(started.elapsed() < Duration::from_secs(1));
}

#[test]
fn stop_ends_a_waiting_accept_and_every_later_one() {
    let name = unique_name("stop");
    let mut listener = Listener::bind(&name, 4).unwrap();
    let stopper = listener.stopper();
    let waiting = thread::spawn(move || {
        let first = listener.accept().err().map(|e| e.kind());
        let again = listener.accept().err().map(|e| e.kind());
        (first, again)
    });
    thread::sleep(Duration::from_millis(100));
    stopper.stop();
    let (first, again) = waiting.join().unwrap();
    assert_eq!(first, Some("channel.stopped"));
    assert_eq!(again, Some("channel.stopped"));
}

#[test]
fn closing_ends_a_read_blocked_on_another_thread() {
    let name = unique_name("closeread");
    let mut listener = Listener::bind(&name, 4).unwrap();
    let server = thread::spawn(move || listener.accept().map(Stream::into_parts));
    let (mut reader, _writer, closer) = connect(&name).unwrap().into_parts();
    let _server_side = server.join().unwrap().unwrap();
    let blocked = thread::spawn(move || {
        let mut buf = [0u8; 16];
        let started = Instant::now();
        (reader.read(&mut buf).unwrap(), started.elapsed())
    });
    thread::sleep(Duration::from_millis(200));
    closer.close();
    let (n, waited) = blocked.join().unwrap();
    assert_eq!(n, 0, "a closed connection reads as its end");
    assert!(waited < Duration::from_secs(3), "{waited:?}");
}

#[test]
fn closing_ends_a_write_to_a_side_that_does_not_read() {
    let name = unique_name("closewrite");
    let mut listener = Listener::bind(&name, 4).unwrap();
    let server = thread::spawn(move || listener.accept().map(Stream::into_parts));
    let (_reader, mut writer, closer) = connect(&name).unwrap().into_parts();
    // The server takes the connection and never reads from it.
    let _server_side = server.join().unwrap().unwrap();
    let blocked = thread::spawn(move || {
        let chunk = vec![b'x'; 64 * 1024];
        loop {
            if writer.write_all(&chunk).is_err() {
                return Instant::now();
            }
        }
    });
    // Long enough for the system's buffers to fill and the write to block.
    thread::sleep(Duration::from_millis(500));
    let closed_at = Instant::now();
    closer.close();
    let failed_at = blocked.join().unwrap();
    assert!(
        failed_at.saturating_duration_since(closed_at) < Duration::from_secs(3),
        "the blocked write ended {:?} after close",
        failed_at.saturating_duration_since(closed_at)
    );
}

#[test]
fn a_write_that_makes_no_progress_gives_up() {
    let name = unique_name("stall");
    let mut listener = Listener::bind(&name, 4).unwrap();
    let server = thread::spawn(move || listener.accept().map(Stream::into_parts));
    let (_reader, mut writer, _closer) = connect(&name).unwrap().into_parts();
    let _server_side = server.join().unwrap().unwrap();
    let started = Instant::now();
    let chunk = vec![b'x'; 64 * 1024];
    let error = loop {
        if let Err(e) = writer.write_all(&chunk) {
            break e;
        }
        assert!(started.elapsed() < WRITE_STALL_TIMEOUT * 3, "never gave up");
    };
    assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
    // Not given up on early: the OS timers (Windows waits, `SO_SNDTIMEO`) may wake up to a
    // tick (~16 ms) before the deadline by our clock, so a strict `>=` failed now and
    // then ("finished in 10.00s"). A give-up much sooner would still be caught.
    assert!(started.elapsed() >= WRITE_STALL_TIMEOUT - Duration::from_millis(100));
}

#[test]
fn dropping_the_writer_ends_the_other_sides_stream() {
    let name = unique_name("dropwriter");
    let mut listener = Listener::bind(&name, 4).unwrap();
    let server = thread::spawn(move || listener.accept().map(Stream::into_parts));
    let (_reader, writer, _closer) = connect(&name).unwrap().into_parts();
    let (mut server_reader, _server_writer, _server_closer) = server.join().unwrap().unwrap();
    drop(writer);
    let mut buf = [0u8; 4];
    assert_eq!(server_reader.read(&mut buf).unwrap(), 0);
}

#[test]
fn a_client_that_left_before_accept_does_not_block_the_next() {
    let name = unique_name("dead");
    let mut listener = Listener::bind(&name, 4).unwrap();
    // Connects and hangs up before the listener looked: on Windows the
    // "dead pipe" of spike S5.
    drop(connect(&name).unwrap());
    let server = thread::spawn(move || {
        // Windows skips the dead client; Unix hands it over as a
        // connection that ends at once. Either way the live one follows.
        for _ in 0..2 {
            let (reader, _w, _c) = listener.accept().unwrap().into_parts();
            let mut line = String::new();
            if BufReader::new(reader).read_line(&mut line).unwrap() > 0 {
                return line;
            }
        }
        String::new()
    });
    let (_r, mut writer, _c) = connect(&name).unwrap().into_parts();
    writeln!(writer, "alive").unwrap();
    assert_eq!(server.join().unwrap().trim_end(), "alive");
}

/// Red team H1/M3: whoever listens must run the expected program.
#[test]
fn a_server_running_another_program_is_refused() {
    let name = unique_name("other");
    let (stop, server) = echo_server(&name);
    let elsewhere = std::env::temp_dir().join("asobia-test-other-program");
    std::fs::write(&elsewhere, b"not the daemon").unwrap();
    assert!(matches!(
        Stream::connect(&name, WAIT, &elsewhere),
        Err(ChannelError::NotOurs)
    ));
    assert!(matches!(
        Stream::connect(&name, WAIT, std::path::Path::new("/no/such/program")),
        Err(ChannelError::NotOurs)
    ));
    // The expected program gets through.
    let (reader, mut writer, _c) = connect(&name).unwrap().into_parts();
    assert_eq!(
        ask(&mut BufReader::new(reader), &mut writer, "ok"),
        "echo ok"
    );
    stop.stop();
    server.join().unwrap();
    let _ = std::fs::remove_file(elsewhere);
}

#[test]
fn an_alternative_name_is_valid_new_and_found_again() {
    let base = ChannelName::new(&"a".repeat(MAX_NAME_LEN)).unwrap();
    let alt = base.alternative();
    assert!(ChannelName::new(alt.as_str()).is_ok(), "{}", alt.as_str());
    assert_ne!(alt, base.alternative());
    let dir = tempfile::tempdir().unwrap();
    assert_eq!(read_redirect(dir.path(), &base), None);
    write_redirect(dir.path(), &base, &alt).unwrap();
    assert_eq!(read_redirect(dir.path(), &base), Some(alt.clone()));
    let other = ChannelName::new("asobia-test-other").unwrap();
    assert_eq!(
        read_redirect(dir.path(), &other),
        None,
        "only for its own name"
    );
    std::fs::write(
        dir.path().join(REDIRECT_FILE),
        format!("{}\nNOT VALID\n", base.as_str()),
    )
    .unwrap();
    assert_eq!(read_redirect(dir.path(), &base), None);
}

#[test]
fn names_are_checked() {
    for bad in [
        "",
        "-a",
        "a-",
        "A",
        "a b",
        "a/b",
        r"a\b",
        "a.b",
        &"a".repeat(65),
    ] {
        assert!(ChannelName::new(bad).is_err(), "{bad:?}");
    }
    assert!(ChannelName::new("asobia-test-1").is_ok());
    let name = ChannelName::for_current_user().unwrap();
    assert!(!format!("{name:?}").contains(name.as_str()));
}
