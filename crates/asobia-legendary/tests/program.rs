//! The fake legendary as a real program (`fake-legendary`), started the way the daemon
//! starts legendary: the platform's tool process (on Windows in a job with the command's
//! limits), its environment changed, its two outputs read back.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use asobia_install::{Control, InstallEngine, RunEnd, Stop, Target, Verb, Work};
use asobia_legendary::fake::steer;
use asobia_legendary::pin::Pin;
use asobia_legendary::tool::sha256_of;
use asobia_legendary::{
    BasePath, Call, Child, Legendary, LegendaryEngine, Spawned, Spawner, Tool, ToolState,
};
use asobia_platform::processes::{ToolLimits, ToolProcess, ToolSpec};

/// The code Asobia's sign-in window would catch: the fake window's, which the fake
/// legendary takes.
fn fake_code(
    _stop: &dyn Fn() -> bool,
) -> Result<asobia_legendary::Code, asobia_legendary::CodeError> {
    Ok(asobia_signin::fake::fake_code())
}

/// The daemon's way to start legendary, as it is in `asobia-daemon` (`epic/spawn.rs`).
struct ProcessSpawner;

struct ProcessChild(ToolProcess);

impl Child for ProcessChild {
    fn wait_timeout(&mut self, within: Duration) -> Option<i32> {
        self.0.wait_timeout(within)
    }
    fn kill(&mut self) {
        self.0.kill();
    }
}

impl Spawner for ProcessSpawner {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
        let spec = ToolSpec {
            program: call.program.clone(),
            args: call.args.clone(),
            env: call.env.clone(),
            current_dir: call.current_dir.clone(),
            limits: ToolLimits {
                processes: call.processes,
                memory: call.memory,
            },
        };
        let (process, outputs) = ToolProcess::spawn(&spec).map_err(std::io::Error::other)?;
        Ok(Spawned {
            child: Box::new(ProcessChild(process)),
            stdout: outputs.stdout,
            stderr: outputs.stderr,
        })
    }
}

fn core(dir: &std::path::Path) -> Arc<Legendary> {
    let program = std::path::PathBuf::from(env!("CARGO_BIN_EXE_fake-legendary"));
    let file = std::fs::File::open(&program).unwrap_or_else(|e| panic!("{e}"));
    let (sha256, size) = sha256_of(file).unwrap_or_else(|e| panic!("{e}"));
    let pin = Pin {
        version: "0.21.1".into(),
        url: String::new(),
        size,
        sha256,
    };
    Arc::new(Legendary::new(
        dir,
        Tool::at(dir, program, pin),
        Arc::new(ProcessSpawner),
        Box::new(|_| {}),
    ))
}

#[derive(Default)]
struct Ctl {
    seen: std::sync::Mutex<Vec<u64>>,
    stop: AtomicBool,
}

impl Control for Ctl {
    fn progress(&self, done: u64, _total: Option<u64>) {
        self.seen
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(done);
    }
    fn stop(&self) -> Option<Stop> {
        self.stop.load(Ordering::Acquire).then_some(Stop::Cancel)
    }
}

fn work(verb: Verb) -> Work {
    Work {
        job: asobia_install::JobId("j".into()),
        target: Target {
            provider: "epic".into(),
            external_id: "Sugar".into(),
        },
        verb,
        resume_from: 0,
    }
}

#[test]
fn the_program_signs_in_installs_and_uninstalls() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let core = core(dir.path());
    assert_eq!(core.tool().state(), ToolState::Ready);
    let signed = core
        .sign_in(None, &fake_code, &|_| {}, &|| false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(signed.name.as_deref(), Some("Fake Player"));
    assert_eq!(signed.games, Some(3));
    let base = BasePath::new(&dir.path().join("Games")).unwrap_or_else(|| panic!("plain"));
    let engine = LegendaryEngine::new(Arc::clone(&core), Some(base), Arc::new(|| true));
    let ctl = Ctl::default();
    assert_eq!(engine.run(&work(Verb::Install), &ctl), Ok(RunEnd::Finished));
    let seen = ctl.seen.lock().unwrap_or_else(|p| p.into_inner()).clone();
    assert_eq!(seen.last().copied(), Some(64 * 1024 * 1024), "{seen:?}");
    assert_eq!(
        engine.run(&work(Verb::Uninstall), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    core.sign_out(&signed.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(core.accounts().list().is_empty());
}

#[test]
fn a_stopped_download_ends_the_program_at_once() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let core = core(dir.path());
    let signed = core
        .sign_in(None, &fake_code, &|_| {}, &|| false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    steer(&core.accounts().folder(&signed.key), &["install=silent"])
        .unwrap_or_else(|e| panic!("{e}"));
    let base = BasePath::new(&dir.path().join("Games")).unwrap_or_else(|| panic!("plain"));
    let engine = LegendaryEngine::new(Arc::clone(&core), Some(base), Arc::new(|| true));
    let ctl = Ctl::default();
    let started = std::time::Instant::now();
    let ended = std::thread::scope(|s| {
        let run = s.spawn(|| engine.run(&work(Verb::Install), &ctl));
        std::thread::sleep(Duration::from_millis(500));
        ctl.stop.store(true, Ordering::Release);
        run.join().unwrap_or(Ok(RunEnd::Finished))
    });
    assert_eq!(ended, Ok(RunEnd::Stopped));
    assert!(started.elapsed() < Duration::from_secs(10));
    assert!(!core.is_busy(&signed.key));
}
