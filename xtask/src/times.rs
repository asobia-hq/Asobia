//! Commit time normalization: hides the maintainer's time zone and work
//! rhythm in the commit history.
//!
//! ```text
//! cargo xtask normalize-times [--dry-run]        # unpublished commits only
//! cargo xtask normalize-times --all [--dry-run]  # whole history, once, before publishing
//! cargo xtask hygiene --times                    # report commits that are not normalized
//! ```
//!
//! What it does to every commit in scope, merges included:
//! - the author date and the committer date both become `12:00:00 +0000`
//!   plus N seconds on the author date's **UTC calendar day**;
//! - N counts up per day in topological order (parents first), so the order
//!   of the history is kept. A commit is never earlier than its parents: if
//!   its own day would put it before a parent, it moves to the next free
//!   second on a later day;
//! - trees, messages, names, e-mails and the shape of the graph stay as they
//!   are. Only the hashes change (they cover the dates).
//!
//! Scope:
//! - default: commits that no remote-tracking ref (`refs/remotes/*`) reaches,
//!   that is, not published yet. Published commits are never touched. With no
//!   remote-tracking refs at all everything is unpublished, so the default
//!   refuses and asks for an explicit `--all`;
//! - `--all`: every commit reachable from a local branch or tag. Use it for
//!   the one-time rewrite before the first push. Remote-tracking refs are
//!   left alone (they would be stale: fetch again afterwards).
//!
//! Safety:
//! - refuses to run when tracked files have uncommitted changes;
//! - refuses when an annotated tag points into the rewritten range (the tag
//!   object would keep the old commit; delete and re-create it by hand), and
//!   when a commit has a signature or other headers the tool cannot copy;
//! - before moving any ref it saves the old value as
//!   `refs/original/normalize-times/<run id>/<full ref name>`, in the same
//!   atomic transaction, and prints the commands to go back. The backup
//!   refs and the reflog still hold the old times: they are local, never
//!   push them, and delete them (`git update-ref -d`, `git reflog expire
//!   --expire=now --all`, `git gc --prune=now`) once you are happy;
//! - the work tree and index are not touched (trees are identical);
//! - running it twice changes nothing the second time.
//!
//! Implementation: plain git plumbing (`rev-list`, `cat-file --batch`,
//! `commit-tree`, `update-ref --stdin`), no extra tools to install. The plan
//! (`plan`) is a pure function and unit-tested; the whole command is tested
//! on throw-away repositories in `xtask/tests/normalize_times.rs`.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::process::{Command, Stdio};

use crate::Violation;

const DAY: i64 = 86_400;
/// Seconds after midnight UTC where every normalized day starts.
const NOON: i64 = 43_200;
/// `hygiene --times` accepts 12:00:00 up to this many seconds later. A real
/// day never has anywhere near that many commits.
const NORMAL_WINDOW: i64 = 3_600;

const USAGE: &str = "usage: cargo xtask normalize-times [--all] [--dry-run]";

/// True when a commit time already looks normalized: UTC and just after noon.
pub fn is_normalized(ts: i64, tz: &str) -> bool {
    tz == "+0000" && (NOON..NOON + NORMAL_WINDOW).contains(&ts.rem_euclid(DAY))
}

// ---------------------------------------------------------------- hygiene

/// `hygiene --times`: lists commits (local branches, tags, remote-tracking
/// refs; not the `refs/original` backups) whose times are not normalized.
pub fn check_commit_times() -> Result<Vec<Violation>, String> {
    let log = git(&[
        "log",
        "--branches",
        "--tags",
        "--remotes",
        "--format=%H%x1f%at%x1f%ct%x1f%ai%x1f%ci",
    ])?;
    let mut out = Vec::new();
    for line in log.lines().filter(|l| !l.is_empty()) {
        let f: Vec<&str> = line.split('\u{1f}').collect();
        let [hash, at, ct, ai, ci] = f.as_slice() else {
            continue;
        };
        let place = format!("commit {}", hash.get(..7).unwrap_or(hash));
        let tz_of = |iso: &str| iso.rsplit(' ').next().unwrap_or("").to_string();
        let author_ok = at
            .parse::<i64>()
            .is_ok_and(|ts| is_normalized(ts, &tz_of(ai)));
        let committer_ok = ct
            .parse::<i64>()
            .is_ok_and(|ts| is_normalized(ts, &tz_of(ci)));
        if !(author_ok && committer_ok) {
            out.push(Violation::new(
                place,
                "commit time is not normalized (cargo xtask normalize-times)",
            ));
        }
    }
    Ok(out)
}

// ------------------------------------------------------------ commit data

#[derive(Debug, Clone)]
struct Ident {
    name: String,
    email: String,
    ts: i64,
    tz: String,
}

#[derive(Debug, Clone)]
struct Commit {
    hash: String,
    tree: String,
    parents: Vec<String>,
    author: Ident,
    committer: Ident,
    /// Raw message bytes, copied back unchanged.
    message: Vec<u8>,
}

/// `Name <mail> 1700000000 +0400`
fn parse_ident(value: &str) -> Result<Ident, String> {
    let bad = || format!("cannot read identity line: {value:?}");
    let gt = value.rfind('>').ok_or_else(bad)?;
    let lt = value[..gt].rfind('<').ok_or_else(bad)?;
    let mut rest = value[gt + 1..].split_whitespace();
    let ts = rest.next().and_then(|t| t.parse().ok()).ok_or_else(bad)?;
    let tz = rest.next().ok_or_else(bad)?.to_string();
    Ok(Ident {
        name: value[..lt].trim_end().to_string(),
        email: value[lt + 1..gt].to_string(),
        ts,
        tz,
    })
}

fn parse_commit(hash: &str, raw: &[u8]) -> Result<Commit, String> {
    let split = raw.windows(2).position(|w| w == b"\n\n");
    let (head, message) = match split {
        Some(i) => (&raw[..i], raw[i + 2..].to_vec()),
        None => (raw, Vec::new()),
    };
    let head =
        std::str::from_utf8(head).map_err(|_| format!("commit {hash}: header is not UTF-8"))?;
    let (mut tree, mut author, mut committer) = (None, None, None);
    let mut parents = Vec::new();
    for line in head.lines() {
        let (key, value) = line.split_once(' ').unwrap_or((line, ""));
        match key {
            "tree" => tree = Some(value.to_string()),
            "parent" => parents.push(value.to_string()),
            "author" => author = Some(parse_ident(value)?),
            "committer" => committer = Some(parse_ident(value)?),
            // A signature or encoding would be lost silently, so stop.
            other => {
                return Err(format!(
                    "commit {hash}: header {other:?} cannot be copied (signed commit?)"
                ));
            }
        }
    }
    match (tree, author, committer) {
        (Some(tree), Some(author), Some(committer)) => Ok(Commit {
            hash: hash.to_string(),
            tree,
            parents,
            author,
            committer,
            message,
        }),
        _ => Err(format!("commit {hash}: incomplete header")),
    }
}

// ------------------------------------------------------------------- plan

/// New time (unix seconds) for every commit of `order`, which must list
/// parents before children. `outside` holds the times of parents that are
/// not in `order` (published commits).
fn plan(order: &[Commit], outside: &HashMap<String, i64>) -> Vec<i64> {
    let mut done: HashMap<&str, i64> = HashMap::new();
    // Next free second after noon, per UTC day number.
    let mut next_offset: HashMap<i64, i64> = HashMap::new();
    let mut result = Vec::with_capacity(order.len());
    for commit in order {
        // Strictly later than every parent, so history order is kept.
        let floor = commit
            .parents
            .iter()
            .filter_map(|p| done.get(p.as_str()).or_else(|| outside.get(p)))
            .max()
            .map(|latest| latest + 1);
        let mut day = commit.author.ts.div_euclid(DAY);
        let ts = loop {
            let offset = next_offset.get(&day).copied().unwrap_or(0);
            let candidate = day * DAY + NOON + offset;
            if offset < NOON && floor.is_none_or(|f| candidate >= f) {
                next_offset.insert(day, offset + 1);
                break candidate;
            }
            day += 1;
        };
        done.insert(&commit.hash, ts);
        result.push(ts);
    }
    result
}

// ----------------------------------------------------------------- run

pub fn run(args: &[&str]) -> Result<(), String> {
    let (mut all, mut dry_run) = (false, false);
    for arg in args {
        match *arg {
            "--all" => all = true,
            "--dry-run" => dry_run = true,
            _ => return Err(USAGE.to_string()),
        }
    }

    if !git(&["status", "--porcelain", "--untracked-files=no"])?
        .trim()
        .is_empty()
    {
        return Err("tracked files have uncommitted changes; commit or stash them first".into());
    }
    let has_remote_refs = !git(&["for-each-ref", "--format=%(refname)", "refs/remotes"])?
        .trim()
        .is_empty();
    if !all && !has_remote_refs {
        return Err(
            "no remote-tracking refs, so every commit counts as unpublished; \
             pass --all to rewrite the whole history on purpose"
                .into(),
        );
    }

    let refs = list_refs()?;
    let mut tips: Vec<String> = refs
        .iter()
        .filter(|r| r.kind == "commit")
        .map(|r| r.oid.clone())
        .collect();
    // A detached HEAD is not under refs/heads; keep its history in scope too.
    let head_is_branch = git_try(&["symbolic-ref", "-q", "HEAD"]).is_some();
    let head = git(&["rev-parse", "HEAD"])
        .ok()
        .map(|h| h.trim().to_string());
    if !head_is_branch && let Some(h) = &head {
        tips.push(h.clone());
    }
    tips.sort();
    tips.dedup();
    if tips.is_empty() {
        println!("nothing to do: no commits");
        return Ok(());
    }

    let mut rev_args = vec!["rev-list", "--topo-order", "--reverse"];
    rev_args.extend(tips.iter().map(String::as_str));
    if !all {
        rev_args.extend(["--not", "--remotes"]);
    }
    let hashes: Vec<String> = git(&rev_args)?.lines().map(str::to_string).collect();
    if hashes.is_empty() {
        println!("nothing to do: every commit is published");
        return Ok(());
    }

    let order = read_commits(&hashes)?;
    let in_scope: HashSet<&str> = hashes.iter().map(String::as_str).collect();
    let mut outside_hashes: Vec<String> = order
        .iter()
        .flat_map(|c| c.parents.iter())
        .filter(|p| !in_scope.contains(p.as_str()))
        .cloned()
        .collect();
    outside_hashes.sort();
    outside_hashes.dedup();
    let outside: HashMap<String, i64> = read_commits(&outside_hashes)?
        .into_iter()
        .map(|c| (c.hash, c.author.ts.max(c.committer.ts)))
        .collect();

    // Annotated tags would keep pointing at the old commits.
    for r in &refs {
        if r.kind == "tag" && in_scope.contains(r.peeled_oid.as_str()) {
            return Err(format!(
                "annotated tag {} points into the rewritten range; delete it and tag again afterwards",
                r.name
            ));
        }
    }

    let new_times = plan(&order, &outside);
    let changed = order
        .iter()
        .zip(&new_times)
        .filter(|(c, ts)| {
            c.author.ts != **ts
                || c.committer.ts != **ts
                || c.author.tz != "+0000"
                || c.committer.tz != "+0000"
        })
        .count();

    if dry_run {
        for (c, ts) in order.iter().zip(&new_times) {
            println!(
                "{}  author {} / committer {}  ->  {}",
                c.hash.get(..7).unwrap_or(&c.hash),
                format_ts(c.author.ts, &c.author.tz),
                format_ts(c.committer.ts, &c.committer.tz),
                format_ts(*ts, "+0000"),
            );
        }
        println!(
            "dry run: {changed} of {} commit(s) would change, nothing was written",
            order.len()
        );
        return Ok(());
    }
    if changed == 0 {
        println!(
            "nothing to do: {} commit(s) already normalized",
            order.len()
        );
        return Ok(());
    }

    let new_hash = rewrite(&order, &new_times)?;
    let run_id = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut targets: Vec<(String, String, String)> = refs
        .iter()
        .filter(|r| r.kind == "commit")
        .map(|r| (r.name.clone(), r.oid.clone(), String::new()))
        .collect();
    if !head_is_branch && let Some(h) = &head {
        targets.push(("HEAD".into(), h.clone(), String::new()));
    }
    for t in &mut targets {
        t.2 = new_hash.get(&t.1).cloned().unwrap_or_default();
    }
    targets.retain(|(_, old, new)| !new.is_empty() && old != new);

    let mut tx = String::from("start\n");
    for (name, old, new) in &targets {
        tx.push_str(&format!(
            "create refs/original/normalize-times/{run_id}/{name} {old}\nupdate {name} {new} {old}\n"
        ));
    }
    tx.push_str("commit\n");
    git_run(&["update-ref", "--stdin"], &[], Some(tx.into_bytes()))?;

    println!(
        "rewrote {} commit(s) ({changed} had other times); moved {} ref(s)",
        order.len(),
        targets.len()
    );
    if has_remote_refs && all {
        println!("note: remote-tracking refs were not touched; fetch again after publishing");
    }
    println!("to undo, run:");
    for (name, old, _) in &targets {
        println!("  git update-ref {name} {old}");
    }
    println!("old values are kept in refs/original/normalize-times/{run_id}/ (local only)");
    Ok(())
}

struct RefInfo {
    name: String,
    /// `commit` or `tag` (annotated); other kinds are skipped.
    kind: String,
    oid: String,
    /// For annotated tags, the commit they point at.
    peeled_oid: String,
}

fn list_refs() -> Result<Vec<RefInfo>, String> {
    let text = git(&[
        "for-each-ref",
        "--format=%(refname)%09%(objecttype)%09%(objectname)%09%(*objecttype)%09%(*objectname)",
        "refs/heads",
        "refs/tags",
    ])?;
    let mut refs = Vec::new();
    for line in text.lines() {
        let f: Vec<&str> = line.split('\t').collect();
        if let [name, kind, oid, peeled_kind, peeled_oid] = f.as_slice() {
            let ok = match *kind {
                "commit" => true,
                "tag" => *peeled_kind == "commit",
                _ => false,
            };
            if ok {
                refs.push(RefInfo {
                    name: (*name).into(),
                    kind: (*kind).into(),
                    oid: (*oid).into(),
                    peeled_oid: (*peeled_oid).into(),
                });
            }
        }
    }
    Ok(refs)
}

/// Reads commit objects in one `cat-file --batch` call.
fn read_commits(hashes: &[String]) -> Result<Vec<Commit>, String> {
    if hashes.is_empty() {
        return Ok(Vec::new());
    }
    let input = hashes.join("\n") + "\n";
    let out = git_run(&["cat-file", "--batch"], &[], Some(input.into_bytes()))?;
    let mut commits = Vec::with_capacity(hashes.len());
    let mut pos = 0;
    for hash in hashes {
        let eol = out[pos..]
            .iter()
            .position(|b| *b == b'\n')
            .ok_or("cat-file: truncated output")?;
        let line = String::from_utf8_lossy(&out[pos..pos + eol]).to_string();
        let f: Vec<&str> = line.split(' ').collect();
        let [_, kind, size] = f.as_slice() else {
            return Err(format!("cat-file: cannot read object {hash}: {line}"));
        };
        if *kind != "commit" {
            return Err(format!("object {hash} is a {kind}, not a commit"));
        }
        let size: usize = size.parse().map_err(|_| "cat-file: bad size")?;
        let start = pos + eol + 1;
        let body = out
            .get(start..start + size)
            .ok_or("cat-file: truncated object")?;
        commits.push(parse_commit(hash, body)?);
        pos = start + size + 1; // the newline after the body
    }
    Ok(commits)
}

/// Creates the new commits oldest first; returns old hash -> new hash.
fn rewrite(order: &[Commit], new_times: &[i64]) -> Result<HashMap<String, String>, String> {
    let mut map: HashMap<String, String> = HashMap::new();
    for (c, ts) in order.iter().zip(new_times) {
        let date = format!("{ts} +0000");
        let mut args: Vec<String> = vec![
            "-c".into(),
            "commit.gpgsign=false".into(),
            "commit-tree".into(),
            c.tree.clone(),
        ];
        for p in &c.parents {
            args.push("-p".into());
            args.push(map.get(p).unwrap_or(p).clone());
        }
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let envs = [
            ("GIT_AUTHOR_NAME", c.author.name.as_str()),
            ("GIT_AUTHOR_EMAIL", c.author.email.as_str()),
            ("GIT_AUTHOR_DATE", date.as_str()),
            ("GIT_COMMITTER_NAME", c.committer.name.as_str()),
            ("GIT_COMMITTER_EMAIL", c.committer.email.as_str()),
            ("GIT_COMMITTER_DATE", date.as_str()),
        ];
        let out = git_run(&args, &envs, Some(c.message.clone()))?;
        let new = String::from_utf8_lossy(&out).trim().to_string();
        map.insert(c.hash.clone(), new);
    }
    Ok(map)
}

// ------------------------------------------------------------------ dates

/// `2026-12-05 22:24:20 +0400`, the time as that zone's clock showed it.
fn format_ts(ts: i64, tz: &str) -> String {
    let sign = if tz.starts_with('-') { -1 } else { 1 };
    let digits: i64 = tz.get(1..).and_then(|d| d.parse().ok()).unwrap_or(0);
    let local = ts + sign * ((digits / 100) * 3600 + (digits % 100) * 60);
    let (days, secs) = (local.div_euclid(DAY), local.rem_euclid(DAY));
    // Civil date from a day count (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02} {tz}",
        secs / 3600,
        secs % 3600 / 60,
        secs % 60
    )
}

// -------------------------------------------------------------------- git

fn git(args: &[&str]) -> Result<String, String> {
    let out = git_run(args, &[], None)?;
    String::from_utf8(out).map_err(|e| format!("git output is not UTF-8: {e}"))
}

/// Output of a git command that is allowed to fail.
fn git_try(args: &[&str]) -> Option<String> {
    git(args).ok()
}

/// Runs git, optionally feeding `input` on stdin from a helper thread (a
/// full pipe in both directions would otherwise deadlock).
fn git_run(
    args: &[&str],
    envs: &[(&str, &str)],
    input: Option<Vec<u8>>,
) -> Result<Vec<u8>, String> {
    let mut cmd = Command::new("git");
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    cmd.stdin(if input.is_some() {
        Stdio::piped()
    } else {
        Stdio::null()
    });
    for (key, value) in envs {
        cmd.env(key, value);
    }
    let mut child = cmd.spawn().map_err(|e| format!("run git: {e}"))?;
    let writer = input.and_then(|data| {
        child.stdin.take().map(|mut stdin| {
            std::thread::spawn(move || {
                // A failed write shows up as a git error below.
                let _ = stdin.write_all(&data);
            })
        })
    });
    let output = child
        .wait_with_output()
        .map_err(|e| format!("wait for git: {e}"))?;
    if let Some(writer) = writer {
        let _ = writer.join();
    }
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(output.stdout)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn commit(hash: &str, parents: &[&str], author_ts: i64) -> Commit {
        let ident = Ident {
            name: "A".into(),
            email: "a@b.c".into(),
            ts: author_ts,
            tz: "+0400".into(),
        };
        Commit {
            hash: hash.into(),
            tree: "t".into(),
            parents: parents.iter().map(|p| (*p).into()).collect(),
            author: ident.clone(),
            committer: ident,
            message: Vec::new(),
        }
    }

    // 2026-12-05 00:00:00 UTC
    const D5: i64 = 1_796_428_800;

    #[test]
    fn same_day_commits_count_up_from_noon() {
        let order = [
            commit("a", &[], D5 + 100),
            commit("b", &["a"], D5 + 80_000),
            commit("c", &["b"], D5 + 3_000),
        ];
        let t = plan(&order, &HashMap::new());
        assert_eq!(t, [D5 + NOON, D5 + NOON + 1, D5 + NOON + 2]);
    }

    #[test]
    fn utc_date_decides_the_day_not_the_local_one() {
        // 23:30 UTC on the 5th is 03:30 on the 6th at +0400: stays the 5th.
        let t = plan(&[commit("a", &[], D5 + 23 * 3600 + 1800)], &HashMap::new());
        assert_eq!(t, [D5 + NOON]);
    }

    #[test]
    fn days_have_their_own_counters() {
        let order = [
            commit("a", &[], D5),
            commit("b", &["a"], D5 + DAY),
            commit("c", &["b"], D5 + DAY + 5),
        ];
        let t = plan(&order, &HashMap::new());
        assert_eq!(t, [D5 + NOON, D5 + DAY + NOON, D5 + DAY + NOON + 1]);
    }

    #[test]
    fn child_dated_before_parent_moves_after_it() {
        let order = [commit("a", &[], D5 + DAY), commit("b", &["a"], D5)];
        let t = plan(&order, &HashMap::new());
        assert!(t[1] > t[0]);
    }

    #[test]
    fn child_of_published_parent_stays_later() {
        let outside = HashMap::from([("p".to_string(), D5 + 20 * 3600)]);
        let t = plan(&[commit("a", &["p"], D5 + 100)], &outside);
        assert!(t[0] > D5 + 20 * 3600);
        assert!(is_normalized(t[0], "+0000"));
    }

    #[test]
    fn merge_is_after_both_parents() {
        let order = [
            commit("a", &[], D5),
            commit("b", &["a"], D5 + 10),
            commit("c", &["a"], D5 + 20),
            commit("m", &["b", "c"], D5 + 30),
        ];
        let t = plan(&order, &HashMap::new());
        assert!(t[3] > t[1] && t[3] > t[2]);
    }

    #[test]
    fn normalized_check() {
        assert!(is_normalized(D5 + NOON, "+0000"));
        assert!(is_normalized(D5 + NOON + 59, "+0000"));
        assert!(!is_normalized(D5 + NOON, "+0400"));
        assert!(!is_normalized(D5 + 14 * 3600, "+0000"));
        assert!(!is_normalized(D5 + 3 * 3600, "+0000"));
    }

    #[test]
    fn dates_are_formatted_in_their_zone() {
        assert_eq!(format_ts(D5 + 100, "+0000"), "2026-12-05 00:01:40 +0000");
        assert_eq!(format_ts(D5 + 100, "+0400"), "2026-12-05 04:01:40 +0400");
        assert_eq!(format_ts(D5 + 100, "-0530"), "2026-12-04 18:31:40 -0530");
        assert_eq!(format_ts(0, "+0000"), "1970-01-01 00:00:00 +0000");
    }

    #[test]
    fn identity_lines_parse() {
        let i = parse_ident("Some Name <a@b.c> 1796428900 +0400").unwrap();
        assert_eq!((i.name.as_str(), i.email.as_str()), ("Some Name", "a@b.c"));
        assert_eq!((i.ts, i.tz.as_str()), (1_796_428_900, "+0400"));
    }

    #[test]
    fn signed_commit_is_refused() {
        let raw = b"tree abc\nauthor A <a@b.c> 1 +0000\ncommitter A <a@b.c> 1 +0000\ngpgsig -----BEGIN\n x\n\nmsg\n";
        assert!(parse_commit("h", raw).is_err());
    }
}
