//! The daemon's side against plugins that misbehave: each fake plugin is a
//! thread on a pair of in-memory pipes, so a crash, a hang or garbage is
//! cheap to stage. The well-behaved fake runs the real plugin side
//! (`guest::serve`), so these tests also cover the whole round trip.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::io::{BufRead, BufReader, Write};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AccountsReport, Capability, FolderRoot, HealthState, HostApi, HostError, HostOs, KnownDir,
    LibraryProvider, Permission, ProviderDescriptor, ProviderError, ProviderHealth, ProviderId,
    RegistryHive, RegistryKey, RegistryValue, ScanReport, ScanRequest,
};
use asobia_plugin::guest::{GuestEnd, StartRefused, serve};
use asobia_plugin::protocol::{InitializeResult, PROTOCOL, ProtocolVersion};
use asobia_plugin::{
    Limits, PluginChild, PluginManifest, PluginSetup, ProcessProvider, Provides, Runtime, Spawn,
    Spawned, Timing,
};
use asobia_rpc::message::{Message, Response};
use serde_json::Value;

type Script = dyn Fn(Box<dyn BufRead + Send>, Box<dyn Write + Send>, &AtomicBool) + Send + Sync;

/// Starts a fake plugin: a thread running `script` on in-memory pipes.
struct ThreadSpawn {
    script: Arc<Script>,
    spawned: Arc<AtomicUsize>,
    /// The fakes that ended, by any way.
    ended: Arc<AtomicUsize>,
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
        let ended = Arc::clone(&self.ended);
        thread::spawn(move || {
            script(
                Box::new(BufReader::new(plugin_in)),
                Box::new(plugin_out),
                &thread_killed,
            );
            thread_done.store(true, Ordering::Release);
            ended.fetch_add(1, Ordering::AcqRel);
        });
        self.spawned.fetch_add(1, Ordering::AcqRel);
        Ok(Spawned {
            input: Box::new(host_out),
            output: Box::new(host_in),
            child: Box::new(ThreadChild { killed, done }),
        })
    }
}

fn registry_key() -> RegistryKey {
    RegistryKey {
        hive: RegistryHive::CurrentUser,
        path: r"Software\Fake".into(),
        value: "Folder".into(),
    }
}

fn permissions() -> Vec<Permission> {
    vec![
        Permission::ReadFolders {
            roots: vec![FolderRoot {
                known: KnownDir::Home,
                path: "data".into(),
            }],
        },
        Permission::ReadRegistry {
            key: registry_key(),
        },
    ]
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
        capabilities: vec![Capability::ChangeStamp],
        permissions: permissions(),
        media_hosts: Vec::new(),
    }
}

fn descriptor() -> ProviderDescriptor {
    manifest().descriptor()
}

/// A provider that reads through the host, to see the host calls work and
/// the guard bite.
struct Reader;

impl LibraryProvider for Reader {
    fn descriptor(&self) -> ProviderDescriptor {
        descriptor()
    }

    fn health(&self, _host: &dyn HostApi) -> ProviderHealth {
        ProviderHealth::ok()
    }

    /// Reads a file outside the granted folder: must be refused.
    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        host.read_file(&asobia_api::HostPath::new(r"C:\etc\secret"), 100)?;
        Err(ProviderError::Protocol)
    }

    fn scan(&self, _host: &dyn HostApi, _r: &ScanRequest) -> Result<ScanReport, ProviderError> {
        Err(ProviderError::StoreNotFound)
    }

    /// The sum of a granted file's bytes, plus the registry value.
    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        let home = host.known_dir(KnownDir::Home);
        // Known folders were not granted: the guard says so.
        assert_eq!(home, Err(HostError::NotAllowed));
        let bytes = host.read_file(&asobia_api::HostPath::new(r"C:\Profile\u\data\f"), 100)?;
        let extra = match host.read_registry(&registry_key())? {
            Some(RegistryValue::U32(n)) => u64::from(n),
            _ => 0,
        };
        Ok(bytes.iter().map(|&b| u64::from(b)).sum::<u64>() + extra)
    }
}

fn fake_computer() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profile\u");
    host.add_file(r"C:\Profile\u\data\f", vec![1, 2, 3]);
    host.add_file(r"C:\etc\secret", b"no".to_vec());
    host.set_registry(&registry_key(), RegistryValue::U32(100));
    host
}

struct Rig {
    provider: ProcessProvider,
    spawned: Arc<AtomicUsize>,
    ended: Arc<AtomicUsize>,
    log: Arc<Mutex<Vec<String>>>,
}

impl Rig {
    fn log_has(&self, text: &str) -> bool {
        self.log
            .lock()
            .unwrap()
            .iter()
            .any(|line| line.contains(text))
    }

    fn spawned(&self) -> usize {
        self.spawned.load(Ordering::Acquire)
    }
}

fn quick() -> Timing {
    Timing {
        quiet: Duration::from_millis(300),
        start: Duration::from_secs(5),
        short_call: Duration::from_secs(5),
        long_call: Duration::from_secs(5),
        idle_stop: Duration::from_secs(60),
        grace: Duration::from_millis(200),
        failures: 3,
        max_rest: Duration::from_secs(600),
        rest: Duration::from_secs(60),
    }
}

fn rig_with(timing: Timing, limits: Limits, script: Arc<Script>) -> Rig {
    let spawned = Arc::new(AtomicUsize::new(0));
    let ended = Arc::new(AtomicUsize::new(0));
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
            ended: Arc::clone(&ended),
        }),
        log: Arc::new(move |line: &str| sink.lock().unwrap().push(line.to_owned())),
        timing,
        limits,
    });
    Rig {
        provider,
        spawned,
        ended,
        log,
    }
}

fn rig(script: Arc<Script>) -> Rig {
    rig_with(quick(), Limits::default(), script)
}

/// The real plugin side with the [`Reader`] provider.
fn good() -> Arc<Script> {
    Arc::new(|input, output, _killed| {
        let _ = serve(input, output, |_| Ok(Reader));
    })
}

/// Answers `initialize` with `descriptor` and `version`, then runs `then`.
fn after_hello(
    version: ProtocolVersion,
    descriptor: ProviderDescriptor,
    then: impl Fn(&mut dyn BufRead, &mut dyn Write, &AtomicBool) + Send + Sync + 'static,
) -> Arc<Script> {
    Arc::new(move |mut input, mut output, killed| {
        let Some(id) = read_request(&mut *input) else {
            return;
        };
        let result = InitializeResult {
            protocol: version,
            descriptor: descriptor.clone(),
        };
        let hello = Message::Response(Response {
            id: Some(id),
            outcome: Ok(serde_json::to_value(result).unwrap()),
        });
        if writeln!(output, "{}", hello.to_line()).is_err() {
            return;
        }
        then(&mut *input, &mut *output, killed);
    })
}

/// The id of the next request on `input`, `None` at its end.
fn read_request(input: &mut dyn BufRead) -> Option<asobia_rpc::message::RequestId> {
    let mut line = String::new();
    if input.read_line(&mut line).ok()? == 0 {
        return None;
    }
    match Message::parse(line.trim_end()).ok()? {
        Message::Request(r) => Some(r.id),
        _ => None,
    }
}

fn hang_until_killed(killed: &AtomicBool) {
    while !killed.load(Ordering::Acquire) {
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_good_plugin_answers_through_the_guarded_host() {
    let host = fake_computer();
    let rig = rig(good());
    assert!(!rig.provider.is_running(), "nothing starts before a call");
    assert_eq!(rig.provider.descriptor(), descriptor());
    // 1 + 2 + 3 from the granted file, 100 from the granted registry value.
    assert_eq!(rig.provider.change_stamp(&host), Ok(106));
    assert_eq!(rig.provider.change_stamp(&host), Ok(106));
    assert_eq!(rig.spawned(), 1, "one process for both calls");
    assert!(rig.log_has("host calls refused (not granted): known folders 1"));
}

#[test]
fn a_read_outside_the_grants_is_refused_and_the_plugin_lives_on() {
    let host = fake_computer();
    let rig = rig(good());
    assert_eq!(
        rig.provider.accounts(&host),
        Err(ProviderError::Host {
            cause: HostError::NotAllowed
        })
    );
    assert!(rig.log_has("paths 1"));
    // The plugin's own error is an answer: no restart.
    assert_eq!(
        rig.provider.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
    assert_eq!(rig.provider.health(&host), ProviderHealth::ok());
    assert_eq!(rig.spawned(), 1);
}

#[test]
fn a_call_the_manifest_does_not_grant_never_reaches_the_plugin() {
    let host = fake_computer();
    let rig = rig(good());
    assert_eq!(
        rig.provider.playtime(&host),
        Err(ProviderError::Unsupported)
    );
    assert_eq!(rig.spawned(), 0);
}

fn assert_stopped_with(rig: &Rig, why: &str) {
    let host = fake_computer();
    let started = Instant::now();
    assert_eq!(
        rig.provider.change_stamp(&host),
        Err(ProviderError::Protocol)
    );
    assert!(started.elapsed() < Duration::from_secs(4), "no long wait");
    assert!(rig.log_has(why), "log: {:?}", rig.log.lock().unwrap());
    assert!(!rig.provider.is_running());
}

#[test]
fn a_crash_fails_the_call_and_the_next_call_starts_it_again() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, _output, _killed| {
            // Takes the call and dies.
            let _ = read_request(input);
        },
    ));
    assert_stopped_with(&rig, "it ended in the middle of a call");
    assert_stopped_with(&rig, "it ended in the middle of a call");
    assert_eq!(rig.spawned(), 2);
}

#[test]
fn a_hang_is_killed_after_the_quiet_time() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, _output, killed| {
            let _ = read_request(input);
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "silent in the middle of a call");
    // The kill reached the fake.
    let until = Instant::now() + Duration::from_secs(2);
    while rig.ended.load(Ordering::Acquire) == 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rig.ended.load(Ordering::Acquire), 1);
}

#[test]
fn a_plugin_that_keeps_talking_is_stopped_at_the_call_limit() {
    let mut timing = quick();
    timing.short_call = Duration::from_millis(500);
    let rig = rig_with(
        timing,
        Limits::default(),
        after_hello(PROTOCOL, descriptor(), |input, output, killed| {
            let _ = read_request(input);
            // Host calls, forever: never silent, never done.
            let mut n = 0u64;
            while !killed.load(Ordering::Acquire) {
                n += 1;
                let call = format!(
                    r#"{{"jsonrpc":"2.0","id":{n},"method":"host.known_dir","params":{{"which":"home"}}}}"#
                );
                if writeln!(output, "{call}").is_err() {
                    return;
                }
                let mut answer = String::new();
                if input.read_line(&mut answer).unwrap_or(0) == 0 {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        }),
    );
    assert_stopped_with(&rig, "the call took too long");
}

#[test]
fn notifications_are_not_progress() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let _ = read_request(input);
            // Lines the host ignores: the quiet time still runs out.
            while !killed.load(Ordering::Acquire) {
                if writeln!(
                    output,
                    r#"{{"jsonrpc":"2.0","method":"note","params":{{}}}}"#
                )
                .is_err()
                {
                    return;
                }
                thread::sleep(Duration::from_millis(20));
            }
        },
    ));
    assert_stopped_with(&rig, "silent in the middle of a call");
}

#[test]
fn garbage_is_a_protocol_failure() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let _ = read_request(input);
            let _ = writeln!(output, "hello, this is not JSON");
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "a line that is not a protocol message");
}

#[test]
fn an_answer_to_another_call_is_a_protocol_failure() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let _ = read_request(input);
            let _ = writeln!(
                output,
                r#"{{"jsonrpc":"2.0","id":999,"result":{{"stamp":1}}}}"#
            );
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "an answer to another call");
}

#[test]
fn an_answer_of_the_wrong_shape_is_a_protocol_failure() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let Some(id) = read_request(input) else {
                return;
            };
            let answer = Message::Response(Response {
                id: Some(id),
                outcome: Ok(Value::from("a stamp?")),
            });
            let _ = writeln!(output, "{}", answer.to_line());
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "an answer of the wrong shape");
}

#[test]
fn an_oversized_line_is_dropped_and_the_plugin_stopped() {
    let rig = rig_with(
        quick(),
        Limits { max_line: 4096 },
        after_hello(PROTOCOL, descriptor(), |input, output, killed| {
            let _ = read_request(input);
            let _ = writeln!(output, "{}", "x".repeat(100_000));
            hang_until_killed(killed);
        }),
    );
    assert_stopped_with(&rig, "a line over the limit");
}

#[test]
fn a_line_that_is_not_utf8_stops_the_plugin() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let _ = read_request(input);
            let _ = output.write_all(b"\xff\xfe\n");
            let _ = output.flush();
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "a line that is not UTF-8");
}

#[test]
fn a_plugin_claiming_more_than_its_manifest_is_refused_at_the_start() {
    let mut greedy = descriptor();
    greedy.permissions.push(Permission::ReadStoreFolders);
    let rig = rig(after_hello(PROTOCOL, greedy, |_input, _output, killed| {
        hang_until_killed(killed);
    }));
    assert_stopped_with(&rig, "claims more than its manifest");

    let mut other = descriptor();
    other.id = ProviderId("steam".into());
    let rig = self::rig(after_hello(PROTOCOL, other, |_input, _output, killed| {
        hang_until_killed(killed);
    }));
    assert_stopped_with(&rig, "claims more than its manifest");
}

#[test]
fn another_major_version_is_refused_at_the_start() {
    let rig = rig(after_hello(
        ProtocolVersion { major: 2, minor: 0 },
        descriptor(),
        |_input, _output, killed| hang_until_killed(killed),
    ));
    assert_stopped_with(&rig, "another major version");
}

#[test]
fn a_silent_start_is_a_failure_too() {
    let mut timing = quick();
    timing.quiet = Duration::from_millis(200);
    timing.start = Duration::from_secs(2);
    let rig = rig_with(
        timing,
        Limits::default(),
        Arc::new(|_input, _output, killed| hang_until_killed(killed)),
    );
    assert_stopped_with(&rig, "silent in the middle of a call");
}

#[test]
fn after_three_failures_it_rests_and_calls_fail_at_once() {
    let rig = rig(Arc::new(|_input, _output, _killed| {
        // Dies before the handshake, every time.
    }));
    let host = fake_computer();
    for _ in 0..3 {
        assert_eq!(
            rig.provider.change_stamp(&host),
            Err(ProviderError::Protocol)
        );
    }
    assert_eq!(rig.spawned(), 3);
    assert!(rig.log_has("failed 3 times in a row; not started again for 60 s"));
    let started = Instant::now();
    assert_eq!(
        rig.provider.change_stamp(&host),
        Err(ProviderError::Protocol)
    );
    assert_eq!(rig.spawned(), 3, "resting: not started");
    assert!(started.elapsed() < Duration::from_millis(100));
    assert_eq!(rig.provider.health(&host).state, HealthState::Unavailable);
}

#[test]
fn an_idle_plugin_is_stopped_and_comes_back_on_the_next_call() {
    let mut timing = quick();
    timing.idle_stop = Duration::from_millis(200);
    let rig = rig_with(timing, Limits::default(), good());
    let host = fake_computer();
    assert_eq!(rig.provider.change_stamp(&host), Ok(106));
    assert!(rig.provider.is_running());
    let until = Instant::now() + Duration::from_secs(3);
    while rig.provider.is_running() && Instant::now() < until {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!rig.provider.is_running(), "stopped while idle");
    // It ended by itself: its input was closed.
    let until = Instant::now() + Duration::from_secs(2);
    while rig.ended.load(Ordering::Acquire) == 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(rig.ended.load(Ordering::Acquire), 1);
    assert!(rig.log_has("stopped: no call for a while"));
    assert_eq!(rig.provider.change_stamp(&host), Ok(106));
    assert_eq!(rig.spawned(), 2);
}

#[test]
fn dropping_the_provider_ends_the_plugin() {
    let host = fake_computer();
    let rig = rig(good());
    assert_eq!(rig.provider.change_stamp(&host), Ok(106));
    let ended = Arc::clone(&rig.ended);
    drop(rig);
    let until = Instant::now() + Duration::from_secs(2);
    while ended.load(Ordering::Acquire) == 0 && Instant::now() < until {
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(ended.load(Ordering::Acquire), 1);
}

#[test]
fn the_plugin_side_ends_cleanly_on_shutdown_and_on_the_end_of_input() {
    let hello = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocol":{"major":1,"minor":0},"host":{"name":"t","version":"0","os":"linux"},"plugin_id":"fake","granted":[],"settings":{}}}"#;
    let input = format!("{hello}\n{{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"shutdown\"}}\n");
    let mut out = Vec::new();
    assert_eq!(
        serve(input.as_bytes(), &mut out, |_| Ok(Reader)),
        GuestEnd::Done
    );
    let text = String::from_utf8(out).unwrap();
    assert_eq!(text.lines().count(), 2, "{text}");
    assert!(text.contains(r#""protocol":{"major":1,"minor":1}"#));

    let mut out = Vec::new();
    assert_eq!(serve(&b""[..], &mut out, |_| Ok(Reader)), GuestEnd::Done);

    // A call before the handshake is refused, and the loop goes on.
    let early = "{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"provider.health\"}\n";
    let mut out = Vec::new();
    assert_eq!(
        serve(early.as_bytes(), &mut out, |_| Ok(Reader)),
        GuestEnd::Done
    );
    assert!(
        String::from_utf8(out)
            .unwrap()
            .contains("plugin.not_initialized")
    );

    // A refused start says so.
    let mut out = Vec::new();
    let input = format!("{hello}\n");
    assert_eq!(
        serve(input.as_bytes(), &mut out, |_| Err::<Reader, _>(
            StartRefused
        )),
        GuestEnd::Done
    );
    assert!(String::from_utf8(out).unwrap().contains("plugin.refused"));

    // Garbage from the host breaks the plugin's loop.
    let mut out = Vec::new();
    assert!(matches!(
        serve(&b"nonsense\n"[..], &mut out, |_| Ok(Reader)),
        GuestEnd::Broken(_)
    ));
}

#[test]
fn shutdown_ends_a_stuck_call_at_once_and_starts_nothing_again() {
    let mut timing = quick();
    // Long clocks: only the shutdown can end this call early.
    timing.quiet = Duration::from_secs(30);
    timing.short_call = Duration::from_secs(30);
    let rig = Arc::new(rig_with(
        timing,
        Limits::default(),
        after_hello(PROTOCOL, descriptor(), |input, _output, killed| {
            let _ = read_request(input);
            hang_until_killed(killed);
        }),
    ));
    let calling = Arc::clone(&rig);
    let call = thread::spawn(move || calling.provider.change_stamp(&fake_computer()));
    thread::sleep(Duration::from_millis(300));
    assert!(rig.provider.is_running());
    let asked = Instant::now();
    rig.provider.shutdown();
    assert!(
        asked.elapsed() < Duration::from_millis(200),
        "shutdown does not wait"
    );
    assert_eq!(call.join().unwrap(), Err(ProviderError::Protocol));
    assert!(
        asked.elapsed() < Duration::from_secs(2),
        "the stuck call ended"
    );
    assert_eq!(
        rig.provider.change_stamp(&fake_computer()),
        Err(ProviderError::Protocol)
    );
    assert_eq!(rig.spawned(), 1, "nothing started after the shutdown");
}

#[test]
fn an_answer_of_a_million_tiny_values_is_refused_before_it_is_read() {
    let rig = rig(after_hello(
        PROTOCOL,
        descriptor(),
        |input, output, killed| {
            let Some(id) = read_request(input) else {
                return;
            };
            // Small on the wire, huge as structures: refused by the budget.
            let swarm = vec![r#"{"name":"a","kind":"file"}"#; 150_000].join(",");
            let line = format!(
                r#"{{"jsonrpc":"2.0","id":{},"result":[{swarm}]}}"#,
                match id {
                    asobia_rpc::message::RequestId::Number(n) => n.to_string(),
                    asobia_rpc::message::RequestId::Text(t) => format!("\"{t}\""),
                }
            );
            let _ = writeln!(output, "{line}");
            hang_until_killed(killed);
        },
    ));
    assert_stopped_with(&rig, "an answer over the budget");
}
