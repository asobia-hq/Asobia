//! The snapshot manifest: what one snapshot contains.
//!
//! A manifest is a JSON file in `snapshots/<game key>/`. It lists the saved
//! files (each pointing at an object by hash), the files that were seen but
//! not stored, and whether the snapshot is complete. Once written it never
//! changes. The full format is in `docs/spec/vault-format.md`.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::names::{GameKey, RelPath, RootToken, case_key};
use crate::object_id::ObjectId;

/// The manifest format version this code writes and reads.
pub const MANIFEST_FORMAT: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotManifest {
    pub format: u32,
    pub id: Uuid,
    pub game: GameInfo,
    pub device: Uuid,
    pub created_at: jiff::Timestamp,
    pub kind: SnapshotKind,
    pub session: Option<Uuid>,
    pub parent: Option<Uuid>,
    /// A label the user gave the snapshot.
    pub label: Option<String>,
    /// Free-form facts about the moment of the snapshot: provider, game
    /// build, rules version. Later also the mod profile.
    pub context: BTreeMap<String, String>,
    /// The save roots that entries are relative to.
    pub roots: BTreeMap<RootToken, RootInfo>,
    pub entries: Vec<Entry>,
    pub skipped: Vec<Skipped>,
    pub complete: bool,
}

/// Who the snapshot belongs to. Also the shape of a game passport in
/// `games/<key>.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GameInfo {
    pub key: GameKey,
    pub title: String,
    /// External ids by namespace, for example `"steam": "1245620"`.
    pub ext: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RootInfo {
    /// Where the root is, in placeholder form, like `<winAppData>` or
    /// `<root>/userdata/<storeUserId>`. The name says "resolved" because
    /// the rule's wildcards are already filled in; the placeholders are
    /// kept on purpose, because an absolute path carries the user's name
    /// and would not fit another PC. Turning it into a real folder is the
    /// job of path expansion at restore time.
    pub resolved: String,
}

/// One stored file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub root: RootToken,
    pub path: RelPath,
    pub object: ObjectId,
    /// Uncompressed size in bytes.
    pub size: u64,
    /// Modification time, nanoseconds since 1970-01-01 UTC, if known.
    pub mtime_ns: Option<i64>,
}

/// A file that was seen but not stored.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Skipped {
    pub root: RootToken,
    pub path: RelPath,
    pub reason: SkipReason,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SnapshotKind {
    PreLaunch,
    PostExit,
    PreRestore,
    Manual,
    ExternalChange,
    Baseline,
    /// A kind written by a newer Asobia. Readable, never written.
    #[serde(other)]
    Unknown,
}

/// Why a file was not stored. See [`SkipReason::is_failure`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    /// Left out on purpose by a rule (logs, shader caches). Not a failure.
    Excluded,
    /// The file name cannot be stored safely (see [`RelPath`]). Not a
    /// failure of the snapshot, but shown to the user.
    UnsupportedName,
    /// Another program held the file open.
    Busy,
    /// The file kept changing while it was read.
    ChangedDuringSnapshot,
    /// A cloud placeholder whose content is not on this PC.
    CloudOnly,
    /// Reading the file failed.
    ReadError,
    /// The file was read, but the vault could not store it.
    StoreError,
    /// A reason written by a newer Asobia. Readable, never written. Whether
    /// it was a failure is unknown here, so the manifest's own `complete`
    /// flag is trusted.
    #[serde(other)]
    Unknown,
}

impl SkipReason {
    /// Whether this file should have been stored. A snapshot with such a
    /// skip is incomplete (invariant 10).
    pub fn is_failure(self) -> bool {
        match self {
            SkipReason::Excluded | SkipReason::UnsupportedName | SkipReason::Unknown => false,
            SkipReason::Busy
            | SkipReason::ChangedDuringSnapshot
            | SkipReason::CloudOnly
            | SkipReason::ReadError
            | SkipReason::StoreError => true,
        }
    }
}

impl SnapshotManifest {
    /// File name of the manifest: `<UTC time>-<device>-<id>.json`, so that
    /// names sort by time.
    pub fn file_name(&self) -> String {
        format!(
            "{}-{}-{}.json",
            self.created_at.strftime("%Y%m%dT%H%M%SZ"),
            self.device,
            self.id
        )
    }

    /// Every object the manifest points at, each once.
    pub fn objects(&self) -> BTreeSet<ObjectId> {
        self.entries.iter().map(|e| e.object).collect()
    }

    /// Checks the rules every reader relies on. Returns the first problem.
    ///
    /// Paths are compared the way Windows compares them (ignoring case),
    /// so a manifest that is fine on Linux can still be restored on
    /// Windows without two files landing on one.
    pub fn check(&self) -> Result<(), String> {
        if self.format != MANIFEST_FORMAT {
            return Err(format!("format {} is not {MANIFEST_FORMAT}", self.format));
        }

        check_roots(&self.roots)?;
        let mut files = FileKeys::default();
        let all = self
            .entries
            .iter()
            .map(|e| (&e.root, &e.path))
            .chain(self.skipped.iter().map(|s| (&s.root, &s.path)));
        for (root, path) in all {
            if !self.roots.contains_key(root) {
                return Err(format!("{path} uses undeclared root {root}"));
            }
            files.add(root, path)?;
        }

        let has_failure = self.skipped.iter().any(|s| s.reason.is_failure());
        if self.complete && has_failure {
            return Err("marked complete but a file failed to be stored".into());
        }
        Ok(())
    }

    /// [`check`](Self::check), plus the rules for writing: values that only
    /// newer versions understand (`unknown`) may be read but never written.
    pub fn check_writable(&self) -> Result<(), String> {
        self.check()?;
        if self.kind == SnapshotKind::Unknown {
            return Err("kind \"unknown\" cannot be written".into());
        }
        if self.skipped.iter().any(|s| s.reason == SkipReason::Unknown) {
            return Err("skip reason \"unknown\" cannot be written".into());
        }
        Ok(())
    }
}

/// Refuses roots whose folders Windows would see as the same folder.
pub(crate) fn check_roots(roots: &BTreeMap<RootToken, RootInfo>) -> Result<(), String> {
    let mut folders = BTreeSet::new();
    for root in roots.keys() {
        if !folders.insert(case_key(&root.folder_name())) {
            return Err(format!("roots {root} and another differ only in case"));
        }
    }
    Ok(())
}

/// The files of one snapshot, keyed the way Windows tells files apart
/// (root folder and path, letter case ignored). Used both when a snapshot
/// is built and when a manifest is checked, so both apply the same rules.
#[derive(Debug, Default)]
pub(crate) struct FileKeys(BTreeSet<(String, String)>);

impl FileKeys {
    /// Adds a file, or refuses it (adding nothing) if Windows would see it
    /// as the same file as one already here, or if one of the two would
    /// have to be a folder of the other (`Game` and `Game/x`).
    pub(crate) fn add(&mut self, root: &RootToken, path: &RelPath) -> Result<(), String> {
        let folder = case_key(&root.folder_name());
        let path_key = case_key(path.as_str());
        if self.0.contains(&(folder.clone(), path_key.clone())) {
            return Err(format!(
                "{root}/{path} is listed twice (maybe in another letter case)"
            ));
        }
        for (i, _) in path_key.match_indices('/') {
            if self
                .0
                .contains(&(folder.clone(), path_key[..i].to_string()))
            {
                return Err(format!("{root}/{path} is inside a path that is a file"));
            }
        }
        // Keys that start with "<path>/" sort right after "<path>/", so the
        // first key at or after it tells whether any exist.
        let below = format!("{path_key}/");
        let first_after = self.0.range((folder.clone(), below.clone())..).next();
        if first_after.is_some_and(|(f, p)| *f == folder && p.starts_with(&below)) {
            return Err(format!(
                "{root}/{path} is a file, but other files are inside it"
            ));
        }
        self.0.insert((folder, path_key));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{app_data, sample_manifest};

    fn skipped(path: &str, reason: SkipReason) -> Skipped {
        Skipped {
            root: app_data(),
            path: RelPath::new(path).unwrap(),
            reason,
        }
    }

    #[test]
    fn json_round_trip() {
        let m = sample_manifest();
        let text = serde_json::to_string_pretty(&m).unwrap();
        let back: SnapshotManifest = serde_json::from_str(&text).unwrap();
        assert_eq!(back, m);
        assert!(text.contains("\"created_at\": \"2026-11-16T18:02:55Z\""));
        assert!(text.contains("\"kind\": \"pre_launch\""));
    }

    #[test]
    fn file_name_sorts_by_time() {
        let m = sample_manifest();
        assert!(m.file_name().starts_with("20261116T180255Z-"));
        assert!(m.file_name().ends_with(&format!("-{}.json", m.id)));
    }

    #[test]
    fn complete_with_a_failed_file_is_rejected() {
        let mut m = sample_manifest();
        m.skipped.push(skipped("Game/locked.sav", SkipReason::Busy));
        assert!(m.check().is_err());
        m.complete = false;
        assert!(m.check().is_ok());
    }

    #[test]
    fn undeclared_root_and_duplicates_are_rejected() {
        let mut m = sample_manifest();
        m.entries[0].root = RootToken::new("winDocuments").unwrap();
        assert!(m.check().is_err());

        let mut m = sample_manifest();
        m.entries.push(m.entries[0].clone());
        assert!(m.check().is_err());

        let mut m = sample_manifest();
        m.skipped
            .push(skipped("Game/save1.sav", SkipReason::Excluded));
        assert!(m.check().is_err(), "stored and skipped at once");
    }

    /// Found by review: these all pass on Linux but break on Windows.
    #[test]
    fn names_that_clash_on_windows_are_rejected() {
        let mut m = sample_manifest();
        let mut upper = m.entries[0].clone();
        upper.path = RelPath::new("GAME/SAVE1.SAV").unwrap();
        m.entries.push(upper);
        assert!(m.check().is_err(), "same file in another case");

        let mut m = sample_manifest();
        m.skipped.push(skipped("Game", SkipReason::Excluded));
        assert!(m.check().is_err(), "Game is a file and a folder");

        let mut m = sample_manifest();
        m.entries[0].path = RelPath::new("ΑΣ").unwrap();
        m.skipped.push(skipped("ας", SkipReason::Excluded));
        assert!(m.check().is_err(), "final sigma folds like NTFS");

        let mut m = sample_manifest();
        m.roots.insert(
            RootToken::new("WINAPPDATA").unwrap(),
            RootInfo {
                resolved: "<x>".into(),
            },
        );
        assert!(m.check().is_err(), "roots differ only in case");
    }

    #[test]
    fn unknown_values_from_newer_versions_are_readable_but_not_writable() {
        let mut value = serde_json::to_value(sample_manifest()).unwrap();
        value["kind"] = "made_by_the_future".into();
        value["something_new"] = serde_json::json!({"x": 1});
        value["skipped"] =
            serde_json::json!([{"root": "winAppData", "path": "x", "reason": "new_reason"}]);
        let m: SnapshotManifest = serde_json::from_value(value).unwrap();
        assert_eq!(m.kind, SnapshotKind::Unknown);
        assert!(
            m.check().is_ok(),
            "a complete manifest with a new skip reason is still readable"
        );
        assert!(m.check_writable().is_err());
    }
}
