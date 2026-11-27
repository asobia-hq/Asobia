//! Save rules: text patterns like `<winAppData>/Game/*.sav` that say where
//! a game keeps its saves, and exclusions like `**/*.log`.
//!
//! The syntax follows the ludusavi manifest; the full description is in
//! `docs/spec/save-paths.md`. Reading a rule only checks its syntax. The
//! placeholders get real values in [`crate::placeholders`].

use std::fmt;

use crate::glob::{GlobPart, GlobPiece};
use crate::names::{RootToken, is_forbidden_char};

/// A rule or exclusion that could not be read.
///
/// It does not repeat the rule: a rule typed by hand may hold an absolute
/// path with the user's name, and errors end up in logs. The caller knows
/// which rule it passed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid rule: {reason}")]
pub struct RuleError {
    pub reason: &'static str,
}

impl RuleError {
    fn new(reason: &'static str) -> Self {
        Self { reason }
    }
}

/// A folder placeholder: the start of every rule, and the root of the
/// files it finds. The table in `docs/spec/save-paths.md` says what each
/// one is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Anchor {
    Root,
    Base,
    Home,
    WinAppData,
    WinLocalAppData,
    WinLocalAppDataLow,
    WinDocuments,
    WinPublic,
    WinProgramData,
    WinDir,
    XdgData,
    XdgConfig,
}

impl Anchor {
    pub const ALL: [Anchor; 12] = [
        Anchor::Root,
        Anchor::Base,
        Anchor::Home,
        Anchor::WinAppData,
        Anchor::WinLocalAppData,
        Anchor::WinLocalAppDataLow,
        Anchor::WinDocuments,
        Anchor::WinPublic,
        Anchor::WinProgramData,
        Anchor::WinDir,
        Anchor::XdgData,
        Anchor::XdgConfig,
    ];

    /// The name between `<` and `>`, which is also the root token.
    pub fn name(self) -> &'static str {
        match self {
            Anchor::Root => "root",
            Anchor::Base => "base",
            Anchor::Home => "home",
            Anchor::WinAppData => "winAppData",
            Anchor::WinLocalAppData => "winLocalAppData",
            Anchor::WinLocalAppDataLow => "winLocalAppDataLow",
            Anchor::WinDocuments => "winDocuments",
            Anchor::WinPublic => "winPublic",
            Anchor::WinProgramData => "winProgramData",
            Anchor::WinDir => "winDir",
            Anchor::XdgData => "xdgData",
            Anchor::XdgConfig => "xdgConfig",
        }
    }

    /// The root token the files found under this placeholder are stored
    /// under, such as `winAppData`.
    pub fn root_token(self) -> RootToken {
        // Every name above is a valid token; a test checks all of them.
        RootToken::known_valid(self.name())
    }

    /// The placeholder with this name (`winAppData`), if there is one.
    pub fn from_name(name: &str) -> Option<Anchor> {
        Anchor::ALL.into_iter().find(|a| a.name() == name)
    }
}

/// A value placeholder: one name inside a rule, such as the Steam account
/// id in `<root>/userdata/<storeUserId>/...`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Var {
    Game,
    StoreUserId,
    StoreGameId,
    OsUserName,
}

impl Var {
    pub const ALL: [Var; 4] = [
        Var::Game,
        Var::StoreUserId,
        Var::StoreGameId,
        Var::OsUserName,
    ];

    /// The name between `<` and `>`.
    pub fn name(self) -> &'static str {
        match self {
            Var::Game => "game",
            Var::StoreUserId => "storeUserId",
            Var::StoreGameId => "storeGameId",
            Var::OsUserName => "osUserName",
        }
    }

    fn from_name(name: &str) -> Option<Var> {
        Var::ALL.into_iter().find(|v| v.name() == name)
    }
}

/// One part of a rule after the folder placeholder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RulePart {
    /// `**`
    AnyDepth,
    Name(Vec<RulePiece>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RulePiece {
    /// A piece the name pattern already knows: text, `*` or `?`.
    Plain(GlobPiece),
    /// A value placeholder, filled in by [`crate::placeholders`].
    Value(Var),
}

/// A checked save rule, such as `<winAppData>/Game/*.sav`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveRule {
    text: String,
    anchor: Anchor,
    parts: Vec<RulePart>,
}

impl SaveRule {
    pub fn parse(text: &str) -> Result<SaveRule, RuleError> {
        let mut split = split_parts(text);
        let anchor = split
            .next()
            .and_then(|first| first.strip_prefix('<'))
            .and_then(|first| first.strip_suffix('>'))
            .and_then(Anchor::from_name)
            .ok_or_else(|| {
                RuleError::new("must start with a folder placeholder such as <winAppData>")
            })?;
        let parts = split
            .map(parse_part)
            .collect::<Result<_, _>>()
            .map_err(RuleError::new)?;
        Ok(SaveRule {
            text: text.to_owned(),
            anchor,
            parts,
        })
    }

    /// The rule as it was written.
    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub fn anchor(&self) -> Anchor {
        self.anchor
    }

    pub(crate) fn parts(&self) -> &[RulePart] {
        &self.parts
    }

    /// Whether the rule names no folder of its own: `<winAppData>`,
    /// `<home>/**`, `<base>/*`, `<home>/**/*.*` (a name of wildcards and dots
    /// names nothing either: `*.*` is every file). The scan warns about such a
    /// rule (`ScanWarning::WholeKnownFolder`); this is the same test before any
    /// scan, for rules a guessed layer gives (`save-paths.md`).
    pub fn takes_whole_folder(&self) -> bool {
        self.parts.iter().all(|part| match part {
            RulePart::AnyDepth => true,
            RulePart::Name(pieces) => pieces.iter().all(|p| match p {
                RulePiece::Plain(piece) => crate::glob::names_nothing(piece),
                RulePiece::Value(_) => false,
            }),
        })
    }

    /// Whether the rule walks a shared folder deep before naming a folder of
    /// its own: `<home>/**/*.sav`, `<winDocuments>/*/**/x` (every game's
    /// `.sav` files under the home folder). The game's own install folder
    /// (`<base>`) may be walked deep. Guessed rules like these are dropped
    /// (`save-paths.md`, decision of the author 27.11.2026 after the red team).
    pub fn walks_shared_folder(&self) -> bool {
        if self.anchor == Anchor::Base {
            return false;
        }
        for part in &self.parts {
            match part {
                RulePart::AnyDepth => return true,
                RulePart::Name(pieces) => {
                    let names_something = pieces.iter().any(|p| match p {
                        RulePiece::Plain(piece) => !crate::glob::names_nothing(piece),
                        RulePiece::Value(_) => true,
                    });
                    if names_something {
                        return false;
                    }
                }
            }
        }
        false
    }

    /// Whether a value placeholder (`<storeUserId>`) is left in the rule.
    pub(crate) fn has_values(&self) -> bool {
        self.parts.iter().any(|part| match part {
            RulePart::AnyDepth => false,
            RulePart::Name(pieces) => pieces.iter().any(|p| matches!(p, RulePiece::Value(_))),
        })
    }
}

impl fmt::Display for SaveRule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text)
    }
}

/// A checked exclusion, such as `**/*.log` or `**/shadercache`. It is
/// matched against the path of a file or folder inside its root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Exclusion {
    text: String,
    parts: Vec<GlobPart>,
}

impl Exclusion {
    /// Placeholders are not allowed in an exclusion: it is matched inside
    /// a root, wherever that root is.
    pub fn parse(text: &str) -> Result<Exclusion, RuleError> {
        let parts = split_parts(text)
            .map(|part| match parse_part(part)? {
                RulePart::AnyDepth => Ok(GlobPart::AnyDepth),
                RulePart::Name(pieces) => plain_pieces(pieces).map(GlobPart::Name),
            })
            .collect::<Result<_, _>>()
            .map_err(RuleError::new)?;
        Ok(Exclusion {
            text: text.to_owned(),
            parts,
        })
    }

    pub fn as_str(&self) -> &str {
        &self.text
    }

    pub(crate) fn parts(&self) -> &[GlobPart] {
        &self.parts
    }
}

/// The parts of a rule or exclusion, between the `/`. One `/` at the end
/// is ignored.
fn split_parts(text: &str) -> std::str::Split<'_, char> {
    text.strip_suffix('/').unwrap_or(text).split('/')
}

/// The pieces of a part, refusing value placeholders (exclusions have
/// none: they are matched inside a root, wherever that root is).
fn plain_pieces(pieces: Vec<RulePiece>) -> Result<Vec<GlobPiece>, &'static str> {
    pieces
        .into_iter()
        .map(|piece| match piece {
            RulePiece::Plain(plain) => Ok(plain),
            RulePiece::Value(_) => Err("placeholders are not allowed in an exclusion"),
        })
        .collect()
}

/// Reads one part of a rule (the text between two `/`).
fn parse_part(part: &str) -> Result<RulePart, &'static str> {
    if part == "**" {
        return Ok(RulePart::AnyDepth);
    }
    if part.is_empty() {
        return Err("has an empty part (double '/')");
    }
    if part == "." || part == ".." {
        return Err("'.' and '..' are not allowed");
    }
    let mut pieces = Vec::new();
    let mut text = String::new();
    let mut rest = part;
    while let Some(c) = rest.chars().next() {
        match c {
            '<' => {
                let end = rest.find('>').ok_or("a '<' without a '>'")?;
                let var = Var::from_name(&rest[1..end]).ok_or(
                    "unknown placeholder, or a folder placeholder that is not at the start",
                )?;
                flush_text(&mut text, &mut pieces)?;
                pieces.push(RulePiece::Value(var));
                rest = &rest[end + 1..];
                continue;
            }
            '*' | '?' => {
                flush_text(&mut text, &mut pieces)?;
                let piece = if c == '*' {
                    GlobPiece::AnyRun
                } else {
                    GlobPiece::AnyChar
                };
                // `a**b` means the same as `a*b`.
                if !(piece == GlobPiece::AnyRun
                    && pieces.last() == Some(&RulePiece::Plain(GlobPiece::AnyRun)))
                {
                    pieces.push(RulePiece::Plain(piece));
                }
            }
            _ => text.push(c),
        }
        rest = &rest[c.len_utf8()..];
    }
    flush_text(&mut text, &mut pieces)?;
    Ok(RulePart::Name(pieces))
}

/// Ends a run of plain text inside a part, checking its characters.
fn flush_text(text: &mut String, pieces: &mut Vec<RulePiece>) -> Result<(), &'static str> {
    if text.is_empty() {
        return Ok(());
    }
    // Only the characters are checked: the rules about the end of a name
    // and about device names are for whole names, and this may be a piece.
    if text.chars().any(is_forbidden_char) {
        return Err("characters Windows forbids in names (\\ : < > \" | and control characters)");
    }
    pieces.push(RulePiece::Plain(GlobPiece::Text(std::mem::take(text))));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_that_walk_a_shared_folder_deep() {
        for text in [
            "<home>/**/*.sav",
            "<winDocuments>/*/**/save.dat",
            "<winAppData>/**",
        ] {
            assert!(
                SaveRule::parse(text).unwrap().walks_shared_folder(),
                "{text}"
            );
        }
        for text in [
            "<base>/**/*.sav",
            "<winDocuments>/My Games/**/*.sav",
            "<root>/userdata/<storeUserId>/1/remote/**",
            "<home>/*.sav",
        ] {
            assert!(
                !SaveRule::parse(text).unwrap().walks_shared_folder(),
                "{text}"
            );
        }
    }

    #[test]
    fn every_placeholder_name_is_a_root_token() {
        for anchor in Anchor::ALL {
            assert_eq!(anchor.root_token().as_str(), anchor.name());
            assert_eq!(Anchor::from_name(anchor.name()), Some(anchor));
        }
        for var in Var::ALL {
            assert_eq!(Var::from_name(var.name()), Some(var));
        }
    }

    #[test]
    fn rules_are_read_into_parts() {
        let rule = SaveRule::parse("<root>/userdata/<storeUserId>/1245620/remote/*.sl?").unwrap();
        assert_eq!(rule.anchor(), Anchor::Root);
        assert_eq!(rule.parts().len(), 5);
        assert_eq!(
            rule.parts()[1],
            RulePart::Name(vec![RulePiece::Value(Var::StoreUserId)])
        );
        assert_eq!(
            rule.parts()[4],
            RulePart::Name(vec![
                RulePiece::Plain(GlobPiece::AnyRun),
                RulePiece::Plain(GlobPiece::Text(".sl".into())),
                RulePiece::Plain(GlobPiece::AnyChar),
            ])
        );
        let mixed = SaveRule::parse("<base>/<storeUserId>_save/**").unwrap();
        assert_eq!(
            mixed.parts()[0],
            RulePart::Name(vec![
                RulePiece::Value(Var::StoreUserId),
                RulePiece::Plain(GlobPiece::Text("_save".into())),
            ])
        );
        assert_eq!(mixed.parts()[1], RulePart::AnyDepth);
        assert!(
            SaveRule::parse("<winDocuments>")
                .unwrap()
                .parts()
                .is_empty()
        );
        assert_eq!(SaveRule::parse("<home>/Game/").unwrap().parts().len(), 1);
        assert_eq!(
            SaveRule::parse("<home>/a**b").unwrap().parts(),
            SaveRule::parse("<home>/a*b").unwrap().parts()
        );
    }

    #[test]
    fn bad_rules_are_refused() {
        for bad in [
            "",
            "Game/save",
            "D:/Games/x",
            "<nope>/x",
            "<game>/x",
            "<home>/<winAppData>/x",
            "<home>/../x",
            "<home>/./x",
            "<home>//x",
            "<home>/a:b",
            "<home>/a\\b",
            "<home>/<game",
            "<home>/a|b",
        ] {
            assert!(SaveRule::parse(bad).is_err(), "{bad:?} should be refused");
        }
    }

    #[test]
    fn exclusions_have_no_placeholders() {
        assert!(Exclusion::parse("**/*.log").is_ok());
        assert!(Exclusion::parse("cache/").is_ok());
        assert!(Exclusion::parse("<game>/x").is_err());
        assert!(Exclusion::parse("<home>/x").is_err());
        assert!(Exclusion::parse("a/../b").is_err());
    }

    #[test]
    fn rules_show_as_written() {
        let rule = SaveRule::parse("<home>/Game/").unwrap();
        assert_eq!(rule.to_string(), "<home>/Game/");
        assert_eq!(Exclusion::parse("**/*.log").unwrap().as_str(), "**/*.log");
        assert_eq!(
            RuleError::new("x").to_string(),
            "invalid rule: x",
            "the error never repeats the rule"
        );
    }
}
