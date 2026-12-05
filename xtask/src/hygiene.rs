//! Anonymity and text hygiene: nothing that identifies the maintainer gets
//! into tracked files or commit metadata.
//!
//! What is checked:
//! - tracked files: absolute user paths, local forbidden words, em dashes in
//!   Markdown;
//! - every commit: identity, `+0000` time zone, no `Co-Authored-By` trailers;
//! - with `--times` (opt-in): commit times are normalized, see `times.rs`;
//! - with `--history`: every patch of every commit, for paths and words.
//!
//! Forbidden words (user name, nicknames, names of other projects) live only
//! in the local, untracked file `.git/info/anon-words`, one per line. Putting
//! them in the repository would itself be the leak. Outside CI the current
//! OS user name is added automatically.
//!
//! The patterns below are assembled from pieces at run time on purpose, so
//! this file does not match its own checks.

use std::process::Command;

use crate::Violation;

/// The project identity every commit must use: the GitHub noreply address of
/// the project account. The old placeholder stays allowed for the commits made
/// before the account existed; it is replaced in the whole history before
/// publishing (see the pre-publish checklist).
const IDENTITY_EMAILS: &[&str] = &[
    "360505120+asobia-dev@users.noreply.github.com",
    "dev@asobia.invalid",
];

/// UI experiments from before the stack was chosen. They contain local
/// paths and are removed from the whole history before the repository is
/// published, so the tree checks skip them until then.
const SKIPPED_DIR: &str = "experiments/";

pub fn run(history: bool, times: bool) -> Result<Vec<Violation>, String> {
    let words = forbidden_words()?;
    let paths = path_needles();
    let mut out = Vec::new();

    let files = git(&["ls-files", "-z"])?;
    let mut skipped = 0usize;
    for file in files.split('\0').filter(|f| !f.is_empty()) {
        if file.starts_with(SKIPPED_DIR) {
            skipped += 1;
            continue;
        }
        let Ok(bytes) = std::fs::read(file) else {
            continue; // deleted in the work tree; git status shows it
        };
        let Ok(text) = String::from_utf8(bytes) else {
            continue; // binary
        };
        out.extend(scan_text(file, &text, &paths, &words));
        if file.ends_with(".md") {
            out.extend(scan_em_dash(file, &text));
        }
    }
    if skipped > 0 {
        eprintln!(
            "note: {skipped} file(s) under {SKIPPED_DIR} not checked (removed from history before publishing)"
        );
    }

    out.extend(check_commits(&words)?);
    if times {
        out.extend(crate::times::check_commit_times()?);
    }

    if history {
        let log = git(&["log", "-p", "--all", "--no-color", "--format=commit %H"])?;
        let mut commit = String::from("history");
        let mut file = String::new();
        for line in log.lines() {
            if let Some(hash) = line.strip_prefix("commit ") {
                commit = format!("history {}", short(hash));
                continue;
            }
            if let Some(name) = line.strip_prefix("+++ b/") {
                file = name.to_string();
                continue;
            }
            let lower = line.to_lowercase();
            if paths
                .iter()
                .chain(words.iter())
                .any(|n| lower.contains(n.as_str()))
            {
                out.push(Violation::new(
                    format!("{commit} {file}"),
                    "forbidden path or word in a patch",
                ));
            }
        }
    }
    Ok(out)
}

/// Lower-case pieces of absolute user paths, on Windows and Unix.
pub fn path_needles() -> Vec<String> {
    let users = "users";
    let bs = '\\';
    vec![
        format!(":{bs}{users}"),
        format!(":{bs}{bs}{users}"),
        format!(":/{users}/"),
        format!("/{users}/"),
        ["/", "home", "/"].concat(),
        format!(":{bs}projects"),
        format!(":{bs}{bs}projects"),
        [":", "/", "projects"].concat(),
    ]
}

fn forbidden_words() -> Result<Vec<String>, String> {
    let mut words = Vec::new();
    let path = git(&["rev-parse", "--git-path", "info/anon-words"])?;
    if let Ok(text) = std::fs::read_to_string(path.trim()) {
        words.extend(parse_words(&text));
    }
    if std::env::var_os("CI").is_none() {
        for var in ["USERNAME", "USER"] {
            if let Ok(name) = std::env::var(var) {
                let name = name.trim().to_lowercase();
                if name.len() >= 3 && !words.contains(&name) {
                    words.push(name);
                }
            }
        }
    }
    Ok(words)
}

/// One word per line, `#` starts a comment, case-insensitive.
pub fn parse_words(text: &str) -> Vec<String> {
    text.lines()
        .map(|l| l.split('#').next().unwrap_or("").trim().to_lowercase())
        .filter(|l| !l.is_empty())
        .collect()
}

/// Paths and words in one text file. Words are never echoed back, so the
/// report itself does not leak them.
pub fn scan_text(file: &str, text: &str, paths: &[String], words: &[String]) -> Vec<Violation> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let lower = line.to_lowercase();
        if paths.iter().any(|p| lower.contains(p.as_str())) {
            out.push(Violation::new(
                format!("{file}:{}", i + 1),
                "absolute user path",
            ));
        }
        if words.iter().any(|w| lower.contains(w.as_str())) {
            out.push(Violation::new(
                format!("{file}:{}", i + 1),
                "forbidden word (see .git/info/anon-words)",
            ));
        }
    }
    out
}

pub fn scan_em_dash(file: &str, text: &str) -> Vec<Violation> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| l.contains('\u{2014}'))
        .map(|(i, _)| {
            Violation::new(
                format!("{file}:{}", i + 1),
                "em dash in text for people; use a hyphen",
            )
        })
        .collect()
}

/// One commit's metadata as git prints it.
#[derive(Debug, Clone)]
pub struct CommitMeta {
    pub hash: String,
    pub author_email: String,
    pub author_date: String,
    pub committer_email: String,
    pub committer_date: String,
    pub names: String,
    pub message: String,
}

fn check_commits(words: &[String]) -> Result<Vec<Violation>, String> {
    // Unit separator between fields, record separator between commits.
    let log = git(&[
        "log",
        "--all",
        "--format=%H%x1f%ae%x1f%ai%x1f%ce%x1f%ci%x1f%an %cn%x1f%B%x1e",
    ])?;
    let commits = log
        .split('\u{1e}')
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .filter_map(|r| {
            let f: Vec<&str> = r.split('\u{1f}').collect();
            match f.as_slice() {
                [h, ae, ad, ce, cd, names, msg] => Some(CommitMeta {
                    hash: (*h).into(),
                    author_email: (*ae).into(),
                    author_date: (*ad).into(),
                    committer_email: (*ce).into(),
                    committer_date: (*cd).into(),
                    names: (*names).into(),
                    message: (*msg).into(),
                }),
                _ => None,
            }
        });
    Ok(commits.flat_map(|c| check_commit(&c, words)).collect())
}

/// Checks one commit. Pure, unit-tested below.
pub fn check_commit(c: &CommitMeta, words: &[String]) -> Vec<Violation> {
    let place = format!("commit {}", short(&c.hash));
    let mut out = Vec::new();
    for email in [&c.author_email, &c.committer_email] {
        if !IDENTITY_EMAILS.contains(&email.as_str()) {
            out.push(Violation::new(
                place.clone(),
                "author or committer is not the project identity",
            ));
        }
    }
    for date in [&c.author_date, &c.committer_date] {
        if !date.trim_end().ends_with("+0000") {
            out.push(Violation::new(
                place.clone(),
                "commit time is not in UTC (use TZ=UTC)",
            ));
        }
    }
    let message = c.message.to_lowercase();
    if message
        .lines()
        .any(|l| l.trim_start().starts_with("co-authored-by:"))
    {
        out.push(Violation::new(
            place.clone(),
            "Co-Authored-By trailer (project rule: none)",
        ));
    }
    let meta = format!("{} {}", c.names, message).to_lowercase();
    if words.iter().any(|w| meta.contains(w.as_str())) {
        out.push(Violation::new(place, "forbidden word in commit metadata"));
    }
    out
}

fn short(hash: &str) -> &str {
    hash.get(..7).unwrap_or(hash)
}

fn git(args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .output()
        .map_err(|e| format!("run git: {e}"))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|e| format!("git output is not UTF-8: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn good_commit() -> CommitMeta {
        CommitMeta {
            hash: "0123456789abcdef".into(),
            author_email: "dev@asobia.invalid".into(),
            author_date: "2026-11-16 14:37:48 +0000".into(),
            committer_email: "dev@asobia.invalid".into(),
            committer_date: "2026-11-16 14:37:48 +0000".into(),
            names: "Asobia Asobia".into(),
            message: "feat(core): something\n".into(),
        }
    }

    #[test]
    fn clean_commit_passes() {
        assert!(check_commit(&good_commit(), &["secretnick".into()]).is_empty());
    }

    #[test]
    fn local_time_zone_is_caught() {
        let mut c = good_commit();
        c.author_date = "2026-11-16 18:37:48 +0400".into();
        assert_eq!(check_commit(&c, &[]).len(), 1);
    }

    #[test]
    fn personal_email_is_caught() {
        let mut c = good_commit();
        c.committer_email = "someone@example.com".into();
        assert_eq!(check_commit(&c, &[]).len(), 1);
    }

    #[test]
    fn co_author_trailer_is_caught() {
        let mut c = good_commit();
        c.message = "fix: x\n\nCo-Authored-By: Someone <a@b.c>\n".into();
        assert_eq!(check_commit(&c, &[]).len(), 1);
    }

    #[test]
    fn forbidden_word_in_message_is_caught() {
        let mut c = good_commit();
        c.message = "docs: thanks SecretNick\n".into();
        assert_eq!(check_commit(&c, &["secretnick".into()]).len(), 1);
    }

    #[test]
    fn windows_and_unix_user_paths_are_caught() {
        let paths = path_needles();
        let bs = '\\';
        let sl = '/';
        let text = format!(
            "ok line\nC:{bs}Users{bs}me{bs}x\nD:{bs}Projects{bs}A\n{sl}home{sl}me{sl}x\n\"C:{bs}{bs}Users{bs}{bs}me\"\n"
        );
        let v = scan_text("a.md", &text, &paths, &[]);
        let places: Vec<_> = v.iter().map(|v| v.place.as_str()).collect();
        assert_eq!(places, ["a.md:2", "a.md:3", "a.md:4", "a.md:5"]);
    }

    #[test]
    fn words_are_matched_without_case_and_not_echoed() {
        let v = scan_text(
            "b.rs",
            "let x = \"SecretNick\";",
            &[],
            &["secretnick".into()],
        );
        assert_eq!(v.len(), 1);
        assert!(!v[0].message.to_lowercase().contains("secretnick"));
    }

    #[test]
    fn word_file_ignores_comments_and_blanks() {
        assert_eq!(
            parse_words("# local only\nNick\n\n  other # x\n"),
            ["nick", "other"]
        );
    }

    #[test]
    fn em_dash_is_caught() {
        let text = format!("fine - here\nbad {} here\n", '\u{2014}');
        assert_eq!(scan_em_dash("c.md", &text).len(), 1);
    }
}
