//! Settings (`setting`): a key and a JSON value. The meaning of each key
//! belongs to the code that uses it; the store only keeps the value.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::access::{Reader, Writer};
use crate::codec::{json_from_db, json_to_db, time_to_db};
use crate::error::{Result, StoreError};

impl Writer<'_> {
    pub fn set_setting<T: Serialize + ?Sized>(
        &self,
        key: &str,
        value: &T,
        now: Timestamp,
    ) -> Result<()> {
        if key.is_empty() {
            return Err(StoreError::invalid("setting key", "must not be empty"));
        }
        self.conn().execute(
            "INSERT INTO setting (key, value_json, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT (key) DO UPDATE SET
                 value_json = excluded.value_json, updated_at = excluded.updated_at",
            params![key, json_to_db("setting", value)?, time_to_db(now)?],
        )?;
        Ok(())
    }

    /// Removes a setting (back to its default). Returns whether it was set.
    pub fn remove_setting(&self, key: &str) -> Result<bool> {
        let n = self
            .conn()
            .execute("DELETE FROM setting WHERE key = ?1", [key])?;
        Ok(n > 0)
    }
}

impl Reader<'_> {
    /// A setting, or `None` if it is not set.
    pub fn setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        self.conn()
            .query_row(
                "SELECT value_json FROM setting WHERE key = ?1",
                [key],
                |r| r.get::<_, String>(0),
            )
            .optional()?
            .map(|json| json_from_db("setting", &json))
            .transpose()
    }
}
