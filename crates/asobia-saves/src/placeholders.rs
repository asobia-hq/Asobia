//! The real values of placeholders on this computer, for one game, and
//! turning rules into patterns rooted at real folders.
//!
//! This crate does not ask the OS where Documents is: `asobia-platform`
//! does that, and the caller hands the answers in as plain paths. That
//! keeps this crate free of OS code and lets tests use any folders.
//!
//! Absolute paths live only in memory here. They never reach a manifest,
//! an error message or a `Debug` print: those use the placeholder form.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::path::{Component, Path, PathBuf};

use crate::glob::{GlobPart, GlobPiece};
use crate::names::{NameCase, RelPath, RootToken, name_problem};
use crate::rules::{Anchor, RulePart, RulePiece, SaveRule, Var};

/// At most this many patterns come out of one rule when value
/// placeholders have several values each.
pub const MAX_COMBINATIONS: usize = 64;

/// A value for a value placeholder that is not a plain name. It does not
/// repeat the value: `<osUserName>` is the user's name, and errors end up
/// in logs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the value for <{placeholder}> is not a plain name: {reason}")]
pub struct BadValue {
    pub placeholder: &'static str,
    pub reason: &'static str,
}

/// A folder for a placeholder that is not an absolute path.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the folder for <{0}> must be an absolute path")]
pub struct NotAbsolute(pub &'static str);

/// Why a rule gives no pattern on this computer. Not an error: a Linux
/// rule on Windows, or a game that is not installed, is normal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unresolved {
    /// This computer has no such folder, or the caller did not give it.
    NoFolder(Anchor),
    /// This computer has such a folder, but it cannot be found right now
    /// (Documents on a drive that is not plugged in). See
    /// [`Placeholders::set_unavailable`].
    Unavailable(Anchor),
    /// A value placeholder has no value (it is never turned into `*`).
    NoValue(Var),
    /// More than [`MAX_COMBINATIONS`] patterns.
    TooManyCombinations,
}

impl Unresolved {
    /// Whether this means saves were probably missed, so a snapshot must
    /// say it is incomplete. A folder this computer does not have is
    /// normal (a Linux rule on Windows). Not normal: too many combinations
    /// (the rule did apply, and nothing of it was looked at), a folder that
    /// cannot be found now, and a value placeholder with no value. Rules
    /// with `<storeUserId>`, `<storeGameId>` or `<game>` belong to one game
    /// in one store; whoever applies them must give their values, and a
    /// value left out (no account found, a store id forgotten) would
    /// otherwise make an empty snapshot that says it is complete.
    pub fn is_failure(&self) -> bool {
        matches!(
            self,
            Unresolved::TooManyCombinations | Unresolved::Unavailable(_) | Unresolved::NoValue(_)
        )
    }
}

impl fmt::Display for Unresolved {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Unresolved::NoFolder(a) => write!(f, "<{}> is not known on this computer", a.name()),
            Unresolved::Unavailable(a) => write!(f, "<{}> cannot be found right now", a.name()),
            Unresolved::NoValue(v) => write!(f, "<{}> has no value", v.name()),
            Unresolved::TooManyCombinations => {
                write!(f, "more than {MAX_COMBINATIONS} combinations of values")
            }
        }
    }
}

/// The values of the placeholders, and how names compare here.
#[derive(Clone)]
pub struct Placeholders {
    folders: BTreeMap<Anchor, PathBuf>,
    unavailable: BTreeSet<Anchor>,
    values: BTreeMap<Var, Vec<String>>,
    case: NameCase,
}

/// A rule with its placeholders filled in: a root folder and a pattern of
/// names below it. Made by [`Placeholders::expand`], used by the scan.
#[derive(Clone)]
pub(crate) struct RootPattern {
    pub(crate) root: RootToken,
    pub(crate) dir: PathBuf,
    pub(crate) parts: Vec<GlobPart>,
}

impl Placeholders {
    /// No folders and no values yet.
    pub fn new(case: NameCase) -> Self {
        Self {
            folders: BTreeMap::new(),
            unavailable: BTreeSet::new(),
            values: BTreeMap::new(),
            case,
        }
    }

    /// How names compare on this computer. It lives here because both
    /// [`Placeholders::rule_for_folder`] and the scan need it, and both get
    /// the placeholders anyway.
    pub fn case(&self) -> NameCase {
        self.case
    }

    /// Sets the folder a placeholder stands for. Replaces an earlier one.
    pub fn set_folder(&mut self, anchor: Anchor, dir: PathBuf) -> Result<(), NotAbsolute> {
        if !dir.is_absolute() {
            return Err(NotAbsolute(anchor.name()));
        }
        self.unavailable.remove(&anchor);
        self.folders.insert(anchor, dir);
        Ok(())
    }

    /// What every placeholder stands for now, one line each in a stable order: the
    /// folders, the folders known to be unavailable, the values. Two equal bindings
    /// resolve every rule to the same places. A restore's confirmation is bound to it,
    /// so a folder that moved between the plan and the restore makes the plan stale
    /// (`docs/spec/restore.md`). Holds absolute paths: never for a log or a message.
    pub fn binding(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (anchor, dir) in &self.folders {
            out.push(format!(
                "folder {} {}",
                anchor.name(),
                dir.to_string_lossy()
            ));
        }
        for anchor in &self.unavailable {
            out.push(format!("unavailable {}", anchor.name()));
        }
        for (var, values) in &self.values {
            for value in values {
                out.push(format!("value {} {value}", var.name()));
            }
        }
        out
    }

    /// Says that this computer has the folder, but it cannot be found now.
    /// Rules starting there are then unresolved as a failure: their saves
    /// may exist and were not looked at.
    pub fn set_unavailable(&mut self, anchor: Anchor) {
        self.folders.remove(&anchor);
        self.unavailable.insert(anchor);
    }

    /// Adds one value of a value placeholder (call it again for a second
    /// Steam account). The value must be a single plain name, so it can
    /// never add `/`, `..` or a wildcard to a rule.
    pub fn add_value(&mut self, var: Var, value: impl Into<String>) -> Result<(), BadValue> {
        let value = value.into();
        if let Some(reason) = name_problem(&value) {
            return Err(BadValue {
                placeholder: var.name(),
                reason,
            });
        }
        let values = self.values.entry(var).or_default();
        if !values.contains(&value) {
            values.push(value);
        }
        Ok(())
    }

    /// Fills in the placeholders of a rule. One pattern per combination of
    /// values, in the order the values were added.
    pub(crate) fn expand(&self, rule: &SaveRule) -> Result<Vec<RootPattern>, Unresolved> {
        let anchor = rule.anchor();
        let dir = match self.folders.get(&anchor) {
            Some(dir) => dir,
            None if self.unavailable.contains(&anchor) => {
                return Err(Unresolved::Unavailable(anchor));
            }
            None => return Err(Unresolved::NoFolder(anchor)),
        };
        let mut patterns: Vec<Vec<GlobPart>> = vec![Vec::new()];
        for part in rule.parts() {
            patterns = every_combination(patterns, &self.part_choices(part)?)?;
        }
        Ok(patterns
            .into_iter()
            .map(|parts| RootPattern {
                root: anchor.root_token(),
                dir: dir.clone(),
                parts,
            })
            .collect())
    }

    /// Every way to fill in one part of a rule.
    fn part_choices(&self, part: &RulePart) -> Result<Vec<GlobPart>, Unresolved> {
        let pieces = match part {
            RulePart::AnyDepth => return Ok(vec![GlobPart::AnyDepth]),
            RulePart::Name(pieces) => pieces,
        };
        let mut names: Vec<Vec<GlobPiece>> = vec![Vec::new()];
        for piece in pieces {
            let options = match piece {
                RulePiece::Plain(plain) => vec![plain.clone()],
                RulePiece::Value(var) => match self.values.get(var) {
                    // `add_value` never leaves an empty list behind.
                    Some(values) => values.iter().map(|v| GlobPiece::Text(v.clone())).collect(),
                    None => return Err(Unresolved::NoValue(*var)),
                },
            };
            names = every_combination(names, &options)?;
        }
        Ok(names.into_iter().map(GlobPart::Name).collect())
    }

    /// Turns a folder the user picked into a rule: the deepest folder
    /// placeholder that contains it, plus the rest of the path
    /// (`...\AppData\Roaming\Game` becomes `<winAppData>/Game`).
    ///
    /// `None` if no placeholder folder contains it, or if a name in the
    /// rest breaks the [`RelPath`] rules (then the rule could not find it).
    pub fn rule_for_folder(&self, path: &Path) -> Option<SaveRule> {
        let path_parts = component_names(path)?;
        let (anchor, used) = self
            .folders
            .iter()
            .filter_map(|(anchor, dir)| {
                let dir_parts = component_names(dir)?;
                let inside = dir_parts.len() <= path_parts.len()
                    && dir_parts
                        .iter()
                        .zip(&path_parts)
                        .all(|(a, b)| self.case.key(a) == self.case.key(b));
                inside.then_some((*anchor, dir_parts.len()))
            })
            .max_by_key(|(_, used)| *used)?;
        let rest = &path_parts[used..];
        let mut text = format!("<{}>", anchor.name());
        if !rest.is_empty() {
            let rest = RelPath::new(rest.join("/")).ok()?;
            text.push('/');
            text.push_str(rest.as_str());
        }
        SaveRule::parse(&text).ok()
    }

    // ----- added for restore (restore/) ----------------------------------

    /// The folder a folder placeholder stands for, if it was given. Restore
    /// writes below it, so it reads the folder the scan read.
    pub fn folder(&self, anchor: Anchor) -> Option<&Path> {
        self.folders.get(&anchor).map(PathBuf::as_path)
    }
}

/// Every list in `lists` extended by every one of `options`: two lists and
/// three options give six lists. Refuses to grow past
/// [`MAX_COMBINATIONS`].
fn every_combination<T: Clone>(
    lists: Vec<Vec<T>>,
    options: &[T],
) -> Result<Vec<Vec<T>>, Unresolved> {
    if lists.len() * options.len() > MAX_COMBINATIONS {
        return Err(Unresolved::TooManyCombinations);
    }
    Ok(lists
        .into_iter()
        .flat_map(|list| {
            options.iter().map(move |option| {
                let mut longer = list.clone();
                longer.push(option.clone());
                longer
            })
        })
        .collect())
}

/// The parts of an absolute path as text, with the drive and root first.
/// `None` for `..`, `.` or a part that is not valid Unicode.
fn component_names(path: &Path) -> Option<Vec<String>> {
    path.components()
        .map(|c| match c {
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                c.as_os_str().to_str().map(str::to_owned)
            }
            Component::CurDir | Component::ParentDir => None,
        })
        .collect()
}

// `Debug` by hand: the derived one would print absolute paths, which hold
// the user's name and end up in logs.
impl fmt::Debug for Placeholders {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Placeholders")
            .field(
                "folders",
                &self.folders.keys().map(|a| a.name()).collect::<Vec<_>>(),
            )
            .field(
                "values",
                &self.values.keys().map(|v| v.name()).collect::<Vec<_>>(),
            )
            .field("case", &self.case)
            .finish()
    }
}

// ----- added for restore: a pattern as rule text ------------------------

impl RootPattern {
    /// The pattern as a rule with only its folder placeholder left
    /// (`<root>/userdata/111/remote`), for the `rules` field of a manifest.
    /// Values are plain names, so the text reads back as the same pattern.
    pub(crate) fn text(&self) -> String {
        let mut text = format!("<{}>", self.root);
        for part in &self.parts {
            text.push('/');
            match part {
                GlobPart::AnyDepth => text.push_str("**"),
                GlobPart::Name(pieces) => {
                    for piece in pieces {
                        match piece {
                            GlobPiece::Text(plain) => text.push_str(plain),
                            GlobPiece::AnyRun => text.push('*'),
                            GlobPiece::AnyChar => text.push('?'),
                        }
                    }
                }
            }
        }
        text
    }
}

impl fmt::Debug for RootPattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RootPattern")
            .field("root", &self.root)
            .field("parts", &self.parts)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn abs(text: &str) -> PathBuf {
        // An absolute path on both Windows and Linux.
        std::env::temp_dir().join(text)
    }

    fn places() -> Placeholders {
        let mut p = Placeholders::new(NameCase::Insensitive);
        p.set_folder(Anchor::Home, abs("home")).unwrap();
        p.set_folder(Anchor::WinAppData, abs("home/AppData/Roaming"))
            .unwrap();
        p.set_folder(Anchor::Root, abs("steam")).unwrap();
        p
    }

    fn rule(text: &str) -> SaveRule {
        SaveRule::parse(text).unwrap()
    }

    #[test]
    fn folders_must_be_absolute_and_values_plain() {
        let mut p = places();
        assert_eq!(
            p.set_folder(Anchor::Base, PathBuf::from("relative")),
            Err(NotAbsolute("base"))
        );
        for bad in ["", "..", "a/b", "a\\b", "*", "x?", "con"] {
            assert!(p.add_value(Var::Game, bad).is_err(), "{bad:?}");
        }
        p.add_value(Var::Game, "Elden Ring").unwrap();
    }

    #[test]
    fn values_multiply_patterns() {
        let mut p = places();
        p.add_value(Var::StoreUserId, "111").unwrap();
        p.add_value(Var::StoreUserId, "222").unwrap();
        p.add_value(Var::StoreUserId, "111").unwrap(); // a repeat is ignored
        let patterns = p
            .expand(&rule("<root>/userdata/<storeUserId>/7/remote"))
            .unwrap();
        assert_eq!(patterns.len(), 2);
        assert_eq!(patterns[0].root.as_str(), "root");
        assert_eq!(patterns[0].dir, abs("steam"));
        assert_eq!(
            patterns[1].parts[1],
            GlobPart::Name(vec![GlobPiece::Text("222".into())])
        );
    }

    #[test]
    fn missing_folders_and_values_leave_the_rule_unresolved() {
        let p = places();
        assert_eq!(
            p.expand(&rule("<xdgData>/game")).unwrap_err(),
            Unresolved::NoFolder(Anchor::XdgData)
        );
        assert_eq!(
            p.expand(&rule("<home>/<game>")).unwrap_err(),
            Unresolved::NoValue(Var::Game)
        );
        assert_eq!(
            Unresolved::NoValue(Var::Game).to_string(),
            "<game> has no value"
        );
    }

    #[test]
    fn combinations_are_capped() {
        let mut p = places();
        for i in 0..9 {
            p.add_value(Var::StoreUserId, format!("u{i}")).unwrap();
            p.add_value(Var::StoreGameId, format!("g{i}")).unwrap();
        }
        // 9 * 9 = 81 patterns, over the cap, whether in one part or two.
        assert_eq!(
            p.expand(&rule("<home>/<storeUserId>/<storeGameId>"))
                .unwrap_err(),
            Unresolved::TooManyCombinations
        );
        assert_eq!(
            p.expand(&rule("<home>/<storeUserId><storeGameId>"))
                .unwrap_err(),
            Unresolved::TooManyCombinations
        );
        assert_eq!(p.expand(&rule("<home>/<storeUserId>")).unwrap().len(), 9);
    }

    #[test]
    fn a_picked_folder_becomes_a_rule_under_the_deepest_placeholder() {
        let p = places();
        let picked = abs("home/AppData/Roaming/Game/Saves");
        assert_eq!(
            p.rule_for_folder(&picked).unwrap().as_str(),
            "<winAppData>/Game/Saves"
        );
        let upper = abs("home/APPDATA/roaming/Game");
        assert_eq!(
            p.rule_for_folder(&upper).unwrap().as_str(),
            "<winAppData>/Game"
        );
        assert_eq!(p.rule_for_folder(&abs("home")).unwrap().as_str(), "<home>");
        assert!(p.rule_for_folder(&abs("elsewhere/Game")).is_none());
        assert!(p.rule_for_folder(&abs("home/bad:name")).is_none());

        let sensitive = Placeholders {
            case: NameCase::Sensitive,
            ..places()
        };
        assert_eq!(
            sensitive.rule_for_folder(&upper).unwrap().as_str(),
            "<home>/APPDATA/roaming/Game"
        );
    }

    /// A restore's confirmation is bound to what the placeholders stand for: a folder
    /// that moved (or went, or a value that changed) gives another binding; the same
    /// places set in another order give the same one.
    #[test]
    fn the_binding_changes_with_any_folder_or_value_and_only_then() {
        let mut a = places();
        a.set_folder(Anchor::Base, abs("games/A")).unwrap();
        let mut same = Placeholders::new(NameCase::Insensitive);
        same.set_folder(Anchor::Base, abs("games/A")).unwrap();
        same.set_folder(Anchor::Root, abs("steam")).unwrap();
        same.set_folder(Anchor::WinAppData, abs("home/AppData/Roaming"))
            .unwrap();
        same.set_folder(Anchor::Home, abs("home")).unwrap();
        assert_eq!(a.binding(), same.binding());

        let mut moved = a.clone();
        moved.set_folder(Anchor::Base, abs("games/B")).unwrap();
        assert_ne!(a.binding(), moved.binding(), "the base moved");
        let mut gone = a.clone();
        gone.set_unavailable(Anchor::Base);
        assert_ne!(a.binding(), gone.binding(), "the base is not there now");
        let mut valued = a.clone();
        valued.add_value(Var::Game, "Thing").unwrap();
        assert_ne!(a.binding(), valued.binding(), "a value more");
        assert_eq!(a.binding(), a.clone().binding());
    }

    #[test]
    fn debug_never_shows_absolute_paths() {
        let p = places();
        let shown = format!("{p:?} {:?}", p.expand(&rule("<home>/x")).unwrap());
        assert!(!shown.contains(&*std::env::temp_dir().to_string_lossy()));
        assert!(shown.contains("winAppData"));
    }

    proptest! {
        /// Folder -> rule -> pattern gives back the same folder and the
        /// same names (invariant 9: a rule never points outside its root).
        #[test]
        fn folder_rule_folder_round_trips(parts in proptest::collection::vec("[a-zA-Z0-9_]{1,8}", 0..5)) {
            prop_assume!(parts.iter().all(|part| name_problem(part).is_none()));
            let p = places();
            let mut picked = abs("home/AppData/Roaming");
            for part in &parts {
                picked.push(part);
            }
            let rule = p.rule_for_folder(&picked).unwrap();
            prop_assert_eq!(rule.anchor(), Anchor::WinAppData);
            let patterns = p.expand(&rule).unwrap();
            prop_assert_eq!(patterns.len(), 1);
            let mut back = patterns[0].dir.clone();
            for part in &patterns[0].parts {
                match part {
                    GlobPart::Name(pieces) => match pieces.as_slice() {
                        [GlobPiece::Text(text)] => back.push(text),
                        other => prop_assert!(false, "not plain text: {:?}", other),
                    },
                    GlobPart::AnyDepth => prop_assert!(false, "unexpected **"),
                }
            }
            prop_assert_eq!(back, picked);
        }
    }

    #[test]
    fn exactly_the_limit_of_combinations_is_fine() {
        let mut p = places();
        for i in 0..8 {
            p.add_value(Var::StoreUserId, format!("u{i}")).unwrap();
            p.add_value(Var::StoreGameId, format!("g{i}")).unwrap();
        }
        let rule = rule("<home>/<storeUserId>/<storeGameId>");
        assert_eq!(p.expand(&rule).unwrap().len(), MAX_COMBINATIONS);
    }

    #[test]
    fn only_some_unresolved_rules_are_failures() {
        assert!(!Unresolved::NoFolder(Anchor::XdgData).is_failure());
        assert!(Unresolved::NoValue(Var::Game).is_failure());
        assert!(Unresolved::NoValue(Var::StoreUserId).is_failure());
        assert!(Unresolved::Unavailable(Anchor::WinDocuments).is_failure());
        assert!(Unresolved::TooManyCombinations.is_failure());
        let shown = format!("{:?}", p_expand_debug());
        assert!(shown.contains("RootPattern") && shown.contains("home"));
    }

    fn p_expand_debug() -> Vec<RootPattern> {
        places().expand(&rule("<home>/x")).unwrap()
    }
}
