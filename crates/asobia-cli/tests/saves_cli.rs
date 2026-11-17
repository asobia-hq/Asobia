//! Runs the real `asobia` binary against folders in a temporary folder.
//! The data folder and `<winAppData>` are set with `--data` and
//! `--folder`, so no test ever touches a real save folder or the user's
//! own vault.

// `allow-unwrap-in-tests` covers `#[test]` functions only, not the helpers
// of an integration test; there too a failure must stop the test.
#![expect(clippy::unwrap_used, reason = "test helpers, a panic fails the test")]

#[path = "support/unreadable.rs"]
mod unreadable;

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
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

    /// `--folder winAppData=<the fake folder>`.
    fn folder_option(&self) -> OsString {
        let mut folder = OsString::from("winAppData=");
        folder.push(self.app_data());
        folder
    }

    /// Runs `asobia` with this sandbox's folders, no terminal and no
    /// overrides from the environment.
    fn run(&self, args: &[&str]) -> Run {
        let mut all: Vec<OsString> = vec![
            "--data".into(),
            self.data().into(),
            "--folder".into(),
            self.folder_option(),
        ];
        all.extend(args.iter().map(OsString::from));
        self.run_raw(&all, &[])
    }

    /// Runs `asobia` with exactly these arguments and variables.
    fn run_raw(&self, args: &[OsString], env: &[(&str, &OsStr)]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_asobia"))
            .args(args)
            .env_remove("ASOBIA_VAULT")
            .env_remove("ASOBIA_DATA_DIR")
            .envs(env.iter().copied())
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

    /// The manifest files of the game, oldest first.
    fn manifests(&self) -> Vec<PathBuf> {
        let dir = self.data().join("vault/snapshots").join(GAME);
        let mut names: Vec<PathBuf> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        names.sort();
        names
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
fn an_empty_title_is_refused() {
    let s = Sandbox::new();
    for title in ["", "   "] {
        let out = s.run(&[
            "saves",
            "add",
            GAME,
            "--title",
            title,
            "--rule",
            "<winAppData>/MyGame",
        ]);
        out.expect_code(2);
        assert!(out.stderr().contains("--title"), "{}", out.stderr());
    }
    assert!(!s.data().join("games.json").exists());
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

/// Snapshot, change the file, restore: the undo point holds "second".
/// Returns the full id of the first snapshot: short ids grow as more
/// snapshots arrive.
fn one_good_restore(s: &Sandbox) -> String {
    s.write("a.sav", "first");
    s.run(&[
        "saves",
        "add",
        GAME,
        "--rule",
        "<winAppData>/MyGame",
        "--exclude",
        "**/b.sav",
    ])
    .ok();
    s.run(&["saves", "snapshot", GAME]).ok();
    let name = s.manifests()[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    let first = name[name.len() - 41..name.len() - 5].to_owned();
    s.write("a.sav", "second");
    s.run(&["saves", "restore", GAME, &first, "--yes"]).ok();
    assert_eq!(s.read("a.sav").as_deref(), Some("first"));
    first
}

#[test]
fn a_restore_refused_after_its_undo_snapshot_is_not_an_undo_point() {
    // Red team t6: a second data folder inside the save folder makes the
    // engine refuse the restore after the undo snapshot was taken.
    let s = Sandbox::new();
    let first = one_good_restore(&s);
    s.write("a.sav", "third");
    let vault = s.data().join("vault");
    let args: Vec<OsString> = vec![
        "--data".into(),
        s.saves().into(),
        "--vault".into(),
        vault.into(),
        "--folder".into(),
        s.folder_option(),
        "saves".into(),
        "restore".into(),
        GAME.into(),
        first.as_str().into(),
        "--rule".into(),
        "<winAppData>/MyGame".into(),
        "--yes".into(),
    ];
    let refused = s.run_raw(&args, &[]);
    refused.expect_code(1);
    // The refusal says its reason once, not twice.
    let reason = "would be changed";
    assert_eq!(
        refused.stderr().matches(reason).count(),
        1,
        "{}",
        refused.stderr()
    );
    assert_eq!(s.read("a.sav").as_deref(), Some("third"));

    s.run(&["saves", "undo", GAME, "--yes"]).ok();
    assert_eq!(s.read("a.sav").as_deref(), Some("second"));
}

#[test]
fn an_incomplete_undo_snapshot_is_not_an_undo_point() {
    let s = Sandbox::new();
    let first = one_good_restore(&s);
    // The first snapshot did not look at b.sav (the game's rules excluded
    // it), so the plan leaves it alone and never reads it; the undo
    // snapshot must read it, and cannot.
    s.write("a.sav", "third");
    s.write("b.sav", "busy");
    let Some(lock) = unreadable::make_unreadable(&s.saves().join("b.sav")) else {
        return; // this user can read anything; nothing to show
    };
    let out = s.run(&[
        "saves",
        "restore",
        GAME,
        &first,
        "--exclude",
        "**/*.txt",
        "--yes",
    ]);
    out.expect_code(1);
    assert!(
        out.stderr().contains("nothing was restored"),
        "{}",
        out.stderr()
    );
    drop(lock);
    assert_eq!(s.read("a.sav").as_deref(), Some("third"));

    s.run(&["saves", "undo", GAME, "--yes"]).ok();
    assert_eq!(s.read("a.sav").as_deref(), Some("second"));
}

#[test]
fn a_snapshot_that_could_not_read_a_file_is_kept_and_says_so() {
    let s = Sandbox::new();
    s.add_game();
    s.write("a.sav", "fine");
    s.write("b.sav", "busy");
    let Some(lock) = unreadable::make_unreadable(&s.saves().join("b.sav")) else {
        return; // this user can read anything; nothing to show
    };
    let out = s.run(&["saves", "snapshot", GAME]).expect_code(3);
    drop(lock);
    assert!(out.contains("kept, but it is incomplete"), "{out}");
    assert!(out.contains("b.sav"), "{out}");
    let list = s.run(&["saves", "list", GAME]).ok();
    assert!(list.contains("incomplete"), "{list}");
}

#[test]
fn undo_refuses_to_guess_past_an_unreadable_newer_snapshot() {
    let s = Sandbox::new();
    one_good_restore(&s);
    s.write("a.sav", "third");
    s.run(&["saves", "snapshot", GAME]).ok();
    let manifests = s.manifests();
    let newest = manifests.last().unwrap();
    let kept_text = fs::read(newest).unwrap();
    fs::write(newest, "{").unwrap();

    let out = s.run(&["saves", "undo", GAME, "--yes"]);
    out.expect_code(1);
    assert!(out.stderr().contains("cannot be read"), "{}", out.stderr());
    assert_eq!(s.read("a.sav").as_deref(), Some("third"));

    // An unreadable snapshot older than the undo point does not stop
    // undo, but the run is not a clean one.
    fs::write(newest, kept_text).unwrap();
    fs::write(&manifests[0], "{").unwrap();
    s.run(&["saves", "undo", GAME, "--yes"]).expect_code(3);
    assert_eq!(s.read("a.sav").as_deref(), Some("second"));
}

#[test]
fn empty_folders_on_the_command_line_are_mistakes() {
    let s = Sandbox::new();
    let data: OsString = s.data().into();
    for args in [
        vec!["--data", "", "vault", "info"],
        vec!["--vault", "", "vault", "info"],
        vec!["--folder", "winAppData=", "vault", "info"],
    ] {
        let args: Vec<OsString> = args.into_iter().map(OsString::from).collect();
        s.run_raw(&args, &[("ASOBIA_DATA_DIR", &data)])
            .expect_code(2);
    }
}

#[test]
fn options_beat_variables_and_an_empty_variable_is_unset() {
    let s = Sandbox::new();
    s.write("a.sav", "x");
    let elsewhere = s.dir.path().join("elsewhere");
    let empty = OsString::new();
    let snapshot = |env: &[(&str, &OsStr)]| {
        let args: Vec<OsString> = [
            OsString::from("--data"),
            s.data().into(),
            "--folder".into(),
            s.folder_option(),
            "saves".into(),
            "snapshot".into(),
            GAME.into(),
            "--rule".into(),
            "<winAppData>/MyGame".into(),
        ]
        .into();
        s.run_raw(&args, env).ok();
    };
    snapshot(&[("ASOBIA_VAULT", elsewhere.as_os_str())]);
    snapshot(&[("ASOBIA_VAULT", &empty), ("ASOBIA_DATA_DIR", &empty)]);
    assert!(s.data().join("vault/VAULT").is_file());
    assert!(!elsewhere.exists());
    assert_eq!(s.manifests().len(), 2);
}

#[test]
fn whole_folder_rules_are_refused_for_add_and_restore() {
    let s = Sandbox::new();
    for rule in ["<winAppData>", "<winAppData>/**", "<winAppData>/*"] {
        s.run(&["saves", "add", GAME, "--rule", rule])
            .expect_code(2);
    }
    let first = one_good_restore(&s);
    s.write("a.sav", "third");
    fs::create_dir_all(s.app_data().join("Other")).unwrap();
    fs::write(s.app_data().join("Other/o.sav"), "someone else's").unwrap();
    let out = s.run(&[
        "saves",
        "restore",
        GAME,
        &first,
        "--rule",
        "<winAppData>",
        "--yes",
    ]);
    out.expect_code(1);
    assert!(
        out.stdout().contains("warning: a rule takes the whole"),
        "{}",
        out.stdout()
    );
    assert!(
        out.stderr().contains("whole <winAppData> folder"),
        "{}",
        out.stderr()
    );
    let out = s.run(&["saves", "undo", GAME, "--rule", "<winAppData>/**", "--yes"]);
    out.expect_code(1);
    assert_eq!(s.read("a.sav").as_deref(), Some("third"));
    assert!(s.app_data().join("Other/o.sav").is_file());
}

#[test]
fn a_snapshot_is_found_by_the_start_of_its_file_name() {
    let s = Sandbox::new();
    s.write("a.sav", "x");
    s.add_game();
    s.run(&["saves", "snapshot", GAME]).ok();
    let name = s.manifests()[0]
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    s.run(&["saves", "pin", GAME, &name[..12]]).ok();
    s.run(&["saves", "unpin", GAME, &name[..12].to_lowercase()])
        .ok();
}

#[test]
fn hints_say_which_options_are_needed_again() {
    let s = Sandbox::new();
    s.write("a.sav", "first");
    s.run(&["saves", "snapshot", GAME, "--rule", "<winAppData>/MyGame"])
        .ok();
    let first = s.snapshot_ids().remove(0);
    s.write("a.sav", "second");
    let out = s
        .run(&[
            "saves",
            "restore",
            GAME,
            &first,
            "--rule",
            "<winAppData>/MyGame",
            "--yes",
        ])
        .ok();
    assert!(
        out.contains("`asobia saves undo local-mygame` with the same --data, --folder and --rule as this command"),
        "{out}"
    );
}

#[test]
fn a_bad_rule_in_the_games_file_names_the_file() {
    let s = Sandbox::new();
    fs::create_dir_all(s.data()).unwrap();
    fs::write(
        s.data().join("games.json"),
        r#"{"format": 1, "games": {"local-mygame": {"title": "x", "rules": ["MyGame"]}}}"#,
    )
    .unwrap();
    let out = s.run(&["saves", "status", GAME]);
    out.expect_code(1);
    assert!(out.stderr().contains("games.json"), "{}", out.stderr());
}

#[test]
fn gc_exits_alike_in_a_preview_and_for_real_when_a_game_is_left_alone() {
    let s = Sandbox::new();
    s.write("a.sav", "x");
    s.add_game();
    s.run(&["saves", "snapshot", GAME]).ok();
    s.run(&["saves", "snapshot", GAME]).ok();
    fs::write(&s.manifests()[0], "{").unwrap();
    let out = s.run(&["vault", "gc"]).expect_code(3);
    assert!(out.contains("left alone"), "{out}");
}
