//! Steam accounts that have used this computer.
//!
//! Two sources, merged by account id:
//! - `userdata/<id32>/`: one folder per account that has local data. The
//!   folder name is the 32-bit account id. Saves under
//!   `<root>/userdata/<storeUserId>` live here.
//! - `config/loginusers.vdf`: accounts that logged in, keyed by SteamID64,
//!   with the persona name and which one was used last.
//!
//! Each account also names its avatar when Steam keeps one:
//! `config/avatarcache/<SteamID64>.png` (see [`avatars`]).
//!
//! An account that `loginusers.vdf` does not list is one the user deleted from this
//! computer, although Steam leaves its `userdata/<id>` folder: `Account::in_login_list`
//! says so. A list that cannot be read, or names no account at all, says nothing: then
//! the field is `None` for everyone and nobody is taken for gone.
//!
//! The login name (`AccountName`) is not read: Asobia does not need it,
//! and it is half of a login.

use std::collections::BTreeMap;

use asobia_api::{
    Account, AccountId, EntryKind, HostApi, HostError, HostPath, IssueKind, StoreUserId, UserIdForm,
};

use crate::issues::{Issues, with_vdf_or_report};
use crate::kv::Kv;
use crate::limits::{
    MAX_ACCOUNTS, MAX_AVATAR_BYTES, MAX_DIR_ENTRIES, MAX_STORE_USER_IDS, SMALL_VDF_MAX_BYTES,
};
use crate::numbers::{parse_id, parse_u64};

pub(crate) const LOGIN_USERS_FILE: &str = "config/loginusers.vdf";
pub(crate) const AVATAR_CACHE_DIR: &str = "config/avatarcache";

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
    /// `loginusers.vdf` names the account.
    listed: bool,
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
    let list_known = read_login_users(host, steam, issues, &mut found);

    if found.len() > MAX_ACCOUNTS {
        issues.add(IssueKind::TooLarge, "accounts");
        found = keep_with_folders_first(found);
    }
    let avatars = avatars(host, steam);
    let most_recent = pick_most_recent(&found);
    found
        .into_iter()
        .map(|(id, f)| Account {
            id: AccountId(id.to_string()),
            display_name: f.persona,
            most_recent: Some(id) == most_recent,
            has_local_data: f.has_folder,
            in_login_list: list_known.then_some(f.listed),
            avatar: avatars.get(&id).cloned(),
            store_user_ids: store_user_ids(id),
        })
        .collect()
}

/// [`MAX_ACCOUNTS`] accounts: those with a data folder first (only they
/// can have saves), then the others, each by id.
fn keep_with_folders_first(found: BTreeMap<u32, Found>) -> BTreeMap<u32, Found> {
    let (with, without): (Vec<_>, Vec<_>) = found.into_iter().partition(|(_, f)| f.has_folder);
    with.into_iter().chain(without).take(MAX_ACCOUNTS).collect()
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

/// The values of `<storeUserId>` for a scan: both forms of every account
/// that has a data folder here (an account without one has no saves
/// under its id on this computer). The most recent account comes first.
///
/// At most [`MAX_STORE_USER_IDS`] values, so the save engine can expand
/// them. Accounts are taken whole (both forms or none); the accounts that
/// no longer fit are returned too, with an issue, so the core can mark
/// their snapshots incomplete.
pub(crate) struct PlaceholderValues {
    pub(crate) values: Vec<StoreUserId>,
    pub(crate) left_out: Vec<AccountId>,
}

pub(crate) fn placeholder_values(accounts: &[Account], issues: &mut Issues) -> PlaceholderValues {
    let mut local: Vec<&Account> = accounts.iter().filter(|a| a.has_local_data).collect();
    local.sort_by_key(|a| !a.most_recent);
    let mut out = PlaceholderValues {
        values: Vec::new(),
        left_out: Vec::new(),
    };
    for account in local {
        if out.values.len() + account.store_user_ids.len() <= MAX_STORE_USER_IDS {
            out.values.extend(account.store_user_ids.iter().cloned());
        } else {
            out.left_out.push(account.id.clone());
        }
    }
    if !out.left_out.is_empty() {
        issues.add(IssueKind::TooLarge, "accounts: <storeUserId> values");
    }
    out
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
/// `ac`, anything not a plain number) are not accounts.
pub(crate) fn userdata_ids(host: &dyn HostApi, steam: &HostPath, issues: &mut Issues) -> Vec<u32> {
    match host.list_dir(&steam.join("userdata"), MAX_DIR_ENTRIES) {
        Ok(entries) => entries
            .iter()
            .filter(|e| matches!(e.kind, EntryKind::Dir | EntryKind::Link))
            .filter_map(|e| parse_id(&e.name))
            .collect(),
        Err(HostError::NotFound) => Vec::new(),
        Err(error) => {
            issues.host(error, "userdata");
            Vec::new()
        }
    }
}

/// The accounts' avatar pictures, by account id: `<SteamID64>.png` in the
/// avatar cache, one listing for the whole scan instead of one failed
/// lookup per account. Only a plain file counts (a link could lead
/// anywhere, and Steam makes none), and only one within
/// [`MAX_AVATAR_BYTES`] (`stat` says the size). Missing files, links and
/// big ones are skipped without a word: an avatar is a nicety, not a fact
/// about the library.
/// A folder that cannot be listed (too full, refused) is skipped the same way.
fn avatars(host: &dyn HostApi, steam: &HostPath) -> BTreeMap<u32, HostPath> {
    let mut out = BTreeMap::new();
    let Ok(entries) = host.list_dir(&steam.join(AVATAR_CACHE_DIR), MAX_DIR_ENTRIES) else {
        return out;
    };
    for entry in entries.iter().filter(|e| e.kind == EntryKind::File) {
        let Some(id) = entry
            .name
            .strip_suffix(".png")
            .and_then(parse_u64)
            .and_then(account_id_of)
        else {
            continue;
        };
        let path = steam.join(&format!("{AVATAR_CACHE_DIR}/{}", entry.name));
        if host
            .stat(&path)
            .is_ok_and(|s| s.kind == EntryKind::File && s.size <= MAX_AVATAR_BYTES)
        {
            out.insert(id, path);
        }
    }
    out
}

/// One login entry, taken out of the file's tree.
struct Login {
    account: Option<u32>,
    persona: Option<String>,
    most_recent: bool,
    timestamp: Option<u64>,
}

/// Reads the login list into `found`. True when the list was read and names at least one
/// account: only then does an account missing from it count as gone. A file that is
/// missing, broken or empty may be Steam's format moving on, not the user's wish, so it
/// condemns nobody.
fn read_login_users(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
    found: &mut BTreeMap<u32, Found>,
) -> bool {
    let path = steam.join(LOGIN_USERS_FILE);
    let logins = with_vdf_or_report(
        host,
        &path,
        SMALL_VDF_MAX_BYTES,
        issues,
        LOGIN_USERS_FILE,
        |tree| {
            let users = tree.get("users").map(Kv::entries).unwrap_or_default();
            users
                .iter()
                .map(|(key, user)| login(key, user))
                .collect::<Vec<_>>()
        },
    );
    let mut any_listed = false;
    for login in logins.unwrap_or_default() {
        let Some(id) = login.account else {
            issues.add(IssueKind::EntrySkipped, LOGIN_USERS_FILE);
            continue;
        };
        any_listed = true;
        let entry = found.entry(id).or_default();
        entry.listed = true;
        entry.persona = login.persona;
        entry.most_recent_flag = login.most_recent;
        entry.timestamp = login.timestamp;
    }
    any_listed
}

fn login(key: &str, user: &Kv<'_>) -> Login {
    Login {
        account: parse_u64(key).and_then(account_id_of),
        persona: user
            .str_of("PersonaName")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        most_recent: user.str_of("MostRecent") == Some("1"),
        timestamp: user.u64_of("Timestamp"),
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

    fn account(id: u32, local: bool, recent: bool) -> Account {
        Account {
            id: AccountId(id.to_string()),
            display_name: None,
            most_recent: recent,
            has_local_data: local,
            in_login_list: None,
            avatar: None,
            store_user_ids: store_user_ids(id),
        }
    }

    #[test]
    fn only_accounts_with_a_folder_give_values_most_recent_first() {
        let accounts = [
            account(1, true, false),
            account(2, false, false),
            account(3, true, true),
        ];
        let mut issues = Issues::default();
        let values: Vec<String> = placeholder_values(&accounts, &mut issues)
            .values
            .into_iter()
            .map(|v| v.value)
            .collect();
        assert_eq!(
            values,
            [
                "3",
                &steam_id64(3).to_string(),
                "1",
                &steam_id64(1).to_string()
            ]
        );
        assert!(issues.into_vec().is_empty());
    }

    #[test]
    fn too_many_values_are_cut_with_an_issue() {
        let accounts: Vec<Account> = (1..=40).map(|id| account(id, true, false)).collect();
        let mut issues = Issues::default();
        let cut = placeholder_values(&accounts, &mut issues);
        assert_eq!(cut.values.len(), MAX_STORE_USER_IDS);
        // Accounts 1..=32 fit (two values each); 33..=40 are named.
        let left_out: Vec<&str> = cut.left_out.iter().map(|a| a.0.as_str()).collect();
        assert_eq!(left_out, ["33", "34", "35", "36", "37", "38", "39", "40"]);
        let issues = issues.into_vec();
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, IssueKind::TooLarge);
    }
}
