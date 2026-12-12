//! The vocabulary every Asobia component speaks: provider traits
//! (including `HostApi`), the data they exchange, and error codes.
//!
//! This crate depends on no other Asobia crate and has no OS code. Every
//! type here is plain data that serializes to JSON, so the same contract
//! works for a built-in provider and, later, for a plugin in another
//! process. The contract is described in `docs/spec/providers.md`.
//!
//! # Map of the crate
//!
//! | Module | What it holds |
//! |---|---|
//! | [`host`] | [`HostApi`]: the provider's only door to files, folders and the registry |
//! | [`path`] | [`HostPath`]: a path on the user's computer, as text |
//! | [`provider`] | [`LibraryProvider`]: health, accounts, scan, play time, launch plan; requests and reports |
//! | [`launch`] | [`LaunchPlan`]: the steps that start a game and how to follow it |
//! | [`copy`] | [`CopyRecord`]: one copy of a game, its install state and save roots |
//! | [`account`] | [`Account`] and the values of `<storeUserId>` |
//! | [`health`] | [`ProviderHealth`]: `ok`, `degraded`, `needs_setup`, `unavailable`, with issues |
//! | [`error`] | [`ProviderError`]: whole failures as stable codes |
//! | [`ids`] | [`ProviderId`], [`ExternalId`], [`AccountId`] |
//! | [`wire`] | every call and answer as a message, for plugins (`asobia-plugin`) and the loop test |
//! | [`loopback`] | runs a provider with every message sent through JSON |
//! | `fake_host` | an in-memory host for tests (feature `fake-host`) |
//!
//! # How a scan flows
//!
//! ```text
//! core --scan--> LibraryProvider --read_file / list_dir / ...--> HostApi
//!      <--ScanReport (CopyRecords + Accounts + ProviderHealth)--
//! core: CopyRecord.save_roots --> asobia-saves placeholders
//! ```

#![forbid(unsafe_code)]

pub mod account;
pub mod copy;
pub mod error;
pub mod health;
pub mod host;
pub mod ids;
pub mod launch;
pub mod loopback;
pub mod path;
pub mod provider;
pub mod wire;

#[cfg(feature = "fake-host")]
pub mod fake_host;

pub use account::{Account, StoreUserId, UserIdForm};
pub use copy::{
    AppKind, AssetKind, CloudInfo, CloudRootOverride, CloudSaveFile, CopyFlags, CopyRecord,
    InstallState, Installation, LocalAsset, LogoPin, LogoPosition, RemoteAsset, SaveRoots,
    StoreArt, StorePageRef,
};
pub use error::ProviderError;
pub use health::{HealthState, Issue, IssueKind, ProviderHealth};
pub use host::{
    DirEntry, EntryKind, FsStat, HostApi, HostError, HostOs, KnownDir, RegistryHive, RegistryKey,
    RegistryValue,
};
pub use ids::{AccountId, ExternalId, ProviderId};
pub use launch::{
    ClientCursor, ClientNews, ClientRefusal, ClientSays, LaunchExpectations, LaunchPlan,
    LaunchStep, TrackingHint,
};
pub use path::HostPath;
pub use provider::{
    AccountsReport, Capability, FolderRoot, LibraryProvider, MAX_ACCOUNT_FOLDERS, Permission,
    PlaytimeRecord, PlaytimeReport, ProviderDescriptor, ScanReport, ScanRequest,
    is_account_folder_name,
};
