//! `LibraryProvider`: what a store provider answers.
//!
//! The provider describes, the core acts. A provider reads its store
//! through [`HostApi`] and returns plain data; it never writes, never
//! launches anything and never sees the database.
//!
//! v0.1 has the read side (health, accounts, the library scan, imported
//! play time) and the launch plan: how a copy starts and how to follow it
//! (architecture plan, section 8.2; [`crate::launch`]). The provider only
//! describes the launch; the pipeline in `asobia-core` runs it.

use serde::{Deserialize, Serialize};

use crate::account::{Account, StoreUserId};
use crate::copy::CopyRecord;
use crate::error::ProviderError;
use crate::health::ProviderHealth;
use crate::host::{HostApi, KnownDir, RegistryKey};
use crate::ids::{AccountId, ExternalId, ProviderId};
use crate::launch::{ClientCursor, ClientNews, LaunchPlan};

/// Who the provider is and what it may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderDescriptor {
    pub id: ProviderId,
    pub capabilities: Vec<Capability>,
    /// What the provider asks the host for. Shown to the user under
    /// "Sources"; a plugin will declare the same list in its manifest.
    pub permissions: Vec<Permission>,
}

/// Optional calls a provider answers. Health, accounts and scan are
/// always there.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    /// [`LibraryProvider::playtime`] gives the store's own play time.
    Playtime,
    /// [`LibraryProvider::launch_plan`] says how to start a copy.
    Launch,
    /// [`LibraryProvider::change_stamp`] tells cheaply whether a new scan
    /// could find something else.
    ChangeStamp,
}

/// One kind of host access a provider uses.
///
/// A built-in provider only declares these. A provider in its own process
/// (`asobia-plugin`) gets every host call checked against the permissions
/// it was granted (`docs/spec/plugins.md`, "Permissions").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Permission {
    /// Read one registry value.
    ReadRegistry { key: RegistryKey },
    /// Read the store client's own folders and the folders its files name
    /// (Steam's library folders may be on any local drive). In effect: read
    /// any local path, within the host's rules.
    ReadStoreFolders,
    /// Ask where well-known folders (home, Program Files) are.
    KnownDirs,
    /// Read only inside these folders (`stat`, listings, files). The
    /// narrow form of [`Permission::ReadStoreFolders`], for a provider that
    /// knows its folders in advance.
    ReadFolders { roots: Vec<FolderRoot> },
    /// Ask what any local path is (`stat` only: kind, size, time), within
    /// the host's rules. No listing and no contents: for a provider whose
    /// store files name folders anywhere (Epic's install folders) and that
    /// only needs to know whether they are there.
    StatPaths,
    /// Read exactly these files (`stat` and the content), nothing beside or
    /// below them: for a store whose data folder also holds what must never
    /// be read (the new Epic launcher keeps its login next to its install
    /// list). Added with plugin protocol 1.1.
    ReadFiles { files: Vec<FolderRoot> },
    /// Read exactly the files named `files` (plain names) in the folders
    /// right below `root` whose names are an account's id: 32 lower-case
    /// hex digits (the new Epic launcher keeps one such folder per account
    /// that signed in, next to what must never be read). A listing of
    /// `root` is answered with those folders only, at most
    /// [`MAX_ACCOUNT_FOLDERS`]; through a plugin each one under an opaque
    /// name that stands for it for as long as the plugin runs (the real id
    /// never reaches the plugin). Nothing else in or below them: no
    /// listing of an account's folder, no other file, no link, no file with
    /// a second name. Added with plugin protocol 1.2.
    AccountFiles {
        root: FolderRoot,
        files: Vec<String>,
    },
}

/// The most account folders an [`Permission::AccountFiles`] listing answers;
/// a folder with more is `too_many_entries`.
pub const MAX_ACCOUNT_FOLDERS: usize = 8;

/// Whether `name` is the name of an account's folder under
/// [`Permission::AccountFiles`]: 32 lower-case hex digits.
pub fn is_account_folder_name(name: &str) -> bool {
    name.len() == 32 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A folder a provider may read in (or, in [`Permission::ReadFiles`], one
/// file it may read), named without an absolute path: a well-known folder
/// and a path below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FolderRoot {
    pub known: KnownDir,
    /// Parts separated by `/` below the known folder; empty for the known
    /// folder itself. Never `..`.
    pub path: String,
}

/// What a scan should include.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScanRequest {
    /// Also list games the store knows but that are not installed.
    pub include_not_installed: bool,
}

/// The answer to a scan: everything found, and what went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScanReport {
    /// Sorted by external id, so two scans of the same disk are equal.
    pub copies: Vec<CopyRecord>,
    /// The store accounts that used this computer.
    pub accounts: Vec<Account>,
    /// The values of `<storeUserId>` for every copy of this scan. Only
    /// accounts with their own data folder here give values, and the list
    /// is cut so the save engine can expand it (an issue says so).
    pub store_user_ids: Vec<StoreUserId>,
    /// Accounts with their own data folder whose `<storeUserId>` values
    /// were cut. Their saves are not looked at, so a snapshot of any game
    /// with a `<storeUserId>` rule must be marked incomplete while this is
    /// not empty.
    pub accounts_left_out: Vec<AccountId>,
    pub health: ProviderHealth,
    /// Some entries could not be looked at whole (a file the host could not
    /// read, garbage, more entries than a limit): a copy missing from
    /// `copies` may still be there. The caller must not take a copy it does
    /// not see as gone. Absent from older answers (false).
    #[serde(default)]
    pub incomplete: bool,
    /// Only the games that are **not installed** could not be looked at
    /// whole (Epic: the list of owned games is not there, cut short or not
    /// read): every installed copy was seen, a not-installed one missing
    /// from `copies` may still be the user's. The caller then takes a copy
    /// it does not see as no longer installed, never as gone. Meaningless
    /// when `incomplete` is set (that keeps everything). Absent from older
    /// answers (false). Added with plugin protocol 1.2.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_installed_incomplete: bool,
    /// The ids of games that are not installed that this scan could not
    /// show yet but that may still be the user's (Epic: an owned game whose
    /// catalog entry is not cached yet). A copy of one that the scan did not
    /// see is kept as it is (no longer installed if it was), never taken as
    /// gone; every other copy it did not see goes as after any complete
    /// scan. Read only when neither `incomplete` nor
    /// `not_installed_incomplete` is set (those keep everything). Absent
    /// from older answers (none). Added with plugin protocol 1.2.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub not_installed_kept: Vec<ExternalId>,
}

/// The answer to [`LibraryProvider::accounts`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccountsReport {
    pub accounts: Vec<Account>,
    pub health: ProviderHealth,
}

/// Play time the store itself counted, per account and game.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaytimeRecord {
    pub account: AccountId,
    pub external_id: ExternalId,
    /// Total play time in minutes, as the store reports it.
    pub minutes: u64,
    /// When the game was last played, seconds since the Unix epoch.
    pub last_played_unix: Option<u64>,
}

/// The answer to [`LibraryProvider::playtime`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaytimeReport {
    /// In the order of the accounts, then by external id.
    pub records: Vec<PlaytimeRecord>,
    pub health: ProviderHealth,
}

/// A source of games: a store, or the user's own list.
///
/// Synchronous for the same reason as [`HostApi`]: a scan is local reads
/// only, and the core calls providers on a worker thread.
///
/// A whole failure is a [`ProviderError`]; anything partial is an answer
/// with a `Degraded` health and its issues.
pub trait LibraryProvider: Send + Sync {
    /// Who the provider is. Cheap, no host calls.
    fn descriptor(&self) -> ProviderDescriptor;

    /// A quick check without a full scan: is the store there?
    fn health(&self, host: &dyn HostApi) -> ProviderHealth;

    /// The store accounts that have used this computer.
    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError>;

    /// Every copy the store has on this computer.
    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError>;

    /// The store's own play time. Only for providers with
    /// [`Capability::Playtime`].
    fn playtime(&self, host: &dyn HostApi) -> Result<PlaytimeReport, ProviderError> {
        let _ = host;
        Err(ProviderError::Unsupported)
    }

    /// How to start `copy` (one this provider's scan returned) and how to
    /// tell that it runs. Only for providers with [`Capability::Launch`].
    ///
    /// Describes, never acts: the provider starts nothing. A copy it cannot
    /// launch (not installed, unknown to it, an id it would have to pass on
    /// unchecked) is [`ProviderError::NotLaunchable`].
    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        let _ = (host, copy);
        Err(ProviderError::Unsupported)
    }

    /// What the store client said about the launch of `copy` since
    /// `since`, while the core waits for the game to show up. `since:
    /// None` starts reading: the answer gives where the client's words end
    /// now (asked before the step runs) and says nothing. The core asks
    /// only for a `ClientCommand` plan and takes the answer as a hint (a
    /// refusal ends the wait at once, a question holds its clock); without
    /// it (`Unsupported`, any error) the start timeout alone decides.
    fn launch_news(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
        since: Option<ClientCursor>,
    ) -> Result<ClientNews, ProviderError> {
        let _ = (host, copy, since);
        Err(ProviderError::Unsupported)
    }

    /// A number that stays the same while nothing a scan reads has changed,
    /// and (nearly always) moves after a change. Only for providers with
    /// [`Capability::ChangeStamp`]. Meant to be cheap (listings and `stat`,
    /// no file contents), so the core can ask every few seconds and scan
    /// again only when it moved. Compares only with stamps of the same
    /// provider version: it is not stable across versions.
    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        let _ = host;
        Err(ProviderError::Unsupported)
    }
}
