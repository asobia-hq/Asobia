//! The loop: a provider and its host, with every call and every answer
//! sent through JSON in between.
//!
//! The architecture plan promises that a built-in provider uses nothing a
//! plugin could not: everything goes through serializable types. The loop
//! test checks that promise. It runs a provider twice, once directly and
//! once wrapped in [`LoopbackProvider`], and the answers must be equal.
//!
//! ```text
//! core --ProviderCall as JSON--> provider --HostCall as JSON--> host
//!      <--ProviderReply as JSON--         <--HostReply as JSON--
//! ```
//!
//! This is also a sketch of the plugin transport: replace "to JSON and
//! back" with "write to the pipe, read from the pipe".

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::copy::CopyRecord;
use crate::error::ProviderError;
use crate::health::{HealthState, ProviderHealth};
use crate::host::{
    DirEntry, FsStat, HostApi, HostError, HostOs, KnownDir, RegistryKey, RegistryValue,
};
use crate::ids::ProviderId;
use crate::launch::{ClientCursor, ClientNews, LaunchPlan};
use crate::path::HostPath;
use crate::provider::{
    AccountsReport, LibraryProvider, PlaytimeReport, ProviderDescriptor, ScanReport, ScanRequest,
};
use crate::wire::{
    HostCall, HostReply, ProviderCall, ProviderReply, serve_host_call, serve_provider_call,
};

/// Sends a value to JSON text and reads it back, as a pipe would.
fn through_json<T: Serialize + DeserializeOwned>(value: &T) -> Option<T> {
    let text = serde_json::to_string(value).ok()?;
    serde_json::from_str(&text).ok()
}

/// A host seen through JSON: each call and answer makes the trip.
pub struct LoopbackHost<'a> {
    inner: &'a dyn HostApi,
}

impl<'a> LoopbackHost<'a> {
    pub fn new(inner: &'a dyn HostApi) -> Self {
        Self { inner }
    }

    fn call(&self, call: HostCall) -> Result<HostReply, HostError> {
        let call = through_json(&call).ok_or(HostError::Protocol)?;
        let answer = serve_host_call(self.inner, &call);
        through_json(&answer).ok_or(HostError::Protocol)?
    }
}

impl HostApi for LoopbackHost<'_> {
    fn os(&self) -> HostOs {
        // `os` cannot fail, so a broken trip falls back to the direct
        // answer; the other calls would show the break anyway.
        match self.call(HostCall::Os) {
            Ok(HostReply::Os(os)) => os,
            _ => self.inner.os(),
        }
    }

    fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
        match self.call(HostCall::KnownDir { which })? {
            HostReply::KnownDir(path) => Ok(path),
            _ => Err(HostError::Protocol),
        }
    }

    fn stat(&self, path: &HostPath) -> Result<FsStat, HostError> {
        match self.call(HostCall::Stat { path: path.clone() })? {
            HostReply::Stat(stat) => Ok(stat),
            _ => Err(HostError::Protocol),
        }
    }

    fn list_dir(&self, dir: &HostPath, max_entries: u32) -> Result<Vec<DirEntry>, HostError> {
        let call = HostCall::ListDir {
            dir: dir.clone(),
            max_entries,
        };
        match self.call(call)? {
            HostReply::ListDir(entries) => Ok(entries),
            _ => Err(HostError::Protocol),
        }
    }

    fn read_file(&self, path: &HostPath, max_bytes: u64) -> Result<Vec<u8>, HostError> {
        let call = HostCall::ReadFile {
            path: path.clone(),
            max_bytes,
        };
        match self.call(call)? {
            HostReply::ReadFile(bytes) => Ok(bytes),
            _ => Err(HostError::Protocol),
        }
    }

    fn read_registry(&self, key: &RegistryKey) -> Result<Option<RegistryValue>, HostError> {
        match self.call(HostCall::ReadRegistry { key: key.clone() })? {
            HostReply::ReadRegistry(value) => Ok(value),
            _ => Err(HostError::Protocol),
        }
    }
}

/// A provider seen through JSON. Its own host calls go through a
/// [`LoopbackHost`], so both directions make the trip.
pub struct LoopbackProvider<P> {
    inner: P,
}

impl<P: LibraryProvider> LoopbackProvider<P> {
    pub fn new(inner: P) -> Self {
        Self { inner }
    }

    fn call(&self, host: &dyn HostApi, call: ProviderCall) -> Result<ProviderReply, ProviderError> {
        let call = through_json(&call).ok_or(ProviderError::Protocol)?;
        let host = LoopbackHost::new(host);
        let answer = serve_provider_call(&self.inner, &host, &call);
        through_json(&answer).ok_or(ProviderError::Protocol)?
    }
}

/// What a health call says when the trip itself broke.
fn broken_health() -> ProviderHealth {
    ProviderHealth {
        state: HealthState::Unavailable,
        issues: Vec::new(),
    }
}

impl<P: LibraryProvider> LibraryProvider for LoopbackProvider<P> {
    fn descriptor(&self) -> ProviderDescriptor {
        // The one call without a host: send the call and the answer
        // through JSON around a direct call.
        let reply = through_json(&ProviderCall::Descriptor)
            .map(|_| ProviderReply::Descriptor(self.inner.descriptor()))
            .and_then(|reply| through_json(&reply));
        match reply {
            Some(ProviderReply::Descriptor(d)) => d,
            // A descriptor that cannot make the trip shows up as an empty
            // one, which the loop test then reports as a difference.
            _ => ProviderDescriptor {
                id: ProviderId(String::new()),
                capabilities: Vec::new(),
                permissions: Vec::new(),
            },
        }
    }

    fn health(&self, host: &dyn HostApi) -> ProviderHealth {
        match self.call(host, ProviderCall::Health) {
            Ok(ProviderReply::Health(health)) => health,
            _ => broken_health(),
        }
    }

    fn accounts(&self, host: &dyn HostApi) -> Result<AccountsReport, ProviderError> {
        match self.call(host, ProviderCall::Accounts)? {
            ProviderReply::Accounts(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn scan(&self, host: &dyn HostApi, request: &ScanRequest) -> Result<ScanReport, ProviderError> {
        match self.call(host, ProviderCall::Scan(*request))? {
            ProviderReply::Scan(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn playtime(&self, host: &dyn HostApi) -> Result<PlaytimeReport, ProviderError> {
        match self.call(host, ProviderCall::Playtime)? {
            ProviderReply::Playtime(report) => Ok(report),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn launch_plan(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
    ) -> Result<LaunchPlan, ProviderError> {
        match self.call(host, ProviderCall::LaunchPlan(Box::new(copy.clone())))? {
            ProviderReply::LaunchPlan(plan) => Ok(plan),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn launch_news(
        &self,
        host: &dyn HostApi,
        copy: &CopyRecord,
        since: Option<ClientCursor>,
    ) -> Result<ClientNews, ProviderError> {
        let call = ProviderCall::LaunchNews {
            copy: Box::new(copy.clone()),
            since,
        };
        match self.call(host, call)? {
            ProviderReply::LaunchNews(news) => Ok(news),
            _ => Err(ProviderError::Protocol),
        }
    }

    fn change_stamp(&self, host: &dyn HostApi) -> Result<u64, ProviderError> {
        match self.call(host, ProviderCall::ChangeStamp)? {
            ProviderReply::ChangeStamp(stamp) => Ok(stamp),
            _ => Err(ProviderError::Protocol),
        }
    }
}
