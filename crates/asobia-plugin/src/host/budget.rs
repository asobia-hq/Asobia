//! A plugin's answer is measured before it is read into its type.
//!
//! The line limit bounds the text, not what the text becomes: a million
//! tiny entries (`{"root":"a"}`) fit in a few megabytes and would become a
//! million structures of a hundred bytes each. So the answer is walked
//! once without keeping anything (no tree, no strings), counting every
//! array element and object member and the length of every string, and is
//! refused before any typed reading when it goes over a budget. The
//! budget is far above what a real scan needs (a library of a few hundred
//! games is a few thousand values; the provider's own caps, 20 000 copies
//! that cannot be reached and 256 accounts, stay under it).

use std::cell::Cell;
use std::fmt;

use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};

/// Every array element and object member of one answer, together.
pub const MAX_VALUES: usize = 300_000;
/// The elements of one array.
pub const MAX_ARRAY: usize = 100_000;
/// The bytes of one string (a path, a name).
pub const MAX_STRING: usize = 64 * 1024;

/// Whether `json` stays within the budget (and is JSON at all).
pub(super) fn fits(json: &str) -> bool {
    let left = Cell::new(MAX_VALUES);
    let mut reader = serde_json::Deserializer::from_str(json);
    Count { left: &left }.deserialize(&mut reader).is_ok() && reader.end().is_ok()
}

#[derive(Clone, Copy)]
struct Count<'b> {
    left: &'b Cell<usize>,
}

impl Count<'_> {
    fn spend<E: de::Error>(&self) -> Result<(), E> {
        match self.left.get().checked_sub(1) {
            Some(left) => {
                self.left.set(left);
                Ok(())
            }
            None => Err(E::custom("over the budget")),
        }
    }
}

impl<'de> DeserializeSeed<'de> for Count<'_> {
    type Value = ();

    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Count<'_> {
    type Value = ();

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("any JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_none<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E: de::Error>(self, text: &str) -> Result<(), E> {
        if text.len() > MAX_STRING {
            return Err(E::custom("a string over the budget"));
        }
        Ok(())
    }

    fn visit_borrowed_str<E: de::Error>(self, text: &'de str) -> Result<(), E> {
        self.visit_str(text)
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut n = 0usize;
        while seq.next_element_seed(self)?.is_some() {
            n += 1;
            if n > MAX_ARRAY {
                return Err(de::Error::custom("an array over the budget"));
            }
            self.spend()?;
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        while map.next_key_seed(self)?.is_some() {
            map.next_value_seed(self)?;
            self.spend()?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_answer_fits_and_a_swarm_of_tiny_values_does_not() {
        assert!(fits(
            r#"{"copies":[{"external_id":"10","title":"Ten"}],"health":{"state":"ok","issues":[]}}"#
        ));
        let swarm = format!("[{}]", vec![r#"{"root":"a"}"#; MAX_ARRAY + 1].join(","));
        assert!(!fits(&swarm));
        let wide = format!(
            "[{}]",
            vec![format!("[{}]", vec!["0"; 50_000].join(",")); 7].join(",")
        );
        assert!(!fits(&wide), "the whole answer has a budget too");
        let long = format!("{{\"title\":\"{}\"}}", "x".repeat(MAX_STRING + 1));
        assert!(!fits(&long));
        let escaped = format!("{{\"title\":\"{}\"}}", "\\u0041".repeat(1000));
        assert!(fits(&escaped));
        assert!(!fits("not json"));
        assert!(!fits("{} trailing"));
    }
}
