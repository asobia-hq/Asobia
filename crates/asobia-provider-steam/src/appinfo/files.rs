//! Which appinfo files are read, through the host only.
//!
//! | On disk | Read |
//! |---|---|
//! | `appcache/appinfo.vdf` | that file (v40, v41), even if shards are there too |
//! | no `appinfo.vdf`, shard files in `appcache/appinfo/` | the shards (v42) |
//! | neither | nothing: one issue, `appinfo.vdf` not found |
//!
//! The old file wins because both are on disk only in two cases, and in
//! both it is the right one: while Steam converts it into shards (it reads
//! the old file, writes the shards, then deletes it, so the shards may be
//! half written), and after going back to an older Steam client (it
//! writes a fresh `appinfo.vdf` and leaves stale shards behind).
//! SteamDatabase/SteamAppInfo's own tool chooses the same way. An old
//! file that is there but cannot be read is an issue, and the shards are
//! not tried either: it is not "absent".
//!
//! A shard file is named `appinfo_XX.vdf`, `XX` two hex digits in either
//! letter case. Other names in the folder (temporary files, anything) are
//! ignored quietly. A shard name on something that is not a regular file
//! (a folder, a link) is skipped with an issue.
//!
//! Each shard is read, parsed and dropped before the next, so memory is
//! one shard plus the apps found. A shard that cannot be read or parsed is
//! skipped on its own; the others still count. Shards are read up to
//! [`APPINFO_SHARD_MAX_BYTES`] each and [`APPINFO_SHARDS_MAX_BYTES`] all
//! together; when the total is spent, the remaining shards are not read
//! (one `too_large` issue for the folder).
//!
//! The issues of broken shards are grouped by kind (`appinfo_00.vdf and
//! 255 more shards`), so a Steam with a newer format gives one clear
//! `unknown_format` issue, not 256. Shards the headers promise but that
//! are not on disk give one `missing` issue.

use std::collections::{BTreeMap, BTreeSet};

use asobia_api::{EntryKind, HostApi, HostError, HostPath, Issue, IssueKind};

use super::shard::{ShardError, parse_shard};
use super::{AppInfo, AppInfoError, AppInfoFile, parse};
use crate::issues::Issues;
use crate::limits::{
    APPINFO_MAX_BYTES, APPINFO_SHARD_MAX_BYTES, APPINFO_SHARDS_MAX_BYTES,
    MAX_APPINFO_SHARD_DIR_ENTRIES,
};

/// The single file of versions 40 and 41.
pub(crate) const APPINFO_FILE: &str = "appcache/appinfo.vdf";

/// The folder of the version 42 shards.
pub(crate) const SHARD_DIR: &str = "appcache/appinfo";

/// The apps Steam's appinfo knows. Without it every kind is `Unknown`
/// and names come from manifests only; that is degraded, not fatal.
pub(crate) fn read_appinfo(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> BTreeMap<u32, AppInfo> {
    match host.read_file(&steam.join(APPINFO_FILE), APPINFO_MAX_BYTES) {
        Ok(bytes) => read_single_file(&bytes, issues),
        Err(HostError::NotFound) => match list_shards(host, steam, issues) {
            Some(shards) if !shards.files.is_empty() => {
                read_shards(host, steam, &shards, ShardLimits::DEFAULT, issues)
            }
            Some(_) => {
                issues.host(HostError::NotFound, APPINFO_FILE);
                BTreeMap::new()
            }
            // The folder could not be listed: its issue says so.
            None => BTreeMap::new(),
        },
        Err(error) => {
            issues.host(error, APPINFO_FILE);
            BTreeMap::new()
        }
    }
}

/// The version 40 or 41 file.
fn read_single_file(bytes: &[u8], issues: &mut Issues) -> BTreeMap<u32, AppInfo> {
    match parse(bytes) {
        Ok(file) => {
            if is_damaged(&file) {
                issues.add(IssueKind::Malformed, APPINFO_FILE);
            }
            file.apps
        }
        Err(AppInfoError::UnknownVersion) => {
            issues.add(IssueKind::UnknownFormat, APPINFO_FILE);
            BTreeMap::new()
        }
        Err(AppInfoError::Malformed) => {
            issues.add(IssueKind::Malformed, APPINFO_FILE);
            BTreeMap::new()
        }
    }
}

fn is_damaged(file: &AppInfoFile) -> bool {
    file.truncated || file.bad_records > 0
}

/// The shard files found in [`SHARD_DIR`].
#[derive(Debug, Default)]
struct ShardFiles {
    /// Shard index to file name, regular files only.
    files: BTreeMap<u32, String>,
    /// Every index that has an entry with a shard name, file or not.
    named: BTreeSet<u32>,
}

/// Lists [`SHARD_DIR`]. No folder means no shards; a folder that cannot
/// be listed is an issue and `None`.
fn list_shards(host: &dyn HostApi, steam: &HostPath, issues: &mut Issues) -> Option<ShardFiles> {
    let mut out = ShardFiles::default();
    let mut entries = match host.list_dir(&steam.join(SHARD_DIR), MAX_APPINFO_SHARD_DIR_ENTRIES) {
        Ok(entries) => entries,
        Err(HostError::NotFound) => return Some(out),
        Err(error) => {
            issues.host(error, SHARD_DIR);
            return None;
        }
    };
    // Sorted, so when two names give one index (`appinfo_0a.vdf` and
    // `appinfo_0A.vdf` on a case-sensitive disk) the same one wins on
    // every scan.
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    for entry in entries {
        let Some(index) = shard_index(&entry.name) else {
            continue;
        };
        out.named.insert(index);
        let subject = format!("{SHARD_DIR}/{}", entry.name);
        if entry.kind != EntryKind::File || out.files.contains_key(&index) {
            issues.add(IssueKind::EntrySkipped, subject);
            continue;
        }
        out.files.insert(index, entry.name);
    }
    Some(out)
}

/// The index in a shard file name `appinfo_XX.vdf`, `XX` two hex digits.
/// The name is compared without ASCII letter case (Windows does too).
fn shard_index(name: &str) -> Option<u32> {
    let lower = name.to_ascii_lowercase();
    let hex = lower.strip_prefix("appinfo_")?.strip_suffix(".vdf")?;
    if hex.len() != 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok()
}

/// Byte limits for reading shards; tests use small ones.
#[derive(Debug, Clone, Copy)]
struct ShardLimits {
    per_shard: u64,
    total: u64,
}

impl ShardLimits {
    const DEFAULT: Self = Self {
        per_shard: APPINFO_SHARD_MAX_BYTES,
        total: APPINFO_SHARDS_MAX_BYTES,
    };
}

/// Reads every shard file, one at a time. The first record of an app
/// wins, in shard order.
fn read_shards(
    host: &dyn HostApi,
    steam: &HostPath,
    shards: &ShardFiles,
    limits: ShardLimits,
    issues: &mut Issues,
) -> BTreeMap<u32, AppInfo> {
    let mut apps = BTreeMap::new();
    let mut problems = ShardProblems::default();
    let mut budget = limits.total;
    let mut promised = None;
    for (&index, name) in &shards.files {
        let subject = format!("{SHARD_DIR}/{name}");
        let max_bytes = limits.per_shard.min(budget);
        let bytes = match host.read_file(&steam.join(&subject), max_bytes) {
            Ok(bytes) => bytes,
            Err(HostError::TooLarge) if max_bytes < limits.per_shard => {
                issues.add(IssueKind::TooLarge, SHARD_DIR);
                break;
            }
            Err(error) => {
                problems.host(error, subject);
                continue;
            }
        };
        budget = budget.saturating_sub(bytes.len() as u64);
        match parse_shard(&bytes, index) {
            Ok(shard) => {
                promised = promised.max(Some(shard.count));
                if is_damaged(&shard.file) {
                    problems.add(IssueKind::Malformed, subject);
                }
                for (appid, info) in shard.file.apps {
                    apps.entry(appid).or_insert(info);
                }
            }
            Err(ShardError::UnknownVersion) => {
                problems.add(IssueKind::UnknownFormat, subject);
            }
            Err(ShardError::BadChecksum | ShardError::Malformed) => {
                problems.add(IssueKind::Malformed, subject);
            }
        }
    }
    problems.report(issues);
    if let Some(promised) = promised {
        let missing = (0..promised).filter(|i| !shards.named.contains(i)).count();
        if missing > 0 {
            let subject = format!("{SHARD_DIR}: {missing} of {promised} shards");
            issues.add(IssueKind::Missing, subject);
        }
    }
    apps
}

/// The problems of single shards, grouped by kind and host answer.
#[derive(Debug, Default)]
struct ShardProblems {
    groups: Vec<ProblemGroup>,
}

#[derive(Debug)]
struct ProblemGroup {
    kind: IssueKind,
    cause: Option<HostError>,
    first: String,
    more: usize,
}

impl ShardProblems {
    /// A problem with one shard.
    fn add(&mut self, kind: IssueKind, subject: String) {
        self.group(Issue::new(kind, subject));
    }

    /// A failed host call for one shard: `too_large` or `unreadable`, as
    /// for every other file.
    fn host(&mut self, error: HostError, subject: String) {
        self.group(Issue::from_host(error, subject));
    }

    fn group(&mut self, issue: Issue) {
        let same = |g: &&mut ProblemGroup| g.kind == issue.kind && g.cause == issue.cause;
        match self.groups.iter_mut().find(same) {
            Some(group) => group.more += 1,
            None => self.groups.push(ProblemGroup {
                kind: issue.kind,
                cause: issue.cause,
                first: issue.subject.unwrap_or_default(),
                more: 0,
            }),
        }
    }

    fn report(self, issues: &mut Issues) {
        for group in self.groups {
            let subject = match group.more {
                0 => group.first,
                more => format!("{} and {more} more shards", group.first),
            };
            issues.push(Issue {
                kind: group.kind,
                subject: Some(subject),
                cause: group.cause,
                external_id: None,
            });
        }
    }
}

#[cfg(test)]
mod tests;
