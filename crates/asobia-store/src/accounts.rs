//! Store accounts seen on this computer (`account`).
//!
//! An account is identified by what its store calls it: `(provider, account
//! id)`. A rescan finds the same row again. Personal data: the account's
//! name is kept only because the window shows it, and `Debug` hides it.

use asobia_api::{Account, AccountId, HostPath, ProviderId, StoreUserId};
use jiff::Timestamp;
use rusqlite::{OptionalExtension, Row, params};

use crate::access::{Reader, Writer};
use crate::codec::{json_from_db, json_to_db, time_from_db, time_to_db};
use crate::error::{Result, StoreError};

const TABLE: &str = "account";

/// An account as stored, with when scans saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredAccount {
    pub provider: ProviderId,
    pub account: Account,
    pub first_seen_at: Timestamp,
    pub last_seen_at: Timestamp,
}

pub(crate) fn check_provider(provider: &ProviderId) -> Result<()> {
    if provider.0.is_empty() {
        return Err(StoreError::invalid("provider id", "must not be empty"));
    }
    Ok(())
}

impl Writer<'_> {
    /// Records an account a scan reported. A known account gets its fields
    /// replaced and `last_seen_at` moved; `first_seen_at` stays. Only
    /// `in_login_list` is kept when the scan does not know it (`None`).
    pub fn put_account(
        &self,
        provider: &ProviderId,
        account: &Account,
        seen_at: Timestamp,
    ) -> Result<()> {
        check_provider(provider)?;
        if account.id.0.is_empty() {
            return Err(StoreError::invalid("account id", "must not be empty"));
        }
        let seen = time_to_db(seen_at)?;
        self.conn().execute(
            "INSERT INTO account (provider, external_id, display_name, most_recent,
                 has_local_data, avatar, store_user_ids_json, first_seen_at, last_seen_at,
                 in_login_list)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8, ?9)
             ON CONFLICT (provider, external_id) DO UPDATE SET
                 display_name = excluded.display_name, most_recent = excluded.most_recent,
                 has_local_data = excluded.has_local_data, avatar = excluded.avatar,
                 store_user_ids_json = excluded.store_user_ids_json,
                 last_seen_at = excluded.last_seen_at,
                 -- A scan that could not read the list (NULL) keeps what was known.
                 in_login_list = COALESCE(excluded.in_login_list, in_login_list)",
            params![
                provider.0,
                account.id.0,
                account.display_name,
                account.most_recent,
                account.has_local_data,
                account.avatar.as_ref().map(HostPath::as_str),
                json_to_db("store user ids", &account.store_user_ids)?,
                seen,
                account.in_login_list,
            ],
        )?;
        Ok(())
    }

    /// Deletes an account and its imported playtime. Refused with
    /// `AccountInUse` while a copy belongs to it.
    pub fn delete_account(&self, provider: &ProviderId, id: &AccountId) -> Result<()> {
        let copies: i64 = self.conn().query_row(
            "SELECT count(*) FROM game_copy WHERE provider = ?1 AND account = ?2",
            [&provider.0, &id.0],
            |r| r.get(0),
        )?;
        if copies > 0 {
            return Err(StoreError::AccountInUse);
        }
        let n = self.conn().execute(
            "DELETE FROM account WHERE provider = ?1 AND external_id = ?2",
            [&provider.0, &id.0],
        )?;
        if n == 0 {
            return Err(StoreError::NotFound { what: "account" });
        }
        Ok(())
    }
}

struct RawAccount {
    provider: String,
    external_id: String,
    display_name: Option<String>,
    most_recent: bool,
    has_local_data: bool,
    avatar: Option<String>,
    store_user_ids_json: String,
    first_seen_at: i64,
    last_seen_at: i64,
    in_login_list: Option<bool>,
}

const COLUMNS: &str = "provider, external_id, display_name, most_recent, has_local_data,
                       avatar, store_user_ids_json, first_seen_at, last_seen_at,
                       in_login_list";

impl RawAccount {
    fn from_row(row: &Row<'_>) -> rusqlite::Result<RawAccount> {
        Ok(RawAccount {
            provider: row.get(0)?,
            external_id: row.get(1)?,
            display_name: row.get(2)?,
            most_recent: row.get(3)?,
            has_local_data: row.get(4)?,
            avatar: row.get(5)?,
            store_user_ids_json: row.get(6)?,
            first_seen_at: row.get(7)?,
            last_seen_at: row.get(8)?,
            in_login_list: row.get(9)?,
        })
    }

    fn into_account(self) -> Result<StoredAccount> {
        let store_user_ids: Vec<StoreUserId> = json_from_db(TABLE, &self.store_user_ids_json)?;
        Ok(StoredAccount {
            provider: ProviderId(self.provider),
            account: Account {
                id: AccountId(self.external_id),
                display_name: self.display_name,
                most_recent: self.most_recent,
                has_local_data: self.has_local_data,
                in_login_list: self.in_login_list,
                avatar: self.avatar.map(HostPath::new),
                store_user_ids,
            },
            first_seen_at: time_from_db(TABLE, self.first_seen_at)?,
            last_seen_at: time_from_db(TABLE, self.last_seen_at)?,
        })
    }
}

impl Reader<'_> {
    pub fn account(&self, provider: &ProviderId, id: &AccountId) -> Result<Option<StoredAccount>> {
        self.conn()
            .query_row(
                &format!("SELECT {COLUMNS} FROM account WHERE provider = ?1 AND external_id = ?2"),
                [&provider.0, &id.0],
                RawAccount::from_row,
            )
            .optional()?
            .map(RawAccount::into_account)
            .transpose()
    }

    /// The accounts of one provider, by id.
    pub fn accounts(&self, provider: &ProviderId) -> Result<Vec<StoredAccount>> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT {COLUMNS} FROM account WHERE provider = ?1 ORDER BY external_id"
        ))?;
        let raws = stmt
            .query_map([&provider.0], RawAccount::from_row)?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        raws.into_iter().map(RawAccount::into_account).collect()
    }
}
