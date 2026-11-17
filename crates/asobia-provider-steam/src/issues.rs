//! Collecting what went wrong, and reading files through the host with
//! the problems turned into issues.

use asobia_api::{HostApi, HostError, HostPath, Issue, IssueKind};

use crate::kv::Kv;
use crate::limits::MAX_ISSUES;
use crate::vdf_text::{self, VdfError};

/// The issues of one call. Capped, so a library of ten thousand broken
/// manifests gives a report of a sane size; the rest is counted.
#[derive(Debug, Default)]
pub(crate) struct Issues {
    list: Vec<Issue>,
    dropped: usize,
}

impl Issues {
    pub(crate) fn push(&mut self, issue: Issue) {
        if self.list.len() < MAX_ISSUES {
            self.list.push(issue);
        } else {
            self.dropped += 1;
        }
    }

    pub(crate) fn add(&mut self, kind: IssueKind, subject: impl Into<String>) {
        self.push(Issue::new(kind, subject));
    }

    pub(crate) fn host(&mut self, error: HostError, subject: impl Into<String>) {
        self.push(Issue::from_host(error, subject));
    }

    /// The first host answer that was a refusal or a failure rather than
    /// "not there": the store may well exist behind it.
    pub(crate) fn refusal(&self) -> Option<HostError> {
        self.list
            .iter()
            .filter_map(|issue| issue.cause)
            .find(|&cause| cause != HostError::NotFound)
    }

    /// The issues, with one more saying how many were left out.
    pub(crate) fn into_vec(mut self) -> Vec<Issue> {
        if self.dropped > 0 {
            let more = format!("{} more issues", self.dropped);
            self.list.push(Issue::new(IssueKind::EntrySkipped, more));
        }
        self.list
    }
}

/// Why a text VDF file gave no tree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FileProblem {
    /// The host could not read it (`NotFound` included).
    Host(HostError),
    /// It was read but is not valid VDF.
    Malformed,
    /// It was read but holds more than the parser keeps.
    TooLarge,
}

impl FileProblem {
    pub(crate) fn is_not_found(self) -> bool {
        self == FileProblem::Host(HostError::NotFound)
    }

    /// The issue for this problem, under `subject`.
    pub(crate) fn issue(self, subject: impl Into<String>) -> Issue {
        match self {
            FileProblem::Host(error) => Issue::from_host(error, subject),
            FileProblem::Malformed => Issue::new(IssueKind::Malformed, subject),
            FileProblem::TooLarge => Issue::new(IssueKind::TooLarge, subject),
        }
    }
}

/// Reads a text VDF file of at most `max_bytes` and hands its tree to
/// `use_tree`. The tree borrows from the file's bytes, which live only
/// during this call, so whatever is needed is taken out in `use_tree`.
pub(crate) fn with_vdf<T>(
    host: &dyn HostApi,
    path: &HostPath,
    max_bytes: u64,
    use_tree: impl FnOnce(&Kv<'_>) -> T,
) -> Result<T, FileProblem> {
    let bytes = host.read_file(path, max_bytes).map_err(FileProblem::Host)?;
    match vdf_text::parse(&bytes) {
        Ok(tree) => Ok(use_tree(&tree)),
        Err(VdfError::TooManyPairs) => Err(FileProblem::TooLarge),
        Err(VdfError::Truncated | VdfError::Unexpected | VdfError::TooDeep) => {
            Err(FileProblem::Malformed)
        }
    }
}

/// Like [`with_vdf`], but a missing file gives `None` quietly, and any
/// other problem gives `None` and an issue under `subject`.
pub(crate) fn with_vdf_or_report<T>(
    host: &dyn HostApi,
    path: &HostPath,
    max_bytes: u64,
    issues: &mut Issues,
    subject: &str,
    use_tree: impl FnOnce(&Kv<'_>) -> T,
) -> Option<T> {
    match with_vdf(host, path, max_bytes, use_tree) {
        Ok(value) => Some(value),
        Err(problem) if problem.is_not_found() => None,
        Err(problem) => {
            issues.push(problem.issue(subject));
            None
        }
    }
}
