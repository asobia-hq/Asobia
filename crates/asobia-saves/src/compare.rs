//! Two read-only questions the launch pipeline asks about a game's save
//! files (`docs/spec/launch.md`):
//!
//! - **Did they change since this snapshot?** [`Vault::compare_with_snapshot`]
//!   compares the files a fresh scan found with a snapshot, by content
//!   (BLAKE3), the way a restore plan does. Before a launch, a change Asobia
//!   did not make (cloud, another PC, a hand edit) earns an
//!   `external_change` snapshot.
//! - **Have they stopped changing?** [`fingerprint`] records names, sizes
//!   and change times. After a game exits, the pipeline takes the "after"
//!   snapshot only once two fingerprints in a row are equal (or a time
//!   limit is over), so it does not catch a save half written.
//!
//! Neither writes anything, and neither reads outside the scan's files and
//! the vault.

use std::collections::BTreeMap;

use crate::error::SavesError;
use crate::fs::Fs;
use crate::names::{NameCase, RootToken};
use crate::restore::{hash_file, shown};
use crate::scan::ScanReport;
use crate::vault::{ManifestRef, Vault};

/// How the files a scan found differ from a snapshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Comparison {
    /// In both, with other content.
    pub changed: usize,
    /// Found now, not in the snapshot (and not skipped by it).
    pub added: usize,
    /// In the snapshot, not found now, under a root the scan looked at.
    pub gone: usize,
    /// In both and equal.
    pub same: usize,
    /// Whether the comparison saw everything on both sides: the snapshot
    /// is complete and the scan looks complete. When not, "no difference"
    /// only speaks for the files both sides hold.
    pub saw_everything: bool,
}

impl Comparison {
    /// No file changed, came or went.
    pub fn no_difference(&self) -> bool {
        self.changed == 0 && self.added == 0 && self.gone == 0
    }
}

impl<F: Fs> Vault<F> {
    /// Compares the files `current` found with the snapshot `target`, by
    /// content. Reads the current files to hash them (never more than a
    /// scan's files) and changes nothing.
    ///
    /// Paths are compared by `case` (the rule of this computer), so
    /// `Save.dat` and `save.dat` are one file on Windows. A path the
    /// snapshot or the scan skipped is not counted on either side.
    pub fn compare_with_snapshot(
        &self,
        target: &ManifestRef,
        current: &ScanReport,
        case: NameCase,
    ) -> Result<Comparison, SavesError> {
        let manifest = self.read_manifest(target)?;
        let key = |root: &RootToken, path: &str| (root.clone(), case.key(path));
        let skipped_then: Vec<_> = manifest
            .skipped
            .iter()
            .map(|s| key(&s.root, s.path.as_str()))
            .collect();
        let skipped_now: Vec<_> = current
            .skipped
            .iter()
            .map(|s| key(&s.root, s.path.as_str()))
            .collect();
        let mut now: BTreeMap<_, _> = current
            .files
            .iter()
            .map(|f| (key(&f.root, f.path.as_str()), f))
            .collect();
        let mut out = Comparison {
            saw_everything: manifest.complete && current.looks_complete(),
            ..Comparison::default()
        };
        for entry in &manifest.entries {
            let k = key(&entry.root, entry.path.as_str());
            match now.remove(&k) {
                Some(file) if file.size != entry.size => out.changed += 1,
                Some(file) => {
                    let id = hash_file(self.fs(), &file.real, &shown(&file.root, &file.path))?;
                    if id == entry.object {
                        out.same += 1;
                    } else {
                        out.changed += 1;
                    }
                }
                None if skipped_now.contains(&k) => {}
                None if current.roots.contains_key(&entry.root) => out.gone += 1,
                // A root the current rules no longer reach: not looked at.
                None => {}
            }
        }
        out.added = now.keys().filter(|k| !skipped_then.contains(k)).count();
        Ok(out)
    }
}

/// Names, sizes and change times of the files a scan found, and what it
/// skipped. Two equal fingerprints a moment apart mean the files did not
/// change in between (as far as the file system's times tell).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Fingerprint {
    files: Vec<(RootToken, String, u64, Option<i64>)>,
    skipped: usize,
    lost: usize,
}

/// The fingerprint of the files `report` found, with their change times
/// read now. A file that cannot be looked at gets no time; a file that
/// vanished since the scan shows as such in the next scan.
pub fn fingerprint<F: Fs>(fs: &F, report: &ScanReport) -> Fingerprint {
    let mut files: Vec<_> = report
        .files
        .iter()
        .map(|f| {
            let meta = fs.metadata(&f.real).ok();
            let size = meta.as_ref().map_or(f.size, |m| m.len);
            let time = meta.and_then(|m| m.mtime_ns);
            (f.root.clone(), f.path.as_str().to_owned(), size, time)
        })
        .collect();
    files.sort();
    Fingerprint {
        files,
        skipped: report.skipped.len(),
        lost: report.lost.len(),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::capture::ReadOptions;
    use crate::fs::StdFs;
    use crate::placeholders::Placeholders;
    use crate::rules::{Anchor, SaveRule};
    use crate::scan::{ScanOptions, scan};
    use crate::test_support::new_snapshot;

    struct Fixture {
        home: tempfile::TempDir,
        vault: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let fx = Self {
                home: tempfile::tempdir().unwrap(),
                vault: tempfile::tempdir().unwrap(),
            };
            fx.write("Game/a.sav", "one");
            fx.write("Game/b.sav", "two");
            fx
        }

        fn write(&self, rel: &str, text: &str) {
            let path = self.home.path().join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        fn scan(&self) -> ScanReport {
            let mut places = Placeholders::new(NameCase::Insensitive);
            places
                .set_folder(Anchor::Home, self.home.path().to_path_buf())
                .unwrap();
            let rules = [SaveRule::parse("<home>/Game").unwrap()];
            scan(&StdFs, &places, &rules, &ScanOptions::default())
        }

        fn vault(&self) -> Vault {
            Vault::open_or_create(self.vault.path()).unwrap()
        }

        fn snapshot(&self) -> ManifestRef {
            let vault = self.vault();
            let options = ReadOptions {
                attempts: 1,
                pause: std::time::Duration::ZERO,
            };
            let mut info = new_snapshot();
            info.roots.clear();
            let manifest = vault.capture_scan(info, &self.scan(), &options).unwrap();
            ManifestRef {
                game: manifest.game.key.clone(),
                file_name: manifest.file_name(),
            }
        }

        fn compare(&self, target: &ManifestRef) -> Comparison {
            self.vault()
                .compare_with_snapshot(target, &self.scan(), NameCase::Insensitive)
                .unwrap()
        }
    }

    #[test]
    fn unchanged_files_are_the_same() {
        let fx = Fixture::new();
        let target = fx.snapshot();
        let c = fx.compare(&target);
        assert!(c.no_difference(), "{c:?}");
        assert_eq!(c.same, 2);
        assert!(c.saw_everything);
    }

    #[test]
    fn same_size_other_content_is_a_change() {
        let fx = Fixture::new();
        let target = fx.snapshot();
        fx.write("Game/a.sav", "eno");
        let c = fx.compare(&target);
        assert_eq!((c.changed, c.added, c.gone, c.same), (1, 0, 0, 1));
    }

    #[test]
    fn files_that_came_or_went_are_counted() {
        let fx = Fixture::new();
        let target = fx.snapshot();
        fs::remove_file(fx.home.path().join("Game/b.sav")).unwrap();
        fx.write("Game/c.sav", "three");
        let c = fx.compare(&target);
        assert_eq!((c.changed, c.added, c.gone, c.same), (0, 1, 1, 1));
        assert!(!c.no_difference());
    }

    #[test]
    fn comparing_changes_nothing() {
        let fx = Fixture::new();
        let target = fx.snapshot();
        fx.write("Game/a.sav", "changed");
        let before = fs::read(fx.home.path().join("Game/a.sav")).unwrap();
        fx.compare(&target);
        assert_eq!(fs::read(fx.home.path().join("Game/a.sav")).unwrap(), before);
        assert_eq!(fx.vault().list_manifests().unwrap().len(), 1);
    }

    #[test]
    fn a_fingerprint_moves_when_a_file_does() {
        let fx = Fixture::new();
        let first = fingerprint(&StdFs, &fx.scan());
        assert_eq!(first, fingerprint(&StdFs, &fx.scan()));
        fx.write("Game/a.sav", "longer content");
        assert_ne!(first, fingerprint(&StdFs, &fx.scan()));
        let second = fingerprint(&StdFs, &fx.scan());
        fx.write("Game/new.sav", "x");
        assert_ne!(second, fingerprint(&StdFs, &fx.scan()));
    }
}
