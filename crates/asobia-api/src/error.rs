//! Errors a provider call can end with, as stable codes.
//!
//! Only whole failures are errors. A file that could not be read is an
//! [`Issue`](crate::health::Issue) in an otherwise good answer.

use serde::{Deserialize, Serialize};

use crate::host::HostError;

/// Why a provider call gave no answer at all.
///
/// Codes are in the 4xxx range of the protocol (`4xxx` = providers), and
/// [`ProviderError::key`] is the stable machine key the window translates.
/// Nothing here carries a path or user text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ProviderError {
    /// The store client is not installed, or cannot be found.
    #[error("store client not found")]
    StoreNotFound,
    /// The store was found, but the host refused or failed a call the
    /// provider cannot work without.
    #[error("host call failed: {cause}")]
    Host { cause: HostError },
    /// The provider does not have this capability.
    #[error("not supported by this provider")]
    Unsupported,
    /// The call or the answer did not survive the trip over the wire.
    #[error("protocol error")]
    Protocol,
    /// The provider cannot launch this copy: it is not installed, the
    /// provider does not know it, its program is not there, or its id is
    /// not one the provider would pass on to the store client.
    #[error("this copy cannot be launched")]
    NotLaunchable,
}

impl ProviderError {
    /// The numeric code for the JSON-RPC error object.
    pub fn code(&self) -> i32 {
        match self {
            ProviderError::StoreNotFound => 4001,
            ProviderError::Host { .. } => 4002,
            ProviderError::Unsupported => 4003,
            ProviderError::Protocol => 4004,
            ProviderError::NotLaunchable => 4005,
        }
    }

    /// The stable machine key, also the translation key.
    pub fn key(&self) -> &'static str {
        match self {
            ProviderError::StoreNotFound => "provider.store_not_found",
            ProviderError::Host { .. } => "provider.host_failed",
            ProviderError::Unsupported => "provider.unsupported",
            ProviderError::Protocol => "provider.protocol",
            ProviderError::NotLaunchable => "provider.not_launchable",
        }
    }
}

impl From<HostError> for ProviderError {
    fn from(cause: HostError) -> Self {
        ProviderError::Host { cause }
    }
}
