//! Matching names against the wildcard parts of a rule.
//!
//! Only three things are special: `*` (any run of characters, also none),
//! `?` (exactly one character) and `**` as a whole part (any number of
//! folders). Everything else, `[` and `]` included, is a plain character.
//! A wildcard never matches across `/`, because it only ever sees one name.
//!
//! A path is matched one name at a time, the way a folder walk meets it:
//! [`Progress`] is "how far into the pattern the names so far can be". It
//! is a set of positions, because `**` can take a folder or not, and both
//! may lead somewhere. Keeping the set (instead of trying each choice in
//! turn) makes every folder cost one step, however many `**` a pattern has.

use std::collections::BTreeSet;

use crate::names::NameCase;

/// One part of a path pattern, with no placeholders left in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GlobPart {
    /// `**`: any number of folders, also none.
    AnyDepth,
    /// One name, which may contain `*` and `?`.
    Name(Vec<GlobPiece>),
}

/// A piece of a name pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum GlobPiece {
    Text(String),
    /// `*`
    AnyRun,
    /// `?`
    AnyChar,
}

/// Whether a piece of a name names nothing of its own: `*`, `?`, or only dots
/// (so `*.*` names nothing: on Windows it is every file).
pub(crate) fn names_nothing(piece: &GlobPiece) -> bool {
    match piece {
        GlobPiece::AnyRun | GlobPiece::AnyChar => true,
        GlobPiece::Text(text) => text.chars().all(|c| c == '.'),
    }
}

impl GlobPart {
    /// Whether the name pattern matches `name`. [`GlobPart::AnyDepth`]
    /// is about folders, not names, and matches no single name here.
    pub(crate) fn matches(&self, name: &str, case: NameCase) -> bool {
        match self {
            GlobPart::AnyDepth => false,
            GlobPart::Name(pieces) => {
                let pattern = to_tokens(pieces, case);
                let name: Vec<char> = case.key(name).chars().collect();
                wildcard_match(&pattern, &name)
            }
        }
    }
}

/// How far into a pattern a path can be after the names seen so far.
///
/// Each position `i` means "the first `i` parts of the pattern have
/// matched". Position `pattern.len()` means the whole pattern has matched;
/// it stays once reached, because a matched folder is taken with
/// everything inside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Progress(BTreeSet<usize>);

impl Progress {
    /// Before any name: the start, and past any `**` there (it may take
    /// no folder).
    pub(crate) fn start(pattern: &[GlobPart]) -> Progress {
        Progress(skip_any_depth(pattern, BTreeSet::from([0])))
    }

    /// After one more name.
    pub(crate) fn step(&self, pattern: &[GlobPart], name: &str, case: NameCase) -> Progress {
        let mut next = BTreeSet::new();
        for &at in &self.0 {
            match pattern.get(at) {
                None => {
                    next.insert(at); // matched already: everything inside is too
                }
                Some(GlobPart::AnyDepth) => {
                    next.insert(at); // `**` takes this folder and goes on
                }
                Some(part) => {
                    if part.matches(name, case) {
                        next.insert(at + 1);
                    }
                }
            }
        }
        Progress(skip_any_depth(pattern, next))
    }

    /// Whether a part made only of text (no `*`, `?` or `**`) matches
    /// `name` from here: the rule names this entry outright, as
    /// `<winAppData>/Game` names `Game`.
    pub(crate) fn names_outright(&self, pattern: &[GlobPart], name: &str, case: NameCase) -> bool {
        self.0.iter().any(|&at| match pattern.get(at) {
            Some(part @ GlobPart::Name(pieces)) => {
                pieces.iter().all(|p| matches!(p, GlobPiece::Text(_))) && part.matches(name, case)
            }
            _ => false,
        })
    }

    /// Whether the whole pattern has matched.
    pub(crate) fn is_done(&self, pattern: &[GlobPart]) -> bool {
        self.0.contains(&pattern.len())
    }

    /// Whether no name can ever match from here: the walk need not go on.
    pub(crate) fn is_dead(&self) -> bool {
        self.0.is_empty()
    }
}

/// Adds, for every position at a `**`, the position after it (`**` may
/// take no folder at all), repeatedly for `**/**`.
fn skip_any_depth(pattern: &[GlobPart], mut at: BTreeSet<usize>) -> BTreeSet<usize> {
    let mut todo: Vec<usize> = at.iter().copied().collect();
    while let Some(i) = todo.pop() {
        if pattern.get(i) == Some(&GlobPart::AnyDepth) && at.insert(i + 1) {
            todo.push(i + 1);
        }
    }
    at
}

/// Whether a whole path (`["Game", "cache", "a.bin"]`) matches a pattern,
/// or lies inside a folder that does (see [`Progress`]).
pub(crate) fn path_matches(pattern: &[GlobPart], parts: &[&str], case: NameCase) -> bool {
    let mut progress = Progress::start(pattern);
    for part in parts {
        progress = progress.step(pattern, part, case);
        if progress.is_dead() {
            return false;
        }
    }
    progress.is_done(pattern)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token {
    Char(char),
    AnyRun,
    AnyChar,
}

fn to_tokens(pieces: &[GlobPiece], case: NameCase) -> Vec<Token> {
    let mut tokens = Vec::new();
    for piece in pieces {
        match piece {
            GlobPiece::Text(text) => tokens.extend(case.key(text).chars().map(Token::Char)),
            GlobPiece::AnyRun => tokens.push(Token::AnyRun),
            GlobPiece::AnyChar => tokens.push(Token::AnyChar),
        }
    }
    tokens
}

/// The classic wildcard match: walk both strings, and when a character
/// does not fit, go back to the last `*` and let it take one more
/// character. Linear in practice, never exponential.
fn wildcard_match(pattern: &[Token], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // Where the last `*` was, and how much of the name it had taken then.
    let mut last_star: Option<(usize, usize)> = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(Token::AnyRun) => {
                last_star = Some((p, n));
                p += 1;
            }
            Some(Token::AnyChar) => {
                p += 1;
                n += 1;
            }
            Some(Token::Char(c)) if *c == name[n] => {
                p += 1;
                n += 1;
            }
            _ => match last_star {
                Some((star_p, star_n)) => {
                    last_star = Some((star_p, star_n + 1));
                    p = star_p + 1;
                    n = star_n + 1;
                }
                None => return false,
            },
        }
    }
    pattern[p..].iter().all(|t| *t == Token::AnyRun)
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn name(text: &str) -> GlobPart {
        let mut pieces = Vec::new();
        for c in text.chars() {
            match c {
                '*' => pieces.push(GlobPiece::AnyRun),
                '?' => pieces.push(GlobPiece::AnyChar),
                c => pieces.push(GlobPiece::Text(c.to_string())),
            }
        }
        GlobPart::Name(pieces)
    }

    #[test]
    fn wildcards_match_within_a_name() {
        let s = NameCase::Sensitive;
        assert!(name("*.sav").matches("slot1.sav", s));
        assert!(name("*.sav").matches(".sav", s));
        assert!(!name("*.sav").matches("slot1.sav.bak", s));
        assert!(name("slot?.sav").matches("slot1.sav", s));
        assert!(!name("slot?.sav").matches("slot.sav", s));
        assert!(name("*a*b*").matches("xaxxbx", s));
        assert!(!name("*a*b*").matches("xbxa", s));
        assert!(
            name("[x]").matches("[x]", s),
            "brackets are plain characters"
        );
        assert!(!name("[x]").matches("x", s));
        assert!(name("*").matches("anything", s));
    }

    #[test]
    fn letter_case_follows_the_rule() {
        assert!(name("Save*.DAT").matches("save1.dat", NameCase::Insensitive));
        assert!(!name("Save*.DAT").matches("save1.dat", NameCase::Sensitive));
        assert!(!GlobPart::AnyDepth.matches("x", NameCase::Sensitive));
    }

    #[test]
    fn any_depth_takes_any_number_of_folders() {
        let s = NameCase::Sensitive;
        let pattern = [GlobPart::AnyDepth, name("*.log")];
        assert!(path_matches(&pattern, &["a.log"], s));
        assert!(path_matches(&pattern, &["x", "y", "a.log"], s));
        assert!(!path_matches(&pattern, &["x", "a.txt"], s));
        assert!(!path_matches(&pattern, &[], s));
        let cache = [GlobPart::AnyDepth, name("cache")];
        assert!(path_matches(&cache, &["Game", "cache"], s));
        assert!(
            path_matches(&cache, &["Game", "cache", "x"], s),
            "inside a matched folder"
        );
        assert!(!path_matches(&cache, &["Game", "cached"], s));
        assert!(path_matches(&[name("a"), name("b")], &["a", "b"], s));
        assert!(!path_matches(&[name("a"), name("b")], &["a"], s));
    }

    /// Found by review: ten `**` against a deep path used to take half a
    /// minute; with progress sets it is one step per name.
    #[test]
    fn many_any_depths_stay_fast() {
        let mut pattern = vec![GlobPart::AnyDepth; 10];
        pattern.push(name("never"));
        let parts = vec!["a"; 40];
        let started = std::time::Instant::now();
        assert!(!path_matches(&pattern, &parts, NameCase::Sensitive));
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
    }

    proptest! {
        /// A pattern with no wildcards matches exactly its own text.
        #[test]
        fn plain_text_matches_only_itself(a in "[a-zA-Z.]{0,6}", b in "[a-zA-Z.]{0,6}") {
            let pattern = GlobPart::Name(vec![GlobPiece::Text(a.clone())]);
            prop_assert_eq!(pattern.matches(&b, NameCase::Sensitive), a == b);
            prop_assert_eq!(
                pattern.matches(&b, NameCase::Insensitive),
                a.to_uppercase() == b.to_uppercase()
            );
        }

        /// `*` alone matches every name; `*x*` matches exactly the names
        /// that contain `x`.
        #[test]
        fn stars_agree_with_contains(text in "[a-z]{0,8}") {
            prop_assert!(name("*").matches(&text, NameCase::Sensitive));
            prop_assert_eq!(name("*x*").matches(&text, NameCase::Sensitive), text.contains('x'));
        }
    }
}
