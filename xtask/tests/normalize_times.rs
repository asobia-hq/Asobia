//! End-to-end tests of `cargo xtask normalize-times` and `hygiene --times`
//! on throw-away repositories under the build directory. The tool is only
//! ever pointed at those, never at the real repository.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BIN: &str = env!("CARGO_BIN_EXE_xtask");
const NOON_2026_12_05: &str = "2026-12-05 12:00:00 +0000";

fn must<T, E: std::fmt::Debug>(r: Result<T, E>) -> T {
    match r {
        Ok(v) => v,
        Err(e) => panic!("unexpected error: {e:?}"),
    }
}

/// A fresh repository with the project identity and no remote.
struct Repo {
    dir: PathBuf,
}

impl Repo {
    fn new(name: &str) -> Self {
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("nt-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        must(std::fs::create_dir_all(&dir));
        let repo = Self { dir };
        repo.git(&["init", "-q", "-b", "main"]);
        repo.git(&["config", "user.name", "Asobia"]);
        repo.git(&[
            "config",
            "user.email",
            "360505120+asobia-dev@users.noreply.github.com",
        ]);
        repo.git(&["config", "commit.gpgsign", "false"]);
        // A global template hook may rewrite time zones on commit; the tests
        // need commits with real zones.
        repo.git(&["config", "core.hooksPath", "no-hooks-here"]);
        repo
    }

    fn cmd(&self, program: &str) -> Command {
        let mut c = Command::new(program);
        c.current_dir(&self.dir);
        for var in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
            c.env_remove(var);
        }
        c
    }

    fn git(&self, args: &[&str]) -> String {
        let out = must(self.cmd("git").args(args).output());
        assert!(
            out.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    /// Commits a new file with both dates set to `date` (any git date).
    fn commit(&self, file: &str, date: &str, message: &str) -> String {
        must(std::fs::write(
            self.dir.join(file),
            format!("{file} {date}\n"),
        ));
        self.git(&["add", file]);
        let out = must(
            self.cmd("git")
                .args(["commit", "-q", "-m", message])
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .output(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        self.git(&["rev-parse", "HEAD"])
    }

    fn merge(&self, branch: &str, date: &str) {
        let out = must(
            self.cmd("git")
                .args(["merge", "-q", "--no-ff", "-m", "merge", branch])
                .env("GIT_AUTHOR_DATE", date)
                .env("GIT_COMMITTER_DATE", date)
                .output(),
        );
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    fn xtask(&self, args: &[&str]) -> Output {
        must(self.cmd(BIN).args(args).output())
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.xtask(args);
        assert!(
            out.status.success(),
            "xtask {args:?}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).to_string()
    }

    fn fails(&self, args: &[&str]) -> String {
        let out = self.xtask(args);
        assert!(!out.status.success(), "xtask {args:?} should have failed");
        String::from_utf8_lossy(&out.stderr).to_string()
    }

    /// `author date | committer date` of each commit, oldest first.
    fn times(&self, rev: &str) -> Vec<String> {
        self.git(&[
            "log",
            "--reverse",
            "--topo-order",
            "--date=iso",
            "--format=%ad | %cd",
            rev,
        ])
        .lines()
        .map(str::to_string)
        .collect()
    }

    fn tree_and_messages(&self, rev: &str) -> Vec<String> {
        self.git(&[
            "log",
            "--reverse",
            "--topo-order",
            "--format=%T %an %ae %B%x00",
            rev,
        ])
        .split('\0')
        .map(|s| s.trim().to_string())
        .collect()
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn rewrites_times_keeps_content_and_order() {
    let r = Repo::new("basic");
    r.commit("a", "2026-12-05 23:30:00 +0400", "first");
    r.commit(
        "b",
        "2026-12-05 01:10:00 -0300",
        "second\n\nbody with  spaces\n",
    );
    r.commit("c", "2026-12-06 02:00:00 +0400", "third");
    let before = r.tree_and_messages("main");

    r.ok(&["normalize-times", "--all"]);

    // 23:30+0400 is 19:30 UTC on the 5th; 01:10-0300 is 04:10 UTC on the 5th;
    // 02:00+0400 on the 6th is 22:00 UTC on the 5th. All three are the 5th.
    assert_eq!(
        r.times("main"),
        [
            format!("{NOON_2026_12_05} | {NOON_2026_12_05}"),
            "2026-12-05 12:00:01 +0000 | 2026-12-05 12:00:01 +0000".to_string(),
            "2026-12-05 12:00:02 +0000 | 2026-12-05 12:00:02 +0000".to_string(),
        ]
    );
    assert_eq!(r.tree_and_messages("main"), before);
    assert_eq!(r.git(&["status", "--porcelain"]), "");
    r.git(&["fsck", "--no-dangling"]);
}

#[test]
fn counter_restarts_each_day() {
    let r = Repo::new("days");
    r.commit("a", "2026-12-01 10:00:00 +0000", "a");
    r.commit("b", "2026-12-01 11:00:00 +0000", "b");
    r.commit("c", "2026-12-03 09:00:00 +0000", "c");
    r.ok(&["normalize-times", "--all"]);
    let t = r.times("main");
    assert!(t[0].starts_with("2026-12-01 12:00:00"));
    assert!(t[1].starts_with("2026-12-01 12:00:01"));
    assert!(t[2].starts_with("2026-12-03 12:00:00"));
}

#[test]
fn merges_and_branches_keep_their_shape() {
    let r = Repo::new("merge");
    r.commit("a", "2026-12-02 10:00:00 +0400", "base");
    r.git(&["checkout", "-q", "-b", "side"]);
    r.commit("s", "2026-12-02 11:00:00 +0400", "side work");
    r.git(&["checkout", "-q", "main"]);
    r.commit("m", "2026-12-02 12:00:00 +0400", "main work");
    r.merge("side", "2026-12-03 01:00:00 +0400");
    let subjects = |r: &Repo| r.git(&["log", "--topo-order", "--format=%s|%P"]);
    let parents_count_before: Vec<usize> = subjects(&r)
        .lines()
        .map(|l| l.split('|').nth(1).unwrap_or("").split_whitespace().count())
        .collect();

    r.ok(&["normalize-times", "--all"]);

    let parents_count_after: Vec<usize> = subjects(&r)
        .lines()
        .map(|l| l.split('|').nth(1).unwrap_or("").split_whitespace().count())
        .collect();
    assert_eq!(parents_count_before, parents_count_after);
    assert_eq!(r.git(&["rev-list", "--count", "main"]), "4");

    // Every commit is strictly later than its parents; the merge too.
    let log = r.git(&["log", "--format=%H %ct %P"]);
    let ts: std::collections::HashMap<&str, i64> = log
        .lines()
        .filter_map(|l| {
            let mut it = l.split(' ');
            Some((it.next()?, it.next()?.parse().ok()?))
        })
        .collect();
    for line in log.lines() {
        let f: Vec<&str> = line.split(' ').collect();
        let own: i64 = must(f[1].parse());
        for p in &f[2..] {
            assert!(own > ts[p], "child must be later than parent");
        }
    }
    // The side branch ref moved too.
    assert_eq!(r.times("side").len(), 2);
    assert!(r.times("side").iter().all(|t| t.contains("12:00:0")));
}

#[test]
fn second_run_changes_nothing() {
    let r = Repo::new("idem");
    r.commit("a", "2026-12-05 10:00:00 +0400", "a");
    r.commit("b", "2026-12-05 11:00:00 +0400", "b");
    r.ok(&["normalize-times", "--all"]);
    let head = r.git(&["rev-parse", "main"]);
    let out = r.ok(&["normalize-times", "--all"]);
    assert!(out.contains("nothing to do"), "{out}");
    assert_eq!(r.git(&["rev-parse", "main"]), head);
}

#[test]
fn dry_run_prints_and_writes_nothing() {
    let r = Repo::new("dry");
    r.commit("a", "2026-12-05 18:00:00 +0400", "a");
    let head = r.git(&["rev-parse", "main"]);
    let out = r.ok(&["normalize-times", "--all", "--dry-run"]);
    assert!(out.contains("2026-12-05 18:00:00 +0400"), "{out}");
    assert!(out.contains(&format!("->  {NOON_2026_12_05}")), "{out}");
    assert!(out.contains("dry run"), "{out}");
    assert_eq!(r.git(&["rev-parse", "main"]), head);
    assert_eq!(r.git(&["for-each-ref", "refs/original"]), "");
}

#[test]
fn backup_ref_allows_undo() {
    let r = Repo::new("undo");
    let old = r.commit("a", "2026-12-05 18:00:00 +0400", "a");
    r.ok(&["normalize-times", "--all"]);
    assert_ne!(r.git(&["rev-parse", "main"]), old);
    let backups = r.git(&[
        "for-each-ref",
        "--format=%(refname) %(objectname)",
        "refs/original",
    ]);
    assert!(backups.contains("/refs/heads/main"), "{backups}");
    assert!(backups.ends_with(&old), "{backups}");
}

#[test]
fn dirty_tree_is_refused() {
    let r = Repo::new("dirty");
    r.commit("a", "2026-12-05 18:00:00 +0400", "a");
    must(std::fs::write(r.dir.join("a"), "changed\n"));
    let err = r.fails(&["normalize-times", "--all"]);
    assert!(err.contains("uncommitted"), "{err}");
}

#[test]
fn without_remotes_the_default_refuses() {
    let r = Repo::new("noremote");
    r.commit("a", "2026-12-05 18:00:00 +0400", "a");
    let err = r.fails(&["normalize-times"]);
    assert!(err.contains("--all"), "{err}");
}

#[test]
fn default_mode_leaves_published_commits_alone() {
    // A bare "remote" next to the repository, one commit pushed, two more local.
    let r = Repo::new("published");
    let remote = r.dir.with_file_name("nt-published-remote.git");
    let _ = std::fs::remove_dir_all(&remote);
    r.git(&["init", "-q", "--bare", &remote.to_string_lossy()]);
    r.git(&["remote", "add", "origin", &remote.to_string_lossy()]);
    let published = r.commit("a", "2026-12-05 10:00:00 +0400", "published");
    r.git(&["push", "-q", "origin", "main"]);
    r.commit("b", "2026-12-05 15:00:00 +0400", "local one");
    r.commit("c", "2026-12-05 16:00:00 +0400", "local two");

    r.ok(&["normalize-times"]);

    // The root keeps its time zone and hash; the two new ones are normalized
    // and come after it.
    let times = r.times("main");
    assert!(times[0].contains("+0400"), "{times:?}");
    assert_eq!(r.git(&["rev-parse", "main~2"]), published);
    assert!(
        times[1].contains("+0000") && times[2].contains("+0000"),
        "{times:?}"
    );
    assert!(times[1].contains("12:00:0") && times[2].contains("12:00:0"));
    assert_eq!(r.git(&["rev-parse", "origin/main"]), published);
    let _ = std::fs::remove_dir_all(&remote);
}

#[test]
fn lightweight_tag_moves_and_annotated_tag_blocks() {
    let r = Repo::new("tags");
    r.commit("a", "2026-12-05 10:00:00 +0400", "a");
    r.git(&["tag", "light"]);
    r.ok(&["normalize-times", "--all"]);
    assert_eq!(
        r.git(&["rev-parse", "light"]),
        r.git(&["rev-parse", "main"])
    );

    let r = Repo::new("tags2");
    r.commit("a", "2026-12-05 10:00:00 +0400", "a");
    r.git(&["tag", "-a", "v1", "-m", "release"]);
    let err = r.fails(&["normalize-times", "--all"]);
    assert!(err.contains("annotated tag"), "{err}");
}

#[test]
fn detached_head_follows_the_rewrite() {
    let r = Repo::new("detached");
    r.commit("a", "2026-12-05 10:00:00 +0400", "a");
    r.commit("b", "2026-12-05 11:00:00 +0400", "b");
    r.git(&["checkout", "-q", "--detach", "HEAD"]);
    r.ok(&["normalize-times", "--all"]);
    assert_eq!(r.git(&["rev-parse", "HEAD"]), r.git(&["rev-parse", "main"]));
}

#[test]
fn hygiene_times_is_opt_in_and_sees_the_difference() {
    let r = Repo::new("hygiene");
    r.commit("a", "2026-12-05 18:00:00 +0000", "a");
    // Without --times the old time is fine for hygiene's time rule.
    let plain = r.xtask(&["hygiene"]);
    let plain_err = String::from_utf8_lossy(&plain.stderr).to_string();
    assert!(!plain_err.contains("not normalized"), "{plain_err}");
    // With --times it is reported.
    let strict = r.xtask(&["hygiene", "--times"]);
    let strict_err = String::from_utf8_lossy(&strict.stderr).to_string();
    assert!(strict_err.contains("not normalized"), "{strict_err}");
    // After the rewrite it is not.
    r.ok(&["normalize-times", "--all"]);
    let after = r.xtask(&["hygiene", "--times"]);
    let after_err = String::from_utf8_lossy(&after.stderr).to_string();
    assert!(!after_err.contains("not normalized"), "{after_err}");
}

#[test]
fn raw_message_bytes_survive() {
    let r = Repo::new("rawmsg");
    r.commit("a", "2026-12-05 10:00:00 +0400", "plain");
    // No trailing newline, non-ASCII text, odd spacing: committed via plumbing
    // so git does not tidy it.
    let tree = r.git(&["rev-parse", "HEAD^{tree}"]);
    let parent = r.git(&["rev-parse", "HEAD"]);
    let mut child = must(
        r.cmd("git")
            .args(["commit-tree", &tree, "-p", &parent])
            .env("GIT_AUTHOR_DATE", "1796479200 +0400")
            .env("GIT_COMMITTER_DATE", "1796479200 +0400")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn(),
    );
    {
        use std::io::Write;
        let mut stdin = child.stdin.take().unwrap_or_else(|| panic!("no stdin"));
        must(stdin.write_all("  odd  \u{442}\u{435}\u{441}\u{442}\n\n\ttail".as_bytes()));
    }
    let out = must(child.wait_with_output());
    let new = String::from_utf8_lossy(&out.stdout).trim().to_string();
    r.git(&["update-ref", "refs/heads/main", &new]);
    let raw = |r: &Repo| {
        let out = must(r.cmd("git").args(["cat-file", "commit", "main"]).output());
        let at = out
            .stdout
            .windows(2)
            .position(|w| w == b"\n\n")
            .unwrap_or(0);
        out.stdout[at..].to_vec()
    };
    let before = raw(&r);
    r.ok(&["normalize-times", "--all"]);
    assert_eq!(raw(&r), before);
}
