//! Finding the processes of a game by its install folder.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::path::Path;

use super::ProcessInfo;

/// Picks the processes whose program file lies inside one of a game's
/// install folders. This is how a game started by a store client is found.
///
/// The match is lexical, part by part, so `C:\Fallout` does not match
/// `C:\Fallout 2\game.exe`. On Windows letters compare without case and
/// both `\` and `/` separate parts; `\\?\C:\x`, `\\.\C:\x` and `C:\x` are
/// the same folder, and so are `\\?\UNC\server\share\x` and
/// `\\server\share\x`. On Linux the comparison is exact and only `/`
/// separates. Links are never followed: the image path is compared as the
/// OS reports it. If an install folder is reached through a link, pass the
/// folder in both forms.
///
/// A folder that is not absolute, or is the root of a drive or share,
/// matches nothing: it would match half the system.
#[derive(Clone)]
pub struct InstallDirMatcher {
    dirs: Vec<Vec<String>>,
    excluded: HashSet<String>,
    names_when_hidden: HashSet<String>,
    /// Name-only matches must come from this session (see
    /// [`ProcessInfo::session`]): a service or another user may run a
    /// program with the same name.
    session: Option<u32>,
    windows_rules: bool,
}

/// How a process was matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedBy {
    /// Its image path lies inside an install folder.
    ImagePath,
    /// Its image path could not be read (an elevated or foreign process),
    /// but its exe name is one the caller listed for this game, and it
    /// runs in the user's own session. Weaker: two games can share an exe
    /// name.
    ExeNameOnly,
}

/// A process that belongs to the game.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatchedProcess<'a> {
    pub process: &'a ProcessInfo,
    pub by: MatchedBy,
}

impl InstallDirMatcher {
    /// A matcher for these install folders, with the path rules of this OS.
    pub fn new<I, P>(dirs: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        Self::with_rules(dirs, cfg!(windows))
    }

    fn with_rules<I, P>(dirs: I, windows_rules: bool) -> Self
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let dirs = dirs
            .into_iter()
            .filter_map(|dir| absolute_parts(dir.as_ref().as_os_str(), windows_rules))
            .filter(|dir| dir.names.len() > dir.root)
            .map(|dir| dir.names)
            .collect();
        Self {
            dirs,
            excluded: HashSet::new(),
            names_when_hidden: HashSet::new(),
            session: super::current_session(),
            windows_rules,
        }
    }

    /// Exe names that never count, even inside the folder: crash
    /// reporters, redistributable installers and other helpers that may
    /// outlive the game. The list is the caller's.
    pub fn excluding<I, S>(mut self, exe_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let rules = self.windows_rules;
        self.excluded
            .extend(exe_names.into_iter().map(|n| name_key(n.as_ref(), rules)));
        self
    }

    /// Exe names that count when the image path of a process cannot be
    /// read, if the process runs in the user's own session. Usually the
    /// `.exe` files found in the install folder.
    pub fn or_by_name_when_hidden<I, S>(mut self, exe_names: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let rules = self.windows_rules;
        self.names_when_hidden
            .extend(exe_names.into_iter().map(|n| name_key(n.as_ref(), rules)));
        self
    }

    /// Whether an exe name is on the exclude list.
    pub fn is_excluded(&self, exe_name: &OsStr) -> bool {
        self.excluded
            .contains(&name_key(exe_name, self.windows_rules))
    }

    /// Whether a program file lies inside one of the install folders.
    pub fn contains(&self, image: &Path) -> bool {
        let Some(image) = absolute_parts(image.as_os_str(), self.windows_rules) else {
            return false;
        };
        self.dirs
            .iter()
            .any(|dir| image.names.len() > dir.len() && image.names.starts_with(dir))
    }

    /// The processes of the game in a process list.
    pub fn find<'a>(&self, processes: &'a [ProcessInfo]) -> Vec<MatchedProcess<'a>> {
        processes
            .iter()
            .filter_map(|process| {
                Some(MatchedProcess {
                    process,
                    by: self.match_one(process)?,
                })
            })
            .collect()
    }

    fn match_one(&self, process: &ProcessInfo) -> Option<MatchedBy> {
        let name = name_key(&process.exe_name, self.windows_rules);
        if self.excluded.contains(&name) {
            return None;
        }
        match &process.image {
            Some(image) => self.contains(image).then_some(MatchedBy::ImagePath),
            None => {
                let ours = process.session.is_some() && process.session == self.session;
                let listed = self.names_when_hidden.contains(&name);
                (ours && listed).then_some(MatchedBy::ExeNameOnly)
            }
        }
    }

    /// Sets the session name-only matches must come from. Only for tests.
    #[cfg(test)]
    fn in_session(mut self, session: Option<u32>) -> Self {
        self.session = session;
        self
    }
}

// Not derived: the folders hold the user's name.
impl std::fmt::Debug for InstallDirMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("InstallDirMatcher")
            .field("dirs", &self.dirs.len())
            .field("excluded", &self.excluded.len())
            .field("names_when_hidden", &self.names_when_hidden.len())
            .finish()
    }
}

/// An absolute path split into names, ready to compare.
struct Parts {
    /// Empty parts and `.` dropped, letters case-folded under the Windows
    /// rules. `..` stays a name: the OS never reports it, so a folder
    /// holding it simply matches nothing.
    names: Vec<String>,
    /// How many of the first names are the root: a drive (`C:`) is one, a
    /// server and a share are two, the Linux `/` is none.
    root: usize,
}

/// Splits an absolute path, or `None` if it is not absolute.
fn absolute_parts(path: &OsStr, windows_rules: bool) -> Option<Parts> {
    let text = path.to_string_lossy();
    if !windows_rules {
        let rest = text.strip_prefix('/')?;
        return Some(Parts {
            names: names(rest.split('/'), false),
            root: 0,
        });
    }
    let text = text.replace('/', "\\");
    // The long-path (`\\?\`) and device (`\\.\`) forms name the same files
    // as the plain forms.
    let strip = |prefixes: &[&str]| prefixes.iter().find_map(|p| text.strip_prefix(p));
    let (rest, is_share) = if let Some(rest) = strip(&[r"\\?\UNC\", r"\\.\UNC\"]) {
        (rest, true)
    } else if let Some(rest) = strip(&[r"\\?\", r"\\.\"]) {
        (rest, false)
    } else if let Some(rest) = strip(&[r"\\"]) {
        (rest, true)
    } else {
        (text.as_str(), false)
    };
    if is_share {
        // `\\server\share\...`: the server and the share are the root.
        let names = names(rest.split('\\'), true);
        return (names.len() >= 2).then_some(Parts { names, root: 2 });
    }
    let mut segments = rest.split('\\');
    let drive = segments.next()?;
    let is_drive = drive.len() == 2
        && drive.ends_with(':')
        && drive.starts_with(|c: char| c.is_ascii_alphabetic());
    if !is_drive {
        // `Games\x`, or `C:Games\x` (relative to the drive's current
        // folder), or a volume name we do not handle.
        return None;
    }
    let mut all = vec![drive.to_ascii_uppercase()];
    all.extend(names(segments, true));
    Some(Parts {
        names: all,
        root: 1,
    })
}

/// The names of path segments: empty ones and `.` dropped, case folded.
fn names<'a>(segments: impl Iterator<Item = &'a str>, windows_rules: bool) -> Vec<String> {
    segments
        .filter(|part| !part.is_empty() && *part != ".")
        .map(|part| fold_case(part, windows_rules))
        .collect()
}

fn name_key(name: &OsStr, windows_rules: bool) -> String {
    fold_case(&name.to_string_lossy(), windows_rules)
}

/// Upper-cases letter by letter: one letter to one letter, so `ß` stays
/// `ß` instead of turning into `SS`. Close to how NTFS compares names but
/// not the same table: a few letters that NTFS keeps apart compare equal
/// here (dotless `ı` and `I`, long `ſ` and `S`). That can only make the
/// match wider, never miss a game.
fn fold_case(text: &str, windows_rules: bool) -> String {
    if !windows_rules {
        return text.to_owned();
    }
    text.chars()
        .map(|c| {
            let mut upper = c.to_uppercase();
            match (upper.next(), upper.next()) {
                (Some(single), None) => single,
                _ => c,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::ffi::OsString;
    use std::path::PathBuf;

    use super::*;

    const OUR_SESSION: Option<u32> = Some(1);

    fn process(name: &str, image: Option<&str>) -> ProcessInfo {
        ProcessInfo {
            pid: 7,
            parent_pid: 1,
            exe_name: OsString::from(name),
            image: image.map(PathBuf::from),
            started: None,
            session: OUR_SESSION,
        }
    }

    fn windows(dirs: &[&str]) -> InstallDirMatcher {
        InstallDirMatcher::with_rules(dirs, true).in_session(OUR_SESSION)
    }

    fn linux(dirs: &[&str]) -> InstallDirMatcher {
        InstallDirMatcher::with_rules(dirs, false).in_session(OUR_SESSION)
    }

    #[test]
    fn a_program_inside_the_folder_matches_at_any_depth() {
        let m = windows(&[r"D:\Games\Fallout"]);
        assert!(m.contains(Path::new(r"D:\Games\Fallout\Fallout.exe")));
        assert!(m.contains(Path::new(r"D:\Games\Fallout\bin\x64\game.exe")));
        let m = linux(&["/games/fallout"]);
        assert!(m.contains(Path::new("/games/fallout/bin/game")));
    }

    #[test]
    fn a_folder_with_a_longer_name_does_not_match() {
        let m = windows(&[r"D:\Games\Fallout"]);
        assert!(!m.contains(Path::new(r"D:\Games\Fallout 2\Fallout2.exe")));
        assert!(!m.contains(Path::new(r"D:\Games\Fallout2.exe")));
        let m = linux(&["/games/fallout"]);
        assert!(!m.contains(Path::new("/games/fallout 2/game")));
    }

    #[test]
    fn a_longer_path_elsewhere_does_not_match() {
        let m = linux(&["/games/fallout"]);
        assert!(!m.contains(Path::new("/other/place/deep/game")));
    }

    #[test]
    fn the_folder_itself_is_not_a_program_inside_it() {
        let m = linux(&["/games/fallout"]);
        assert!(!m.contains(Path::new("/games/fallout")));
        assert!(!m.contains(Path::new("/games/fallout/")));
    }

    #[test]
    fn windows_ignores_case_separators_and_prefixes() {
        let m = windows(&[r"d:/games/FALLOUT\"]);
        assert!(m.contains(Path::new(r"D:\Games\Fallout\Fallout.exe")));
        assert!(m.contains(Path::new(r"\\?\D:\Games\Fallout\Fallout.exe")));
        assert!(m.contains(Path::new(r"\\.\D:\Games\Fallout\Fallout.exe")));
        assert!(m.contains(Path::new(r"D:\Games\.\Fallout\Fallout.exe")));
        let unc = windows(&[r"\\nas\games\Fallout"]);
        assert!(unc.contains(Path::new(r"\\?\UNC\nas\games\Fallout\f.exe")));
        assert!(!unc.contains(Path::new(r"\\nas\other\Fallout\f.exe")));
    }

    #[test]
    fn a_long_path_folder_one_level_under_a_drive_matches() {
        // `std::fs::canonicalize` returns this form.
        let m = windows(&[r"\\?\C:\Games"]);
        assert!(m.contains(Path::new(r"C:\Games\x.exe")));
        let unc = windows(&[r"\\?\UNC\nas\games\G"]);
        assert!(unc.contains(Path::new(r"\\nas\games\G\x.exe")));
    }

    #[test]
    fn windows_case_folding_is_letter_by_letter() {
        let m = windows(&[r"C:\Spiele\Straße"]);
        assert!(m.contains(Path::new(r"C:\SPIELE\STRAßE\game.exe")));
        assert!(!m.contains(Path::new(r"C:\SPIELE\STRASSE\game.exe")));
    }

    #[test]
    fn linux_compares_exactly() {
        let m = linux(&["/games/Fallout"]);
        assert!(!m.contains(Path::new("/games/fallout/game")));
        // On Linux a backslash is a letter of a name, not a separator.
        assert!(!m.contains(Path::new(r"/games/Fallout\game")));
    }

    #[test]
    fn roots_and_relative_folders_match_nothing() {
        let windows_dirs = [
            r"C:\",
            "C:",
            r"\\?\C:\",
            r"\\.\C:\",
            r"Games\Fallout",
            r"C:Games\Fallout",
            r"\\nas\games",
            r"\\?\UNC\nas\games",
            "",
        ];
        for dir in windows_dirs {
            let m = windows(&[dir]);
            assert!(!m.contains(Path::new(r"C:\Games\Fallout\f.exe")), "{dir}");
            assert!(!m.contains(Path::new(r"C:\f.exe")), "{dir}");
            assert!(!m.contains(Path::new(r"\\nas\games\f.exe")), "{dir}");
        }
        for dir in ["/", "games/fallout", "games", ""] {
            let m = linux(&[dir]);
            assert!(!m.contains(Path::new("/games/fallout/f")), "{dir}");
        }
    }

    #[test]
    fn a_relative_image_matches_nothing() {
        let m = linux(&["/games/fallout"]);
        assert!(!m.contains(Path::new("games/fallout/f")));
    }

    #[test]
    fn any_of_several_folders_matches() {
        let m = linux(&["/games/a", "/mnt/b/a"]);
        assert!(m.contains(Path::new("/mnt/b/a/game")));
    }

    #[test]
    fn find_picks_by_path_skips_excluded_and_falls_back_to_names() {
        let list = [
            process("Game.exe", Some(r"D:\G\Game.exe")),
            process("CrashHandler.exe", Some(r"D:\G\CrashHandler.exe")),
            process("game.exe", None),
            process("other.exe", None),
            process("Game.exe", Some(r"D:\Other\Game.exe")),
        ];
        let m = windows(&[r"D:\G"])
            .excluding(["crashhandler.exe"])
            .or_by_name_when_hidden(["GAME.EXE"]);
        let found: Vec<_> = m
            .find(&list)
            .iter()
            .map(|hit| (hit.process.exe_name.clone(), hit.by))
            .collect();
        assert_eq!(
            found,
            [
                (OsString::from("Game.exe"), MatchedBy::ImagePath),
                (OsString::from("game.exe"), MatchedBy::ExeNameOnly),
            ]
        );
    }

    #[test]
    fn a_name_fallback_needs_the_users_own_session() {
        let service = ProcessInfo {
            session: Some(0),
            ..process("game.exe", None)
        };
        let unknown = ProcessInfo {
            session: None,
            ..process("game.exe", None)
        };
        let m = windows(&[r"D:\G"]).or_by_name_when_hidden(["game.exe"]);
        assert!(m.find(&[service, unknown.clone()]).is_empty());
        // Unknown on both sides is not "the same session" either.
        let blind = m.clone().in_session(None);
        assert!(blind.find(&[unknown]).is_empty());
        assert_eq!(m.find(&[process("game.exe", None)]).len(), 1);
    }

    #[test]
    fn a_name_fallback_never_beats_a_known_path() {
        let list = [process("game", Some("/elsewhere/game"))];
        let m = linux(&["/games/g"]).or_by_name_when_hidden(["game"]);
        assert!(m.find(&list).is_empty());
    }

    #[test]
    fn debug_hides_the_folders() {
        let m = linux(&["/srv/someone/games"]);
        let shown = format!("{m:?}");
        assert!(shown.contains("dirs: 1"));
        assert!(!shown.contains("someone"));
    }
}
