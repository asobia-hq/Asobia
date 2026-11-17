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
use crate::rules::{Exclusion, SaveRule};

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
    // ----- added for restore: what the snapshot covered -----------------
    /// The rules the scan used. `None` for a snapshot written file by file
    /// (and for older ones): then it covers nothing, and a restore of it
    /// never removes a file. See `docs/spec/restore.md`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<CoveredRule>>,
    /// The exclusions the scan used, as written.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exclusions: Option<Vec<String>>,
}

/// One rule a scan used, and what it became on that computer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoveredRule {
    /// The rule as written, such as `<root>/userdata/<storeUserId>/remote`.
    pub rule: String,
    /// The rule with its value placeholders filled in, one per
    /// combination of values (`<root>/userdata/111/remote`). Empty if the
    /// rule did not resolve.
    pub patterns: Vec<String>,
}

fn check_root_declared(
    roots: &BTreeMap<RootToken, RootInfo>,
    root: &RootToken,
    path: &RelPath,
) -> Result<(), String> {
    if roots.contains_key(root) {
        Ok(())
    } else {
        Err(format!("{path} uses undeclared root {root}"))
    }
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
    /// Where the root is, in placeholder form. Today the scan always
    /// writes the folder placeholder alone (`<winAppData>`); the name
    /// "resolved" is historical and stays because it is part of format 1.
    /// The placeholder is kept on purpose: an absolute path carries the
    /// user's name and would not fit another PC. Turning it into a real
    /// folder is the job of the placeholders at restore time.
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
    /// The file name cannot be stored safely (see [`RelPath`]). A failure:
    /// the file (or everything in the folder) is missing from the snapshot.
    /// The recorded path is a display form of the name (see
    /// `docs/spec/vault-format.md`).
    UnsupportedName,
    /// A symbolic link, a junction or another entry that is not a plain
    /// file or folder. Asobia never follows or stores them. A failure:
    /// people move save folders with junctions, and a snapshot that missed
    /// the saves behind one must not say it is complete.
    NotAFile,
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
    /// The reason as the manifest writes it, such as `not_a_file`.
    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::Excluded => "excluded",
            SkipReason::UnsupportedName => "unsupported_name",
            SkipReason::NotAFile => "not_a_file",
            SkipReason::Busy => "busy",
            SkipReason::ChangedDuringSnapshot => "changed_during_snapshot",
            SkipReason::CloudOnly => "cloud_only",
            SkipReason::ReadError => "read_error",
            SkipReason::StoreError => "store_error",
            SkipReason::Unknown => "unknown",
        }
    }

    /// Whether this file should have been stored. A snapshot with such a
    /// skip is incomplete (invariant 10).
    pub fn is_failure(self) -> bool {
        match self {
            SkipReason::Excluded | SkipReason::Unknown => false,
            SkipReason::UnsupportedName
            | SkipReason::NotAFile
            | SkipReason::Busy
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

    // ----- added for garbage collection --------------------------------------

    /// Whether `name` has the shape [`SnapshotManifest::file_name`] gives:
    /// `<YYYYMMDDTHHMMSSZ>-<uuid>-<uuid>.json`. The quarantine deletes only
    /// files with such names, so it never deletes a file the vault did not
    /// write.
    pub(crate) fn is_file_name(name: &str) -> bool {
        let Some(stem) = name.strip_suffix(".json") else {
            return false;
        };
        let Some((time, ids)) = stem.split_once('-') else {
            return false;
        };
        // A uuid is 36 characters, so the device and snapshot ids split at
        // the 37th.
        let (device, snapshot) = (ids.get(..36), ids.get(36..));
        let ids_ok = matches!((device, snapshot), (Some(d), Some(s))
            if s.len() == 37
                && Uuid::try_parse(d).is_ok()
                && s.strip_prefix('-').is_some_and(|s| Uuid::try_parse(s).is_ok()));
        ids_ok && jiff::civil::DateTime::strptime("%Y%m%dT%H%M%SZ", time).is_ok()
    }

    /// Every object the manifest points at, each once.
    pub fn objects(&self) -> BTreeSet<ObjectId> {
        self.entries.iter().map(|e| e.object).collect()
    }

    /// Checks the rules every reader relies on. Returns the first problem.
    ///
    /// Stored files are compared the way Windows compares names (ignoring
    /// case), so a manifest that is fine on Linux can still be restored on
    /// Windows without two files landing on one. Skipped paths are only
    /// shown, never restored, so they only need a declared root.
    pub fn check(&self) -> Result<(), String> {
        if self.format != MANIFEST_FORMAT {
            return Err(format!("format {} is not {MANIFEST_FORMAT}", self.format));
        }

        check_roots(&self.roots)?;
        let mut files = FileKeys::default();
        for entry in &self.entries {
            check_root_declared(&self.roots, &entry.root, &entry.path)?;
            files.add(&entry.root, &entry.path)?;
        }
        for skipped in &self.skipped {
            check_root_declared(&self.roots, &skipped.root, &skipped.path)?;
        }

        let has_failure = self.skipped.iter().any(|s| s.reason.is_failure());
        if self.complete && has_failure {
            return Err("marked complete but a file failed to be stored".into());
        }
        self.check_coverage()
    }

    /// The rules and exclusions must be readable, and every pattern a
    /// rule of its own rule's root, with no value placeholder left.
    fn check_coverage(&self) -> Result<(), String> {
        for covered in self.rules.iter().flatten() {
            let rule = SaveRule::parse(&covered.rule)
                .map_err(|e| format!("rule {:?}: {e}", covered.rule))?;
            for text in &covered.patterns {
                let pattern =
                    SaveRule::parse(text).map_err(|e| format!("pattern {text:?}: {e}"))?;
                if pattern.anchor() != rule.anchor() || pattern.has_values() {
                    return Err(format!("pattern {text:?} does not fit its rule"));
                }
                if !self.roots.contains_key(&pattern.anchor().root_token()) {
                    return Err(format!("pattern {text:?} uses an undeclared root"));
                }
            }
        }
        for text in self.exclusions.iter().flatten() {
            Exclusion::parse(text).map_err(|e| format!("exclusion {text:?}: {e}"))?;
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
    fn only_names_the_writer_makes_count_as_manifest_names() {
        let name = sample_manifest().file_name();
        assert!(SnapshotManifest::is_file_name(&name));
        let simple = Uuid::from_u128(1).simple().to_string();
        for odd in [
            "notes.json".to_string(),
            name.replace(".json", ".txt"),
            name.replace(".json", ".sync-conflict-1.json"),
            name.replacen('T', "X", 1),
            format!("20261116T180255Z-{}-{simple}.json", Uuid::from_u128(2)),
            format!("20261116T180255Z-{simple}-{}.json", Uuid::from_u128(2)),
        ] {
            assert!(!SnapshotManifest::is_file_name(&odd), "{odd}");
        }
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
        m.skipped.push(Skipped {
            root: RootToken::new("winDocuments").unwrap(),
            ..skipped("x", SkipReason::Excluded)
        });
        assert!(m.check().is_err(), "a skip under an undeclared root");

        // Skips are only shown, never restored: one may share a stored
        // file's name (found by review: a display name clashing with a
        // real save used to cost that save).
        let mut m = sample_manifest();
        m.skipped
            .push(skipped("Game/save1.sav", SkipReason::Excluded));
        m.skipped.push(skipped("GAME", SkipReason::Excluded));
        assert!(m.check().is_ok());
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
        let mut file = m.entries[0].clone();
        file.path = RelPath::new("Game").unwrap();
        m.entries.push(file);
        assert!(m.check().is_err(), "Game is a file and a folder");

        let mut m = sample_manifest();
        m.entries[0].path = RelPath::new("ΑΣ").unwrap();
        let mut sigma = m.entries[0].clone();
        sigma.path = RelPath::new("ασ").unwrap();
        m.entries.push(sigma);
        assert!(m.check().is_err(), "sigma folds like NTFS");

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

    #[test]
    fn reason_names_match_the_manifest() {
        for reason in [
            SkipReason::Excluded,
            SkipReason::UnsupportedName,
            SkipReason::NotAFile,
            SkipReason::Busy,
            SkipReason::ChangedDuringSnapshot,
            SkipReason::CloudOnly,
            SkipReason::ReadError,
            SkipReason::StoreError,
            SkipReason::Unknown,
        ] {
            let json = serde_json::to_string(&reason).unwrap();
            assert_eq!(json, format!("\"{}\"", reason.as_str()));
        }
    }
}
