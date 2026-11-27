//! The scan: finding the files that save rules point at, without reading
//! them.
//!
//! The scan only lists folders and looks at sizes. It reports what it
//! found, what it skipped and why, and warnings for rules that look too
//! broad, so the caller can ask the user before anything is copied.
//! Reading the files into the vault is [`crate::Vault::capture_scan`].
//!
//! The rules of the scan (links are never followed, odd names are
//! recorded, not dropped, and so on) are in `docs/spec/save-paths.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use crate::fs::{EntryKind, Fs, SaveDirItem};
use crate::glob::{GlobPart, Progress, path_matches};
use crate::manifest::{CoveredRule, RootInfo, SkipReason, Skipped};
use crate::names::{NameCase, RelPath, RootToken, display_name, name_problem};
use crate::placeholders::{Placeholders, RootPattern, Unresolved};
use crate::restore::WORK_PREFIX;
use crate::rules::{Exclusion, SaveRule};

/// How many folders deep the scan goes below a root. Saves are never this
/// deep; the limit keeps a strange folder tree from exhausting the stack.
/// Deeper folders are counted as lost.
pub const MAX_DEPTH: usize = 64;

/// What the scan should leave out, and when it should stop.
#[derive(Clone)]
pub struct ScanOptions {
    /// Files and folders to leave out, matched against the path inside the
    /// root (`**/*.log`).
    pub exclusions: Vec<Exclusion>,
    /// Folders never to enter, such as the vault itself when it sits inside
    /// a save folder.
    pub never_enter: Vec<PathBuf>,
    /// The scan stops after this many files; see [`ScanReport::stopped_early`].
    pub max_files: usize,
    /// Above this many bytes in total, the report carries a warning.
    pub max_bytes: u64,
}

impl Default for ScanOptions {
    fn default() -> Self {
        Self {
            exclusions: Vec::new(),
            never_enter: Vec::new(),
            max_files: 10_000,
            max_bytes: 1 << 30,
        }
    }
}

/// A file the scan found, to be read into a snapshot.
#[derive(Clone, PartialEq, Eq)]
pub struct FoundFile {
    pub root: RootToken,
    pub path: RelPath,
    /// Size when the scan saw it.
    pub size: u64,
    /// Where the file is. Absolute, so it is kept out of `Debug`.
    pub(crate) real: PathBuf,
}

/// Something the caller should look at before going on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScanWarning {
    /// A rule is a whole known folder (`<winDocuments>`, `<home>`).
    WholeKnownFolder(RootToken),
    /// The files add up to more than [`ScanOptions::max_bytes`].
    ManyBytes(u64),
    /// More than [`ScanOptions::max_files`] files; the scan stopped. The
    /// number is the files kept (the limit), not how many there are.
    ManyFiles(usize),
}

/// Something that belongs in the snapshot but cannot even be recorded as
/// skipped. Any of these makes the snapshot incomplete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    /// The root folder exists but could not be listed.
    RootUnreadable(RootToken),
    /// A path too long to record, even in display form.
    PathTooLong(RootToken),
    /// A folder deeper than [`MAX_DEPTH`].
    TooDeep(RootToken),
    /// The root folder is missing. A placeholder folder is one the
    /// computer has (Documents, the install folder), so its absence means
    /// a drive that is not there, not "no saves yet".
    RootMissing(RootToken),
    /// The root folder is a never-enter folder or inside one.
    RootNeverEntered(RootToken),
    /// None of the rules could be expanded, so nothing was looked at.
    NoRuleApplies,
}

impl fmt::Display for ScanWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScanWarning::WholeKnownFolder(root) => {
                write!(f, "a rule takes the whole <{root}> folder")
            }
            ScanWarning::ManyBytes(bytes) => write!(f, "the files add up to {bytes} bytes"),
            ScanWarning::ManyFiles(kept) => {
                write!(f, "more than {kept} files; the scan stopped there")
            }
        }
    }
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Lost::RootUnreadable(root) => write!(f, "the <{root}> folder cannot be listed"),
            Lost::PathTooLong(root) => write!(f, "a path in <{root}> is too long to record"),
            Lost::TooDeep(root) => write!(f, "a folder in <{root}> is nested too deep"),
            Lost::RootMissing(root) => write!(f, "the <{root}> folder is missing"),
            Lost::RootNeverEntered(root) => {
                write!(f, "the <{root}> folder is inside a folder never to enter")
            }
            Lost::NoRuleApplies => write!(f, "none of the rules applies on this computer"),
        }
    }
}

/// A rule that gave no files on this computer, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnresolvedRule {
    pub rule: String,
    pub reason: Unresolved,
}

/// What a scan found.
#[derive(Debug, Clone, Default)]
pub struct ScanReport {
    /// The roots the files are under, in placeholder form, ready for the
    /// snapshot manifest.
    pub roots: BTreeMap<RootToken, RootInfo>,
    pub files: Vec<FoundFile>,
    /// Seen but not to be stored: excluded, links, odd names, folders that
    /// could not be listed.
    pub skipped: Vec<Skipped>,
    pub lost: Vec<Lost>,
    pub unresolved: Vec<UnresolvedRule>,
    pub warnings: Vec<ScanWarning>,
    /// Sum of the sizes of `files`.
    pub total_bytes: u64,
    /// The scan hit [`ScanOptions::max_files`] and did not finish. Such a
    /// report cannot become a snapshot.
    pub stopped_early: bool,
    /// Every rule of the scan and the patterns it became (none if it did
    /// not resolve). With `exclusions`, this is what the scan covered; a
    /// snapshot keeps it, and restore relies on it.
    pub rules: Vec<CoveredRule>,
    /// The exclusions the scan used.
    pub exclusions: Vec<Exclusion>,
}

impl ScanReport {
    /// Whether a snapshot of this report, read without trouble, would say
    /// it is complete. For showing before the snapshot is taken.
    pub fn looks_complete(&self) -> bool {
        !self.stopped_early
            && self.lost.is_empty()
            && !self.skipped.iter().any(|s| s.reason.is_failure())
            && !self.unresolved.iter().any(|u| u.reason.is_failure())
    }
}

/// Finds the files the rules point at. Never fails as a whole: problems
/// with single folders end up in the report.
pub fn scan<F: Fs>(
    fs: &F,
    places: &Placeholders,
    rules: &[SaveRule],
    options: &ScanOptions,
) -> ScanReport {
    let case = places.case();
    let mut walk = Walk {
        fs,
        case,
        options,
        never_enter: options
            .never_enter
            .iter()
            .map(|dir| case.path_parts(dir))
            .collect(),
        seen: BTreeSet::new(),
        report: ScanReport {
            exclusions: options.exclusions.clone(),
            ..ScanReport::default()
        },
    };
    for rule in rules {
        let mut covered = CoveredRule {
            rule: rule.as_str().to_owned(),
            patterns: Vec::new(),
        };
        match places.expand(rule) {
            Ok(patterns) => {
                for pattern in patterns {
                    covered.patterns.push(pattern.text());
                    walk.walk_pattern(&pattern);
                }
            }
            Err(reason) => walk.report.unresolved.push(UnresolvedRule {
                rule: rule.as_str().to_owned(),
                reason,
            }),
        }
        walk.report.rules.push(covered);
    }
    let mut report = walk.report;
    if !rules.is_empty() && report.unresolved.len() == rules.len() {
        report.lost.push(Lost::NoRuleApplies);
    }
    if report.total_bytes > options.max_bytes {
        report
            .warnings
            .push(ScanWarning::ManyBytes(report.total_bytes));
    }
    if report.stopped_early {
        report
            .warnings
            .push(ScanWarning::ManyFiles(report.files.len()));
    }
    report
}

/// The state of one scan.
struct Walk<'a, F: Fs> {
    fs: &'a F,
    case: NameCase,
    options: &'a ScanOptions,
    /// The folders of [`ScanOptions::never_enter`], as path parts.
    never_enter: Vec<Vec<String>>,
    /// The real path of every entry recorded so far (as a file or a skip),
    /// so a file reached by two rules is taken once. Raw bytes, exactly as
    /// the OS gave the names: two different names never share a key, so a
    /// file can never be mistaken for another and dropped.
    seen: BTreeSet<Vec<u8>>,
    report: ScanReport,
}

/// Where the walk is: the real folder, and the names that lead to it from
/// the root (all of them plain names).
struct Place<'p> {
    root: &'p RootToken,
    dir: PathBuf,
    rel: Vec<String>,
}

impl Place<'_> {
    /// Whether this is the root folder itself (no names lead to it).
    fn is_root(&self) -> bool {
        self.rel.is_empty()
    }

    /// The place of a folder inside this one.
    fn child(&self, name: &str, real: PathBuf) -> Place<'_> {
        let mut rel = self.rel.clone();
        rel.push(name.to_owned());
        Place {
            root: self.root,
            dir: real,
            rel,
        }
    }
}

impl<F: Fs> Walk<'_, F> {
    /// Walks one expanded rule from its root folder.
    fn walk_pattern(&mut self, pattern: &RootPattern) {
        // Declared even when nothing is found: the manifest then says this
        // root was looked at and was empty.
        self.report.roots.insert(
            pattern.root.clone(),
            RootInfo {
                resolved: format!("<{}>", pattern.root),
            },
        );
        if takes_whole_folder(&pattern.parts) {
            self.report
                .warnings
                .push(ScanWarning::WholeKnownFolder(pattern.root.clone()));
        }
        let place = Place {
            root: &pattern.root,
            dir: pattern.dir.clone(),
            rel: Vec::new(),
        };
        // A root inside a never-enter folder (the vault) is not walked.
        // There is no path to record it under (it is the root itself), so
        // it counts as lost.
        if self.must_not_enter(&place.dir) {
            self.report
                .lost
                .push(Lost::RootNeverEntered(place.root.clone()));
            return;
        }
        let progress = Progress::start(&pattern.parts);
        self.walk_folder(&place, &pattern.parts, &progress);
    }

    /// Lists a folder and visits every entry the pattern can still match.
    fn walk_folder(&mut self, place: &Place<'_>, pattern: &[GlobPart], progress: &Progress) {
        let Some(items) = self.list(place) else {
            return;
        };
        for item in &items {
            if self.report.stopped_early {
                return;
            }
            let name = item.name.to_string_lossy();
            // A restore's own drafts and work folders, never saves.
            if name.starts_with(WORK_PREFIX) {
                continue;
            }
            let next = progress.step(pattern, &name, self.case);
            if !next.is_dead() {
                let named = progress.names_outright(pattern, &name, self.case);
                self.visit(place, item, pattern, &next, named);
            }
        }
    }

    /// Handles an entry whose name the pattern can match. `progress`
    /// already includes this name; `named` says whether a plain-text part
    /// of the rule named it outright.
    fn visit(
        &mut self,
        place: &Place<'_>,
        item: &SaveDirItem,
        pattern: &[GlobPart],
        progress: &Progress,
        named: bool,
    ) {
        let done = progress.is_done(pattern);
        // A plain file is taken only when it completes the pattern.
        // Folders, links and odd names stay: the rest may match inside.
        if item.meta.kind == EntryKind::File && !done {
            return;
        }
        // Entries the scan cannot go into (links, odd names) are recorded,
        // as failures, when saves are surely behind them: the rule names
        // them outright (`<winAppData>/Game` and `Game` is a junction), or
        // they complete the rule. Met only through a wildcard with more
        // rule to come, they are passed over like any folder where nothing
        // matches: otherwise the junctions every Windows profile has
        // (`Application Data`, `My Music`) would make every `*` rule
        // incomplete forever.
        let saves_behind = done || named;
        let real = place.dir.join(&item.name);
        let plain = item.name.to_str().filter(|n| name_problem(n).is_none());
        let Some(name) = plain else {
            if saves_behind {
                let shown = display_name(&item.name.to_string_lossy());
                self.skip(place, &real, &shown, SkipReason::UnsupportedName);
            }
            return;
        };
        if self.excluded(place, name) {
            self.skip(place, &real, name, SkipReason::Excluded);
            return;
        }
        match item.meta.kind {
            EntryKind::NotAFile if saves_behind => {
                self.skip(place, &real, name, SkipReason::NotAFile);
            }
            EntryKind::NotAFile => {}
            EntryKind::File => self.take_file(place, &real, name, item.meta.len),
            EntryKind::Dir if self.must_not_enter(&real) => {
                self.skip(place, &real, name, SkipReason::Excluded);
            }
            EntryKind::Dir if place.rel.len() >= MAX_DEPTH => {
                self.report.lost.push(Lost::TooDeep(place.root.clone()));
            }
            EntryKind::Dir => self.walk_folder(&place.child(name, real), pattern, progress),
        }
    }

    /// Lists a folder. A folder inside the root that cannot be listed is
    /// recorded as a `read_error` skip. The root itself has no path to
    /// record it under, so a missing or unreadable root goes to `lost`. (A
    /// game that has not saved yet is not this case: its folder is simply
    /// not among the root's entries.)
    fn list(&mut self, place: &Place<'_>) -> Option<Vec<SaveDirItem>> {
        let error = match self.fs.list_save_dir(&place.dir) {
            Ok(items) => return Some(items),
            Err(error) => error,
        };
        if place.is_root() {
            let lost = if error.kind() == io::ErrorKind::NotFound {
                Lost::RootMissing(place.root.clone())
            } else {
                Lost::RootUnreadable(place.root.clone())
            };
            self.report.lost.push(lost);
        } else if let Some((name, parent_rel)) = place.rel.split_last() {
            // The folder was there a moment ago: whether it vanished or
            // cannot be read, its files are missing from the scan.
            let parent = Place {
                root: place.root,
                dir: PathBuf::new(), // not used for a skip
                rel: parent_rel.to_vec(),
            };
            self.skip(&parent, &place.dir, name, SkipReason::ReadError);
        }
        None
    }

    /// Whether `dir` is a never-enter folder or inside one.
    fn must_not_enter(&self, dir: &Path) -> bool {
        let parts = self.case.path_parts(dir);
        self.never_enter.iter().any(|no| parts.starts_with(no))
    }

    /// Whether an exclusion matches the entry `name` in this place. The
    /// path matched is the one inside the root (the placeholder folder),
    /// not inside the folder the rule names.
    fn excluded(&self, place: &Place<'_>, name: &str) -> bool {
        let mut parts: Vec<&str> = place.rel.iter().map(String::as_str).collect();
        parts.push(name);
        self.options
            .exclusions
            .iter()
            .any(|e| path_matches(e.parts(), &parts, self.case))
    }

    fn take_file(&mut self, place: &Place<'_>, real: &Path, name: &str, size: u64) {
        let Some(path) = self.claim_path(place, real, name) else {
            return;
        };
        if self.report.files.len() >= self.options.max_files {
            self.report.stopped_early = true;
            return;
        }
        self.report.total_bytes = self.report.total_bytes.saturating_add(size);
        self.report.files.push(FoundFile {
            root: place.root.clone(),
            path,
            size,
            real: real.to_path_buf(),
        });
    }

    /// Records the entry `name` in this place as skipped.
    fn skip(&mut self, place: &Place<'_>, real: &Path, name: &str, reason: SkipReason) {
        if let Some(path) = self.claim_path(place, real, name) {
            self.report.skipped.push(Skipped {
                root: place.root.clone(),
                path,
                reason,
            });
        }
    }

    /// Claims the entry `name` in this place for the report: marks its
    /// real path as seen and builds the path to record. `None` if another
    /// rule recorded it already, or if it is too long to record at all
    /// (then it is counted as lost).
    fn claim_path(&mut self, place: &Place<'_>, real: &Path, name: &str) -> Option<RelPath> {
        if !self
            .seen
            .insert(real.as_os_str().as_encoded_bytes().to_vec())
        {
            return None;
        }
        let mut text = place.rel.join("/");
        if !text.is_empty() {
            text.push('/');
        }
        text.push_str(name);
        match RelPath::new(text) {
            Ok(path) => Some(path),
            Err(_) => {
                self.report.lost.push(Lost::PathTooLong(place.root.clone()));
                None
            }
        }
    }
}

/// Whether a pattern takes a whole known folder: no part of it names
/// anything (`<home>`, `<home>/**`, `<home>/*`, `<home>/**/*`, `<home>/**/*.*`).
fn takes_whole_folder(parts: &[GlobPart]) -> bool {
    parts.iter().all(|part| match part {
        GlobPart::AnyDepth => true,
        GlobPart::Name(pieces) => pieces.iter().all(crate::glob::names_nothing),
    })
}

// `Debug` by hand: `never_enter` holds absolute paths.
impl fmt::Debug for ScanOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScanOptions")
            .field("exclusions", &self.exclusions)
            .field("never_enter", &self.never_enter.len())
            .field("max_files", &self.max_files)
            .field("max_bytes", &self.max_bytes)
            .finish()
    }
}

// `Debug` by hand: the real path is absolute and stays out of logs.
impl fmt::Debug for FoundFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FoundFile")
            .field("root", &self.root)
            .field("path", &self.path)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fs::SaveDirItem;
    use crate::fs::StdFs;
    use crate::rules::Anchor;
    use crate::test_support::link_folder;

    /// A save folder in a temp dir, as `<home>`.
    struct Fixture {
        dir: tempfile::TempDir,
        places: Placeholders,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut places = Placeholders::new(NameCase::Insensitive);
            places
                .set_folder(Anchor::Home, dir.path().to_path_buf())
                .unwrap();
            Self { dir, places }
        }

        fn file(&self, rel: &str, content: &[u8]) -> &Self {
            let path = self.dir.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, content).unwrap();
            self
        }

        fn scan(&self, rules: &[&str]) -> ScanReport {
            self.scan_with(rules, &ScanOptions::default())
        }

        fn scan_with(&self, rules: &[&str], options: &ScanOptions) -> ScanReport {
            let rules: Vec<_> = rules.iter().map(|r| SaveRule::parse(r).unwrap()).collect();
            scan(&StdFs, &self.places, &rules, options)
        }
    }

    fn paths(report: &ScanReport) -> Vec<&str> {
        report.files.iter().map(|f| f.path.as_str()).collect()
    }

    fn skips(report: &ScanReport) -> Vec<(&str, SkipReason)> {
        report
            .skipped
            .iter()
            .map(|s| (s.path.as_str(), s.reason))
            .collect()
    }

    #[test]
    fn a_folder_rule_takes_everything_inside() {
        let fx = Fixture::new();
        fx.file("Game/a.sav", b"a")
            .file("Game/sub/b.sav", b"bb")
            .file("Other/c.sav", b"c");
        let report = fx.scan(&["<home>/Game"]);
        assert_eq!(paths(&report), ["Game/a.sav", "Game/sub/b.sav"]);
        assert_eq!(report.total_bytes, 3);
        assert_eq!(report.roots.len(), 1);
        assert_eq!(report.roots[&Anchor::Home.root_token()].resolved, "<home>");
        assert!(report.warnings.is_empty());
    }

    #[test]
    fn wildcards_and_any_depth() {
        let fx = Fixture::new();
        fx.file("Game/slot1.sav", b"")
            .file("Game/slot2.sav", b"")
            .file("Game/notes.txt", b"")
            .file("Game/deep/er/slot3.sav", b"");
        assert_eq!(
            paths(&fx.scan(&["<home>/Game/*.sav"])),
            ["Game/slot1.sav", "Game/slot2.sav"]
        );
        assert_eq!(
            paths(&fx.scan(&["<home>/Game/**/*.sav"])),
            ["Game/deep/er/slot3.sav", "Game/slot1.sav", "Game/slot2.sav"],
            "in folder order: `deep` sorts before `slot1.sav`"
        );
        assert_eq!(
            paths(&fx.scan(&["<home>/game/SLOT?.SAV"])),
            ["Game/slot1.sav", "Game/slot2.sav"],
            "names are recorded as they are on disk"
        );
    }

    #[test]
    fn a_file_reached_twice_is_taken_once() {
        let fx = Fixture::new();
        fx.file("Game/a.sav", b"a").file("Game/b.sav", b"b");
        let report = fx.scan(&["<home>/Game", "<home>/Game/*.sav", "<home>/game/a.sav"]);
        assert_eq!(paths(&report), ["Game/a.sav", "Game/b.sav"]);
    }

    #[test]
    fn exclusions_cover_files_and_whole_folders() {
        let fx = Fixture::new();
        fx.file("Game/a.sav", b"")
            .file("Game/debug.log", b"")
            .file("Game/shadercache/x.bin", b"")
            .file("Game/shadercache/y.bin", b"");
        let options = ScanOptions {
            exclusions: vec![
                Exclusion::parse("**/*.log").unwrap(),
                Exclusion::parse("**/shadercache").unwrap(),
            ],
            ..ScanOptions::default()
        };
        let report = fx.scan_with(&["<home>/Game"], &options);
        assert_eq!(paths(&report), ["Game/a.sav"]);
        assert_eq!(
            skips(&report),
            [
                ("Game/debug.log", SkipReason::Excluded),
                ("Game/shadercache", SkipReason::Excluded)
            ]
        );
        // A second rule pointing inside the excluded folder finds the same
        // folder record, not its files.
        let report = fx.scan_with(&["<home>/Game", "<home>/Game/shadercache/*.bin"], &options);
        assert_eq!(paths(&report), ["Game/a.sav"]);
        assert_eq!(report.skipped.len(), 2);
    }

    #[test]
    fn the_vault_is_never_entered() {
        let fx = Fixture::new();
        fx.file("Game/a.sav", b"").file("Game/vault/VAULT", b"");
        let options = ScanOptions {
            never_enter: vec![fx.dir.path().join("Game").join("vault")],
            ..ScanOptions::default()
        };
        let report = fx.scan_with(&["<home>/Game"], &options);
        assert_eq!(paths(&report), ["Game/a.sav"]);
        assert_eq!(skips(&report), [("Game/vault", SkipReason::Excluded)]);
        // Nor is a root that is the vault.
        let options = ScanOptions {
            never_enter: vec![fx.dir.path().to_path_buf()],
            ..ScanOptions::default()
        };
        assert!(fx.scan_with(&["<home>/Game"], &options).files.is_empty());
    }

    #[test]
    fn unsupported_names_are_recorded_in_display_form() {
        let fx = Fixture::new();
        fx.file("Game/ok.sav", b"");
        let game = fx.dir.path().join("Game");
        // Linux allows `:` in names. Windows does not, but it keeps a dot
        // at the end of a name when the path starts with `\\?\`.
        let expected = if fs::write(game.join("a:b.sav"), b"").is_ok() {
            "Game/a%3Ab.sav"
        } else {
            let verbatim = format!(r"\\?\{}", game.join("bad.").display());
            fs::write(verbatim, b"").unwrap();
            "Game/bad%2E"
        };
        let report = fx.scan(&["<home>/Game"]);
        assert_eq!(paths(&report), ["Game/ok.sav"]);
        assert_eq!(skips(&report), [(expected, SkipReason::UnsupportedName)]);
    }

    #[test]
    fn missing_roots_are_empty_and_unresolved_rules_are_reported() {
        let fx = Fixture::new();
        let report = fx.scan(&["<home>/NoSuchGame", "<xdgData>/game", "<home>/<game>"]);
        assert!(report.files.is_empty() && report.skipped.is_empty());
        assert!(report.lost.is_empty());
        let reasons: Vec<_> = report.unresolved.iter().map(|u| u.reason.clone()).collect();
        assert_eq!(
            reasons,
            [
                Unresolved::NoFolder(Anchor::XdgData),
                Unresolved::NoValue(crate::rules::Var::Game)
            ]
        );
    }

    /// Red team (forward risk): a Steam rule whose `<storeUserId>` has no
    /// value finds nothing; that must not pass for a complete, empty
    /// snapshot.
    #[test]
    fn a_value_placeholder_without_a_value_makes_the_scan_incomplete() {
        let fx = Fixture::new();
        let report = fx.scan(&["<home>/userdata/<storeUserId>/10/remote"]);
        assert!(report.files.is_empty());
        assert_eq!(
            report.unresolved[0].reason,
            Unresolved::NoValue(crate::rules::Var::StoreUserId)
        );
        assert!(!report.looks_complete());
    }

    #[test]
    fn broad_rules_and_big_scans_are_warned_about() {
        let fx = Fixture::new();
        fx.file("a", b"12345")
            .file("b", b"12345")
            .file("c", b"12345");
        let report = fx.scan(&["<home>"]);
        assert_eq!(
            report.warnings,
            [ScanWarning::WholeKnownFolder(Anchor::Home.root_token())]
        );
        let options = ScanOptions {
            max_files: 2,
            max_bytes: 4,
            ..ScanOptions::default()
        };
        let report = fx.scan_with(&["<home>/**"], &options);
        assert!(report.stopped_early);
        assert_eq!(report.files.len(), 2);
        assert!(report.warnings.contains(&ScanWarning::ManyFiles(2)));
        assert!(report.warnings.contains(&ScanWarning::ManyBytes(10)));
    }

    #[test]
    fn debug_never_shows_absolute_paths() {
        let fx = Fixture::new();
        fx.file("Game/a.sav", b"");
        let shown = format!("{:?}", fx.scan(&["<home>/Game"]));
        assert!(shown.contains("Game/a.sav"));
        assert!(!shown.contains(&*fx.dir.path().to_string_lossy()));
    }

    /// Found by review: a save folder moved with a junction gave an empty
    /// snapshot that said it was complete.
    #[test]
    fn a_linked_save_folder_is_recorded_as_a_failure() {
        let fx = Fixture::new();
        fx.file("Elsewhere/a.sav", b"a");
        link_folder(
            &fx.dir.path().join("Elsewhere"),
            &fx.dir.path().join("Game"),
        );
        let report = fx.scan(&["<home>/Game"]);
        assert!(report.files.is_empty());
        assert_eq!(skips(&report), [("Game", SkipReason::NotAFile)]);
        assert!(SkipReason::NotAFile.is_failure());
    }

    /// A file system that serves a made-up folder tree and counts listings.
    struct TreeFs {
        tree: BTreeMap<PathBuf, Vec<SaveDirItem>>,
        listings: std::cell::Cell<usize>,
    }

    impl TreeFs {
        fn file(name: &str) -> SaveDirItem {
            Self::item(name, EntryKind::File)
        }

        fn dir(name: &str) -> SaveDirItem {
            Self::item(name, EntryKind::Dir)
        }

        fn item(name: &str, kind: EntryKind) -> SaveDirItem {
            SaveDirItem {
                name: name.into(),
                meta: crate::fs::EntryMeta {
                    kind,
                    len: 1,
                    mtime_ns: None,
                },
            }
        }
    }

    fn unsupported<T>() -> io::Result<T> {
        Err(io::ErrorKind::Unsupported.into())
    }

    impl Fs for TreeFs {
        type File = fs::File;
        type Reader = fs::File;
        type Lock = fs::File;

        fn create_dir_all(&self, _: &Path) -> io::Result<()> {
            unsupported()
        }
        fn create_new(&self, _: &Path) -> io::Result<fs::File> {
            unsupported()
        }
        fn open(&self, _: &Path) -> io::Result<fs::File> {
            unsupported()
        }
        fn rename(&self, _: &Path, _: &Path) -> io::Result<()> {
            unsupported()
        }
        fn exists(&self, _: &Path) -> io::Result<bool> {
            unsupported()
        }
        fn list_dir(&self, _: &Path) -> io::Result<Vec<crate::fs::DirItem>> {
            unsupported()
        }
        fn remove_file(&self, _: &Path) -> io::Result<()> {
            unsupported()
        }
        fn sync_dir(&self, _: &Path) -> io::Result<()> {
            unsupported()
        }
        fn lock_exclusive(&self, _: &Path) -> io::Result<fs::File> {
            unsupported()
        }
        fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
            self.listings.set(self.listings.get() + 1);
            self.tree
                .get(path)
                .cloned()
                .ok_or_else(|| io::ErrorKind::NotFound.into())
        }
        fn metadata(&self, _: &Path) -> io::Result<crate::fs::EntryMeta> {
            unsupported()
        }
        fn canonical(&self, _: &Path) -> io::Result<PathBuf> {
            unsupported()
        }
        fn remove_empty_dir(&self, _: &Path) -> io::Result<()> {
            unsupported()
        }
        fn move_no_replace(&self, _: &Path, _: &Path) -> io::Result<crate::fs::Moved> {
            unsupported()
        }
    }

    fn tree_places(root: &Path) -> Placeholders {
        let mut places = Placeholders::new(NameCase::Insensitive);
        places.set_folder(Anchor::Home, root.to_path_buf()).unwrap();
        places
    }

    /// Found by review: names that differ only in letter case (possible in
    /// a case-sensitive folder) used to collapse into one, silently.
    #[test]
    fn names_differing_only_in_case_are_both_reported() {
        let root = std::env::temp_dir().join("tree");
        let fs = TreeFs {
            tree: BTreeMap::from([
                (root.clone(), vec![TreeFs::dir("Game")]),
                (
                    root.join("Game"),
                    vec![TreeFs::file("SAVE.dat"), TreeFs::file("save.dat")],
                ),
            ]),
            listings: Default::default(),
        };
        let rules = [SaveRule::parse("<home>/Game").unwrap()];
        let report = scan(&fs, &tree_places(&root), &rules, &ScanOptions::default());
        assert_eq!(paths(&report), ["Game/SAVE.dat", "Game/save.dat"]);
        // Capturing them would refuse the second one and say the snapshot
        // is incomplete (`writer::tests::a_case_clash_costs_one_file_not_the_snapshot`).
    }

    /// Found by review: each extra `**` used to multiply the folder
    /// listings. Now every folder is listed once per rule.
    #[test]
    fn each_folder_is_listed_once_however_many_any_depths() {
        let root = std::env::temp_dir().join("tree");
        let mut tree = BTreeMap::new();
        let mut dir = root.clone();
        for _ in 0..12 {
            tree.insert(dir.clone(), vec![TreeFs::dir("a"), TreeFs::file("x.sav")]);
            dir = dir.join("a");
        }
        tree.insert(dir, vec![TreeFs::file("x.sav")]);
        let fs = TreeFs {
            tree,
            listings: Default::default(),
        };
        let rules = [SaveRule::parse("<home>/**/**/**/**/**/x.sav").unwrap()];
        let report = scan(&fs, &tree_places(&root), &rules, &ScanOptions::default());
        assert_eq!(report.files.len(), 13);
        assert_eq!(fs.listings.get(), 13);
    }

    /// Found by review: a very deep folder tree overflowed the stack.
    #[test]
    fn folders_deeper_than_the_limit_are_counted_as_lost() {
        let root = std::env::temp_dir().join("tree");
        let mut tree = BTreeMap::new();
        let mut dir = root.clone();
        for _ in 0..MAX_DEPTH + 10 {
            tree.insert(dir.clone(), vec![TreeFs::dir("a")]);
            dir = dir.join("a");
        }
        let fs = TreeFs {
            tree,
            listings: Default::default(),
        };
        let rules = [SaveRule::parse("<home>").unwrap()];
        let report = scan(&fs, &tree_places(&root), &rules, &ScanOptions::default());
        assert_eq!(report.lost, [Lost::TooDeep(Anchor::Home.root_token())]);
    }

    #[test]
    fn rules_that_name_nothing_warn_about_the_whole_folder() {
        let fx = Fixture::new();
        for rule in [
            "<home>",
            "<home>/**",
            "<home>/*",
            "<home>/**/*",
            "<home>/**/*.*",
            "<home>/*.*",
        ] {
            let report = fx.scan(&[rule]);
            assert_eq!(
                report.warnings,
                [ScanWarning::WholeKnownFolder(Anchor::Home.root_token())],
                "{rule}"
            );
        }
        assert!(fx.scan(&["<home>/*.sav"]).warnings.is_empty());
    }

    #[test]
    fn options_debug_hides_the_folders() {
        let options = ScanOptions {
            never_enter: vec![std::env::temp_dir()],
            ..ScanOptions::default()
        };
        let shown = format!("{options:?}");
        assert!(!shown.contains(&*std::env::temp_dir().to_string_lossy()));
    }

    /// Found by review: Documents on a drive that is not plugged in gave
    /// an empty snapshot that said it was complete.
    #[test]
    fn a_missing_or_unavailable_root_is_lost() {
        let fx = Fixture::new();
        let mut places = Placeholders::new(NameCase::Insensitive);
        places
            .set_folder(Anchor::Home, fx.dir.path().join("unplugged"))
            .unwrap();
        places.set_unavailable(Anchor::WinDocuments);
        let rules = [
            SaveRule::parse("<home>/Game").unwrap(),
            SaveRule::parse("<winDocuments>/Game").unwrap(),
        ];
        let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
        assert_eq!(report.lost, [Lost::RootMissing(Anchor::Home.root_token())]);
        assert_eq!(
            report.unresolved[0].reason,
            Unresolved::Unavailable(Anchor::WinDocuments)
        );
        assert!(report.unresolved[0].reason.is_failure());
        assert!(!report.looks_complete());
    }

    #[test]
    fn a_scan_where_no_rule_applies_is_not_complete() {
        let fx = Fixture::new();
        let report = fx.scan(&["<xdgData>/game", "<base>/saves"]);
        assert_eq!(report.lost, [Lost::NoRuleApplies]);
        assert!(fx.scan(&["<home>/NoSuchGame"]).looks_complete());
    }

    #[test]
    fn a_root_inside_a_never_enter_folder_is_lost() {
        let fx = Fixture::new();
        let options = ScanOptions {
            never_enter: vec![fx.dir.path().to_path_buf()],
            ..ScanOptions::default()
        };
        let report = fx.scan_with(&["<home>/Game"], &options);
        assert_eq!(
            report.lost,
            [Lost::RootNeverEntered(Anchor::Home.root_token())]
        );
    }

    /// Found by review: the junctions every Windows profile has made every
    /// rule with a `*` incomplete. A link met through a wildcard, with
    /// more rule to come, is passed over; a link the rule names, or one
    /// that completes it, is recorded.
    #[test]
    fn links_are_recorded_only_where_saves_are_surely_behind_them() {
        let fx = Fixture::new();
        fx.file("Real/x.sav", b"x");
        link_folder(&fx.dir.path().join("Real"), &fx.dir.path().join("Legacy"));
        let passed_over = fx.scan(&["<home>/*/NoSuchGame/x.sav"]);
        assert!(passed_over.skipped.is_empty());
        assert!(passed_over.looks_complete());
        let completes = fx.scan(&["<home>/Leg*"]);
        assert_eq!(skips(&completes), [("Legacy", SkipReason::NotAFile)]);
        let named = fx.scan(&["<home>/Legacy/x.sav"]);
        assert_eq!(skips(&named), [("Legacy", SkipReason::NotAFile)]);
        assert!(!named.looks_complete());
    }

    #[test]
    fn warnings_and_losses_read_well() {
        let home = Anchor::Home.root_token();
        assert_eq!(
            ScanWarning::WholeKnownFolder(home.clone()).to_string(),
            "a rule takes the whole <home> folder"
        );
        assert_eq!(
            ScanWarning::ManyBytes(5).to_string(),
            "the files add up to 5 bytes"
        );
        assert!(
            ScanWarning::ManyFiles(2)
                .to_string()
                .contains("more than 2")
        );
        for lost in [
            Lost::RootUnreadable(home.clone()),
            Lost::PathTooLong(home.clone()),
            Lost::TooDeep(home.clone()),
            Lost::RootMissing(home.clone()),
            Lost::RootNeverEntered(home.clone()),
        ] {
            assert!(lost.to_string().contains("<home>"), "{lost:?}");
        }
        assert!(
            Lost::NoRuleApplies
                .to_string()
                .contains("none of the rules")
        );
        assert!(format!("{:?}", ScanOptions::default()).contains("max_files"));
    }

    #[test]
    fn exactly_the_byte_limit_is_no_warning() {
        let fx = Fixture::new();
        fx.file("Game/a", b"12345");
        let options = ScanOptions {
            max_bytes: 5,
            ..ScanOptions::default()
        };
        assert!(fx.scan_with(&["<home>/Game"], &options).warnings.is_empty());
    }

    /// The walk goes only where the rule can still match, and a folder that
    /// cannot be listed is a `read_error` skip inside the root, but a lost
    /// root at the top.
    #[test]
    fn the_walk_lists_only_what_it_needs_and_tells_root_from_folder() {
        let root = std::env::temp_dir().join("tree");
        let fs = TreeFs {
            tree: BTreeMap::from([
                (
                    root.clone(),
                    vec![
                        TreeFs::dir("Game"),
                        TreeFs::dir("Other"),
                        TreeFs::dir("Gone"),
                    ],
                ),
                (root.join("Game"), vec![TreeFs::file("a.sav")]),
                (root.join("Other"), vec![TreeFs::file("b.sav")]),
            ]),
            listings: Default::default(),
        };
        let places = tree_places(&root);
        let one = [SaveRule::parse("<home>/Game").unwrap()];
        let report = scan(&fs, &places, &one, &ScanOptions::default());
        assert_eq!(paths(&report), ["Game/a.sav"]);
        assert_eq!(fs.listings.get(), 2, "the root and Game, not Other");

        let gone = [SaveRule::parse("<home>/Gone").unwrap()];
        let report = scan(&fs, &places, &gone, &ScanOptions::default());
        assert_eq!(skips(&report), [("Gone", SkipReason::ReadError)]);
        assert!(report.lost.is_empty());

        let elsewhere = tree_places(&std::env::temp_dir().join("no-such-tree"));
        let report = scan(&fs, &elsewhere, &one, &ScanOptions::default());
        assert_eq!(report.lost, [Lost::RootMissing(Anchor::Home.root_token())]);
        assert!(report.skipped.is_empty());
    }
}
