//! Store accounts found on this computer.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::AccountId;

/// One store account that has used this computer.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    /// The name the store shows for the account (Steam: the persona name).
    /// Personal data: shown in the window, never logged. `Debug` hides it.
    pub display_name: Option<String>,
    /// The account the store client used last on this computer.
    pub most_recent: bool,
    /// Whether the account has its own data folder here (Steam:
    /// `userdata/<id>`). Saves under `<storeUserId>` exist only then.
    pub has_local_data: bool,
    /// The values this account gives to `<storeUserId>` in save rules.
    pub store_user_ids: Vec<StoreUserId>,
}

/// One value of the `<storeUserId>` placeholder.
///
/// A store can have more than one way to write the same account. Steam
/// names its own folders with the short account id
/// (`userdata/<id32>/...`), while many games name their save folders with
/// the long SteamID64. The rule engine tries every value, so both are
/// given; a rule that does not fit one form simply finds nothing there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreUserId {
    pub value: String,
    pub form: UserIdForm,
}

/// Which form of the account id a [`StoreUserId`] is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UserIdForm {
    /// The form the store uses for its own folders on disk.
    /// Steam: the 32-bit account id (`userdata/<id32>`).
    StoreFolder,
    /// The store-wide long id. Steam: the SteamID64 (`7656...`).
    StoreGlobal,
}

impl fmt::Debug for Account {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Account")
            .field("id", &self.id)
            .field(
                "display_name",
                &self.display_name.as_ref().map(|_| "<hidden>"),
            )
            .field("most_recent", &self.most_recent)
            .field("has_local_data", &self.has_local_data)
            .field("store_user_ids", &self.store_user_ids)
            .finish()
    }
}
