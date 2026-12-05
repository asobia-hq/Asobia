//! Red team of the plugin host: what one line from a plugin costs the
//! daemon in memory. Its own test program, because it counts every
//! allocation of the process (a global allocator).
//!
//! The daemon parses each line into a `serde_json::Value` tree (each JSON
//! value is a 32-byte node, plus vectors that grow by doubling), and
//! `protocol::from_params` clones the whole params object once more before
//! it picks the fields it needs. Unknown fields are ignored, so a valid
//! host call can carry any padding, and the call is served, not refused:
//! the plugin can send such lines back to back for the whole call limit.

use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{BufRead, BufReader, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use asobia_api::fake_host::FakeHost;
use asobia_api::{Capability, HostOs, KnownDir, LibraryProvider, Permission, ProviderDescriptor};
use asobia_plugin::protocol::{InitializeResult, PROTOCOL};
use asobia_plugin::{
    Limits, PluginChild, PluginManifest, PluginSetup, ProcessProvider, Provides, Runtime, Spawn,
    Spawned, Timing,
};
use asobia_rpc::message::{Message, Response};

/// Counts the bytes in use and the most ever in use.
struct Counting;

static IN_USE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

// SAFETY: every call goes to the system allocator unchanged; only counters
// are added.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: the caller's contract, passed on.
        let p = unsafe { System.alloc(layout) };
        if !p.is_null() {
            let now = IN_USE.fetch_add(layout.size(), Ordering::Relaxed) + layout.size();
            PEAK.fetch_max(now, Ordering::Relaxed);
        }
        p
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract, passed on.
        unsafe { System.dealloc(ptr, layout) };
        IN_USE.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

#[global_allocator]
static ALLOCATOR: Counting = Counting;

/// A fake plugin: a function of its input and output.
type Script = dyn Fn(Box<dyn BufRead + Send>, Box<dyn Write + Send>) + Send + Sync;

struct ThreadSpawn(Arc<Script>);

struct ThreadChild(Arc<AtomicBool>);

impl PluginChild for ThreadChild {
    fn kill(&mut self) {}

    fn wait(&mut self, within: Duration) -> bool {
        let until = Instant::now() + within;
        while Instant::now() < until && !self.0.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(5));
        }
        self.0.load(Ordering::Acquire)
    }
}

impl Spawn for ThreadSpawn {
    fn spawn(&self) -> std::io::Result<Spawned> {
        let (plugin_in, host_out) = std::io::pipe()?;
        let (host_in, plugin_out) = std::io::pipe()?;
        let done = Arc::new(AtomicBool::new(false));
        let script = Arc::clone(&self.0);
        let thread_done = Arc::clone(&done);
        thread::spawn(move || {
            script(Box::new(BufReader::new(plugin_in)), Box::new(plugin_out));
            thread_done.store(true, Ordering::Release);
        });
        Ok(Spawned {
            input: Box::new(host_out),
            output: Box::new(host_in),
            child: Box::new(ThreadChild(done)),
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
        capabilities: vec![Capability::ChangeStamp],
        permissions: vec![Permission::KnownDirs],
    }
}

fn descriptor() -> ProviderDescriptor {
    manifest().descriptor()
}

fn read_line(input: &mut dyn BufRead) -> Option<Message> {
    let mut line = String::new();
    if input.read_line(&mut line).ok()? == 0 {
        return None;
    }
    Message::parse(line.trim_end()).ok()
}

/// The padding: `n` zeros in an array, `[0,0,...,0]`, two bytes each.
fn padding(n: usize) -> String {
    let mut text = String::with_capacity(2 * n + 2);
    text.push('[');
    for i in 0..n {
        if i > 0 {
            text.push(',');
        }
        text.push('0');
    }
    text.push(']');
    text
}

const PAD_ZEROS: usize = 4 * 1024 * 1024; // an 8 MiB line

/// One valid `host.known_dir` call with 8 MiB of padding the daemon does not
/// need, then an honest answer. The line limit is 64 MiB: the same line at
/// the limit costs eight times as much.
#[test]
#[ignore = "red team: one line from a plugin costs the daemon ~32x its size in memory (2 GiB at the 64 MiB line limit)"]
fn rt6_one_padded_host_call_costs_the_daemon_many_times_its_size() {
    let script = Arc::new(
        |mut input: Box<dyn BufRead + Send>, mut output: Box<dyn Write + Send>| {
            let Some(Message::Request(hello)) = read_line(&mut *input) else {
                return;
            };
            let answer = Message::Response(Response {
                id: Some(hello.id),
                outcome: Ok(serde_json::to_value(InitializeResult {
                    protocol: PROTOCOL,
                    descriptor: descriptor(),
                })
                .unwrap()),
            });
            let _ = writeln!(output, "{}", answer.to_line());
            let Some(Message::Request(call)) = read_line(&mut *input) else {
                return;
            };
            let line = format!(
                r#"{{"jsonrpc":"2.0","id":1,"method":"host.known_dir","params":{{"which":"home","pad":{}}}}}"#,
                padding(PAD_ZEROS)
            );
            let _ = writeln!(output, "{line}");
            let _ = output.flush();
            drop(line);
            let _ = read_line(&mut *input); // the host's answer
            let answer = Message::Response(Response {
                id: Some(call.id),
                outcome: Ok(serde_json::json!({ "stamp": 5 })),
            });
            let _ = writeln!(output, "{}", answer.to_line());
            let _ = output.flush();
            let _ = read_line(&mut *input);
        },
    );
    let provider = ProcessProvider::new(PluginSetup {
        manifest: manifest(),
        settings: serde_json::Map::new(),
        host_name: "test".into(),
        host_version: "0".into(),
        spawn: Box::new(ThreadSpawn(script)),
        log: Arc::new(|_line: &str| {}),
        timing: Timing {
            quiet: Duration::from_secs(20),
            short_call: Duration::from_secs(60),
            ..Timing::default()
        },
        limits: Limits::default(),
    });
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profile\u");

    let line_bytes = 2 * PAD_ZEROS;
    let base = IN_USE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    assert_eq!(provider.change_stamp(&host), Ok(5));
    let peak = PEAK.load(Ordering::Relaxed) - base;
    // The fake plugin itself holds the padding (2 bytes a zero) and the
    // formatted line (the same again): count both against it.
    let daemon = peak.saturating_sub(2 * line_bytes);
    let ratio = daemon / line_bytes;
    println!(
        "line {} MiB, daemon peak about {} MiB ({}x the line)",
        line_bytes >> 20,
        daemon >> 20,
        ratio
    );
    assert!(
        ratio < 4,
        "an {} MiB line made the daemon hold about {} MiB at once ({}x); at the 64 MiB line limit that is about {} MiB",
        line_bytes >> 20,
        daemon >> 20,
        ratio,
        (64 * ratio)
    );
}
