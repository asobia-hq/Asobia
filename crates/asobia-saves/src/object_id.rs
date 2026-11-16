//! The name of a stored file: the BLAKE3 hash of its uncompressed content.
//!
//! In manifests it is written as `b3:<64 hex>`. On disk the object lives at
//! `objects/<first 2 hex>/<other 62 hex>`.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::names::InvalidName;

const PREFIX: &str = "b3:";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct ObjectId([u8; 32]);

impl ObjectId {
    pub fn from_hash(hash: blake3::Hash) -> Self {
        Self(*hash.as_bytes())
    }

    /// The id of some content, hashed in one go. Handy in tests; the vault
    /// itself hashes while streaming.
    pub fn of(content: &[u8]) -> Self {
        Self::from_hash(blake3::hash(content))
    }

    /// 64 lowercase hex characters.
    pub fn to_hex(&self) -> String {
        blake3::Hash::from_bytes(self.0).to_hex().to_string()
    }

    /// Where the object lives, relative to the vault folder.
    pub fn vault_path(&self) -> PathBuf {
        let hex = self.to_hex();
        let (dir, file) = hex.split_at(2);
        Path::new("objects").join(dir).join(file)
    }

    /// Parses `b3:<64 hex>`.
    pub fn parse(text: &str) -> Result<Self, InvalidName> {
        let fail = |reason| InvalidName {
            what: "object id",
            value: text.to_string(),
            reason,
        };
        let hex = text
            .strip_prefix(PREFIX)
            .ok_or_else(|| fail("must start with \"b3:\""))?;
        if hex.len() != 64
            || !hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(fail("must have 64 lowercase hex characters"));
        }
        blake3::Hash::from_hex(hex)
            .map(Self::from_hash)
            .map_err(|_| fail("is not valid hex"))
    }
}

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{PREFIX}{}", self.to_hex())
    }
}

impl fmt::Debug for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl TryFrom<String> for ObjectId {
    type Error = InvalidName;
    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::parse(&value)
    }
}

impl From<ObjectId> for String {
    fn from(value: ObjectId) -> String {
        value.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_form_round_trips() {
        let id = ObjectId::of(b"hello");
        let text = id.to_string();
        assert!(text.starts_with("b3:"));
        assert_eq!(text.len(), 3 + 64);
        assert_eq!(ObjectId::parse(&text).unwrap(), id);
    }

    #[test]
    fn path_splits_after_two_characters() {
        let id = ObjectId::of(b"hello");
        let hex = id.to_hex();
        assert_eq!(
            id.vault_path(),
            Path::new("objects").join(&hex[..2]).join(&hex[2..])
        );
    }

    #[test]
    fn bad_text_is_rejected() {
        let hex = ObjectId::of(b"x").to_hex();
        for bad in [
            hex.clone(),
            format!("sha:{hex}"),
            format!("b3:{}", &hex[1..]),
            format!("b3:{}", hex.to_uppercase()),
        ] {
            assert!(ObjectId::parse(&bad).is_err(), "{bad:?} should be rejected");
        }
    }

    #[test]
    fn debug_shows_the_manifest_form() {
        let id = ObjectId::of(b"x");
        assert_eq!(format!("{id:?}"), id.to_string());
    }
}
