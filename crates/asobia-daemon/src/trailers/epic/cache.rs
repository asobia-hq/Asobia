//! The Epic store page's cache of answers: `cache/epic-store/` under the data folder.
//!
//! **No way out of the folder.** `cache` and `epic-store` are opened one by one by handle
//! ([`PlainDir`]), each refused when it is a link or junction, and every read, draft, rename
//! and delete goes relative to that open folder (as the picture cache does): a folder swapped
//! for a link after the check is still the folder that was checked, and a junction to a
//! network share is never followed (Codex review 5, 10.12.2026).
//!
//! **Bounded.** At most [`MAX_FILES`] answers and [`MAX_BYTES`] in all; an answer older than
//! [`STALE_AFTER`] is taken away (the freshest an answer is kept is 14 days), then the oldest
//! ones while over a bound (Codex review 6). The map of products and the window's last
//! language are kept whatever their age: they are what an offline start lives on. Only the
//! daemon's own names are ever deleted: `<product>-<locale>.json` with one of the store's
//! locales, the map, the language file and their drafts. A rename into place and a deletion
//! never run at once (one lock, held for one file at a time), and a trim deletes a file only
//! when it is still the one it listed (same size, and the same time to the whole second, the
//! finest a listing gives on every system), so it never takes away a page that was just
//! written in place of an old one. A folder with more entries than a trim lists (someone
//! else's files) takes no new page until a trim succeeds again (tried again, before a new
//! page, at most once a minute while pages are refused; a folder that is gone is empty): it
//! cannot grow past what is enforced.
//!
//! **A write in two halves, the second under the network switch's lock.** [`JsonCache::stage`]
//! writes a [`Draft`] in the folder it opened (and keeps that folder: the rename and the
//! draft's removal go through it, never through the path opened again).
//! [`JsonCache::renames`] takes the lock deletions take, before the switch's lock, so under
//! the switch's lock only the rename runs ([`Renames::place`]): a turn never waits for a
//! trim's look at a file and its deletion, nor for a draft's removal (Codex review 3). A
//! draft that did not land is taken away when it is dropped.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime};

use asobia_platform::plain_dir::{DirEntry, EntryKind, PlainDir, PlainDirError};

/// The folder of the cache, under the data folder.
pub const FOLDER: [&str; 2] = ["cache", "epic-store"];

/// The map of products' file, and the window's last language's.
pub const MAPPING_FILE: &str = "productmapping.json";
pub const LOCALE_FILE: &str = "last-locale.txt";

/// The most answers kept, and their bytes in all.
pub const MAX_FILES: usize = 1024;
pub const MAX_BYTES: u64 = 16 * 1024 * 1024;
/// An answer this old is no use any more (pages are kept 14 days at most).
pub const STALE_AFTER: Duration = Duration::from_secs(15 * 24 * 3600);
/// A draft this old is a leftover of a write that died.
const STALE_DRAFT: Duration = Duration::from_secs(10 * 60);
/// How often a folder too full to list is looked at again while pages are refused.
const FULL_RECHECK: Duration = Duration::from_secs(60);
/// The most entries listed when the folder is trimmed.
const MAX_LISTED: usize = 8 * MAX_FILES;

/// The store's locales the daemon asks in (`epic_locale`).
pub const LOCALES: [&str; 11] = [
    "en-US", "ru", "zh-CN", "zh-Hant", "es-ES", "es-MX", "pt-BR", "de", "fr", "ja", "ko",
];

/// The cache folder of one daemon run.
pub struct JsonCache {
    data_dir: PathBuf,
    /// Held by every rename into place and every deletion, one file at a time.
    busy: Mutex<()>,
    /// The last trim could not list the folder whole: no new page is written.
    full: AtomicBool,
    /// When the folder was last trimmed (a too full one is looked at again a minute later).
    trimmed: Mutex<Option<Instant>>,
}

impl JsonCache {
    pub fn new(data_dir: &Path) -> Self {
        Self {
            data_dir: data_dir.to_path_buf(),
            busy: Mutex::new(()),
            full: AtomicBool::new(false),
            trimmed: Mutex::new(None),
        }
    }

    fn folder(&self, create: bool) -> Result<PlainDir, PlainDirError> {
        if create {
            PlainDir::create_beneath(&self.data_dir, &FOLDER)
        } else {
            PlainDir::open_beneath(&self.data_dir, &FOLDER)
        }
    }

    /// The file `name`, read whole when it is a plain file of at most `max` bytes.
    pub fn read(&self, name: &str, max: u64) -> Option<Vec<u8>> {
        let file = self.folder(false).ok()?.open_file(name).ok()?;
        let mut bytes = Vec::new();
        file.take(max + 1).read_to_end(&mut bytes).ok()?;
        (bytes.len() as u64 <= max).then_some(bytes)
    }

    /// Writes `bytes` as `name` whole: [`JsonCache::stage`], then [`Renames::place`].
    #[cfg(test)]
    pub fn write(&self, name: &str, bytes: &[u8]) -> Result<(), PlainDirError> {
        let mut draft = self.stage(name, bytes)?;
        self.renames().place(&mut draft, name)
    }

    /// The first half of a write: a new draft of `name` (a leftover one, even a hard link to
    /// another file, is taken away first, never written through). A new page while the folder
    /// is too full is refused ([`PlainDirError::TooMany`]).
    pub fn stage(&self, name: &str, bytes: &[u8]) -> Result<Draft, PlainDirError> {
        if is_answer(name) && !self.takes_pages() {
            return Err(PlainDirError::TooMany);
        }
        let dir = self.folder(true)?;
        let draft = format!("{name}.draft");
        match dir.remove_file(&draft) {
            Ok(_) | Err(PlainDirError::NotFound) => {}
            Err(e) => return Err(e),
        }
        let written = dir
            .create_new_file(&draft)
            .and_then(|mut file| file.write_all(bytes).map_err(|_| PlainDirError::Io));
        let draft = Draft {
            dir,
            name: draft,
            placed: false,
        };
        // On failure the draft goes as it is dropped.
        written.map(|()| draft)
    }

    /// The right to rename drafts into place: the lock every deletion takes, held until it
    /// is dropped. Taken before the network switch's lock, never under it (see the module
    /// docs), and dropped before a trim on the same thread.
    pub fn renames(&self) -> Renames<'_> {
        Renames {
            _busy: lock(&self.busy),
        }
    }

    /// As if the last trim, just now, found the folder too full to list (tests).
    #[cfg(test)]
    pub fn as_if_full(&self) {
        self.full.store(true, Ordering::Release);
        *lock(&self.trimmed) = Some(Instant::now());
    }

    /// As if the last trim was a minute ago (tests).
    #[cfg(test)]
    pub fn as_if_a_minute_passed(&self) {
        *lock(&self.trimmed) = Some(Instant::now() - FULL_RECHECK);
    }

    /// Whether the folder takes a new page: when the last trim found it too full to list, it
    /// is trimmed again first, at most once a minute (Codex review 3: a folder freed meanwhile
    /// took no page until some other write's trim).
    fn takes_pages(&self) -> bool {
        if !self.full.load(Ordering::Acquire) {
            return true;
        }
        if lock(&self.trimmed).is_none_or(|at| at.elapsed() >= FULL_RECHECK) {
            self.trim();
        }
        !self.full.load(Ordering::Acquire)
    }

    /// Deletes `entry` when it is still the file the listing saw (same size, same time to
    /// the whole second), under the lock a rename takes.
    fn remove_listed(&self, dir: &PlainDir, entry: &DirEntry) -> bool {
        let _busy = lock(&self.busy);
        let same = dir
            .open_file(&entry.name)
            .ok()
            .and_then(|f| f.metadata().ok())
            .is_some_and(|meta| {
                meta.len() == entry.len
                    && whole_seconds(meta.modified().ok()) == whole_seconds(entry.modified)
            });
        same && dir.remove_file(&entry.name).is_ok()
    }

    /// Takes away stale answers and drafts, then the oldest answers while over a bound; the
    /// number of files taken away. A folder that is not there, or a link, is left alone.
    pub fn trim(&self) -> usize {
        self.trim_at(SystemTime::now())
    }

    pub(super) fn trim_at(&self, now: SystemTime) -> usize {
        *lock(&self.trimmed) = Some(Instant::now());
        let dir = match self.folder(false) {
            Ok(dir) => dir,
            // Gone: empty, it takes pages again.
            Err(PlainDirError::NotFound) => {
                self.full.store(false, Ordering::Release);
                return 0;
            }
            Err(_) => return 0,
        };
        let entries = match dir.entries_up_to(MAX_LISTED) {
            Ok(entries) => entries,
            Err(e) => {
                // Too many to list: no new page until a trim can see them all.
                self.full
                    .store(e == PlainDirError::TooMany, Ordering::Release);
                return 0;
            }
        };
        self.full.store(false, Ordering::Release);
        let age = |e: &DirEntry| {
            e.modified
                .and_then(|m| now.duration_since(m).ok())
                .unwrap_or(Duration::ZERO)
        };
        let mut removed = 0;
        let mut answers = Vec::new();
        for entry in entries.into_iter().filter(|e| e.kind == EntryKind::File) {
            let name = entry.name.as_str();
            if name.ends_with(".draft") && is_own(name.trim_end_matches(".draft")) {
                if age(&entry) > STALE_DRAFT && self.remove_listed(&dir, &entry) {
                    removed += 1;
                }
            } else if is_answer(name) {
                if age(&entry) > STALE_AFTER {
                    if self.remove_listed(&dir, &entry) {
                        removed += 1;
                    }
                } else {
                    answers.push(entry);
                }
            }
        }
        // The oldest first, until both bounds hold.
        answers.sort_by_key(|e| std::cmp::Reverse(age(e)));
        let mut count = answers.len();
        let mut bytes: u64 = answers.iter().map(|e| e.len).sum();
        for entry in &answers {
            if count <= MAX_FILES && bytes <= MAX_BYTES {
                break;
            }
            if self.remove_listed(&dir, entry) {
                removed += 1;
                count -= 1;
                bytes = bytes.saturating_sub(entry.len);
            }
        }
        removed
    }
}

/// A draft written in the cache folder, in the folder handle it was made in; taken away when
/// dropped before it landed.
pub struct Draft {
    dir: PlainDir,
    name: String,
    placed: bool,
}

impl Drop for Draft {
    fn drop(&mut self) {
        if !self.placed {
            let _ = self.dir.remove_file(&self.name);
        }
    }
}

/// See [`JsonCache::renames`].
pub struct Renames<'a> {
    _busy: MutexGuard<'a, ()>,
}

impl Renames<'_> {
    /// The draft renamed over `name`, and nothing else (a draft that did not land goes when
    /// it is dropped).
    pub fn place(&self, draft: &mut Draft, name: &str) -> Result<(), PlainDirError> {
        draft.dir.rename_file(&draft.name, name)?;
        draft.placed = true;
        Ok(())
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|p| p.into_inner())
}

/// A file's time to the whole second since 1970: a listing on Unix gives no finer, the file's
/// own metadata does (Codex review 3: compared in full, a file with a fraction was never
/// deleted).
fn whole_seconds(time: Option<SystemTime>) -> Option<u64> {
    time?
        .duration_since(SystemTime::UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs())
}

/// A file the daemon writes here.
fn is_own(name: &str) -> bool {
    name == MAPPING_FILE || name == LOCALE_FILE || is_answer(name)
}

/// A page's answer: `<product>-<locale>.json`, the product lower case letters, digits and
/// `-` (starting with a letter or digit), the locale one of [`LOCALES`].
pub fn is_answer(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".json") else {
        return false;
    };
    LOCALES.iter().any(|locale| {
        stem.strip_suffix(locale)
            .and_then(|rest| rest.strip_suffix('-'))
            .is_some_and(|product| {
                product.len() <= 96
                    && product
                        .bytes()
                        .next()
                        .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                    && product
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache() -> (tempfile::TempDir, JsonCache) {
        let dir = tempfile::tempdir().unwrap();
        let cache = JsonCache::new(dir.path());
        (dir, cache)
    }

    #[test]
    fn a_written_file_reads_back_within_its_cap_only() {
        let (_dir, cache) = cache();
        cache.write("a-en-US.json", b"12345").unwrap();
        assert_eq!(
            cache.read("a-en-US.json", 5).as_deref(),
            Some(&b"12345"[..])
        );
        assert_eq!(cache.read("a-en-US.json", 4), None);
        assert_eq!(cache.read("b-en-US.json", 100), None);
        // Written again: replaced whole.
        cache.write("a-en-US.json", b"9").unwrap();
        assert_eq!(cache.read("a-en-US.json", 5).as_deref(), Some(&b"9"[..]));
    }

    /// A junction on Windows, a symlink elsewhere: the cache folder that is a link is never
    /// read through nor written into.
    #[test]
    fn a_cache_folder_that_is_a_link_is_neither_read_nor_written() {
        let (dir, cache) = cache();
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::write(elsewhere.path().join("a-en-US.json"), b"{}").unwrap();
        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        asobia_platform::links::make_dir_link(
            elsewhere.path(),
            &dir.path().join("cache").join("epic-store"),
        )
        .unwrap();
        assert_eq!(cache.read("a-en-US.json", 100), None);
        assert!(cache.write("b-en-US.json", b"{}").is_err());
        assert!(!elsewhere.path().join("b-en-US.json").exists());
        assert_eq!(cache.trim(), 0);
        assert!(elsewhere.path().join("a-en-US.json").exists());
    }

    #[test]
    fn a_folder_too_full_to_list_takes_no_new_page_until_a_trim_sees_it_all() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        std::fs::create_dir_all(&folder).unwrap();
        for n in 0..=MAX_LISTED {
            std::fs::write(folder.join(format!("foreign-{n}.txt")), b"").unwrap();
        }
        assert_eq!(cache.trim(), 0);
        assert_eq!(
            cache.write("a-en-US.json", b"{}"),
            Err(PlainDirError::TooMany)
        );
        // The map still is written (it replaces itself, it does not add up).
        cache.write(MAPPING_FILE, b"{}").unwrap();
        for n in 0..=MAX_LISTED {
            std::fs::remove_file(folder.join(format!("foreign-{n}.txt"))).unwrap();
        }
        // Within the minute: not looked at again.
        assert!(cache.write("a-en-US.json", b"{}").is_err());
        // A minute later the next page looks again, and is written.
        *lock(&cache.trimmed) = Some(Instant::now() - FULL_RECHECK);
        cache.write("a-en-US.json", b"{}").unwrap();
    }

    /// Codex review 3: a folder that was too full and is gone entirely takes pages again.
    #[test]
    fn a_full_folder_that_is_gone_takes_pages_again() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        cache.as_if_full();
        assert!(cache.write("a-en-US.json", b"{}").is_err());
        assert!(!folder.exists());
        cache.as_if_a_minute_passed();
        cache.write("a-en-US.json", b"{}").unwrap();
        assert!(folder.join("a-en-US.json").is_file());
    }

    /// Codex review 3: a listing to the second (Unix) and a file's time with a fraction are the
    /// same file: an old one is deleted, the cache keeps its bounds.
    #[test]
    fn a_file_listed_to_the_second_is_still_the_one_listed() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        cache.write("a-en-US.json", b"{}").unwrap();
        let old = SystemTime::UNIX_EPOCH + Duration::from_millis(1_700_000_000_500);
        std::fs::File::options()
            .write(true)
            .open(folder.join("a-en-US.json"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let listed = DirEntry {
            name: "a-en-US.json".into(),
            kind: EntryKind::File,
            len: 2,
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
        };
        let d = PlainDir::open_beneath(dir.path(), &FOLDER).unwrap();
        assert!(cache.remove_listed(&d, &listed));
        assert!(!folder.join("a-en-US.json").exists());
    }

    /// Codex review 3: a draft keeps the folder it was made in: a rename and a removal never
    /// open the folder by its path again, and a draft dropped before it landed is taken away.
    #[test]
    fn a_draft_lands_in_its_own_folder_or_goes() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        let draft = cache.stage("a-en-US.json", b"{}").unwrap();
        assert!(folder.join("a-en-US.json.draft").is_file());
        drop(draft);
        assert!(!folder.join("a-en-US.json.draft").exists());
        let mut draft = cache.stage("a-en-US.json", b"{}").unwrap();
        // The folder moved away after the draft was made: the rename follows the folder.
        let moved = dir.path().join("cache").join("moved");
        std::fs::rename(&folder, &moved).unwrap();
        cache.renames().place(&mut draft, "a-en-US.json").unwrap();
        drop(draft);
        assert!(moved.join("a-en-US.json").is_file());
        assert!(!moved.join("a-en-US.json.draft").exists());
        assert!(!folder.exists());
    }

    #[test]
    fn a_page_replaced_after_the_listing_is_not_deleted() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        cache.write("a-en-US.json", b"{}").unwrap();
        let old = SystemTime::now() - Duration::from_secs(20 * 24 * 3600);
        std::fs::File::options()
            .write(true)
            .open(folder.join("a-en-US.json"))
            .unwrap()
            .set_modified(old)
            .unwrap();
        let listed = PlainDir::open_beneath(dir.path(), &FOLDER)
            .unwrap()
            .entries_up_to(10)
            .unwrap()
            .into_iter()
            .find(|e| e.name == "a-en-US.json")
            .unwrap();
        // Replaced between the listing and the deletion.
        cache.write("a-en-US.json", b"{\"new\":1}").unwrap();
        let d = PlainDir::open_beneath(dir.path(), &FOLDER).unwrap();
        assert!(!cache.remove_listed(&d, &listed));
        assert!(folder.join("a-en-US.json").exists());
    }

    #[test]
    fn a_leftover_draft_linked_to_another_file_is_not_written_through() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        std::fs::create_dir_all(&folder).unwrap();
        let other = dir.path().join("someone-elses.txt");
        std::fs::write(&other, "keep me").unwrap();
        std::fs::hard_link(&other, folder.join("a-en-US.json.draft")).unwrap();
        cache.write("a-en-US.json", b"{}").unwrap();
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
    }

    #[test]
    fn the_trim_takes_stale_answers_then_the_oldest_and_leaves_the_rest() {
        let (dir, cache) = cache();
        let folder = dir.path().join("cache").join("epic-store");
        let set_age = |name: &str, days: u64| {
            let file = std::fs::File::options()
                .write(true)
                .open(folder.join(name))
                .unwrap();
            file.set_modified(SystemTime::now() - Duration::from_secs(days * 24 * 3600))
                .unwrap();
        };
        cache.write("old-en-US.json", b"{}").unwrap();
        set_age("old-en-US.json", 20);
        cache.write(MAPPING_FILE, b"{}").unwrap();
        set_age(MAPPING_FILE, 200);
        cache.write(LOCALE_FILE, b"ru").unwrap();
        std::fs::write(folder.join("not-ours.txt"), b"x").unwrap();
        // Looks like an answer, is not one: never deleted, however old.
        for name in ["notes.json", "x-xx.json", "Upper-en-US.json"] {
            std::fs::write(folder.join(name), b"{}").unwrap();
            set_age(name, 30);
        }
        for n in 0..MAX_FILES + 3 {
            cache.write(&format!("p{n}-en-US.json"), b"{}").unwrap();
        }
        // The first three answers are the oldest.
        for n in 0..3 {
            set_age(&format!("p{n}-en-US.json"), 2);
        }
        let removed = cache.trim();
        assert_eq!(removed, 4, "the stale one and the three oldest");
        assert!(!folder.join("old-en-US.json").exists());
        assert!(!folder.join("p0-en-US.json").exists());
        assert!(folder.join("p3-en-US.json").exists());
        assert!(folder.join(MAPPING_FILE).exists() && folder.join(LOCALE_FILE).exists());
        assert!(folder.join("not-ours.txt").exists());
        for name in ["notes.json", "x-xx.json", "Upper-en-US.json"] {
            assert!(folder.join(name).exists(), "{name}");
        }
        // Bytes count too.
        let (dir, cache) = super::tests::cache();
        let big = vec![b' '; (MAX_BYTES / 3) as usize];
        for n in 0..4 {
            cache.write(&format!("b{n}-en-US.json"), &big).unwrap();
        }
        assert_eq!(cache.trim(), 1);
        let left = std::fs::read_dir(dir.path().join("cache").join("epic-store"))
            .unwrap()
            .count();
        assert_eq!(left, 3);
    }
}
