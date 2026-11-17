//! Provider health: is the provider working, and if not, why.
//!
//! Games that disappear without a word are the worst failure of game
//! launchers. So a provider never fails silently: everything it skipped
//! is an [`Issue`], and the health state says how bad it is.

use serde::{Deserialize, Serialize};

use crate::host::HostError;
use crate::ids::ExternalId;

/// How well the provider works right now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProviderHealth {
    pub state: HealthState,
    /// What went wrong, in the order it was found. Empty when `Ok`.
    pub issues: Vec<Issue>,
}

/// The four states the window shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    /// Everything was read.
    Ok,
    /// Results are there, but something was skipped (see the issues).
    Degraded,
    /// The user has to do something first (install the store, or point
    /// Asobia to its folder).
    NeedsSetup,
    /// The provider cannot work at all right now.
    Unavailable,
}

/// One thing that went wrong. No free text: the window translates `kind`
/// and shows `subject`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Issue {
    pub kind: IssueKind,
    /// What it is about, without anything personal: a path relative to
    /// the store folder (`steamapps/appmanifest_10.acf`), a library
    /// number (`library 2`) or an app id. Never an absolute path.
    pub subject: Option<String>,
    /// The host's answer, when the issue came from a failed host call.
    pub cause: Option<HostError>,
    /// The game the issue is about, when known. A game that was left out
    /// of a scan because of this issue can then keep its card (as
    /// "unknown state") instead of disappearing.
    pub external_id: Option<ExternalId>,
}

/// The kinds of issues.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueKind {
    /// The store client is not installed, or Asobia cannot find it.
    StoreNotFound,
    /// A store library folder is listed but cannot be reached.
    LibraryMissing,
    /// A path from a store file was refused: a network share, a device
    /// path or a relative path. The host is never asked to open it.
    RefusedPath,
    /// A file or folder could not be read.
    Unreadable,
    /// Something the store's own files promise is not on disk (a listed
    /// app without its manifest, an installed game without its folder).
    Missing,
    /// A file is not in the expected format (garbage, cut off).
    Malformed,
    /// A file uses a format version this provider does not know.
    UnknownFormat,
    /// A file, folder or list is over a limit and was not read whole.
    TooLarge,
    /// One entry was left out (a duplicate, an odd name, a bad value).
    EntrySkipped,
}

impl Issue {
    pub fn new(kind: IssueKind, subject: impl Into<String>) -> Self {
        Self {
            kind,
            subject: Some(subject.into()),
            cause: None,
            external_id: None,
        }
    }

    /// An issue caused by a failed host call. `TooLarge` answers become a
    /// `TooLarge` issue, so the window can say "too big" instead of
    /// "unreadable".
    pub fn from_host(error: HostError, subject: impl Into<String>) -> Self {
        let kind = match error {
            HostError::TooLarge | HostError::TooManyEntries => IssueKind::TooLarge,
            _ => IssueKind::Unreadable,
        };
        Self {
            kind,
            subject: Some(subject.into()),
            cause: Some(error),
            external_id: None,
        }
    }

    /// The same issue, marked as being about one game.
    pub fn for_game(mut self, id: ExternalId) -> Self {
        self.external_id = Some(id);
        self
    }
}

impl ProviderHealth {
    pub fn ok() -> Self {
        Self {
            state: HealthState::Ok,
            issues: Vec::new(),
        }
    }

    /// `Ok` without issues, `Degraded` with some.
    pub fn from_issues(issues: Vec<Issue>) -> Self {
        let state = if issues.is_empty() {
            HealthState::Ok
        } else {
            HealthState::Degraded
        };
        Self { state, issues }
    }
}
