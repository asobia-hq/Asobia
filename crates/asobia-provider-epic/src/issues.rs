//! Collecting what went wrong.

use asobia_api::{HostError, Issue, IssueKind};

use crate::limits::MAX_ISSUES;

/// The issues of one call. Capped, so a folder of ten thousand broken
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

impl Issues {
    /// Adds the issues of another collection after these (its count of
    /// dropped ones too).
    pub(crate) fn extend(&mut self, other: Issues) {
        for issue in other.list {
            self.push(issue);
        }
        self.dropped += other.dropped;
    }
}
