//! Checks that the whole vault is intact: every manifest reads and passes
//! its rules, and every object it points at exists, has the size the
//! manifest says and matches its hash.
//!
//! Verify only reads. It reports problems and goes on; it never repairs
//! anything.

use std::collections::BTreeMap;

use crate::error::SavesError;
use crate::fs::Fs;
use crate::object_id::ObjectId;
use crate::vault::Vault;

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    /// Manifests that were read without problems.
    pub manifests_ok: usize,
    /// Distinct objects that were checked.
    pub objects_checked: usize,
    pub problems: Vec<Problem>,
}

impl VerifyReport {
    pub fn is_clean(&self) -> bool {
        self.problems.is_empty()
    }
}

/// One thing that is wrong. Names match the errors in [`SavesError`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// A manifest that cannot be parsed or breaks the format rules.
    BadManifest { path: String, reason: String },
    /// An object a manifest points at is not in the vault.
    ObjectMissing(ObjectId),
    /// An object whose content does not match its hash.
    ObjectCorrupt(ObjectId),
    /// An object whose content is fine but whose size differs from what a
    /// manifest says.
    SizeMismatch {
        object: ObjectId,
        manifest: u64,
        actual: u64,
    },
    /// A file that could not be read at all right now (locked, offline).
    /// Not proof of damage; worth checking again later.
    Unreadable { what: String, reason: String },
}

impl<F: Fs> Vault<F> {
    /// Reads every manifest and checks every object they use.
    pub fn verify(&self) -> Result<VerifyReport, SavesError> {
        let mut report = VerifyReport::default();
        // Object -> the sizes manifests claim for it.
        let mut objects: BTreeMap<ObjectId, Vec<u64>> = BTreeMap::new();

        for manifest_ref in self.list_manifests()? {
            match self.read_manifest(&manifest_ref) {
                Ok(manifest) => {
                    report.manifests_ok += 1;
                    for entry in &manifest.entries {
                        objects.entry(entry.object).or_default().push(entry.size);
                    }
                }
                Err(SavesError::BadManifest { path, reason }) => {
                    report.problems.push(Problem::BadManifest { path, reason });
                }
                Err(other) => report.problems.push(Problem::Unreadable {
                    what: manifest_ref.file_name.clone(),
                    reason: other.to_string(),
                }),
            }
        }

        for (id, claimed_sizes) in objects {
            report.objects_checked += 1;
            match self.read_object(id, &mut std::io::sink()) {
                Ok(actual) => {
                    if let Some(&wrong) = claimed_sizes.iter().find(|&&size| size != actual) {
                        report.problems.push(Problem::SizeMismatch {
                            object: id,
                            manifest: wrong,
                            actual,
                        });
                    }
                }
                Err(SavesError::ObjectMissing(id)) => {
                    report.problems.push(Problem::ObjectMissing(id))
                }
                Err(SavesError::ObjectCorrupt(id)) => {
                    report.problems.push(Problem::ObjectCorrupt(id))
                }
                Err(other) => report.problems.push(Problem::Unreadable {
                    what: id.to_string(),
                    reason: other.to_string(),
                }),
            }
        }
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::names::RelPath;
    use crate::test_support::{app_data, new_snapshot};

    #[test]
    fn finds_missing_and_corrupt_objects_and_bad_manifests() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        let a = writer
            .add_file(
                &app_data(),
                RelPath::new("a").unwrap(),
                &mut &b"aaa"[..],
                None,
            )
            .unwrap();
        let b = writer
            .add_file(
                &app_data(),
                RelPath::new("b").unwrap(),
                &mut &b"bbb"[..],
                None,
            )
            .unwrap();
        writer.finish().unwrap();

        let clean = vault.verify().unwrap();
        assert!(clean.is_clean(), "{clean:?}");
        assert_eq!((clean.manifests_ok, clean.objects_checked), (1, 2));

        std::fs::remove_file(dir.path().join(a.vault_path())).unwrap();
        std::fs::write(dir.path().join(b.vault_path()), b"garbage").unwrap();
        let game_dir = dir.path().join("snapshots/steam-1245620");
        std::fs::write(game_dir.join("20000101T000000Z-x-y.json"), b"{ not json").unwrap();

        let report = vault.verify().unwrap();
        assert_eq!(report.manifests_ok, 1);
        assert!(report.problems.contains(&Problem::ObjectMissing(a)));
        assert!(report.problems.contains(&Problem::ObjectCorrupt(b)));
        assert!(
            report
                .problems
                .iter()
                .any(|p| matches!(p, Problem::BadManifest { .. }))
        );
    }

    #[test]
    fn finds_a_size_that_does_not_match() {
        let dir = tempfile::tempdir().unwrap();
        let vault = Vault::open_or_create(dir.path()).unwrap();
        let mut writer = vault.begin_snapshot(new_snapshot()).unwrap();
        writer
            .add_file(
                &app_data(),
                RelPath::new("a").unwrap(),
                &mut &b"aaa"[..],
                None,
            )
            .unwrap();
        let manifest = writer.finish().unwrap();

        let refs = vault.list_manifests().unwrap();
        let path = dir.path().join(refs[0].vault_path());
        let text = std::fs::read_to_string(&path)
            .unwrap()
            .replace("\"size\": 3", "\"size\": 4");
        std::fs::write(&path, text).unwrap();

        let report = vault.verify().unwrap();
        assert_eq!(
            report.problems,
            vec![Problem::SizeMismatch {
                object: manifest.entries[0].object,
                manifest: 4,
                actual: 3
            }]
        );
    }

    #[test]
    fn a_report_with_problems_is_not_clean() {
        let report = VerifyReport {
            problems: vec![Problem::ObjectMissing(ObjectId::of(b"x"))],
            ..VerifyReport::default()
        };
        assert!(!report.is_clean());
    }
}
