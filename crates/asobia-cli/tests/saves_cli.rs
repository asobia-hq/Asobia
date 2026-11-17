//! Runs the real `asobia` binary against folders in a temporary folder.
//! The data folder and `<winAppData>` are set with `--data` and
//! `--folder`, so no test ever touches a real save folder or the user's
//! own vault.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helpers
// of an integration test; there too a failure must stop the test.
#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

const GAME: &str = "local-mygame";

/// One temporary computer: a data folder and a fake `<winAppData>`.
struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let sandbox = Sandbox {
            dir: tempfile::tempdir().unwrap(),
        };
        fs::create_dir_all(sandbox.saves().join("sub")).unwrap();
        sandbox
    }

    fn data(&self) -> PathBuf {
        self.dir.path().join("data")
    }

    fn app_data(&self) -> PathBuf {
        self.dir.path().join("appdata")
    }

    /// The fake game's save folder: `<winAppData>/MyGame`.
    fn saves(&self) -> PathBuf {
        self.app_data().join("MyGame")
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.saves().join(name), text).unwrap();
    }

    fn read(&self, name: &str) -> Option<String> {
        fs::read_to_string(self.saves().join(name)).ok()
    }

    /// Runs `asobia` with this sandbox's folders, no terminal and no
    /// overrides from the environment.
    fn run(&self, args: &[&str]) -> Run {
        let mut folder = std::ffi::OsString::from("winAppData=");
        folder.push(self.app_data());
        let output = Command::new(env!("CARGO_BIN_EXE_asobia"))
            .arg("--data")
            .arg(self.data())
            .arg("--folder")
            .arg(folder)
            .args(args)
            .env_remove("ASOBIA_VAULT")
            .env_remove("ASOBIA_DATA_DIR")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let run = Run(output);
        // Whatever the command, it never shows where the sandbox is.
        let place = self.dir.path().to_string_lossy().into_owned();
        assert!(
            !run.stdout().contains(&place) && !run.stderr().contains(&place),
            "an absolute path was printed:\n{}{}",
            run.stdout(),
            run.stderr()
        );
        run
    }

    fn add_game(&self) {
        self.run(&[
            "saves",
            "add",
            GAME,
            "--title",
            "My Game",
            "--rule",
            "<winAppData>/MyGame",
            "--exclude",
            "**/*.log",
        ])
        .ok();
    }

    /// The short ids `saves list` shows, oldest first.
    fn snapshot_ids(&self) -> Vec<String> {
        let list = self.run(&["saves", "list", GAME]).ok();
        list.lines()
            .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
            .collect()
    }

    /// Every file of the vault with its content.
    fn vault_files(&self) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut files = BTreeMap::new();
        collect(&self.data().join("vault"), Path::new(""), &mut files);
        files
    }
}

fn collect(dir: &Path, rel: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let rel = rel.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            collect(&entry.path(), &rel, out);
        } else {
            out.insert(rel, fs::read(entry.path()).unwrap());
        }
    }
}

struct Run(Output);

impl Run {
    fn code(&self) -> i32 {
        self.0.status.code().unwrap()
    }

    fn stdout(&self) -> String {
        String::from_utf8_lossy(&self.0.stdout).into_owned()
    }

    fn stderr(&self) -> String {
        String::from_utf8_lossy(&self.0.stderr).into_owned()
    }

    /// Checks the exit code and returns the output.
    fn expect_code(&self, code: i32) -> String {
        assert_eq!(
            self.code(),
            code,
            "stdout:\n{}\nstderr:\n{}",
            self.stdout(),
            self.stderr()
        );
        self.stdout()
    }

    fn ok(&self) -> String {
        self.expect_code(0)
    }
}

#[test]
fn snapshot_restore_undo_verify_export_and_gc() {
    let s = Sandbox::new();
    s.write("a.sav", "first");
    s.write("sub/b.sav", "second");
    s.write("game.log", "not a save");
    s.add_game();
    assert!(s.run(&["saves", "games"]).ok().contains("My Game"));

    let out = s
        .run(&["saves", "snapshot", GAME, "--label", "before"])
        .ok();
    assert!(out.contains("2 file(s)"), "{out}");
    let ids = s.snapshot_ids();
    assert_eq!(ids.len(), 1);
    let first = &ids[0];

    // The game changes one file and makes a new one.
    s.write("a.sav", "first, but changed");
    s.write("c.sav", "made later");
    let status = s.run(&["saves", "status", GAME]).ok();
    assert!(status.contains("1 changed, 0 gone, 1 new"), "{status}");

    let out = s.run(&["saves", "restore", GAME, first, "--yes"]).ok();
    assert!(out.contains("1 replaced, 0 added, 1 removed"), "{out}");
    assert_eq!(s.read("a.sav").as_deref(), Some("first"));
    assert_eq!(s.read("sub/b.sav").as_deref(), Some("second"));
    assert_eq!(s.read("c.sav"), None);
    assert_eq!(s.read("game.log").as_deref(), Some("not a save"));

    s.run(&["saves", "undo", GAME, "--yes"]).ok();
    assert_eq!(s.read("a.sav").as_deref(), Some("first, but changed"));
    assert_eq!(s.read("c.sav").as_deref(), Some("made later"));
    assert_eq!(s.read("sub/b.sav").as_deref(), Some("second"));

    let list = s.run(&["saves", "list", GAME]).ok();
    assert_eq!(list.matches("pre_restore").count(), 2, "{list}");
    assert!(list.contains("\"before\""), "{list}");

    let verify = s.run(&["saves", "verify"]).ok();
    assert!(verify.contains("no problems found"), "{verify}");

    // Ids grow longer as snapshots taken close together share their start.
    let first = &s.snapshot_ids()[0];
    let export = s.dir.path().join("export");
    let export_arg = export.to_string_lossy().into_owned();
    s.run(&["saves", "export", GAME, first, &export_arg]).ok();
    let exported = fs::read_to_string(export.join("winAppData/MyGame/a.sav")).unwrap();
    assert_eq!(exported, "first");
    assert!(export.join("snapshot.json").is_file());

    let before = s.vault_files();
    let gc = s.run(&["vault", "gc"]).ok();
    assert!(gc.contains("nothing was changed"), "{gc}");
    assert_eq!(s.vault_files(), before, "a dry run changed the vault");
}

#[test]
fn restore_without_a_terminal_needs_yes() {
    let s = Sandbox::new();
    s.write("a.sav", "old");
    s.add_game();
    s.run(&["saves", "snapshot", GAME]).ok();
    let id = s.snapshot_ids().remove(0);
    s.write("a.sav", "new");

    let out = s.run(&["saves", "restore", GAME, &id]);
    out.expect_code(2);
    assert!(out.stderr().contains("--yes"), "{}", out.stderr());
    assert_eq!(s.read("a.sav").as_deref(), Some("new"));
    // Not even an undo snapshot was taken.
    assert_eq!(s.snapshot_ids().len(), 1);
}

#[test]
fn an_incomplete_scan_is_refused_unless_allowed() {
    let s = Sandbox::new();
    s.add_game();
    // `<winAppData>` points at a folder that is not there: a missing drive.
    fs::remove_dir_all(s.app_data()).unwrap();

    let out = s.run(&["saves", "snapshot", GAME]);
    out.expect_code(1);
    assert!(out.stdout().contains("missing"), "{}", out.stdout());
    assert!(
        !s.data().join("vault").exists(),
        "a refused snapshot made a vault"
    );

    s.run(&["saves", "snapshot", GAME, "--allow-incomplete"])
        .expect_code(3);
    let list = s.run(&["saves", "list", GAME]).ok();
    assert!(list.contains("incomplete"), "{list}");
}

#[test]
fn rules_on_the_command_line_need_no_games_file() {
    let s = Sandbox::new();
    s.write("a.sav", "x");
    s.run(&["saves", "snapshot", GAME]).expect_code(2);
    let out = s
        .run(&["saves", "snapshot", GAME, "--rule", "<winAppData>/MyGame"])
        .ok();
    assert!(out.contains("1 file(s)"), "{out}");
    let games = s.run(&["saves", "games"]).ok();
    assert!(games.contains("not in the games file"), "{games}");
}

#[test]
fn pins_show_in_the_list_and_unpin_removes_them() {
    let s = Sandbox::new();
    s.write("a.sav", "x");
    s.add_game();
    s.run(&["saves", "snapshot", GAME]).ok();
    let id = s.snapshot_ids().remove(0);
    s.run(&["saves", "pin", GAME, &id]).ok();
    assert!(s.run(&["saves", "list", GAME]).ok().contains("pinned"));
    s.run(&["saves", "unpin", GAME, &id]).ok();
    assert!(!s.run(&["saves", "list", GAME]).ok().contains("pinned"));
    s.run(&["saves", "pin", GAME, "ffffffff"]).expect_code(1);
}

#[test]
fn undo_without_a_restore_and_vault_commands_without_a_vault_fail() {
    let s = Sandbox::new();
    s.add_game();
    s.run(&["saves", "list", GAME]).expect_code(1);
    s.run(&["vault", "gc"]).expect_code(1);
    let info = s.run(&["vault", "info"]).ok();
    assert!(info.contains("no vault yet"), "{info}");
    s.write("a.sav", "x");
    s.run(&["saves", "snapshot", GAME]).ok();
    s.run(&["saves", "undo", GAME, "--yes"]).expect_code(1);
    assert!(s.run(&["vault", "recover"]).ok().contains("no unfinished"));
}

#[test]
fn command_line_mistakes_exit_with_two() {
    let s = Sandbox::new();
    for args in [
        &["saves", "nonsense"][..],
        &["saves", "list", "Not A Key"],
        &["saves", "add", GAME, "--rule", "<base>/saves"],
        &["saves", "add", GAME, "--rule", "<winDocuments>/<game>"],
        &["saves", "add", GAME],
        &["saves", "list", GAME, "--yes"],
        &["vault", "gc", "--apply", "--dry-run"],
        &["--nope"],
    ] {
        s.run(args).expect_code(2);
    }
}
