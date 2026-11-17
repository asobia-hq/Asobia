//! Turning Rust values into column values and back: times, ids, flags,
//! enum words and JSON. One place, so every table spells them the same.

use jiff::Timestamp;
use serde::Serialize;
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::error::{Result, StoreError};

/// A time as stored: whole nanoseconds since 1970-01-01 UTC. That is the
/// precision of a manifest's `created_at`, so a rebuilt row equals the
/// original. `i64` lasts until the year 2262.
pub(crate) fn time_to_db(at: Timestamp) -> Result<i64> {
    i64::try_from(at.as_nanosecond())
        .map_err(|_| StoreError::invalid("time", "outside the years 1677 to 2262"))
}

pub(crate) fn time_from_db(table: &'static str, ns: i64) -> Result<Timestamp> {
    Timestamp::from_nanosecond(i128::from(ns)).map_err(|e| StoreError::bad_row(table, e))
}

pub(crate) fn opt_time_to_db(at: Option<Timestamp>) -> Result<Option<i64>> {
    at.map(time_to_db).transpose()
}

pub(crate) fn opt_time_from_db(table: &'static str, ns: Option<i64>) -> Result<Option<Timestamp>> {
    ns.map(|ns| time_from_db(table, ns)).transpose()
}

pub(crate) fn uuid_from_db(table: &'static str, text: &str) -> Result<Uuid> {
    Uuid::try_parse(text).map_err(|e| StoreError::bad_row(table, e))
}

pub(crate) fn opt_uuid_from_db(table: &'static str, text: Option<String>) -> Result<Option<Uuid>> {
    text.map(|t| uuid_from_db(table, &t)).transpose()
}

/// A count or size as stored. SQLite integers are signed.
pub(crate) fn count_to_db(what: &'static str, n: u64) -> Result<i64> {
    i64::try_from(n).map_err(|_| StoreError::invalid(what, "too large"))
}

pub(crate) fn count_from_db(table: &'static str, n: i64) -> Result<u64> {
    u64::try_from(n).map_err(|_| StoreError::bad_row(table, "negative count"))
}

/// The JSON word of a unit enum variant (`AppKind::Game` is `"game"`), so
/// the column holds the same word the contract uses on the wire.
pub(crate) fn word_to_db<T: Serialize>(what: &'static str, value: &T) -> Result<String> {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(word)) => Ok(word),
        Ok(_) => Err(StoreError::invalid(what, "not a plain word")),
        Err(e) => Err(StoreError::invalid(what, e.to_string())),
    }
}

pub(crate) fn word_from_db<T: DeserializeOwned>(table: &'static str, word: String) -> Result<T> {
    serde_json::from_value(serde_json::Value::String(word))
        .map_err(|e| StoreError::bad_row(table, e))
}

pub(crate) fn json_to_db<T: Serialize + ?Sized>(what: &'static str, value: &T) -> Result<String> {
    serde_json::to_string(value).map_err(|e| StoreError::invalid(what, e.to_string()))
}

pub(crate) fn json_from_db<T: DeserializeOwned>(table: &'static str, text: &str) -> Result<T> {
    serde_json::from_str(text).map_err(|e| StoreError::bad_row(table, e))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #[test]
        fn every_storable_time_comes_back_exactly(ns in i64::MIN..i64::MAX) {
            // Not every i64 is a jiff time (jiff stops at year -9999 and
            // 9999), but every jiff time inside i64 must round-trip.
            if let Ok(at) = Timestamp::from_nanosecond(i128::from(ns)) {
                let stored = time_to_db(at).map_err(|e| TestCaseError::fail(e.to_string()))?;
                prop_assert_eq!(stored, ns);
                let back = time_from_db("t", stored).map_err(|e| TestCaseError::fail(e.to_string()))?;
                prop_assert_eq!(back, at);
            }
        }
    }

    #[test]
    fn a_time_past_2262_is_refused_not_wrapped() {
        let far = Timestamp::from_second(10_000_000_000).unwrap_or(Timestamp::MAX);
        assert!(matches!(time_to_db(far), Err(StoreError::Invalid { .. })));
    }

    #[test]
    fn enum_words_are_the_wire_words() {
        let word = word_to_db("kind", &asobia_api::AppKind::Dlc).ok();
        assert_eq!(word.as_deref(), Some("dlc"));
        let back: Option<asobia_api::AppKind> = word_from_db("t", "demo".into()).ok();
        assert_eq!(back, Some(asobia_api::AppKind::Demo));
        assert!(word_from_db::<asobia_api::AppKind>("t", "nonsense".into()).is_err());
    }
}
