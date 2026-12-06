//! Red team of the plugin host (`docs/spec/plugins.md`, "Containment").
//!
//! Each test stages one hostile or broken plugin as a thread on a pair of
//! real OS pipes (`std::io::pipe`, the same bounded buffers a plugin
//! process has). Tests marked `#[ignore = "red team: ..."]` show a problem
//! that is still open: they fail today and pass once it is fixed. The
//! others record attacks that held up.
//!
//! A test that shows a hang never waits for the call itself: the call runs
//! on a thread of its own, and the test gives up on it after a bound. A
//! provider stuck in a call is leaked on purpose (dropping it would wait
//! for the stuck call too).

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::fake_host::FakeHost;
use asobia_api::wire::HostCall;
use asobia_api::{
    Capability, FolderRoot, HostOs, HostPath, KnownDir, LibraryProvider, Permission,
    ProviderDescriptor, ProviderError, ScanRequest,
};
use asobia_plugin::protocol::{self, InitializeResult, PROTOCOL};
use asobia_plugin::{
    Limits, PluginChild, PluginManifest, PluginSetup, ProcessProvider, Provides, Runtime, Spawn,
    Spawned, Timing,
};
use asobia_rpc::message::{Message, Request, RequestId, Response};

type Script = dyn Fn(Box<dyn BufRead + Send>, Box<dyn Write + Send>, &AtomicBool) + Send + Sync;

// ----- the rig (the same shape as `tests/host.rs`) ---------------------------

struct ThreadSpawn {
    script: Arc<Script>,
    spawned: Arc<AtomicUsize>,
}

struct ThreadChild {
    killed: Arc<AtomicBool>,
    done: Arc<AtomicBool>,
}

impl PluginChild for ThreadChild {
    fn kill(&mut self) {
        self.killed.store(true, Ordering::Release);
    }

    fn wait(&mut self, within: Duration) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until {
            if self.done.load(Ordering::Acquire) {
                return true;
            }
            thread::sleep(Duration::from_millis(5));
        }
        self.done.load(Ordering::Acquire)
    }
}

impl Spawn for ThreadSpawn {
    fn spawn(&self) -> std::io::Result<Spawned> {
        let (plugin_in, host_out) = std::io::pipe()?;
        let (host_in, plugin_out) = std::io::pipe()?;
        let killed = Arc::new(AtomicBool::new(false));
        let done = Arc::new(AtomicBool::new(false));
        let script = Arc::clone(&self.script);
        let (thread_killed, thread_done) = (Arc::clone(&killed), Arc::clone(&done));
        thread::spawn(move || {
            script(
                Box::new(BufReader::new(plugin_in)),
                Box::new(plugin_out),
                &thread_killed,
            );
            thread_done.store(true, Ordering::Release);
        });
        self.spawned.fetch_add(1, Ordering::AcqRel);
        Ok(Spawned {
            input: Box::new(host_out),
            output: Box::new(host_in),
            child: Box::new(ThreadChild { killed, done }),
        })
    }
}

fn manifest() -> PluginManifest {
    PluginManifest {
        id: "fake".into(),
        name: "Fake".into(),
        version: "0.0.1".into(),
        license: "MIT OR Apache-2.0".into(),
        runtime: Runtime::Process {
            program: "fake".into(),
        },
        provides: vec![Provides::Library],
        capabilities: vec![Capability::ChangeStamp, Capability::Launch],
        permissions: vec![
            Permission::KnownDirs,
            Permission::ReadFolders {
                roots: vec![FolderRoot {
                    known: KnownDir::Home,
                    path: "data".into(),
                }],
            },
        ],
        media_hosts: Vec::new(),
    }
}

fn descriptor() -> ProviderDescriptor {
    manifest().descriptor()
}

/// A home with one big granted file (4 MiB: far more than any pipe holds).
fn fake_computer() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profile\u");
    host.add_file(r"C:\Profile\u\data\big", vec![7u8; 4 * 1024 * 1024]);
    host.add_file(r"C:\Profile\u\data\small", b"1".to_vec());
    host
}

fn timing() -> Timing {
    Timing {
        quiet: Duration::from_millis(500),
        start: Duration::from_secs(2),
        short_call: Duration::from_secs(1),
        long_call: Duration::from_secs(3),
        idle_stop: Duration::from_secs(60),
        grace: Duration::from_millis(200),
        failures: 3,
        max_rest: Duration::from_secs(600),
        rest: Duration::from_secs(60),
    }
}

struct Rig {
    provider: Arc<ProcessProvider>,
    spawned: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
}

fn rig(timing: Timing, script: Arc<Script>) -> Rig {
    let spawned = Arc::new(AtomicUsize::new(0));
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&log);
    let provider = ProcessProvider::new(PluginSetup {
        manifest: manifest(),
        settings: serde_json::Map::new(),
        host_name: "test".into(),
        host_version: "0".into(),
        spawn: Box::new(ThreadSpawn {
            script,
            spawned: Arc::clone(&spawned),
        }),
        log: Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_owned())),
        timing,
        limits: Limits::default(),
    });
    Rig {
        provider: Arc::new(provider),
        spawned,
        log,
    }
}

impl Rig {
    fn log_has(&self, text: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains(text))
    }
}

/// Answers `initialize` with the manifest's descriptor, then runs `then`.
fn after_hello(
    then: impl Fn(&mut dyn BufRead, &mut dyn Write, &AtomicBool) + Send + Sync + 'static,
) -> Arc<Script> {
    Arc::new(move |mut input, mut output, killed| {
        let Some(id) = read_request(&mut *input) else {
            return;
        };
        let hello = Message::Response(Response {
            id: Some(id),
            outcome: Ok(serde_json::to_value(InitializeResult {
                protocol: PROTOCOL,
                descriptor: descriptor(),
            })
            .unwrap()),
        });
        if writeln!(output, "{}", hello.to_line()).is_err() {
            return;
        }
        then(&mut *input, &mut *output, killed);
    })
}

fn read_request(input: &mut dyn BufRead) -> Option<RequestId> {
    let mut line = String::new();
    if input.read_line(&mut line).ok()? == 0 {
        return None;
    }
    match Message::parse(line.trim_end()).ok()? {
        Message::Request(r) => Some(r.id),
        _ => None,
    }
}

/// A `host.*` request line with the plugin's id `n`.
fn host_line(n: u64, call: &HostCall) -> String {
    let (method, params) = protocol::host_request(call).unwrap();
    Message::Request(Request {
        id: RequestId::Number(i128::from(n)),
        method: method.to_owned(),
        params,
    })
    .to_line()
}

fn hang_until_killed(killed: &AtomicBool) {
    while !killed.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(5));
    }
}

/// Runs `f` on its own thread; `None` if it did not end within `bound`
/// (the thread is left behind, stuck).
fn within<T: Send + 'static>(bound: Duration, f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(f());
    });
    rx.recv_timeout(bound).ok()
}

// ----- RT-1: writes to the plugin have no time limit -------------------------

/// The plugin asks the host many times and never reads the answers. Once
/// the pipe to the plugin is full, the daemon's `write_all` blocks. The
/// deadline is only looked at between frames, nobody kills the plugin, and
/// the state lock stays held: this call, every later call, the idle watch
/// and the provider's `Drop` (so the daemon's shutdown, which joins the
/// library watch) all wait for ever.
#[test]
fn rt1_a_plugin_that_never_reads_its_input_hangs_the_daemon() {
    let rig = rig(
        timing(),
        after_hello(|input, output, killed| {
            let _ = read_request(input);
            let call = HostCall::KnownDir {
                which: KnownDir::Home,
            };
            // ~70 bytes of answer each: 20 000 answers are ~1.4 MB, far
            // more than any pipe buffer.
            for n in 1..=20_000 {
                if writeln!(output, "{}", host_line(n, &call)).is_err() {
                    return;
                }
            }
            let _ = output.flush();
            hang_until_killed(killed);
        }),
    );
    let provider = Arc::clone(&rig.provider);
    let first = within(Duration::from_secs(6), move || {
        provider.change_stamp(&fake_computer())
    });
    // A second caller, as the launch would be.
    let provider = Arc::clone(&rig.provider);
    let second = within(Duration::from_secs(4), move || {
        provider.health(&fake_computer()).state
    });
    let ended = first.is_some();
    if !ended {
        // The provider is stuck inside a call: dropping it would hang the
        // test too.
        std::mem::forget(rig);
        panic!(
            "the call never ended (short_call is 1 s); a second caller ended: {}",
            second.is_some()
        );
    }
    assert_eq!(first, Some(Err(ProviderError::Protocol)));
}

/// The same with the answer to one file read: the daemon streams the
/// base64 into the pipe, the plugin does not read it, the daemon blocks.
/// Also what a plugin that reads slowly (a byte a second) does: the
/// deadline is never looked at while an answer is being written.
#[test]
fn rt2_a_plugin_that_does_not_read_a_file_answer_hangs_the_daemon() {
    let rig = rig(
        timing(),
        after_hello(|input, output, killed| {
            let _ = read_request(input);
            let call = HostCall::ReadFile {
                path: HostPath::new(r"C:\Profile\u\data\big"),
                max_bytes: 8 * 1024 * 1024,
            };
            let _ = writeln!(output, "{}", host_line(1, &call));
            let _ = output.flush();
            hang_until_killed(killed);
        }),
    );
    let provider = Arc::clone(&rig.provider);
    let outcome = within(Duration::from_secs(6), move || {
        provider.change_stamp(&fake_computer())
    });
    if outcome.is_none() {
        std::mem::forget(rig);
        panic!("the call never ended (short_call is 1 s, quiet 0.5 s)");
    }
    assert_eq!(outcome, Some(Err(ProviderError::Protocol)));
}

// ----- RT-3: the quiet time is beaten by notifications; others queue ---------

/// "Says nothing for 20 s" is meant to catch a hung plugin early. Any line
/// resets it, notifications included (the daemon ignores them). So a plugin
/// that drips a notification now and then holds a scan for the whole long
/// limit (5 min in the daemon), and every other call waits behind it: a
/// launch plan asked meanwhile waits up to 5 min + 60 s, with the window
/// showing "starting".
#[test]
fn rt3_a_dripping_scan_holds_a_short_call_for_the_long_limit() {
    let rig = rig(
        timing(),
        after_hello(|input, output, killed| {
            // A scan: drip, never answer. Anything else: answer at once.
            let mut line = String::new();
            if input.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let Ok(Message::Request(request)) = Message::parse(line.trim_end()) else {
                return;
            };
            if request.method != "provider.scan" {
                let answer = Message::Response(Response {
                    id: Some(request.id),
                    outcome: Ok(serde_json::json!({ "stamp": 1 })),
                });
                let _ = writeln!(output, "{}", answer.to_line());
                hang_until_killed(killed);
                return;
            }
            while !killed.load(Ordering::Acquire) {
                if writeln!(output, r#"{{"jsonrpc":"2.0","method":"tick"}}"#).is_err() {
                    return;
                }
                let _ = output.flush();
                thread::sleep(Duration::from_millis(100));
            }
        }),
    );
    let provider = Arc::clone(&rig.provider);
    let scan = thread::spawn(move || provider.scan(&fake_computer(), &ScanRequest::default()));
    thread::sleep(Duration::from_millis(200));
    let started = Instant::now();
    let stamp = rig.provider.change_stamp(&fake_computer());
    let waited = started.elapsed();
    assert_eq!(scan.join().unwrap(), Err(ProviderError::Protocol));
    // Fixed: notifications are not progress, so the quiet time ends the
    // dripping scan.
    assert!(rig.log_has("silent in the middle of a call"));
    assert_eq!(stamp, Ok(1));
    // The short call's own limit is 1 s; the scan's long limit is 3 s.
    assert!(
        waited < Duration::from_millis(1500),
        "a short call waited {waited:?} behind a dripping scan; quiet time 0.5 s never fired"
    );
}

// ----- attacks that held up --------------------------------------------------

/// A line that never ends: the reader keeps collecting (then dropping past
/// the limit) and never hands over a frame, so the quiet time ends it.
#[test]
fn held_a_line_without_end_is_stopped_by_the_quiet_time() {
    let rig = rig(
        timing(),
        after_hello(|input, output, killed| {
            let _ = read_request(input);
            let chunk = vec![b'x'; 64 * 1024];
            while !killed.load(Ordering::Acquire) {
                if output.write_all(&chunk).is_err() {
                    return;
                }
            }
        }),
    );
    let started = Instant::now();
    let provider = Arc::clone(&rig.provider);
    let outcome = within(Duration::from_secs(5), move || {
        provider.change_stamp(&fake_computer())
    });
    if outcome.is_none() {
        std::mem::forget(rig);
        panic!("hung");
    }
    assert_eq!(outcome, Some(Err(ProviderError::Protocol)));
    assert!(started.elapsed() < Duration::from_secs(3));
    // Since the reader gives up at the limit, the line ends the plugin as
    // soon as it passes 64 MiB (or the quiet time, whichever comes first).
    assert!(rig.log_has("a line over the limit") || rig.log_has("silent in the middle of a call"));
}

/// Duplicate ids, text ids and refused calls in a storm: each is answered,
/// the call still ends at its limit, the refusal list stays bounded.
#[test]
fn held_a_storm_of_host_calls_ends_at_the_call_limit() {
    let rig = rig(
        timing(),
        after_hello(|input, output, killed| {
            let _ = read_request(input);
            let calls = [
                HostCall::Stat {
                    path: HostPath::new(r"C:\Profile\u\data\small"),
                },
                // Outside the root: refused.
                HostCall::Stat {
                    path: HostPath::new(r"C:\Windows\win.ini"),
                },
                HostCall::Stat {
                    path: HostPath::new(r"\\?\C:\Profile\u\data\small"),
                },
            ];
            let mut i = 0usize;
            while !killed.load(Ordering::Acquire) {
                // Always the same id: the daemon keeps no table of them.
                if writeln!(output, "{}", host_line(7, &calls[i % calls.len()])).is_err() {
                    return;
                }
                let mut answer = String::new();
                if input.read_line(&mut answer).unwrap_or(0) == 0 {
                    return;
                }
                i += 1;
            }
        }),
    );
    let started = Instant::now();
    let provider = Arc::clone(&rig.provider);
    let outcome = within(Duration::from_secs(5), move || {
        provider.change_stamp(&fake_computer())
    });
    if outcome.is_none() {
        std::mem::forget(rig);
        panic!("hung");
    }
    assert_eq!(outcome, Some(Err(ProviderError::Protocol)));
    assert!(started.elapsed() < Duration::from_secs(3));
    assert!(rig.log_has("the call took too long"));
    assert!(rig.log_has("host calls refused (not granted): paths"));
}

/// A plugin that crashes at every start is started 3 times, then rests;
/// calls in the rest fail at once without a start.
#[test]
fn held_restarts_do_not_storm() {
    let mut t = timing();
    t.rest = Duration::from_millis(300);
    let rig = rig(t, Arc::new(|_input, _output, _killed| {}));
    let host = fake_computer();
    let until = Instant::now() + Duration::from_secs(2);
    let mut calls = 0;
    while Instant::now() < until {
        let _ = rig.provider.change_stamp(&host);
        calls += 1;
        thread::sleep(Duration::from_millis(10));
    }
    let spawned = rig.spawned.load(Ordering::Acquire);
    // 2 s with a 0.3 s rest: at most 3 starts per rest, ~7 rests.
    assert!(calls > 50, "{calls}");
    assert!(spawned <= 3 * 8, "{spawned} starts in 2 s");
}
