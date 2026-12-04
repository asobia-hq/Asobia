//! Store accounts found on this computer.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::ids::AccountId;
use crate::path::HostPath;

/// One store account that has used this computer.
///
/// Personal data throughout: `Debug` hides the name and every id.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub id: AccountId,
    /// The name the store shows for the account (Steam: the persona name).
    /// Shown in the window, never logged.
    pub display_name: Option<String>,
    /// The account the store client used last on this computer.
    pub most_recent: bool,
    /// Whether the account has its own data folder here (Steam:
    /// `userdata/<id>`). Saves under `<storeUserId>` exist only then.
    pub has_local_data: bool,
    /// Whether the store's own list of accounts that signed in on this computer (Steam:
    /// `config/loginusers.vdf`) names the account. `Some(false)` is an account the user
    /// deleted from this computer: its data folder may be left, but it is gone, and what
    /// it played is not counted. `None`: the list could not be read, so nothing is known
    /// (and a store without such a list never says).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_login_list: Option<bool>,
    /// The account's avatar picture the store keeps on disk (Steam:
    /// `config/avatarcache/<SteamID64>.png`), or `None`: the store has
    /// none, the file is missing, or it is too big. A path the window
    /// loads; the daemon sends it only after the host passed it as a
    /// plain file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub avatar: Option<HostPath>,
    /// The forms of this account's id (see [`StoreUserId`]).
    pub store_user_ids: Vec<StoreUserId>,
}

/// One value of the `<storeUserId>` placeholder.
///
/// A store can have more than one way to write the same account. Steam
/// names its own folders with the short account id
/// (`userdata/<id32>/...`), while many games name their save folders with
/// the long SteamID64. The rule engine tries every value, so both are
/// given; a rule that does not fit one form simply finds nothing there.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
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
            .field("in_login_list", &self.in_login_list)
            .field("avatar", &self.avatar)
            .field("store_user_ids", &self.store_user_ids)
            .finish()
    }
}

impl fmt::Debug for StoreUserId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StoreUserId")
            .field("value", &"<hidden>")
            .field("form", &self.form)
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_hides_names_and_ids() {
        let account = Account {
            id: AccountId("123456789".into()),
            display_name: Some("Somebody".into()),
            most_recent: true,
            has_local_data: true,
            in_login_list: Some(true),
            avatar: Some(HostPath::new(
                r"C:\Steam\config\avatarcache\76561198083722517.png",
            )),
            store_user_ids: vec![StoreUserId {
                value: "76561198083722517".into(),
                form: UserIdForm::StoreGlobal,
            }],
        };
        let debug = format!("{account:?}");
        for secret in ["123456789", "Somebody", "76561198083722517"] {
            assert!(!debug.contains(secret), "{debug}");
        }
    }
}
