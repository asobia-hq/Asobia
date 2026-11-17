//! Steam accounts that have used this computer.
//!
//! Two sources, merged by account id:
//! - `userdata/<id32>/`: one folder per account that has local data. The
//!   folder name is the 32-bit account id. Saves under
//!   `<root>/userdata/<storeUserId>` live here.
//! - `config/loginusers.vdf`: accounts that logged in, keyed by SteamID64,
//!   with the persona name and which one was used last.
//!
//! The login name (`AccountName`) is not read: Asobia does not need it,
//! and it is half of a login.

use std::collections::BTreeMap;

use asobia_api::{
    Account, AccountId, EntryKind, HostApi, HostError, HostPath, IssueKind, StoreUserId, UserIdForm,
};

use crate::issues::{Issues, read_vdf_or_report};
use crate::limits::{MAX_ACCOUNTS, MAX_DIR_ENTRIES, SMALL_VDF_MAX_BYTES};

pub(crate) const LOGIN_USERS_FILE: &str = "config/loginusers.vdf";

/// The upper 32 bits of a SteamID64 of an ordinary account: universe 1
/// (public), type 1 (individual), instance 1.
const INDIVIDUAL_ID64_HIGH: u64 = 0x0110_0001;

/// The SteamID64 of a 32-bit account id.
pub(crate) fn steam_id64(account_id: u32) -> u64 {
    (INDIVIDUAL_ID64_HIGH << 32) | u64::from(account_id)
}

/// The 32-bit account id inside a SteamID64, if it is an ordinary
/// account.
pub(crate) fn account_id_of(id64: u64) -> Option<u32> {
    if id64 >> 32 != INDIVIDUAL_ID64_HIGH {
        return None;
    }
    u32::try_from(id64 & 0xFFFF_FFFF).ok().filter(|&id| id != 0)
}

/// What the two sources say about one account.
#[derive(Debug, Default)]
struct Found {
    has_folder: bool,
    persona: Option<String>,
    most_recent_flag: bool,
    timestamp: Option<u64>,
}

/// The accounts, sorted by account id. The one Steam used last is marked:
/// by its `MostRecent` flag, or if no entry has the flag, by the newest
/// `timestamp` (newer clients dropped the flag).
pub(crate) fn read_accounts(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> Vec<Account> {
    let mut found: BTreeMap<u32, Found> = BTreeMap::new();
    for id in userdata_ids(host, steam, issues) {
        found.entry(id).or_default().has_folder = true;
    }
    read_login_users(host, steam, issues, &mut found);

    if found.len() > MAX_ACCOUNTS {
        issues.add(IssueKind::TooLarge, "accounts");
        found = found.into_iter().take(MAX_ACCOUNTS).collect();
    }
    let most_recent = pick_most_recent(&found);
    found
        .into_iter()
        .map(|(id, f)| Account {
            id: AccountId(id.to_string()),
            display_name: f.persona,
            most_recent: Some(id) == most_recent,
            has_local_data: f.has_folder,
            store_user_ids: store_user_ids(id),
        })
        .collect()
}

/// Both forms of the id, the folder form first.
pub(crate) fn store_user_ids(account_id: u32) -> Vec<StoreUserId> {
    vec![
        StoreUserId {
            value: account_id.to_string(),
            form: UserIdForm::StoreFolder,
        },
        StoreUserId {
            value: steam_id64(account_id).to_string(),
            form: UserIdForm::StoreGlobal,
        },
    ]
}

fn pick_most_recent(found: &BTreeMap<u32, Found>) -> Option<u32> {
    if let Some((&id, _)) = found.iter().find(|(_, f)| f.most_recent_flag) {
        return Some(id);
    }
    found
        .iter()
        .filter_map(|(&id, f)| Some((f.timestamp?, id)))
        .max()
        .map(|(_, id)| id)
}

/// Account ids from the folder names in `userdata/`. Other names (`0`,
/// `ac`, anything not a number) are not accounts.
fn userdata_ids(host: &dyn HostApi, steam: &HostPath, issues: &mut Issues) -> Vec<u32> {
    match host.list_dir(&steam.join("userdata"), MAX_DIR_ENTRIES) {
        Ok(entries) => entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Dir | EntryKind::Link))
            .filter_map(|e| e.name.parse::<u32>().ok())
            .filter(|&id| id != 0)
            .collect(),
        Err(HostError::NotFound) => Vec::new(),
        Err(error) => {
            issues.host(error, "userdata");
            Vec::new()
        }
    }
}

fn read_login_users(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
    found: &mut BTreeMap<u32, Found>,
) {
    let path = steam.join(LOGIN_USERS_FILE);
    let Some(tree) = read_vdf_or_report(host, &path, SMALL_VDF_MAX_BYTES, issues, LOGIN_USERS_FILE)
    else {
        return;
    };
    for (key, user) in tree.get("users").map(|u| u.entries()).unwrap_or_default() {
        let Some(id) = key.parse::<u64>().ok().and_then(account_id_of) else {
            issues.add(IssueKind::EntrySkipped, LOGIN_USERS_FILE);
            continue;
        };
        let entry = found.entry(id).or_default();
        entry.persona = user
            .str_of("PersonaName")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned);
        entry.most_recent_flag = user.str_of("MostRecent") == Some("1");
        entry.timestamp = user.u64_of("Timestamp");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn id64_and_account_id_convert_both_ways() {
        assert_eq!(steam_id64(1), 76_561_197_960_265_729);
        assert_eq!(account_id_of(76_561_197_960_265_729), Some(1));
        assert_eq!(account_id_of(steam_id64(u32::MAX)), Some(u32::MAX));
        // Another universe or account type is not an ordinary account.
        assert_eq!(account_id_of(0x0120_0001_0000_0001), None);
        assert_eq!(account_id_of(steam_id64(0)), None);
        assert_eq!(account_id_of(5), None);
    }
}
