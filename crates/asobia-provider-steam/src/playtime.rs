//! Play time Steam counted, from
//! `userdata/<id32>/config/localconfig.vdf` of each account:
//!
//! ```text
//! "UserLocalConfigStore" { "Software" { "Valve" { "Steam" { "apps" {
//!     "10" { "LastPlayed" "1763316123" "Playtime" "97" ... } } } } } }
//! ```
//!
//! `Playtime` is total minutes by community knowledge; no official source
//! confirms it (spike S9 in the plan). `LastPlayed` is Unix seconds; `0`
//! means never. Asobia only reads this as a starting value and never
//! writes it.

use std::collections::BTreeSet;

use asobia_api::{Account, AccountId, ExternalId, HostApi, HostPath, PlaytimeRecord};

use crate::issues::{Issues, with_vdf_or_report};
use crate::kv::Kv;
use crate::limits::LOCALCONFIG_MAX_BYTES;
use crate::numbers::parse_id;

const APPS_PATH: &[&str] = &["UserLocalConfigStore", "Software", "Valve", "Steam", "apps"];

/// Records of every account with local data, in the order of `accounts`,
/// each account's sorted by app id.
pub(crate) fn read_playtime(
    host: &dyn HostApi,
    steam: &HostPath,
    accounts: &[Account],
    issues: &mut Issues,
) -> Vec<PlaytimeRecord> {
    let mut out = Vec::new();
    for (index, account) in accounts.iter().enumerate() {
        if !account.has_local_data {
            continue;
        }
        let path = steam.join(&format!("userdata/{}/config/localconfig.vdf", account.id));
        // Issues name the account by its place in the list, not its id.
        let subject = format!("account {index}: config/localconfig.vdf");
        let records = with_vdf_or_report(
            host,
            &path,
            LOCALCONFIG_MAX_BYTES,
            issues,
            &subject,
            |tree| records_of(&account.id, tree),
        );
        out.extend(records.unwrap_or_default());
    }
    out
}

/// Apps played on at least one account: a play time above 0 or a last
/// play time. This is the library's "played, not installed" list; an app
/// that `localconfig.vdf` names with neither is not in it.
pub(crate) fn played_app_ids(records: &[PlaytimeRecord]) -> BTreeSet<u32> {
    records
        .iter()
        .filter(|r| was_played(r))
        .filter_map(|r| parse_id(&r.external_id.0))
        .collect()
}

/// Whether a record says its account played the app.
fn was_played(record: &PlaytimeRecord) -> bool {
    record.minutes > 0 || record.last_played_unix.is_some()
}

/// The records of one account, sorted by app id.
fn records_of(account: &AccountId, tree: &Kv<'_>) -> Vec<PlaytimeRecord> {
    let apps = tree
        .get_path(APPS_PATH)
        .map(Kv::entries)
        .unwrap_or_default();
    let mut records: Vec<(u32, PlaytimeRecord)> = apps
        .iter()
        .filter_map(|(key, app)| {
            let appid = parse_id(key)?;
            let minutes = app.u64_of("Playtime");
            let last_played = app.u64_of("LastPlayed").filter(|&t| t > 0);
            if minutes.is_none() && last_played.is_none() {
                return None;
            }
            let record = PlaytimeRecord {
                account: account.clone(),
                external_id: ExternalId(appid.to_string()),
                minutes: minutes.unwrap_or(0),
                last_played_unix: last_played,
            };
            Some((appid, record))
        })
        .collect();
    records.sort_by_key(|(appid, _)| *appid);
    records.into_iter().map(|(_, record)| record).collect()
}
