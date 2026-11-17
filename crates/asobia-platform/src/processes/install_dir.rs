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
/// both `\` and `/` separate parts; on Linux the comparison is exact and
/// only `/` separates. Links are never followed: the image path is
/// compared as the OS reports it. If an install folder is reached through
/// a link, pass the folder in both forms.
///
/// A folder that is not absolute, or is the root of a drive, matches
/// nothing: it would match half the system.
#[derive(Clone)]
pub struct InstallDirMatcher {
    dirs: Vec<Vec<String>>,
    excluded: HashSet<String>,
    names_when_hidden: HashSet<String>,
    windows_rules: bool,
}

/// How a process was matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatchedBy {
    /// Its image path lies inside an install folder.
    ImagePath,
    /// Its image path could not be read (an elevated or foreign process),
    /// but its exe name is one the caller listed for this game. Weaker:
    /// two games can share an exe name.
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
            .filter_map(|dir| install_dir_parts(dir.as_ref().as_os_str(), windows_rules))
            .collect();
        Self {
            dirs,
            excluded: HashSet::new(),
            names_when_hidden: HashSet::new(),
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
    /// read. Usually the `.exe` files found in the install folder.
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

    /// Whether a program file lies inside one of the install folders.
    pub fn contains(&self, image: &Path) -> bool {
        let parts = path_parts(image.as_os_str(), self.windows_rules);
        self.dirs
            .iter()
            .any(|dir| parts.len() > dir.len() && parts.starts_with(dir))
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
            None => self
                .names_when_hidden
                .contains(&name)
                .then_some(MatchedBy::ExeNameOnly),
        }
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

/// The parts of an install folder, or `None` if it may not be used: not
/// absolute, or a root.
fn install_dir_parts(dir: &OsStr, windows_rules: bool) -> Option<Vec<String>> {
    let text = dir.to_string_lossy();
    let parts = path_parts(dir, windows_rules);
    let (absolute, min_parts) = if windows_rules {
        let unc = text.starts_with(r"\\") || text.starts_with("//");
        let drive = parts
            .first()
            .is_some_and(|p| p.len() == 2 && p.ends_with(':'));
        // `C:\x` is a drive and one name; `\\server\share\x` is two parts
        // of root and one name.
        (unc || drive, if unc { 3 } else { 2 })
    } else {
        (text.starts_with('/'), 1)
    };
    (absolute && parts.len() >= min_parts).then_some(parts)
}

/// Splits a path into its names, ready to compare: empty parts and `.`
/// dropped, Windows long-path prefixes removed, letters case-folded under
/// the Windows rules. `..` stays a name: the OS never reports it, so a
/// folder holding it simply matches nothing.
fn path_parts(path: &OsStr, windows_rules: bool) -> Vec<String> {
    let text = path.to_string_lossy();
    let parts: Vec<&str> = if windows_rules {
        let text = text
            .strip_prefix(r"\\?\UNC\")
            .or_else(|| text.strip_prefix(r"\\?\"))
            .unwrap_or(&text);
        text.split(['\\', '/']).collect()
    } else {
        text.split('/').collect()
    };
    parts
        .into_iter()
        .filter(|part| !part.is_empty() && *part != ".")
        .map(|part| fold_case(part, windows_rules))
        .collect()
}

fn name_key(name: &OsStr, windows_rules: bool) -> String {
    fold_case(&name.to_string_lossy(), windows_rules)
}

/// Upper-cases letter by letter, as NTFS compares names: one letter to one
/// letter, so `ß` stays `ß` instead of turning into `SS`.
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

    fn process(name: &str, image: Option<&str>) -> ProcessInfo {
        ProcessInfo {
            pid: 7,
            parent_pid: 1,
            exe_name: OsString::from(name),
            image: image.map(PathBuf::from),
            started: None,
        }
    }

    fn windows(dirs: &[&str]) -> InstallDirMatcher {
        InstallDirMatcher::with_rules(dirs, true)
    }

    fn linux(dirs: &[&str]) -> InstallDirMatcher {
        InstallDirMatcher::with_rules(dirs, false)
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
        assert!(m.contains(Path::new(r"D:\Games\.\Fallout\Fallout.exe")));
        let unc = windows(&[r"\\nas\games\Fallout"]);
        assert!(unc.contains(Path::new(r"\\?\UNC\nas\games\Fallout\f.exe")));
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
        for dir in [r"C:\", "C:", r"Games\Fallout", r"\\nas\games", ""] {
            let m = windows(&[dir]);
            assert!(!m.contains(Path::new(r"C:\Games\Fallout\f.exe")), "{dir}");
            assert!(!m.contains(Path::new(r"\\nas\games\f.exe")), "{dir}");
        }
        for dir in ["/", "games/fallout", ""] {
            assert!(
                !linux(&[dir]).contains(Path::new("/games/fallout/f")),
                "{dir}"
            );
        }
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
    fn a_name_fallback_never_beats_a_known_path() {
        let list = [process("game", Some("/elsewhere/game"))];
        let m = linux(&["/games/g"]).or_by_name_when_hidden(["game"]);
        assert!(m.find(&list).is_empty());
    }

    #[test]
    fn debug_hides_the_folders() {
        let m = linux(&["/srv/someone/games"]);
        assert!(!format!("{m:?}").contains("someone"));
    }
}
