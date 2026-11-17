//! Collecting what went wrong, and reading files through the host with
//! the problems turned into issues.

use asobia_api::{HostApi, HostError, HostPath, Issue, IssueKind};

use crate::kv::Kv;
use crate::limits::MAX_ISSUES;
use crate::vdf_text;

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
}

impl FileProblem {
    pub(crate) fn is_not_found(self) -> bool {
        self == FileProblem::Host(HostError::NotFound)
    }

    pub(crate) fn report(self, issues: &mut Issues, subject: impl Into<String>) {
        match self {
            FileProblem::Host(error) => issues.host(error, subject),
            FileProblem::Malformed => issues.add(IssueKind::Malformed, subject),
        }
    }
}

/// Reads and parses a text VDF file of at most `max_bytes`.
pub(crate) fn read_vdf(
    host: &dyn HostApi,
    path: &HostPath,
    max_bytes: u64,
) -> Result<Kv, FileProblem> {
    let bytes = host.read_file(path, max_bytes).map_err(FileProblem::Host)?;
    vdf_text::parse(&bytes).map_err(|_| FileProblem::Malformed)
}

/// Reads a text VDF file. A missing file gives `None` quietly; any other
/// problem gives `None` and an issue under `subject`.
pub(crate) fn read_vdf_or_report(
    host: &dyn HostApi,
    path: &HostPath,
    max_bytes: u64,
    issues: &mut Issues,
    subject: &str,
) -> Option<Kv> {
    match read_vdf(host, path, max_bytes) {
        Ok(tree) => Some(tree),
        Err(problem) if problem.is_not_found() => None,
        Err(problem) => {
            problem.report(issues, subject);
            None
        }
    }
}
