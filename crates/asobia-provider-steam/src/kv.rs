//! `Kv`: the tree both VDF formats are read into.
//!
//! Steam's KeyValues are ordered lists of `key -> value`, where a value is
//! a string or another list. The binary form adds numbers. Keys repeat
//! sometimes and their letter case varies between files (`StateFlags`,
//! `installdir`), so lookups ignore case and take the first match.

/// One value in a KeyValues tree.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kv {
    Obj(Vec<(String, Kv)>),
    Str(String),
    Int(i64),
    /// A binary value we do not need (float, color, wide string).
    Other,
}

impl Kv {
    /// The first child named `key`, ignoring ASCII letter case.
    pub(crate) fn get(&self, key: &str) -> Option<&Kv> {
        self.entries()
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    }

    /// Follows `keys` one level each.
    pub(crate) fn get_path(&self, keys: &[&str]) -> Option<&Kv> {
        keys.iter().try_fold(self, |node, key| node.get(key))
    }

    /// The children, or nothing for a plain value.
    pub(crate) fn entries(&self) -> &[(String, Kv)] {
        match self {
            Kv::Obj(entries) => entries,
            Kv::Str(_) | Kv::Int(_) | Kv::Other => &[],
        }
    }

    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Kv::Str(s) => Some(s),
            Kv::Obj(_) | Kv::Int(_) | Kv::Other => None,
        }
    }

    /// A non-negative whole number, written as text or stored as one.
    pub(crate) fn as_u64(&self) -> Option<u64> {
        match self {
            Kv::Str(s) => s.trim().parse().ok(),
            Kv::Int(n) => u64::try_from(*n).ok(),
            Kv::Obj(_) | Kv::Other => None,
        }
    }

    /// The text of the child `key`, if it is text.
    pub(crate) fn str_of(&self, key: &str) -> Option<&str> {
        self.get(key).and_then(Kv::as_str)
    }

    /// The number in the child `key`, if it is one.
    pub(crate) fn u64_of(&self, key: &str) -> Option<u64> {
        self.get(key).and_then(Kv::as_u64)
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
                Kv::Obj(vec![("n".into(), Kv::Str(" 42 ".into()))]),
            ),
            ("a".into(), Kv::Str("second".into())),
        ]);
        assert_eq!(tree.get_path(&["a", "N"]).and_then(Kv::as_u64), Some(42));
        assert_eq!(Kv::Int(-1).as_u64(), None);
        assert_eq!(tree.str_of("missing"), None);
    }
}
