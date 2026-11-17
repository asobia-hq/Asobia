//! `Kv`: the tree a text VDF file is read into.
//!
//! Steam's KeyValues are ordered lists of `key -> value`, where a value is
//! a string or another list. Keys repeat sometimes and their letter case
//! varies between files (`StateFlags`, `installdir`), so lookups ignore
//! case and take the first match.
//!
//! Strings borrow from the file's bytes whenever they can (no escapes,
//! valid UTF-8), so the tree costs little more than the file itself.

use std::borrow::Cow;

use crate::numbers::parse_u64;

/// One value in a KeyValues tree, borrowing from the file's bytes.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kv<'a> {
    Obj(Vec<(Cow<'a, str>, Kv<'a>)>),
    Str(Cow<'a, str>),
}

impl<'a> Kv<'a> {
    /// The first child named `key`, ignoring ASCII letter case.
    pub(crate) fn get(&self, key: &str) -> Option<&Kv<'a>> {
        self.entries()
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Follows `keys` one level each.
    pub(crate) fn get_path(&self, keys: &[&str]) -> Option<&Kv<'a>> {
        keys.iter().try_fold(self, |node, key| node.get(key))
    }

    /// The children, or nothing for a plain value.
    pub(crate) fn entries(&self) -> &[(Cow<'a, str>, Kv<'a>)] {
        match self {
            Kv::Obj(entries) => entries,
            Kv::Str(_) => &[],
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Kv::Str(s) => Some(s),
            Kv::Obj(_) => None,
        }
    }

    /// The text of the child `key`, if it is text.
    pub(crate) fn str_of(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Kv::as_str)
    }

    /// The whole number in the child `key`, if it is written as one
    /// (digits only, see [`parse_u64`]).
    pub(crate) fn u64_of(&self, key: &str) -> Option<u64> {
        self.str_of(key).and_then(parse_u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lookups_ignore_case_and_take_the_first_match() {
        let tree = Kv::Obj(vec![
            (
                "A".into(),
                Kv::Obj(vec![("n".into(), Kv::Str("42".into()))]),
            ),
            ("a".into(), Kv::Str("second".into())),
        ]);
        assert_eq!(tree.get_path(&["a", "N"]).and_then(Kv::as_str), Some("42"));
        assert_eq!(tree.get("a").and_then(|a| a.u64_of("n")), Some(42));
        assert_eq!(tree.str_of("missing"), None);
        let signed = Kv::Obj(vec![("n".into(), Kv::Str("+4".into()))]);
        assert_eq!(signed.u64_of("n"), None);
    }
}
