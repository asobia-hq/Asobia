//! The launch pipeline end to end: the real `asobia` binary, the real file
//! system, the real process tracking, and a stub game.
//!
//! The stub game is a copy of this test binary in the sandbox's own game
//! folder, running `stub_game` below: it writes one save file and exits on
//! its own. Nothing else is ever launched (no Steam, no real game). The
//! copy matters: the folder fallback of the tracking must not see the
//! other test binaries next to this one.

#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::ffi::OsString;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use asobia_saves::GameKey;
use asobia_store::Store;

const GAME: &str = "local-stubgame";
const PLAN_VAR: &str = "ASOBIA_TEST_STUB_GAME";
const STUB_TEST: &str = "stub_game";
/// A stub game that lives longer than a launcher stub would (10 s), so a
/// launch takes the plain way out: running, exiting after the grace,
/// finalizing. A program that exits sooner leaves nothing to follow and
/// is waited for a whole minute (a possible hand-over).
const LIVES: &str = "sleep:11000";
/// How long a test waits for something to happen in another process.
const DEADLINE: Duration = Duration::from_secs(60);

/// What the stub game does: `save:<file>|<text>|<ms>` writes `text` into
/// `file` and lives `ms` milliseconds; `sleep:<ms>` only lives.
#[test]
#[ignore = "runs only as the stub game started by the launch tests"]
fn stub_game() {
    let Ok(plan) = std::env::var(PLAN_VAR) else {
        return;
    };
    let sleep = |ms: &str| thread::sleep(Duration::from_millis(ms.parse().unwrap_or(0)));
    if let Some(rest) = plan.strip_prefix("save:") {
        let parts: Vec<&str> = rest.split('|').collect();
        if let [file, text, ms] = parts[..] {
            let _ = fs::write(file, text);
            sleep(ms);
        }
    } else if let Some(ms) = plan.strip_prefix("sleep:") {
        sleep(ms);
    }
}

struct Sandbox {
    dir: tempfile::TempDir,
}

struct Run(Output);

impl Run {
    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.0.stdout).into_owned()
    }
    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.0.stderr).into_owned()
    }
    fn code(&self) -> Option<i32> {
        self.0.status.code()
    }
    fn ok(self) -> Self {
        assert_eq!(self.code(), Some(0), "{}\n{}", self.stdout(), self.stderr());
        self
    }
}

impl Sandbox {
    fn new() -> Self {
        let sandbox = Sandbox {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(sandbox.saves()).unwrap();
        fs::create_dir_all(sandbox.game_dir()).unwrap();
        let exe = std::env::current_exe().unwrap();
        fs::copy(exe, sandbox.game_exe()).unwrap();
        sandbox
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn app_data(&self) -> PathBuf {
        self.dir.path().join("appdata")
    }

    fn saves(&self) -> PathBuf {
        self.app_data().join("StubGame")
    }

    fn save_file(&self) -> PathBuf {
        self.saves().join("slot.sav")
    }

    fn game_dir(&self) -> PathBuf {
        self.dir.path().join("Game")
    }

    fn game_exe(&self) -> PathBuf {
        let name = Path::new(&std::env::current_exe().unwrap())
            .extension()
            .map_or("stub-game".to_owned(), |ext| {
                format!("stub-game.{}", ext.to_string_lossy())
            });
        self.game_dir().join(name)
    }

    fn write_save(&self, text: &str) {
        fs::write(self.save_file(), text).unwrap();
    }

    fn read_save(&self) -> String {
        fs::read_to_string(self.save_file()).unwrap()
    }

    /// The `asobia` command with this sandbox's folders and the stub's plan.
    fn command(&self, args: &[&str], plan: &str) -> Command {
        let mut folder = OsString::from("winAppData=");
        folder.push(self.app_data());
        let mut all: Vec<OsString> = vec![
            "--data".into(),
            self.data().into(),
            "--folder".into(),
            folder,
        ];
        all.extend(args.iter().map(OsString::from));
        let mut command = Command::new(env!("CARGO_BIN_EXE_asobia"));
        command
            .args(all)
            .env_remove("ASOBIA_VAULT")
            .env_remove("ASOBIA_DATA_DIR")
            .env(PLAN_VAR, plan)
            .stdin(Stdio::null());
        command
    }

    /// Starts `asobia launch` without waiting for it.
    fn start_launch(&self, plan: &str) -> Child {
        self.command(&["launch", GAME], plan)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    }

    /// Waits (at most [`DEADLINE`]) until the stub game has written `text`
    /// into the save file: the game runs, the "before" snapshot is taken.
    fn wait_for_save(&self, text: &str) {
        let start = Instant::now();
        while fs::read_to_string(self.save_file()).ok().as_deref() != Some(text) {
            assert!(
                start.elapsed() < DEADLINE,
                "the stub game never wrote {text}"
            );
            thread::sleep(Duration::from_millis(100));
        }
    }

    /// Runs `asobia` with this sandbox's folders and the stub's plan.
    fn run_with_plan(&self, args: &[&str], plan: &str) -> Run {
        let run = Run(self.command(args, plan).output().unwrap());
        self.check_no_path(&run);
        run
    }

    /// Whatever the command, it never shows where the sandbox is.
    fn check_no_path(&self, run: &Run) {
        let place = self.dir.path().to_string_lossy().into_owned();
        assert!(
            !run.stdout().contains(&place) && !run.stderr().contains(&place),
            "an absolute path was printed:\n{}{}",
            run.stdout(),
            run.stderr()
        );
    }

    fn run(&self, args: &[&str]) -> Run {
        self.run_with_plan(args, "")
    }

    /// `saves add` with the stub's save folder, and `launch add` with the
    /// stub game.
    fn add_game(&self, with_rules: bool) {
        if with_rules {
            self.run(&[
                "saves",
                "add",
                GAME,
                "--title",
                "Stub Game",
                "--rule",
                "<winAppData>/StubGame",
            ])
            .ok();
        }
        let exe = self.game_exe();
        let mut args = vec!["launch", "add", GAME, "--exe", exe.to_str().unwrap()];
        for arg in [STUB_TEST, "--exact", "--ignored", "--test-threads=1", "-q"] {
            args.extend(["--arg", arg]);
        }
        self.run(&args).ok();
    }

    fn launch(&self, plan: &str, extra: &[&str]) -> Run {
        let mut args = vec!["launch", GAME];
        args.extend(extra);
        self.run_with_plan(&args, plan)
    }

    /// `(short id, kind)` of every snapshot of the game, oldest first.
    fn snapshots(&self) -> Vec<(String, String)> {
        let list = self.run(&["saves", "list", GAME]).ok().stdout();
        list.lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                let id = words.next()?.to_owned();
                // id, date, time, "UTC", kind
                let kind = words.nth(3)?.to_owned();
                Some((id, kind))
            })
            .collect()
    }

    fn sessions(&self) -> Vec<asobia_store::Session> {
        let store = Store::open(&self.data().join("asobia.db")).unwrap();
        let key = GameKey::new(GAME).unwrap();
        store.read(|r| r.sessions_of_game(&key)).unwrap()
    }
}

fn kinds(snapshots: &[(String, String)]) -> Vec<&str> {
    snapshots.iter().map(|(_, k)| k.as_str()).collect()
}

#[test]
fn launch_snapshots_counts_and_the_saves_can_be_restored_and_undone() {
    let sandbox = Sandbox::new();
    sandbox.write_save("before the session");
    sandbox.add_game(true);

    // The stub game writes its save and lives longer than a launcher stub
    // would, so the plain way out is taken.
    let plan = format!(
        "save:{}|after the session|11000",
        sandbox.save_file().display()
    );
    let run = sandbox.launch(&plan, &[]).ok();
    let out = run.stdout();
    for state in [
        "preparing",
        "starting",
        "waiting_process",
        "running",
        "exiting",
        "finalizing",
        "finished",
    ] {
        assert!(
            out.contains(&format!("state: {state}\n")),
            "no {state}:\n{out}"
        );
    }
    assert_eq!(sandbox.read_save(), "after the session");

    // A snapshot before and one after.
    let snapshots = sandbox.snapshots();
    assert_eq!(
        kinds(&snapshots),
        ["pre_launch", "post_exit"],
        "{snapshots:?}"
    );

    // The session is recorded, closed, with its play time.
    let sessions = sandbox.sessions();
    assert_eq!(sessions.len(), 1);
    let session = &sessions[0];
    assert!(session.ended_at.is_some());
    assert!(
        session.played_s >= 1 && session.played_s <= 30,
        "{session:?}"
    );
    assert!(out.contains("play time: "), "{out}");

    // Break the save, put the "after" snapshot back, then undo that.
    sandbox.write_save("broken");
    let after = &snapshots[1].0;
    sandbox
        .run(&["saves", "restore", GAME, after, "--yes"])
        .ok();
    assert_eq!(sandbox.read_save(), "after the session");
    sandbox.run(&["saves", "undo", GAME, "--yes"]).ok();
    assert_eq!(sandbox.read_save(), "broken");

    // The files are what the undo put back: Asobia's own doing, so the
    // next launch's "before" snapshot is a plain pre_launch.
    sandbox.launch(LIVES, &[]).ok();
    let snapshots = sandbox.snapshots();
    let tail: Vec<&str> = kinds(&snapshots).into_iter().rev().take(2).collect();
    assert_eq!(tail, ["post_exit", "pre_launch"], "{snapshots:?}");

    // Changed by hand since: the next "before" snapshot says so.
    sandbox.write_save("edited by hand");
    sandbox.launch(LIVES, &[]).ok();
    let snapshots = sandbox.snapshots();
    let tail: Vec<&str> = kinds(&snapshots).into_iter().rev().take(2).collect();
    assert_eq!(tail, ["post_exit", "external_change"], "{snapshots:?}");
    assert_eq!(sandbox.sessions().len(), 3);
    assert!(sandbox.sessions().iter().all(|s| s.ended_at.is_some()));

    sandbox.run(&["saves", "verify"]).ok();
}

#[test]
fn a_game_whose_launch_is_held_is_not_launched_again() {
    let sandbox = Sandbox::new();
    sandbox.write_save("v1");
    sandbox.add_game(true);
    // Hold the game's launch lock, as a running launch would.
    let locks = sandbox.data().join("locks");
    fs::create_dir_all(&locks).unwrap();
    let held = File::create(locks.join(format!("launch-{GAME}.lock"))).unwrap();
    held.try_lock().unwrap();
    let run = sandbox.launch(LIVES, &[]);
    assert_eq!(run.code(), Some(1), "{}", run.stdout());
    assert!(
        run.stderr().contains("launch.already_running"),
        "{}",
        run.stderr()
    );
    assert!(
        !sandbox.data().join("vault").exists(),
        "a snapshot was taken"
    );

    // A snapshot only reads the game's files: allowed. A restore is not,
    // while the game is held.
    sandbox.run(&["saves", "snapshot", GAME]).ok();
    sandbox.write_save("v2");
    let id = sandbox.snapshots()[0].0.clone();
    let run = sandbox.run(&["saves", "restore", GAME, &id, "--yes"]);
    assert_eq!(run.code(), Some(1), "{}", run.stdout());
    assert!(
        run.stderr().contains("held by another asobia command"),
        "{}",
        run.stderr()
    );
    assert_eq!(sandbox.read_save(), "v2");
    drop(held);
    sandbox.run(&["saves", "restore", GAME, &id, "--yes"]).ok();
    assert_eq!(sandbox.read_save(), "v1");
}

#[test]
fn unknown_save_folders_need_an_explicit_launch_without_a_snapshot() {
    let sandbox = Sandbox::new();
    sandbox.add_game(false);
    let run = sandbox.launch(LIVES, &[]);
    assert_eq!(run.code(), Some(1));
    assert!(
        run.stderr().contains("launch.unknown_save_paths"),
        "{}",
        run.stderr()
    );
    assert!(!run.stdout().contains("state: starting"));

    let run = sandbox.launch(LIVES, &["--without-snapshot"]).ok();
    assert!(run.stdout().contains("state: finished"), "{}", run.stdout());
    assert!(run.stdout().contains("before: no snapshot"));
    assert_eq!(sandbox.sessions().len(), 1);
}

#[test]
fn launch_add_keeps_the_rules_and_saves_add_keeps_the_program() {
    let sandbox = Sandbox::new();
    sandbox.add_game(true);
    sandbox
        .run(&[
            "saves",
            "add",
            GAME,
            "--rule",
            "<winAppData>/StubGame/slots",
        ])
        .ok();
    let games = fs::read_to_string(sandbox.data().join("games.json")).unwrap();
    assert!(games.contains("\"launch\""), "{games}");
    assert!(games.contains("StubGame/slots"), "{games}");
    // A program that is not there is refused.
    let run = sandbox.run(&["launch", "add", GAME, "--exe", "no-such-program.exe"]);
    assert_eq!(run.code(), Some(2));
}

/// Red team H1: another command holds the vault while the game exits (the
/// test itself holds it, like `saves list`, `vault gc` or a restore at its
/// prompt would). The "after" snapshot waits for the vault instead of
/// failing.
#[test]
fn h1_a_vault_held_while_the_game_exits_delays_the_after_snapshot() {
    let sandbox = Sandbox::new();
    sandbox.write_save("before");
    sandbox.add_game(true);
    let plan = format!("save:{}|played|11000", sandbox.save_file().display());
    let launch = sandbox.start_launch(&plan);
    sandbox.wait_for_save("played");
    // The game runs; its "before" snapshot is in. Hold the vault over the
    // exit (11 s), the grace and the settling, then let go.
    let held = asobia_saves::Vault::open(&sandbox.data().join("vault")).unwrap();
    thread::sleep(Duration::from_secs(25));
    drop(held);
    let run = Run(launch.wait_with_output().unwrap());
    sandbox.check_no_path(&run);
    assert_eq!(run.code(), Some(0), "{}\n{}", run.stdout(), run.stderr());
    assert!(run.stdout().contains("vault is busy"), "{}", run.stdout());
    assert_eq!(kinds(&sandbox.snapshots()), ["pre_launch", "post_exit"]);
}

/// Red team H2: the `asobia launch` process dies while the game keeps
/// running. Its launch lock is gone with it, but a restore is still
/// refused while a program runs from the game's folder; it would be
/// overwritten when the game exits.
#[test]
fn h2_a_restore_is_refused_while_the_game_runs_even_without_its_launch() {
    let sandbox = Sandbox::new();
    sandbox.write_save("before");
    sandbox.add_game(true);
    let plan = format!("save:{}|in memory|8000", sandbox.save_file().display());
    let mut launch = sandbox.start_launch(&plan);
    sandbox.wait_for_save("in memory");
    // Our own `asobia` process; the game is not in danger from this.
    launch.kill().unwrap();
    launch.wait().unwrap();
    let before = sandbox.snapshots()[0].0.clone();

    let run = sandbox.run(&["saves", "restore", GAME, &before, "--yes"]);
    assert_eq!(run.code(), Some(1), "{}\n{}", run.stdout(), run.stderr());
    assert!(
        run.stderr().contains("saves.game_running"),
        "{}",
        run.stderr()
    );
    assert_eq!(sandbox.read_save(), "in memory", "nothing was changed");

    // Once the game has exited, the restore goes through.
    let start = Instant::now();
    loop {
        let run = sandbox.run(&["saves", "restore", GAME, &before, "--yes"]);
        if run.code() == Some(0) {
            break;
        }
        assert!(
            run.stderr().contains("saves.game_running"),
            "{}",
            run.stderr()
        );
        assert!(start.elapsed() < DEADLINE, "the stub game never exited");
        thread::sleep(Duration::from_millis(500));
    }
    assert_eq!(sandbox.read_save(), "before");
}
