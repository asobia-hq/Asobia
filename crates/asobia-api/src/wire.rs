//! The provider contract as messages: every call and every answer as a
//! serializable value.
//!
//! These travel between the core and a plugin process inside JSON-RPC
//! (`asobia-plugin`, `docs/spec/plugins.md`). Built-in providers use them
//! in the loop test too (see [`crate::loopback`]): if a call or an answer
//! could not be written as JSON, that test fails, so whatever Steam can do
//! a plugin can do too.
//!
//! File contents travel as a plain list of numbers here. That is fine for
//! the loop test; the plugin protocol carries them as base64.

use serde::{Deserialize, Serialize};

use crate::copy::CopyRecord;
use crate::error::ProviderError;
use crate::health::ProviderHealth;
use crate::host::{
    DirEntry, FsStat, HostApi, HostError, HostOs, KnownDir, RegistryKey, RegistryValue,
};
use crate::launch::{ClientCursor, ClientNews, LaunchPlan};
use crate::path::HostPath;
use crate::provider::{
    AccountsReport, LibraryProvider, PlaytimeReport, ProviderDescriptor, ScanReport, ScanRequest,
};

/// A call from a provider to its host.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum HostCall {
    Os,
    KnownDir { which: KnownDir },
    Stat { path: HostPath },
    ListDir { dir: HostPath, max_entries: u32 },
    ReadFile { path: HostPath, max_bytes: u64 },
    ReadRegistry { key: RegistryKey },
}

/// The host's answer to a [`HostCall`], one variant per call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum HostReply {
    Os(HostOs),
    KnownDir(HostPath),
    Stat(FsStat),
    ListDir(Vec<DirEntry>),
    ReadFile(Vec<u8>),
    ReadRegistry(Option<RegistryValue>),
}

/// Answers one host call with a real host.
pub fn serve_host_call(host: &dyn HostApi, call: &HostCall) -> Result<HostReply, HostError> {
    Ok(match call {
        HostCall::Os => HostReply::Os(host.os()),
        HostCall::KnownDir { which } => HostReply::KnownDir(host.known_dir(*which)?),
        HostCall::Stat { path } => HostReply::Stat(host.stat(path)?),
        HostCall::ListDir { dir, max_entries } => {
            HostReply::ListDir(host.list_dir(dir, *max_entries)?)
        }
        HostCall::ReadFile { path, max_bytes } => {
            HostReply::ReadFile(host.read_file(path, *max_bytes)?)
        }
        HostCall::ReadRegistry { key } => HostReply::ReadRegistry(host.read_registry(key)?),
    })
}

/// A call from the core to a provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "method", content = "params", rename_all = "snake_case")]
pub enum ProviderCall {
    Descriptor,
    Health,
    Accounts,
    Scan(ScanRequest),
    Playtime,
    LaunchPlan(Box<CopyRecord>),
    LaunchNews {
        copy: Box<CopyRecord>,
        since: Option<ClientCursor>,
    },
    ChangeStamp,
}

/// The provider's answer to a [`ProviderCall`], one variant per call.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ProviderReply {
    Descriptor(ProviderDescriptor),
    Health(ProviderHealth),
    Accounts(AccountsReport),
    Scan(ScanReport),
    Playtime(PlaytimeReport),
    LaunchPlan(LaunchPlan),
    LaunchNews(ClientNews),
    ChangeStamp(u64),
}

/// Answers one provider call with a real provider and host.
pub fn serve_provider_call(
    provider: &dyn LibraryProvider,
    host: &dyn HostApi,
    call: &ProviderCall,
) -> Result<ProviderReply, ProviderError> {
    Ok(match call {
        ProviderCall::Descriptor => ProviderReply::Descriptor(provider.descriptor()),
        ProviderCall::Health => ProviderReply::Health(provider.health(host)),
        ProviderCall::Accounts => ProviderReply::Accounts(provider.accounts(host)?),
        ProviderCall::Scan(request) => ProviderReply::Scan(provider.scan(host, request)?),
        ProviderCall::Playtime => ProviderReply::Playtime(provider.playtime(host)?),
        ProviderCall::LaunchPlan(copy) => {
            ProviderReply::LaunchPlan(provider.launch_plan(host, copy)?)
        }
        ProviderCall::LaunchNews { copy, since } => {
            ProviderReply::LaunchNews(provider.launch_news(host, copy, *since)?)
        }
        ProviderCall::ChangeStamp => ProviderReply::ChangeStamp(provider.change_stamp(host)?),
    })
}
