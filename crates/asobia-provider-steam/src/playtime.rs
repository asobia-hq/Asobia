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

use asobia_api::{Account, AccountId, ExternalId, HostApi, HostPath, PlaytimeRecord};

use crate::issues::{Issues, read_vdf_or_report};
use crate::kv::Kv;
use crate::limits::LOCALCONFIG_MAX_BYTES;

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
        let Some(tree) = read_vdf_or_report(host, &path, LOCALCONFIG_MAX_BYTES, issues, &subject)
        else {
            continue;
        };
        let mut records = records_of(&account.id, &tree);
        records.sort_by_key(|r| numeric(&r.external_id));
        out.extend(records);
    }
    out
}

/// The app id as a number, for sorting `9` before `10`.
fn numeric(id: &ExternalId) -> u64 {
    id.0.parse().unwrap_or(u64::MAX)
}

fn records_of(account: &AccountId, tree: &Kv) -> Vec<PlaytimeRecord> {
    let apps = tree
        .get_path(APPS_PATH)
        .map(Kv::entries)
        .unwrap_or_default();
    apps.iter()
        .filter_map(|(key, app)| {
            let appid: u32 = key.parse().ok()?;
            let minutes = app.u64_of("Playtime");
            let last_played = app.u64_of("LastPlayed").filter(|&t| t > 0);
            if minutes.is_none() && last_played.is_none() {
                return None;
            }
            Some(PlaytimeRecord {
                account: account.clone(),
                external_id: ExternalId(appid.to_string()),
                minutes: minutes.unwrap_or(0),
                last_played_unix: last_played,
            })
        })
        .collect()
}
