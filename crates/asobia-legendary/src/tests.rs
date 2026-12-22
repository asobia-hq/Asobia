//! Sign-in, sign-out and the engine against the fake legendary run inside the test
//! (`fake::FakeSpawner`). The same fake runs as a real process in `tests/program.rs`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use asobia_install::{Control, InstallEngine, RunEnd, Stop, Target, Verb, Work, kinds};

use crate::fake::{FakeSpawner, steer};
use crate::pin::Pin;
use crate::session::{CodeError, SignInStep};
use crate::tool::sha256_of;
use crate::*;

struct World {
    _dir: tempfile::TempDir,
    data: std::path::PathBuf,
    spawner: Arc<FakeSpawner>,
    core: Arc<Legendary>,
    log: Arc<Mutex<Vec<String>>>,
}

/// A data folder with a "program" (any bytes, pinned as they are: the fake runs inside
/// the test whatever the program is).
fn world() -> World {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let data = dir.path().to_path_buf();
    let program = data.join("legendary.exe");
    std::fs::write(&program, b"a program").unwrap_or_else(|e| panic!("{e}"));
    let (sha256, size) = sha256_of(&b"a program"[..]).unwrap_or_default();
    let pin = Pin {
        version: "0.21.1".into(),
        url: String::new(),
        size,
        sha256,
    };
    let tool = Tool::at(&data, program, pin);
    let spawner = Arc::new(FakeSpawner::new());
    let log = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&log);
    let core = Arc::new(Legendary::new(
        &data,
        tool,
        Arc::clone(&spawner) as Arc<dyn Spawner>,
        Box::new(move |line| {
            sink.lock()
                .unwrap_or_else(|p| p.into_inner())
                .push(line.to_owned())
        }),
    ));
    World {
        _dir: dir,
        data,
        spawner,
        core,
        log,
    }
}

/// The code Asobia's sign-in window would catch: the fake window's, which the fake
/// legendary takes.
fn fake_code(_stop: &dyn Fn() -> bool) -> Result<Code, CodeError> {
    Ok(asobia_signin::fake::fake_code())
}

fn sign_in(w: &World) -> SignedIn {
    w.core
        .sign_in(None, &fake_code, &|_| {}, &|| false)
        .unwrap_or_else(|e| panic!("{e:?}"))
}

#[derive(Default)]
struct Ctl {
    progress: Mutex<Vec<(u64, Option<u64>)>>,
    stop: AtomicBool,
}

impl Control for Ctl {
    fn progress(&self, done: u64, total: Option<u64>) {
        self.progress
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((done, total));
    }
    fn stop(&self) -> Option<Stop> {
        self.stop.load(Ordering::Acquire).then_some(Stop::Pause)
    }
}

fn engine(w: &World, online: Arc<AtomicBool>) -> LegendaryEngine {
    let base = BasePath::new(&w.data.join("Games")).unwrap_or_else(|| panic!("a plain folder"));
    LegendaryEngine::new(
        Arc::clone(&w.core),
        Some(base),
        Arc::new(move || online.load(Ordering::Acquire)),
    )
}

fn work(app: &str, verb: Verb) -> Work {
    Work {
        job: asobia_install::JobId("job".into()),
        target: Target {
            provider: "epic".into(),
            external_id: app.into(),
        },
        verb,
        resume_from: 0,
    }
}

const MIB: u64 = 1024 * 1024;

#[test]
fn a_sign_in_gets_the_code_then_signs_in_with_it_and_reads_the_name_and_the_games() {
    let w = world();
    let steps = Mutex::new(Vec::new());
    let signed = w
        .core
        .sign_in(
            None,
            &fake_code,
            &|s| steps.lock().unwrap_or_else(|p| p.into_inner()).push(s),
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(
        *steps.lock().unwrap_or_else(|p| p.into_inner()),
        [SignInStep::Waiting, SignInStep::Reading]
    );
    assert_eq!(signed.name.as_deref(), Some(fake::DEFAULT_NAME));
    assert_eq!(signed.games, Some(3));
    assert!(!signed.already);
    assert!(w.core.accounts().signed_in(&signed.key));
    assert_eq!(w.core.accounts().list().len(), 1);
    // auth --code, then status offline, then list.
    let calls = w.spawner.calls();
    let args: Vec<Vec<String>> = calls
        .iter()
        .map(|c| {
            c.args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .collect();
    assert_eq!(
        args,
        [
            vec!["auth", "--code", asobia_signin::fake::FAKE_CODE],
            vec!["status", "--offline", "--json"],
            vec!["list", "--json"]
        ]
    );
    // Every run in the account's own folder, with the environment Asobia sets.
    let folder = w.core.accounts().folder(&signed.key);
    for call in &calls {
        let get = |k: &str| {
            call.env
                .iter()
                .find(|(n, _)| n == k)
                .map(|(_, v)| v.clone())
        };
        assert_eq!(
            get("LEGENDARY_CONFIG_PATH"),
            Some(Some(folder.clone().into_os_string()))
        );
        assert_eq!(get("XDG_CONFIG_HOME"), Some(None));
        assert_eq!(get("PYTHONIOENCODING"), Some(Some("utf-8".into())));
        assert_eq!(call.current_dir.as_deref(), Some(folder.as_path()));
    }
    // The log: command, code, time. No name, no token.
    let log = w.log.lock().unwrap_or_else(|p| p.into_inner()).join("\n");
    assert!(log.contains("legendary: sign-in ended 0 in"), "{log}");
    for never in [
        fake::DEFAULT_NAME,
        "eg1~",
        asobia_signin::fake::FAKE_CODE,
        "0123456789abcdef",
    ] {
        assert!(!log.contains(never), "{log}");
    }
}

#[test]
fn the_lines_legendary_prints_while_it_signs_in_never_show_the_code() {
    let w = world();
    let lines = Mutex::new(Vec::new());
    let mut seen = |line: &str| {
        lines
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(line.to_owned())
    };
    let key = AccountKey::random();
    w.core
        .accounts()
        .prepare_new(&key)
        .unwrap_or_else(|e| panic!("{e}"));
    w.core
        .accounts()
        .put(crate::accounts::Account {
            key: key.clone(),
            name: None,
            games: None,
            apps: Arc::default(),
            added: 0,
        })
        .unwrap_or_else(|e| panic!("{e}"));
    let ran = w
        .core
        .run(
            Some(&key),
            &crate::command::Command::SignInCode {
                code: asobia_signin::fake::fake_code(),
            },
            &mut seen,
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
    let lines = lines.lock().unwrap_or_else(|p| p.into_inner()).join(
        "
",
    );
    // The fake prints the code it got; the scrubber hid it before anyone saw the line.
    assert!(lines.contains("authorization code"), "{lines}");
    assert!(!lines.contains(asobia_signin::fake::FAKE_CODE), "{lines}");
    assert!(
        !ran.tail
            .join(
                "
"
            )
            .contains(asobia_signin::fake::FAKE_CODE)
    );
}

#[test]
fn a_code_legendary_refuses_signs_nobody_in() {
    let w = world();
    let refused = |_: &dyn Fn() -> bool| {
        Code::new(asobia_signin::EPIC.code, "0123456789abcdef0123456789abcdef")
            .ok_or(CodeError::Failed)
    };
    assert_eq!(
        w.core.sign_in(None, &refused, &|_| {}, &|| false).err(),
        Some(SignInError::Failed)
    );
    assert!(w.core.accounts().list().is_empty());
}

#[test]
fn no_code_means_no_run_of_legendary() {
    for (error, want) in [
        (CodeError::Cancelled, SignInError::Cancelled),
        (CodeError::Unavailable, SignInError::CodeUnavailable),
        (CodeError::TimedOut, SignInError::TimedOut),
        (CodeError::Failed, SignInError::Failed),
    ] {
        let w = world();
        let steps = Mutex::new(Vec::new());
        let none = |_: &dyn Fn() -> bool| Err(error);
        assert_eq!(
            w.core
                .sign_in(
                    None,
                    &none,
                    &|s| steps.lock().unwrap_or_else(|p| p.into_inner()).push(s),
                    &|| false
                )
                .err(),
            Some(want)
        );
        assert_eq!(
            *steps.lock().unwrap_or_else(|p| p.into_inner()),
            [SignInStep::Waiting]
        );
        assert!(w.spawner.calls().is_empty(), "{error:?}");
        assert!(w.core.accounts().list().is_empty());
        let folders = std::fs::read_dir(w.data.join("epic"))
            .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
            .unwrap_or(0);
        assert_eq!(folders, 0, "no folder of a sign-in without a code stays");
    }
}

#[test]
fn a_sign_in_that_fails_or_is_cancelled_leaves_nothing() {
    for (scenario, want) in [
        ("auth=fail", SignInError::Failed),
        ("auth=offline", SignInError::Unreachable),
    ] {
        let w = world();
        w.spawner.steer_all(&[scenario]);
        assert_eq!(
            w.core.sign_in(None, &fake_code, &|_| {}, &|| false).err(),
            Some(want),
            "{scenario}"
        );
        assert!(w.core.accounts().list().is_empty());
        let folders = std::fs::read_dir(w.data.join("epic"))
            .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
            .unwrap_or(0);
        assert_eq!(folders, 0, "no folder of a failed sign-in stays");
    }
    let w = world();
    w.spawner.steer_all(&["auth=hang"]);
    let stop = AtomicBool::new(false);
    let result = std::thread::scope(|s| {
        let run = s.spawn(|| {
            w.core
                .sign_in(None, &fake_code, &|_| {}, &|| stop.load(Ordering::Acquire))
        });
        std::thread::sleep(Duration::from_millis(150));
        stop.store(true, Ordering::Release);
        run.join().unwrap_or(Err(SignInError::Failed))
    });
    assert_eq!(result.err(), Some(SignInError::Cancelled));
    assert!(w.core.accounts().list().is_empty());
}

#[test]
fn the_same_account_twice_stays_one_and_two_accounts_are_two() {
    let w = world();
    let first = sign_in(&w);
    let again = sign_in(&w);
    assert!(again.already);
    assert_eq!(again.key, first.key);
    assert_eq!(w.core.accounts().list().len(), 1);
    w.spawner.steer_all(&["name=Second Player"]);
    let second = sign_in(&w);
    assert!(!second.already);
    assert_ne!(second.key, first.key);
    assert_eq!(w.core.accounts().signed_in_keys(), [first.key, second.key]);
}

#[test]
fn a_sign_out_forgets_the_tokens_and_keeps_an_account_with_games() {
    let w = world();
    let plain = sign_in(&w);
    w.core
        .sign_out(&plain.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(w.core.accounts().list().is_empty());
    assert!(!w.core.accounts().folder(&plain.key).exists());

    let with_games = sign_in(&w);
    let online = Arc::new(AtomicBool::new(true));
    let e = engine(&w, online);
    assert_eq!(
        e.run(&work("Sugar", Verb::Install), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    w.core
        .sign_out(&with_games.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(!w.core.accounts().signed_in(&with_games.key));
    assert_eq!(
        w.core.accounts().list().len(),
        1,
        "it keeps its game's owner"
    );
    assert_eq!(
        w.core.sign_out(&AccountKey::random(), false),
        Err(SignOutError::Unknown)
    );
}

#[test]
fn an_install_reports_bytes_and_records_its_owner_and_components() {
    let w = world();
    let online = Arc::new(AtomicBool::new(true));
    let e = engine(&w, Arc::clone(&online));
    let target = work("Sugar", Verb::Install).target;
    assert!(e.stores().is_empty(), "no Download before a sign-in");
    assert!(!e.can(&target, Verb::Install));
    let signed = sign_in(&w);
    assert_eq!(e.stores(), ["epic"]);
    assert!(e.can(&target, Verb::Install));
    assert!(!e.can(&target, Verb::Uninstall), "nobody installed it yet");
    let bad = Target {
        provider: "epic".into(),
        external_id: "-y".into(),
    };
    assert!(!e.can(&bad, Verb::Install));
    assert!(!e.can(
        &Target {
            provider: "steam".into(),
            ..target.clone()
        },
        Verb::Install
    ));

    let ctl = Ctl::default();
    assert_eq!(
        e.run(&work("Sugar", Verb::Install), &ctl),
        Ok(RunEnd::Finished)
    );
    let progress = ctl
        .progress
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    assert!(
        progress.contains(&(64 * MIB, Some(64 * MIB))),
        "{progress:?}"
    );
    assert!(
        progress.windows(2).all(|p| p[0].0 <= p[1].0),
        "{progress:?}"
    );
    let sugar = AppName::new("Sugar").unwrap_or_else(|| panic!("plain"));
    assert_eq!(w.core.accounts().owner_of(&sugar), Some(signed.key.clone()));
    assert!(e.can(&target, Verb::Uninstall));
    let components = w.core.prerequisites(&sugar);
    assert_eq!(components.len(), 1);
    assert_eq!(components[0].name, "Fake Runtime 2026");
    // The install's arguments: the closed table's.
    let install = w
        .spawner
        .calls()
        .into_iter()
        .find(|c| c.args.iter().any(|a| a == "install"));
    let args: Vec<String> = install
        .map(|c| {
            c.args
                .iter()
                .map(|a| a.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(args[..3], ["-y", "install", "Sugar"]);
    assert!(args.iter().any(|a| a.starts_with("--base-path=")));
    // Then it goes.
    assert_eq!(
        e.run(&work("Sugar", Verb::Uninstall), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    assert_eq!(w.core.accounts().owner_of(&sugar), None);
    assert!(w.core.prerequisites(&sugar).is_empty());
}

#[test]
fn an_install_tries_each_account_until_one_owns_the_game() {
    let w = world();
    let first = sign_in(&w);
    w.spawner.steer_all(&["name=Second Player"]);
    let second = sign_in(&w);
    steer(
        &w.core.accounts().folder(&first.key),
        &["install=not_owned"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    assert_eq!(
        e.run(&work("Kinglet", Verb::Install), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    let kinglet = AppName::new("Kinglet").unwrap_or_else(|| panic!("plain"));
    assert_eq!(
        w.core.accounts().owner_of(&kinglet),
        Some(second.key.clone())
    );
    // Nobody owns it: not_owned.
    steer(
        &w.core.accounts().folder(&second.key),
        &["install=not_owned"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let failure = e.run(&work("Other", Verb::Install), &Ctl::default()).err();
    assert_eq!(failure.map(|f| f.kind), Some(kinds::NOT_OWNED.to_owned()));
}

#[test]
fn each_failure_has_its_kind() {
    let cases = [
        ("install=no_space", kinds::NO_SPACE, false),
        ("install=offline", kinds::UNREACHABLE, true),
        ("install=signed_out", kinds::SIGNED_OUT, false),
        ("install=crash", kinds::FAILED, true),
    ];
    for (scenario, kind, retryable) in cases {
        let w = world();
        let signed = sign_in(&w);
        steer(&w.core.accounts().folder(&signed.key), &[scenario])
            .unwrap_or_else(|e| panic!("{e}"));
        let e = engine(&w, Arc::new(AtomicBool::new(true)));
        let failure = e
            .run(&work("Sugar", Verb::Install), &Ctl::default())
            .err()
            .unwrap_or_else(|| panic!("{scenario} must fail"));
        assert_eq!(
            (failure.kind.as_str(), failure.retryable),
            (kind, retryable),
            "{scenario}"
        );
    }
}

#[test]
fn a_stop_ends_the_run_and_the_network_switch_is_respected() {
    let w = world();
    let signed = sign_in(&w);
    steer(&w.core.accounts().folder(&signed.key), &["install=hang"])
        .unwrap_or_else(|e| panic!("{e}"));
    let online = Arc::new(AtomicBool::new(true));
    let e = engine(&w, Arc::clone(&online));
    let ctl = Ctl::default();
    let ended = std::thread::scope(|s| {
        let run = s.spawn(|| e.run(&work("Sugar", Verb::Install), &ctl));
        std::thread::sleep(Duration::from_millis(200));
        ctl.stop.store(true, Ordering::Release);
        run.join()
            .unwrap_or(Err(asobia_install::Failure::new("x", false)))
    });
    assert_eq!(ended, Ok(RunEnd::Stopped));
    assert!(!w.core.is_busy(&signed.key), "the account is free again");

    // Switched off mid-run: a failure that may be retried.
    let ctl = Ctl::default();
    let ended = std::thread::scope(|s| {
        let run = s.spawn(|| e.run(&work("Sugar", Verb::Install), &ctl));
        std::thread::sleep(Duration::from_millis(200));
        online.store(false, Ordering::Release);
        run.join()
            .unwrap_or(Err(asobia_install::Failure::new("x", false)))
    });
    let failure = ended
        .err()
        .unwrap_or_else(|| asobia_install::Failure::new("none", false));
    assert_eq!(
        (failure.kind.as_str(), failure.retryable),
        (kinds::NETWORK_OFF, true)
    );
    // Off: nothing online starts at all.
    let before = w.spawner.calls().len();
    let failure = e.run(&work("Sugar", Verb::Install), &Ctl::default()).err();
    assert_eq!(failure.map(|f| f.kind), Some(kinds::NETWORK_OFF.to_owned()));
    assert_eq!(w.spawner.calls().len(), before);
}

#[test]
fn a_busy_account_cannot_sign_out() {
    let w = world();
    let signed = sign_in(&w);
    steer(&w.core.accounts().folder(&signed.key), &["install=hang"])
        .unwrap_or_else(|e| panic!("{e}"));
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    let ctl = Ctl::default();
    std::thread::scope(|s| {
        let run = s.spawn(|| e.run(&work("Sugar", Verb::Install), &ctl));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(w.core.sign_out(&signed.key, false), Err(SignOutError::Busy));
        ctl.stop.store(true, Ordering::Release);
        let _ = run.join();
    });
    assert_eq!(w.core.sign_out(&signed.key, false), Ok(()));
}

#[test]
fn tokens_in_legendarys_output_never_reach_the_progress_or_the_log() {
    let w = world();
    let signed = sign_in(&w);
    steer(&w.core.accounts().folder(&signed.key), &["tokens=yes"])
        .unwrap_or_else(|e| panic!("{e}"));
    let mut lines = Vec::new();
    let ran = w
        .core
        .run(
            Some(&signed.key),
            &command::Command::Install {
                app: AppName::new("Sugar").unwrap_or_else(|| panic!("plain")),
                base: BasePath::new(&w.data.join("Games")).unwrap_or_else(|| panic!("plain")),
            },
            &mut |l| lines.push(l.to_owned()),
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
    let all = format!(
        "{}\n{}\n{}",
        lines.join("\n"),
        ran.tail.join("\n"),
        ran.stdout
    );
    for secret in [
        "leaked-token-value",
        "leaked-code",
        "leaked-access",
        "leaked-refresh",
    ] {
        assert!(!all.contains(secret), "{secret} in {all}");
    }
    let log = w.log.lock().unwrap_or_else(|p| p.into_inner()).join("\n");
    assert!(!log.contains("leaked"), "{log}");
    assert!(log.lines().all(|l| l.starts_with("legendary: ")), "{log}");
}

#[test]
fn a_launch_plan_keeps_its_code_for_the_parser_only() {
    let w = world();
    let signed = sign_in(&w);
    let ran = w
        .core
        .run(
            Some(&signed.key),
            &command::Command::LaunchPlan {
                app: AppName::new("Sugar").unwrap_or_else(|| panic!("plain")),
                offline: false,
            },
            &mut |_| {},
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
    let plan = output::launch_plan(&ran.stdout).unwrap_or_default();
    assert!(
        plan.args
            .iter()
            .any(|a| a == "-AUTH_PASSWORD=fake-exchange-code")
    );
    let log = w.log.lock().unwrap_or_else(|p| p.into_inner()).join("\n");
    assert!(!log.contains("fake-exchange-code"));
}

#[test]
fn a_program_that_is_not_the_pinned_one_never_runs() {
    let w = world();
    std::fs::write(w.data.join("legendary.exe"), b"another program")
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(w.core.tool().state(), ToolState::Bad);
    assert_eq!(
        w.core.sign_in(None, &fake_code, &|_| {}, &|| false).err(),
        Some(SignInError::Tool(ToolError::Bad))
    );
    assert!(w.spawner.calls().is_empty());
}

/// Asobia never opens legendary's token file: it only looks whether it is there, deletes
/// it, and moves it whole to another account's folder (a new sign-in of an account that
/// is there already). Outside the fake and the tests, the file's name appears only as
/// the constant, and the constant only next to `is_file`, `remove_file` and `rename`.
#[test]
fn no_code_reads_the_token_file() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut uses = 0;
    for entry in std::fs::read_dir(&src).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if matches!(name.as_str(), "fake.rs" | "tests.rs") || !name.ends_with(".rs") {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap_or_default();
        let code = text.split("#[cfg(test)]").next().unwrap_or_default();
        for line in code.lines() {
            let trimmed = line.trim_start();
            if trimmed.starts_with("//") {
                continue;
            }
            if line.contains("user.json") {
                assert!(
                    line.contains("pub const CREDENTIALS_FILE"),
                    "{name}: {line}"
                );
            }
            if line.contains("CREDENTIALS_FILE") && !line.contains("pub const") {
                uses += 1;
                assert!(
                    line.contains(".is_file()")
                        || line.contains("remove_file")
                        || line.contains("std::fs::rename("),
                    "{name}: {line}"
                );
            }
        }
    }
    assert_eq!(uses, 3);
}

// ----- after the review of the legendary runner (12.12.2026) ----------------------------

fn first_install(e: &LegendaryEngine) {
    assert_eq!(
        e.run(&work("Sugar", Verb::Install), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
}

/// A repair checks every file first, printing a line per file on the standard output and
/// nothing else: a large game (here 20 000 files, over a megabyte of those lines) still
/// ends well. Before, the lines counted against a cap of 1 MiB and the job failed.
#[test]
fn a_repair_of_a_large_game_ends_well() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    steer(&w.core.accounts().folder(&signed.key), &["files=20000"])
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        e.run(&work("Sugar", Verb::Repair), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
}

/// Going on after a pause, legendary counts only what is left: the bar goes on from where
/// it was, not back to nothing.
#[test]
fn a_download_that_goes_on_keeps_its_bytes() {
    let w = world();
    let signed = sign_in(&w);
    steer(&w.core.accounts().folder(&signed.key), &["resume=yes"])
        .unwrap_or_else(|e| panic!("{e}"));
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    let ctl = Ctl::default();
    let mut again = work("Sugar", Verb::Install);
    again.resume_from = 32 * MIB;
    assert_eq!(e.run(&again, &ctl), Ok(RunEnd::Finished));
    let progress = ctl
        .progress
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone();
    assert!(
        progress.iter().all(|(done, _)| *done >= 32 * MIB),
        "{progress:?}"
    );
    assert_eq!(progress.last(), Some(&(96 * MIB, Some(96 * MIB))));
}

/// legendary forgets a game whose files it could not all delete and ends well: that is
/// not a success.
#[test]
fn an_uninstall_that_left_files_says_so() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    steer(
        &w.core.accounts().folder(&signed.key),
        &["uninstall=files_left"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let failure = e
        .run(&work("Sugar", Verb::Uninstall), &Ctl::default())
        .err();
    assert_eq!(
        failure.map(|f| (f.kind, f.retryable)),
        Some((kinds::FILES_LEFT.to_owned(), false))
    );
}

/// The oldest account's sign-in expired (legendary deletes it), the next one owns the
/// game: the install goes through the next one, and the window hears that an account
/// changed. Before, the first account's failure ended the job.
#[test]
fn an_expired_account_gives_way_to_the_next_and_the_window_hears_of_it() {
    let w = world();
    let first = sign_in(&w);
    w.spawner.steer_all(&["name=Second Player"]);
    let second = sign_in(&w);
    steer(&w.core.accounts().folder(&first.key), &["install=expired"])
        .unwrap_or_else(|e| panic!("{e}"));
    let heard = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&heard);
    w.core.set_on_change(Box::new(move |sign_ins| {
        sink.lock()
            .unwrap_or_else(|p| p.into_inner())
            .push(sign_ins);
    }));
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    assert_eq!(
        e.run(&work("Kinglet", Verb::Install), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    let kinglet = AppName::new("Kinglet").unwrap_or_else(|| panic!("plain"));
    assert_eq!(w.core.accounts().owner_of(&kinglet), Some(second.key));
    assert!(!w.core.accounts().signed_in(&first.key));
    let heard = heard.lock().unwrap_or_else(|p| p.into_inner()).clone();
    // The first: signed out (which stores get Download changed); the second: a game more.
    assert_eq!(heard, [true, false]);

    // Only signed-out accounts left that might own it: signed_out, not not_owned.
    let w = world();
    let only = sign_in(&w);
    steer(&w.core.accounts().folder(&only.key), &["install=expired"])
        .unwrap_or_else(|e| panic!("{e}"));
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    let failure = e.run(&work("Sugar", Verb::Install), &Ctl::default()).err();
    assert_eq!(failure.map(|f| f.kind), Some(kinds::SIGNED_OUT.to_owned()));
}

/// A sign-in again holds its account: an install that comes meanwhile does not run in the
/// same folder (it would share legendary's files with the sign-in), and the account cannot
/// be signed out. Before, nothing held an account but its runs, marked a moment late.
#[test]
fn a_held_account_runs_nothing_else() {
    let w = world();
    // A sign-in again needs an account that stays signed out: one with a game.
    let kept = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    w.core
        .sign_out(&kept.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    steer(&w.core.accounts().folder(&kept.key), &["auth=hang"]).unwrap_or_else(|e| panic!("{e}"));
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        let signing = s.spawn(|| {
            w.core.sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| {
                stop.load(Ordering::Acquire)
            })
        });
        std::thread::sleep(Duration::from_millis(200));
        assert!(w.core.is_busy(&kept.key));
        let before = w.spawner.calls().len();
        let ran = w.core.run(
            Some(&kept.key),
            &command::Command::Uninstall {
                app: AppName::new("Sugar").unwrap_or_else(|| panic!("plain")),
            },
            &mut |_| {},
            &|| false,
        );
        assert_eq!(ran.err(), Some(session::RunFailed::Unavailable));
        assert_eq!(w.spawner.calls().len(), before, "nothing started");
        assert_eq!(w.core.sign_out(&kept.key, false), Err(SignOutError::Busy));
        stop.store(true, Ordering::Release);
        assert_eq!(
            signing.join().ok().and_then(Result::err),
            Some(SignInError::Cancelled)
        );
    });
    assert!(!w.core.is_busy(&kept.key));
    // An account that left the list runs nothing (its folder is not made again).
    let gone = AccountKey::random();
    assert_eq!(
        w.core
            .run(Some(&gone), &command::Command::Status, &mut |_| {}, &|| {
                false
            })
            .err(),
        Some(session::RunFailed::Unavailable)
    );
    assert!(!w.core.accounts().folder(&gone).exists());
}

/// A list of installed games that cannot be read (cut short) is not "no games": the
/// account stays on sign-out, with its folder. Before, the folder went, and with it
/// legendary's only record of games still on the disk.
#[test]
fn a_sign_out_keeps_an_account_whose_games_cannot_be_read() {
    let w = world();
    let signed = sign_in(&w);
    let folder = w.core.accounts().folder(&signed.key);
    std::fs::write(folder.join("installed.json"), br#"{"Sugar": {"title"#)
        .unwrap_or_else(|e| panic!("{e}"));
    w.core
        .sign_out(&signed.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(w.core.accounts().list().len(), 1);
    assert!(folder.join("installed.json").is_file());
}

/// Signing in "again" as another Epic account is refused, and that sign-in forgotten: the
/// row keeps its name and its games. Before, the row took the other account's sign-in.
#[test]
fn a_sign_in_again_as_another_account_is_refused() {
    let w = world();
    let kept = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    w.core
        .sign_out(&kept.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    steer(&w.core.accounts().folder(&kept.key), &["name=Someone Else"])
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(
        w.core
            .sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| false)
            .err(),
        Some(SignInError::OtherAccount)
    );
    assert!(!w.core.accounts().signed_in(&kept.key));
    let row = w.core.accounts().get(&kept.key);
    assert_eq!(
        row.and_then(|a| a.name).as_deref(),
        Some(fake::DEFAULT_NAME)
    );
    // The same account: welcome back.
    std::fs::write(
        w.core.accounts().folder(&kept.key).join("fake-scenario"),
        b"",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let back = w
        .core
        .sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert_eq!(back.key, kept.key);
    assert!(w.core.accounts().signed_in(&kept.key));
}

/// Add, then signing in as an account that is in the list signed out (it kept its games):
/// the sign-in moves to that row. Before, a second row of the same name came, and the old
/// one, signed out, kept the games.
#[test]
fn a_new_sign_in_of_a_signed_out_account_returns_to_its_row() {
    let w = world();
    let kept = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    w.core
        .sign_out(&kept.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let back = sign_in(&w);
    assert!(back.already);
    assert_eq!(back.key, kept.key);
    assert_eq!(back.installed, 1);
    assert_eq!(w.core.accounts().list().len(), 1);
    assert!(w.core.accounts().signed_in(&kept.key));
    let folders = std::fs::read_dir(w.data.join("epic"))
        .map(|d| d.flatten().filter(|e| e.path().is_dir()).count())
        .unwrap_or(0);
    assert_eq!(folders, 1, "the new folder went");
}

/// Cancelled once the code came (legendary signs in, then the name and the games are
/// read): cancelled, nothing kept. And the player closing Asobia's sign-in window is a
/// cancel too, not a failure.
#[test]
fn a_cancel_while_reading_and_a_closed_window_are_cancels() {
    let w = world();
    let reading = AtomicBool::new(false);
    let result = w.core.sign_in(
        None,
        &fake_code,
        &|step| {
            if step == SignInStep::Reading {
                reading.store(true, Ordering::Release);
            }
        },
        &|| reading.load(Ordering::Acquire),
    );
    assert_eq!(result.err(), Some(SignInError::Cancelled));
    assert!(w.core.accounts().list().is_empty());

    let w = world();
    let closed = |_: &dyn Fn() -> bool| Err(CodeError::Cancelled);
    assert_eq!(
        w.core.sign_in(None, &closed, &|_| {}, &|| false).err(),
        Some(SignInError::Cancelled)
    );
    assert!(w.core.accounts().list().is_empty());
}

// ----- after the red team of the Epic library (12.12.2026) ------------------------------

/// A sign-in again of a row that is signed in is refused before anything runs, and the
/// row's own sign-in stays: every run of it goes as its own account. Before, `auth` over a
/// stale token file let another account in, the refusal kept that account's tokens, and
/// the row ran as the other account.
#[test]
fn rt_other_account_refused_but_its_tokens_stay_in_a_signed_in_row() {
    let w = world();
    let kept = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    assert!(w.core.accounts().signed_in(&kept.key));
    steer(&w.core.accounts().folder(&kept.key), &["name=Someone Else"])
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(
        w.core
            .sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| false)
            .is_err()
    );
    let ran = w
        .core
        .run(
            Some(&kept.key),
            &command::Command::Status,
            &mut |_| {},
            &|| false,
        )
        .unwrap_or_else(|e| panic!("{e:?}"));
    let holder = output::status(&ran.stdout).and_then(|s| s.name);
    assert_eq!(holder.as_deref(), Some(fake::DEFAULT_NAME));
}

struct NoStatus(Arc<FakeSpawner>);

impl Spawner for NoStatus {
    fn spawn(&self, call: &Call) -> std::io::Result<Spawned> {
        if call.args.first().is_some_and(|a| a == "status") {
            return Err(std::io::Error::other("no"));
        }
        self.0.spawn(call)
    }
}

/// The other-account check fails closed: a sign-in again whose name cannot be read is not
/// kept. Before, no name skipped the check and another account took the row.
#[test]
fn rt_other_account_is_taken_when_status_gives_no_name() {
    let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
    let data = dir.path().to_path_buf();
    let program = data.join("legendary.exe");
    std::fs::write(&program, b"a program").unwrap_or_else(|e| panic!("{e}"));
    let (sha256, size) = sha256_of(&b"a program"[..]).unwrap_or_default();
    let pin = || Pin {
        version: "0.21.1".into(),
        url: String::new(),
        size,
        sha256: sha256.clone(),
    };
    let fake = Arc::new(FakeSpawner::new());
    let good = Legendary::new(
        &data,
        Tool::at(&data, program.clone(), pin()),
        Arc::clone(&fake) as Arc<dyn Spawner>,
        Box::new(|_| {}),
    );
    let kept = good
        .sign_in(None, &fake_code, &|_| {}, &|| false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    let folder = good.accounts().folder(&kept.key);
    std::fs::write(folder.join("installed.json"), br#"{"Sugar": {}}"#)
        .unwrap_or_else(|e| panic!("{e}"));
    good.sign_out(&kept.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    drop(good);
    steer(&folder, &["name=Someone Else"]).unwrap_or_else(|e| panic!("{e}"));
    let core = Legendary::new(
        &data,
        Tool::at(&data, program, pin()),
        Arc::new(NoStatus(Arc::clone(&fake))),
        Box::new(|_| {}),
    );
    let result = core.sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| false);
    // The fake's own file in a temporary folder, never a real one.
    let text = std::fs::read_to_string(folder.join("user.json")).unwrap_or_default();
    assert!(result.is_err() || !text.contains("Someone Else"));
    assert!(!core.accounts().signed_in(&kept.key), "{result:?}");
}

/// The same account under a new display name signs in again to its row: it still owns
/// every game the row installed. Before, a renamed account was refused for ever.
#[test]
fn rt_a_renamed_account_cannot_sign_in_again() {
    let w = world();
    let kept = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    w.core
        .sign_out(&kept.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    steer(
        &w.core.accounts().folder(&kept.key),
        &["name=Fake Player 2", "owns=Sugar"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let back = w
        .core
        .sign_in(Some(&kept.key), &fake_code, &|_| {}, &|| false);
    assert!(back.is_ok(), "{back:?}");
    assert_eq!(
        w.core
            .accounts()
            .get(&kept.key)
            .and_then(|a| a.name)
            .as_deref(),
        Some("Fake Player 2")
    );
}

/// A list of games whose text holds a secret word before an escaped quote stays JSON
/// after the scrubber. Before, it broke, and the account lost its count of games.
#[test]
fn rt_scrubbed_list_is_no_longer_json() {
    let answer = r#"[{"app_name": "A", "metadata": {"description": "Redeem the code: \"ABC\" in the menu"}}, {"app_name": "B"}]"#;
    assert_eq!(output::games_listed(answer), Some(2));
    let scrubbed = scrub::scrub(answer);
    assert_eq!(output::games_listed(&scrubbed), Some(2), "{scrubbed}");
}

/// What names the account goes too: a quoted name after "logged in as", a display name
/// with a space, the rest of a token after an escaped quote, cookies, a user's folder.
#[test]
fn rt_scrubber_lets_names_and_paths_through() {
    for (line, secret) in [
        (
            "[cli] INFO: Successfully logged in as \"Some Player\" via WebView",
            "Some Player",
        ),
        ("displayName: Some Player", "Player"),
        (r#"{"access_token": "abc\"REST-OF-TOKEN"}"#, "REST-OF-TOKEN"),
        (
            "Cookie: EPIC_SSO=abcdef123; EPIC_BEARER_TOKEN=xyz987",
            "abcdef123",
        ),
    ] {
        let out = scrub::scrub(line);
        assert!(!out.contains(secret), "{line} -> {out}");
    }
    // A user's folder (the paths made from pieces: none stands in the code).
    let bs = '\\';
    for path in [
        format!("C:{bs}{}{bs}RealName{bs}Games{bs}X", "Users"),
        format!(
            "{{\"p\": \"C:{bs}{bs}{}{bs}{bs}RealName{bs}{bs}X\"}}",
            "Users"
        ),
        format!("/{}/RealName/Games", "home"),
    ] {
        let out = scrub::scrub(&format!("[cli] INFO: Install path: {path}"));
        assert!(!out.contains("RealName"), "{path} -> {out}");
    }
}

/// An uninstall that goes on after a restart, when legendary already forgot the game (the
/// first run ended, the daemon never heard it): the goal is reached. Before, it ended
/// `install.signed_out` and the owner stayed.
#[test]
fn rt_an_uninstall_that_goes_on_after_legendary_forgot_the_game_ends_well() {
    let w = world();
    let _signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    assert_eq!(
        e.run(&work("Sugar", Verb::Uninstall), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    let again = e.run(&work("Sugar", Verb::Uninstall), &Ctl::default());
    assert_eq!(again.map_err(|f| f.kind), Ok(RunEnd::Finished));
    // An update or a check of its files says it is not there, never "signed out".
    for verb in [Verb::Update, Verb::Repair] {
        let failure = e.run(&work("Sugar", verb), &Ctl::default()).err();
        assert_eq!(
            failure.map(|f| f.kind),
            Some(kinds::NOT_INSTALLED.to_owned()),
            "{verb:?}"
        );
    }
}

/// Files left by an uninstall: legendary forgot the game, so the failure says the engine
/// no longer has it (the queue forgets the owner) and names the folder that stayed.
#[test]
fn rt_after_files_left_the_engine_no_longer_has_the_game() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    let target = work("Sugar", Verb::Uninstall).target;
    let folder = e.folder(&target);
    assert_eq!(folder, Some(w.data.join("Games").join("Sugar")));
    steer(
        &w.core.accounts().folder(&signed.key),
        &["uninstall=files_left"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let failure = e
        .run(&work("Sugar", Verb::Uninstall), &Ctl::default())
        .err()
        .unwrap_or_else(|| panic!("files left is no success"));
    assert_eq!(failure.kind, kinds::FILES_LEFT);
    assert!(failure.gone, "the engine no longer has it");
    assert_eq!(
        failure.folder.map(std::path::PathBuf::from),
        folder,
        "the window names the folder"
    );
    assert!(!e.can(&target, Verb::Uninstall));
}

/// A new sign-in whose name cannot be read is not kept either: the dedupe of "the same
/// account twice" needs it.
#[test]
fn a_new_sign_in_without_a_name_is_not_kept() {
    let w = world();
    let program = w
        .core
        .tool()
        .program()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let pin = w
        .core
        .tool()
        .pin()
        .cloned()
        .unwrap_or_else(|| panic!("pinned"));
    let core = Legendary::new(
        &w.data,
        Tool::at(&w.data, program, pin),
        Arc::new(NoStatus(Arc::clone(&w.spawner))),
        Box::new(|_| {}),
    );
    assert_eq!(
        core.sign_in(None, &fake_code, &|_| {}, &|| false).err(),
        Some(SignInError::Failed)
    );
    assert!(core.accounts().list().is_empty());
}

/// Every run has a TEMP of its own, and it is gone when the run ended, however it ended
/// (what PyInstaller unpacked, and anything else of the run's).
#[test]
fn a_runs_own_temp_goes_with_it() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    steer(&w.core.accounts().folder(&signed.key), &["install=hang"])
        .unwrap_or_else(|e| panic!("{e}"));
    let ctl = Ctl::default();
    ctl.stop.store(true, Ordering::Release);
    assert_eq!(
        e.run(&work("Sugar", Verb::Update), &ctl),
        Ok(RunEnd::Stopped)
    );
    let temps: Vec<std::path::PathBuf> = w
        .spawner
        .calls()
        .iter()
        .filter_map(|c| {
            c.env
                .iter()
                .find(|(k, _)| k == "TEMP")
                .and_then(|(_, v)| v.clone())
                .map(std::path::PathBuf::from)
        })
        .collect();
    assert!(temps.len() >= 4, "{}", temps.len());
    let mut distinct = temps.clone();
    distinct.dedup();
    assert_eq!(distinct.len(), temps.len(), "one TEMP per run");
    assert!(temps.iter().all(|t| !t.exists()), "every run's TEMP went");
}

// ----- after the second look at the Epic installs (12.12.2026) ---------------------------

/// The player removed the game, then signed out of the last account (it goes, its games
/// are gone). An uninstall that goes on after a restart (its end was never heard) has no
/// account to read: none can hold the game, so it finished. Before, "no account" was "a
/// list that cannot be read" and the owner could never be cleared.
#[test]
fn rt2_uninstall_again_with_no_account_left_ends_well() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    assert_eq!(
        e.run(&work("Sugar", Verb::Uninstall), &Ctl::default()),
        Ok(RunEnd::Finished)
    );
    w.core
        .sign_out(&signed.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(w.core.accounts().list().is_empty());
    let target = work("Sugar", Verb::Uninstall).target;
    assert!(e.forgot(&target), "nothing can hold it");
    let again = e.run(&work("Sugar", Verb::Uninstall), &Ctl::default());
    assert_eq!(
        again.map_err(|f| (f.kind, f.retryable)),
        Ok(RunEnd::Finished)
    );
    // An update or a check of its files: not there, touching nothing.
    for verb in [Verb::Update, Verb::Repair] {
        let failure = e.run(&work("Sugar", verb), &Ctl::default()).err();
        assert_eq!(
            failure.map(|f| (f.kind, f.untouched)),
            Some((kinds::NOT_INSTALLED.to_owned(), true)),
            "{verb:?}"
        );
    }
}

/// A list of accounts that could not be read is put aside and the list starts empty, but
/// the accounts' folders stay: their lists of installed games still count. "No account"
/// is then not "gone": the uninstall may be tried again, and the engine cannot say it
/// forgot the game.
#[test]
fn rt2_folders_of_a_list_put_aside_still_hold_the_game() {
    let w = world();
    let _signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    let root = w.core.accounts().root().to_path_buf();
    std::fs::write(root.join(crate::accounts::ACCOUNTS_FILE), b"{broken")
        .unwrap_or_else(|e| panic!("{e}"));
    let reopened = crate::accounts::Accounts::open(&root);
    assert!(reopened.list().is_empty());
    assert!(
        !reopened.all_lists_readable(),
        "a folder outside the list holds a list"
    );
    // No folder of accounts at all: nothing can hold a game.
    assert!(crate::accounts::Accounts::open(&w.data.join("nowhere")).all_lists_readable());
}

/// An update that fails before legendary begins (the network switch off, the sign-in
/// gone) changed no file: its failure says so, so the game stays playable (Q9).
#[test]
fn rt2_an_update_that_fails_at_once_touched_nothing() {
    let w = world();
    let signed = sign_in(&w);
    let online = Arc::new(AtomicBool::new(true));
    let e = engine(&w, Arc::clone(&online));
    first_install(&e);
    online.store(false, Ordering::Release);
    let failure = e.run(&work("Sugar", Verb::Update), &Ctl::default()).err();
    assert_eq!(
        failure.map(|f| (f.kind, f.retryable, f.untouched)),
        Some((kinds::NETWORK_OFF.to_owned(), true, true))
    );
    online.store(true, Ordering::Release);
    steer(
        &w.core.accounts().folder(&signed.key),
        &["install=signed_out"],
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let failure = e.run(&work("Sugar", Verb::Update), &Ctl::default()).err();
    assert_eq!(
        failure.map(|f| (f.kind, f.untouched)),
        Some((kinds::SIGNED_OUT.to_owned(), true))
    );
    // A failure on the way (here the program crashing mid-download) may have changed files.
    steer(&w.core.accounts().folder(&signed.key), &["fail_late=crash"])
        .unwrap_or_else(|e| panic!("{e}"));
    let failure = e.run(&work("Sugar", Verb::Update), &Ctl::default()).err();
    assert_eq!(failure.map(|f| f.untouched), Some(false));
}

// ----- after the third look at the Epic installs (12.12.2026) ----------------------------

/// legendary's refusals (the sign-in gone, not in the list, not installed) after the same
/// run already began its work (the sizes, a progress line) may have changed files: a
/// plain failure, never "untouched", so the game waits for a check of its files. Before,
/// the kind alone made them untouched.
#[test]
fn rt3_a_refusal_after_the_work_began_is_not_untouched() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    let folder = w.core.accounts().folder(&signed.key);
    for (late, kind) in [
        ("signed_out", kinds::SIGNED_OUT),
        ("not_owned", kinds::NOT_OWNED),
        ("not_installed", kinds::FAILED),
    ] {
        steer(&folder, &[&format!("fail_late={late}")]).unwrap_or_else(|e| panic!("{e}"));
        let failure = e.run(&work("Sugar", Verb::Update), &Ctl::default()).err();
        assert_eq!(
            failure.map(|f| (f.kind, f.untouched)),
            Some((kind.to_owned(), false)),
            "{late}"
        );
    }
}

/// A run that failed before any sign of work (a real network error, not the switch; a
/// crash at once) changed no file whatever the kind: the update that fails at once leaves
/// the game playable. Before, only legendary's own refusals were untouched.
#[test]
fn rt3_a_failure_before_any_sign_of_work_is_untouched() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    let folder = w.core.accounts().folder(&signed.key);
    for (what, kind) in [("offline", kinds::UNREACHABLE), ("crash", kinds::FAILED)] {
        steer(&folder, &[&format!("install={what}")]).unwrap_or_else(|e| panic!("{e}"));
        let failure = e.run(&work("Sugar", Verb::Update), &Ctl::default()).err();
        assert_eq!(
            failure.map(|f| (f.kind, f.untouched)),
            Some((kind.to_owned(), true)),
            "{what}"
        );
    }
}

/// A listed account whose folder is gone cannot say "no games": the game's files may be
/// on the disk. The engine cannot say it forgot the game, and an uninstall is not
/// finished. Before, the missing folder read as an empty list: the owner went and no copy
/// of the saves was made. A later run makes the folder again (empty, without the mark of
/// a new sign-in): still "cannot tell".
#[test]
fn rt3_an_account_whose_folder_went_cannot_tell() {
    let w = world();
    let signed = sign_in(&w);
    let e = engine(&w, Arc::new(AtomicBool::new(true)));
    first_install(&e);
    let target = work("Sugar", Verb::Uninstall).target;
    assert!(!e.forgot(&target), "legendary still has it");
    let folder = w.core.accounts().folder(&signed.key);
    std::fs::remove_dir_all(&folder).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(w.core.accounts().installed(&signed.key), None);
    assert!(!e.forgot(&target), "a folder that went is not \"no games\"");
    let failure = e.run(&work("Sugar", Verb::Uninstall), &Ctl::default());
    assert_eq!(
        failure.map_err(|f| (f.kind, f.retryable)),
        Err((kinds::FAILED.to_owned(), true))
    );
    // A run of the account makes its folder again, empty: still "cannot tell".
    w.core
        .accounts()
        .prepare(&signed.key)
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(folder.is_dir());
    assert_eq!(w.core.accounts().installed(&signed.key), None);
    assert!(!e.forgot(&target));
    // The whole folder of the accounts gone, while accounts are listed: cannot tell.
    std::fs::remove_dir_all(w.core.accounts().root()).unwrap_or_else(|e| panic!("{e}"));
    assert!(!w.core.accounts().all_lists_readable());
    assert!(!e.forgot(&target));
}

/// A new sign-in's folder holds the mark: with no list yet, it has no games, and an
/// account without games still goes on sign-out.
#[test]
fn rt3_a_new_sign_ins_folder_has_no_games_yet() {
    let w = world();
    let signed = sign_in(&w);
    let accounts = w.core.accounts();
    assert_eq!(accounts.installed(&signed.key), Some(Vec::new()));
    assert!(accounts.all_lists_readable());
    w.core
        .sign_out(&signed.key, false)
        .unwrap_or_else(|e| panic!("{e:?}"));
    assert!(w.core.accounts().list().is_empty());
}
