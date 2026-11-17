//! Identifiers that come from outside Asobia: which provider, which game
//! in that provider, which account.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A provider's id: `steam`, `manual`, later `plugin:<id>`. An open set,
/// not an enum: a new store must not need a change here.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProviderId(pub String);

/// A game's id inside its provider. For Steam it is the app id in decimal
/// (`"1245620"`). It is also the value of `<storeGameId>` in save rules.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ExternalId(pub String);

/// An account's id inside its provider, stable across scans. For Steam it
/// is the 32-bit account id in decimal: the name of the account's folder
/// in `userdata/`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct AccountId(pub String);

impl fmt::Display for ProviderId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for ExternalId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl fmt::Display for AccountId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}
