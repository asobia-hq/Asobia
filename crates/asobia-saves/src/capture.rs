//! Reading the files a scan found into a snapshot.
//!
//! The files are only read, never written: taking a snapshot does not
//! change the game's files (invariant 1). Each file is checked before and
//! after reading, so a file the game was writing at that moment is
//! recorded as `changed_during_snapshot` instead of being stored half
//! written. The steps are in `docs/spec/save-paths.md`, "Reading the
//! files".

use std::io;
use std::path::Path;
use std::thread;
use std::time::Duration;

use crate::error::SavesError;
use crate::fs::{EntryKind, EntryMeta, Fs};
use crate::manifest::{SkipReason, SnapshotManifest};
use crate::names::NameCase;
use crate::object_id::ObjectId;
use crate::scan::{FoundFile, ScanReport};
use crate::vault::Vault;
use crate::writer::{NewSnapshot, SnapshotWriter};

/// How hard to try with a file that is busy or keeps changing.
#[derive(Debug, Clone)]
pub struct ReadOptions {
    /// Tries per file, at least one.
    pub attempts: u32,
    /// Wait between tries.
    pub pause: Duration,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            attempts: 3,
            pause: Duration::from_millis(200),
        }
    }
}

/// What one try at reading a file came to.
enum ReadAttempt {
    /// Stored, with the modification time from before the read.
    Stored {
        object: ObjectId,
        size: u64,
        mtime_ns: Option<i64>,
    },
    /// Worth another try: busy, or it changed while being read. If no try
    /// is left, it is recorded as skipped for this reason.
    Retry(SkipReason),
    /// Recorded as skipped for this reason, without more tries.
    Skip(SkipReason),
}

impl<F: Fs> Vault<F> {
    /// Takes a snapshot of the files in `report`.
    ///
    /// The manifest declares the roots of the report; `info.roots` is
    /// usually left empty, and roots given there are kept as well. The
    /// skips of the report go into the manifest as they are. Files that are
    /// busy, keep changing or cannot be read are recorded as skipped and
    /// make the snapshot incomplete; only a failure of the vault itself
    /// stops the snapshot (then no manifest is written).
    ///
    /// Files inside the vault itself are never read, even if the scan found
    /// them. A rule the scan could not expand for a reason that means
    /// missed saves ([`crate::Unresolved::is_failure`]) makes the snapshot
    /// incomplete.
    ///
    /// The report should be fresh: files created after the scan are not
    /// in it. Scan right before capturing.
    ///
    /// A report that stopped early is refused: it would miss files. So is a
    /// snapshot of a game whose restore is unfinished (see
    /// [`Vault::recover_restores`]). The manifest records the report's
    /// rules and exclusions: what the snapshot covered.
    pub fn capture_scan(
        &self,
        mut info: NewSnapshot,
        report: &ScanReport,
        options: &ReadOptions,
    ) -> Result<SnapshotManifest, SavesError> {
        if report.stopped_early {
            return Err(SavesError::ScanStoppedEarly);
        }
        // A half-restored game is not a state to keep: recover first.
        if !self.restore_journals_of(&info.game.key)?.is_empty() {
            return Err(SavesError::RestorePending);
        }
        info.roots
            .extend(report.roots.iter().map(|(k, v)| (k.clone(), v.clone())));
        let mut writer = self.begin_snapshot(info)?;
        writer.set_coverage(
            report.rules.clone(),
            report
                .exclusions
                .iter()
                .map(|e| e.as_str().to_owned())
                .collect(),
        );
        let missed_rules = report.unresolved.iter().any(|u| u.reason.is_failure());
        if !report.lost.is_empty() || missed_rules {
            writer.mark_lost();
        }
        let vault = self.place_of(self.dir());
        for file in &report.files {
            if self.place_of(&file.real).starts_with(&vault) {
                // The vault sits inside a save folder and the caller did not
                // say `never_enter`: never back the vault up into itself.
                let _ = writer.skip(&file.root, file.path.clone(), SkipReason::Excluded);
                continue;
            }
            self.read_file(&mut writer, file, options)?;
        }
        for skipped in &report.skipped {
            // A refused skip already marks the snapshot incomplete.
            let _ = writer.skip(&skipped.root, skipped.path.clone(), skipped.reason);
        }
        writer.finish()
    }

    /// Where a path really is, for the "is it inside the vault" check:
    /// links, junctions and short names (`GAMESA~1`) resolved, so the
    /// vault is recognised however it was reached. If that fails (the file
    /// is gone), the path as written. Names are compared ignoring case:
    /// wrongly treating a save folder as the vault costs at most a skip,
    /// wrongly missing the vault would copy it into itself.
    fn place_of(&self, path: &Path) -> Vec<String> {
        let real = self.fs().canonical(path);
        NameCase::Insensitive.path_parts(real.as_deref().unwrap_or(path))
    }

    /// Reads one file into the snapshot, with retries.
    fn read_file(
        &self,
        writer: &mut SnapshotWriter<'_, F>,
        file: &FoundFile,
        options: &ReadOptions,
    ) -> Result<(), SavesError> {
        let Ok(claim) = writer.claim(&file.root, file.path.clone()) else {
            return Ok(()); // refused: the writer marked the snapshot incomplete
        };
        let attempts = options.attempts.max(1);
        let mut attempt = 1;
        let reason = loop {
            match self.try_read(&file.real)? {
                ReadAttempt::Stored {
                    object,
                    size,
                    mtime_ns,
                } => {
                    writer.push_entry(claim, object, size, mtime_ns);
                    return Ok(());
                }
                ReadAttempt::Skip(reason) => break reason,
                ReadAttempt::Retry(reason) if attempt >= attempts => break reason,
                ReadAttempt::Retry(_) => {
                    attempt += 1;
                    thread::sleep(options.pause);
                }
            }
        };
        writer.push_skip(claim, reason);
        Ok(())
    }

    /// One try at reading a file. `Err` only when the vault itself fails.
    fn try_read(&self, real: &Path) -> Result<ReadAttempt, SavesError> {
        let before = match self.stat_file(real) {
            Ok(meta) => meta,
            Err(attempt) => return Ok(attempt),
        };
        let mut reader = match self.fs().open(real) {
            Ok(reader) => reader,
            Err(e) => return Ok(self.read_failed(&e)),
        };
        let stored = match self.put_object(&mut reader) {
            Ok(stored) => stored,
            Err(SavesError::SourceRead(e)) => return Ok(self.read_failed(&e)),
            Err(vault_failed) => return Err(vault_failed),
        };
        drop(reader);
        let after = match self.stat_file(real) {
            Ok(meta) => meta,
            Err(attempt) => return Ok(attempt),
        };
        if before != after || stored.size != before.len {
            return Ok(ReadAttempt::Retry(SkipReason::ChangedDuringSnapshot));
        }
        Ok(ReadAttempt::Stored {
            object: stored.id,
            size: stored.size,
            mtime_ns: before.mtime_ns,
        })
    }

    /// Size and time of a file about to be read or just read. When it is
    /// not a readable plain file, `Err` says what to do instead: a file
    /// that is gone or is no longer a plain file counts as changed (it may
    /// be in the middle of a "write new, rename over old" save).
    fn stat_file(&self, real: &Path) -> Result<EntryMeta, ReadAttempt> {
        match self.fs().metadata(real) {
            Ok(meta) if meta.kind == EntryKind::File => Ok(meta),
            Ok(_) => Err(ReadAttempt::Retry(SkipReason::ChangedDuringSnapshot)),
            Err(e) => Err(self.read_failed(&e)),
        }
    }

    /// What a failed look, open or read of a game file means.
    fn read_failed(&self, err: &io::Error) -> ReadAttempt {
        if err.kind() == io::ErrorKind::NotFound {
            ReadAttempt::Retry(SkipReason::ChangedDuringSnapshot)
        } else if self.fs().is_busy(err) {
            ReadAttempt::Retry(SkipReason::Busy)
        } else {
            ReadAttempt::Skip(SkipReason::ReadError)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::Write;
    use std::path::PathBuf;
    use std::rc::Rc;

    use super::*;
    use crate::fs::{DirItem, SaveDirItem, StdFs};
    use crate::manifest::Skipped;
    use crate::names::NameCase;
    use crate::names::RelPath;
    use crate::placeholders::Placeholders;
    use crate::rules::{Anchor, SaveRule};
    use crate::scan::{Lost, ScanOptions, scan};
    use crate::test_support::new_snapshot;

    /// What a test does to a game file when the vault opens it.
    type Hook = Box<dyn FnMut(&Path) -> io::Result<()>>;

    /// The real file system, but `open` on a file outside the vault first
    /// runs a hook: that is how the tests play "the game is writing" or
    /// "the game holds the file".
    #[derive(Clone)]
    struct GameFs {
        vault_dir: PathBuf,
        hook: Rc<RefCell<Hook>>,
        opens: Rc<RefCell<usize>>,
    }

    impl GameFs {
        fn new(vault_dir: &Path, hook: impl FnMut(&Path) -> io::Result<()> + 'static) -> Self {
            Self {
                vault_dir: vault_dir.to_path_buf(),
                hook: Rc::new(RefCell::new(Box::new(hook))),
                opens: Rc::new(RefCell::new(0)),
            }
        }
    }

    impl Fs for GameFs {
        type File = fs::File;
        type Reader = fs::File;
        type Lock = fs::File;

        fn create_dir_all(&self, path: &Path) -> io::Result<()> {
            StdFs.create_dir_all(path)
        }
        fn create_new(&self, path: &Path) -> io::Result<fs::File> {
            StdFs.create_new(path)
        }
        fn open(&self, path: &Path) -> io::Result<fs::File> {
            if !path.starts_with(&self.vault_dir) {
                *self.opens.borrow_mut() += 1;
                (self.hook.borrow_mut())(path)?;
            }
            StdFs.open(path)
        }
        fn rename(&self, from: &Path, to: &Path) -> io::Result<()> {
            StdFs.rename(from, to)
        }
        fn exists(&self, path: &Path) -> io::Result<bool> {
            StdFs.exists(path)
        }
        fn list_dir(&self, path: &Path) -> io::Result<Vec<DirItem>> {
            StdFs.list_dir(path)
        }
        fn remove_file(&self, path: &Path) -> io::Result<()> {
            StdFs.remove_file(path)
        }
        fn sync_dir(&self, path: &Path) -> io::Result<()> {
            StdFs.sync_dir(path)
        }
        fn lock_exclusive(&self, path: &Path) -> io::Result<fs::File> {
            StdFs.lock_exclusive(path)
        }
        fn list_save_dir(&self, path: &Path) -> io::Result<Vec<SaveDirItem>> {
            StdFs.list_save_dir(path)
        }
        fn metadata(&self, path: &Path) -> io::Result<EntryMeta> {
            StdFs.metadata(path)
        }
        fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
            StdFs.canonical(path)
        }
        fn remove_empty_dir(&self, path: &Path) -> io::Result<()> {
            StdFs.remove_empty_dir(path)
        }
        fn move_no_replace(&self, from: &Path, to: &Path) -> io::Result<crate::fs::Moved> {
            StdFs.move_no_replace(from, to)
        }
    }

    /// A game folder (as `<home>`) and a vault next to it.
    struct Fixture {
        game: tempfile::TempDir,
        vault: tempfile::TempDir,
    }

    impl Fixture {
        fn new(files: &[(&str, &[u8])]) -> Self {
            let fx = Self {
                game: tempfile::tempdir().unwrap(),
                vault: tempfile::tempdir().unwrap(),
            };
            for (rel, content) in files {
                let path = fx.game.path().join(rel);
                fs::create_dir_all(path.parent().unwrap()).unwrap();
                fs::write(path, content).unwrap();
            }
            fx
        }

        fn scan(&self, rule: &str) -> ScanReport {
            let mut places = Placeholders::new(NameCase::Insensitive);
            places
                .set_folder(Anchor::Home, self.game.path().to_path_buf())
                .unwrap();
            let rules = [SaveRule::parse(rule).unwrap()];
            scan(&StdFs, &places, &rules, &ScanOptions::default())
        }

        fn snapshot(&self, fs: GameFs, report: &ScanReport) -> SnapshotManifest {
            let vault = Vault::open_or_create_with(fs, self.vault.path()).unwrap();
            vault.capture_scan(info(), report, &quick()).unwrap()
        }

        fn game_fs(&self, hook: impl FnMut(&Path) -> io::Result<()> + 'static) -> GameFs {
            GameFs::new(self.vault.path(), hook)
        }
    }

    /// Snapshot info without roots: the scan brings them.
    fn info() -> NewSnapshot {
        NewSnapshot {
            roots: BTreeMap::new(),
            ..new_snapshot()
        }
    }

    fn quick() -> ReadOptions {
        ReadOptions {
            attempts: 3,
            pause: Duration::ZERO,
        }
    }

    fn reasons(manifest: &SnapshotManifest) -> Vec<(&str, SkipReason)> {
        manifest
            .skipped
            .iter()
            .map(|s| (s.path.as_str(), s.reason))
            .collect()
    }

    fn append(path: &Path, text: &[u8]) -> io::Result<()> {
        fs::OpenOptions::new()
            .append(true)
            .open(path)?
            .write_all(text)
    }

    /// Every file under `dir`: path, content and modification time.
    fn tree(dir: &Path) -> Vec<(PathBuf, Vec<u8>, std::time::SystemTime)> {
        let mut out = Vec::new();
        let mut stack = vec![dir.to_path_buf()];
        while let Some(d) = stack.pop() {
            for entry in fs::read_dir(d).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                } else {
                    let modified = fs::metadata(&path).unwrap().modified().unwrap();
                    out.push((path.clone(), fs::read(&path).unwrap(), modified));
                }
            }
        }
        out.sort();
        out
    }

    /// Invariant 1: taking a snapshot never changes the game files. And
    /// what was stored comes back out byte for byte.
    #[test]
    fn a_snapshot_reads_the_game_files_and_changes_nothing() {
        let fx = Fixture::new(&[
            ("Game/slot1.sav", b"one"),
            ("Game/sub/slot2.sav", b"two"),
            ("Game/empty.cfg", b""),
        ]);
        let before = tree(fx.game.path());
        let report = fx.scan("<home>/Game");
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert_eq!(tree(fx.game.path()), before, "the game files changed");

        assert!(manifest.complete);
        assert_eq!(manifest.entries.len(), 3);
        assert_eq!(
            manifest.roots[&Anchor::Home.root_token()].resolved,
            "<home>"
        );
        assert!(manifest.entries.iter().all(|e| e.mtime_ns.is_some()));

        let vault = Vault::open(fx.vault.path()).unwrap();
        let out = tempfile::tempdir().unwrap();
        let listed = vault.list_manifests().unwrap();
        vault.export_snapshot(&listed[0], out.path()).unwrap();
        for (rel, content) in [("Game/slot1.sav", "one"), ("Game/sub/slot2.sav", "two")] {
            let exported = out.path().join("home").join(rel);
            assert_eq!(fs::read_to_string(exported).unwrap(), content);
        }
    }

    #[test]
    fn a_file_written_once_during_the_read_is_read_again() {
        let fx = Fixture::new(&[("Game/a.sav", b"old")]);
        let report = fx.scan("<home>/Game");
        let mut writes_left = 1;
        let manifest = fx.snapshot(
            fx.game_fs(move |path| {
                if writes_left > 0 {
                    writes_left -= 1;
                    append(path, b"+new")?;
                }
                Ok(())
            }),
            &report,
        );
        assert!(manifest.complete);
        assert_eq!(
            manifest.entries[0].size, 7,
            "the second, settled read counts"
        );
    }

    #[test]
    fn a_file_that_keeps_changing_is_recorded_as_such() {
        let fx = Fixture::new(&[("Game/a.sav", b"old"), ("Game/b.sav", b"b")]);
        let report = fx.scan("<home>/Game");
        let manifest = fx.snapshot(
            fx.game_fs(|path| {
                if path.ends_with("a.sav") {
                    append(path, b"+")?;
                }
                Ok(())
            }),
            &report,
        );
        assert!(!manifest.complete);
        assert_eq!(
            reasons(&manifest),
            [("Game/a.sav", SkipReason::ChangedDuringSnapshot)]
        );
        assert_eq!(manifest.entries.len(), 1, "the other file is still stored");
    }

    #[test]
    fn a_busy_file_is_retried_and_a_broken_one_is_not() {
        let fx = Fixture::new(&[("Game/busy.sav", b"x"), ("Game/denied.sav", b"y")]);
        let report = fx.scan("<home>/Game");
        let fs = fx.game_fs(|path| {
            if path.ends_with("busy.sav") {
                Err(io::ErrorKind::ResourceBusy.into())
            } else {
                Err(io::ErrorKind::PermissionDenied.into())
            }
        });
        let opens = Rc::clone(&fs.opens);
        let manifest = fx.snapshot(fs, &report);
        assert!(!manifest.complete);
        assert_eq!(
            reasons(&manifest),
            [
                ("Game/busy.sav", SkipReason::Busy),
                ("Game/denied.sav", SkipReason::ReadError)
            ]
        );
        assert_eq!(
            *opens.borrow(),
            3 + 1,
            "three tries for busy, one for denied"
        );
    }

    #[test]
    fn a_file_gone_since_the_scan_counts_as_changed() {
        let fx = Fixture::new(&[("Game/a.sav", b"a"), ("Game/b.sav", b"b")]);
        let report = fx.scan("<home>/Game");
        fs::remove_file(fx.game.path().join("Game/a.sav")).unwrap();
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert!(!manifest.complete);
        assert_eq!(
            reasons(&manifest),
            [("Game/a.sav", SkipReason::ChangedDuringSnapshot)]
        );
    }

    #[test]
    fn skips_from_the_scan_are_kept_and_unrecorded_files_make_it_incomplete() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let mut report = fx.scan("<home>/Game");
        report.skipped.push(Skipped {
            root: Anchor::Home.root_token(),
            path: RelPath::new("Game/debug.log").unwrap(),
            reason: SkipReason::Excluded,
        });
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert!(manifest.complete, "an exclusion is not a failure");
        assert_eq!(
            reasons(&manifest),
            [("Game/debug.log", SkipReason::Excluded)]
        );

        report
            .lost
            .push(Lost::RootUnreadable(Anchor::Home.root_token()));
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert!(!manifest.complete);
    }

    #[test]
    fn a_scan_that_stopped_early_is_refused() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let mut report = fx.scan("<home>/Game");
        report.stopped_early = true;
        let vault = Vault::open_or_create(fx.vault.path()).unwrap();
        assert!(matches!(
            vault.capture_scan(info(), &report, &quick()),
            Err(SavesError::ScanStoppedEarly)
        ));
        assert!(vault.list_manifests().unwrap().is_empty());
    }

    /// Found by review: with the vault inside the save folder and no
    /// `never_enter`, the second snapshot held the vault itself.
    #[test]
    fn the_vault_never_backs_itself_up() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let vault_dir = fx.game.path().join("Game").join("Vault");
        let vault = Vault::open_or_create(&vault_dir).unwrap();
        vault
            .capture_scan(info(), &fx.scan("<home>/Game"), &quick())
            .unwrap();
        let second = vault
            .capture_scan(info(), &fx.scan("<home>/Game"), &quick())
            .unwrap();
        let stored: Vec<_> = second.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(stored, ["Game/a.sav"]);
        assert!(second.complete);
        assert!(second.skipped.iter().all(
            |s| s.reason == SkipReason::Excluded && s.path.as_str().starts_with("Game/Vault/")
        ));
    }

    /// Found by review: a rule that expanded to too many combinations was
    /// left out, and the snapshot still said it was complete.
    #[test]
    fn a_rule_that_could_not_be_expanded_makes_it_incomplete() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let mut places = Placeholders::new(NameCase::Insensitive);
        places
            .set_folder(Anchor::Home, fx.game.path().to_path_buf())
            .unwrap();
        for i in 0..9 {
            places
                .add_value(crate::rules::Var::StoreUserId, format!("u{i}"))
                .unwrap();
            places
                .add_value(crate::rules::Var::StoreGameId, format!("g{i}"))
                .unwrap();
        }
        let rules = [
            SaveRule::parse("<home>/Game").unwrap(),
            SaveRule::parse("<home>/<storeUserId>/<storeGameId>").unwrap(),
            SaveRule::parse("<xdgData>/game").unwrap(),
        ];
        let report = scan(&StdFs, &places, &rules, &ScanOptions::default());
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert_eq!(manifest.entries.len(), 1);
        assert!(!manifest.complete);
    }

    /// Found by review: a save folder moved with a junction gave an empty
    /// snapshot that said it was complete.
    #[test]
    fn a_linked_save_folder_makes_it_incomplete() {
        let fx = Fixture::new(&[("Elsewhere/a.sav", b"a")]);
        crate::test_support::link_folder(
            &fx.game.path().join("Elsewhere"),
            &fx.game.path().join("Game"),
        );
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &fx.scan("<home>/Game"));
        assert!(manifest.entries.is_empty());
        assert!(!manifest.complete);
    }

    /// Found by review: a vault opened through a junction was not
    /// recognised inside the save folder, and backed itself up.
    #[test]
    fn the_vault_is_recognised_however_it_is_reached() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let real_dir = fx.game.path().join("Game").join("Vault");
        drop(Vault::open_or_create(&real_dir).unwrap());
        let elsewhere = fx.vault.path().join("link");
        crate::test_support::link_folder(&real_dir, &elsewhere);
        let vault = Vault::open(&elsewhere).unwrap();
        let manifest = vault
            .capture_scan(info(), &fx.scan("<home>/Game"), &quick())
            .unwrap();
        let stored: Vec<_> = manifest.entries.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(stored, ["Game/a.sav"]);
        assert!(manifest.complete);
    }

    /// Found by mutation testing: a file rewritten in place with the same
    /// size, but a new time, must still count as changed.
    #[test]
    fn a_file_rewritten_with_the_same_size_counts_as_changed() {
        let fx = Fixture::new(&[("Game/a.sav", b"old")]);
        let report = fx.scan("<home>/Game");
        let mut stamp = std::time::SystemTime::UNIX_EPOCH;
        let manifest = fx.snapshot(
            fx.game_fs(move |path| {
                stamp += Duration::from_secs(60);
                let file = fs::OpenOptions::new().write(true).open(path)?;
                file.set_modified(stamp)
            }),
            &report,
        );
        assert_eq!(
            reasons(&manifest),
            [("Game/a.sav", SkipReason::ChangedDuringSnapshot)]
        );
    }

    /// A file that turned into a folder since the scan counts as changed,
    /// not as unreadable.
    #[test]
    fn a_file_that_became_a_folder_counts_as_changed() {
        let fx = Fixture::new(&[("Game/a.sav", b"a")]);
        let report = fx.scan("<home>/Game");
        let path = fx.game.path().join("Game/a.sav");
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        let manifest = fx.snapshot(fx.game_fs(|_| Ok(())), &report);
        assert_eq!(
            reasons(&manifest),
            [("Game/a.sav", SkipReason::ChangedDuringSnapshot)]
        );
    }
}
