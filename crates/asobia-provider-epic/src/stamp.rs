//! The change stamp (`LibraryProvider::change_stamp`): one number that
//! moves when anything a scan reads may have changed, so the daemon scans
//! again only then. Cheap on purpose: one listing and a `stat` per file,
//! no file is read.
//!
//! ```text
//! v1 (the old launcher):
//! Manifests/            the names of the `.item` files, sorted
//!   <name>.item         its size and last change
//! LauncherInstalled.dat its size and last change (or "not there")
//!
//! v2 (the new launcher):
//! installations.jsonl   its size and last change (or "not there")
//! cache/prod/account/   how many account folders, and of each (by time, never by name):
//!   library-cache.json                 its size and last change
//!   platform-availability-cache.json   its size and last change
//! ```
//!
//! For v2 the install list and the owned lists count (the names of the
//! account folders, personal ids, never go into the hash: the folders are
//! taken in the order of their lists' times). Its catalog cache is rewritten
//! about every 30 minutes whatever happens, so counting it would rescan
//! for nothing; a title or picture the cache gains shows at the next scan
//! (the backstop's, at the latest). The layout's own word starts the hash,
//! so the stamp moves when the new launcher replaces the old one.
//!
//! Times count to the nanosecond where the system keeps them. What a stamp
//! still cannot see (a rewrite of the same size within the same instant, a
//! system without sub-second times) the daemon's periodic rescan catches
//! (`asobia-daemon`'s `live.rs`, the backstop).
//!
//! A game's install folder appearing or going (a drive plugged in) does not
//! move it: the launcher rewrites its manifest when it installs, moves or
//! removes a game, and an unplugged drive shows at the next scan anyway.

use asobia_api::{
    EntryKind, FsStat, HostApi, HostError, HostPath, MAX_ACCOUNT_FOLDERS, is_account_folder_name,
};

use crate::limits::{MAX_DIR_ENTRIES, MAX_ITEMS};
use crate::owned::{ACCOUNTS_DIR, AVAILABILITY_FILE, LIBRARY_FILE};
use crate::scan::{installed_list_file, is_item_name, manifests_dir};
use crate::v2::LIST_FILE;

/// The stamp of the new launcher's data folder `root`.
pub(crate) fn stamp_v2(host: &dyn HostApi, root: &HostPath) -> u64 {
    let mut hash = Fnv::new();
    hash.add(b"v2");
    add_stat(&mut hash, host.stat(&root.join(LIST_FILE)));
    hash.add(b"owned");
    let dir = root.join(ACCOUNTS_DIR);
    // The account folders' names are only used to reach their files.
    match host.list_dir(&dir, 256) {
        Ok(entries) => {
            let mut stats: Vec<[Result<FsStat, HostError>; 2]> = entries
                .iter()
                .filter(|e| e.kind == EntryKind::Dir && is_account_folder_name(&e.name))
                .take(MAX_ACCOUNT_FOLDERS + 1)
                .map(|e| {
                    let folder = dir.join(&e.name);
                    [
                        host.stat(&folder.join(LIBRARY_FILE)),
                        host.stat(&folder.join(AVAILABILITY_FILE)),
                    ]
                })
                .collect();
            stats.sort_by_key(|[list, _]| match list {
                Ok(stat) => (0, stat.modified_unix, stat.modified_nanos, stat.size),
                Err(_) => (1, None, None, 0),
            });
            hash.add(&stats.len().to_le_bytes());
            for [list, availability] in stats {
                add_stat(&mut hash, list);
                add_stat(&mut hash, availability);
            }
        }
        Err(error) => hash.add(error_mark(error)),
    }
    hash.finish()
}

/// The stamp of the old launcher's data folder `epic_root`.
pub(crate) fn stamp(host: &dyn HostApi, epic_root: &HostPath) -> u64 {
    let mut hash = Fnv::new();
    let dir = manifests_dir(epic_root);
    match host.list_dir(&dir, MAX_DIR_ENTRIES) {
        Ok(entries) => {
            let mut names: Vec<&str> = entries
                .iter()
                .filter(|entry| entry.kind == EntryKind::File && is_item_name(&entry.name))
                .map(|entry| entry.name.as_str())
                .collect();
            names.sort_unstable();
            names.truncate(MAX_ITEMS);
            hash.add(b"items");
            for name in names {
                hash.add(name.as_bytes());
                add_stat(&mut hash, host.stat(&dir.join(name)));
            }
        }
        Err(error) => hash.add(error_mark(error)),
    }
    hash.add(b"list");
    add_stat(&mut hash, host.stat(&installed_list_file(epic_root)));
    hash.finish()
}

fn add_stat(hash: &mut Fnv, stat: Result<FsStat, HostError>) {
    match stat {
        Ok(stat) => {
            hash.add(&stat.size.to_le_bytes());
            hash.add(&stat.modified_unix.unwrap_or(i64::MIN).to_le_bytes());
            // Two rewrites of one size within a second differ here, where the
            // system keeps sub-second times.
            hash.add(&stat.modified_nanos.unwrap_or(u32::MAX).to_le_bytes());
        }
        Err(error) => hash.add(error_mark(error)),
    }
}

/// A failure moves the stamp too (the folder became readable, or not).
fn error_mark(error: HostError) -> &'static [u8] {
    match error {
        HostError::NotFound => b"not found",
        _ => b"failed",
    }
}

/// FNV-1a, 64 bits: stable across runs and builds (unlike the standard
/// library's hasher), and plenty for "did anything change".
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    /// Adds `bytes` and a separator, so `ab`+`c` differs from `a`+`bc`.
    fn add(&mut self, bytes: &[u8]) {
        for byte in bytes.iter().chain(&[0xff]) {
            self.0 ^= u64::from(*byte);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::LibraryProvider;

    use crate::EpicProvider;
    use crate::tests::{MANIFESTS, game_item_with, windows_host};

    #[test]
    fn the_stamp_stays_while_nothing_changes_and_moves_when_a_manifest_does() {
        let mut host = windows_host();
        let epic = EpicProvider::default();
        let first = epic.change_stamp(&host).unwrap();
        assert_eq!(epic.change_stamp(&host).unwrap(), first);
        // A rewritten manifest (another size).
        host.add_file(
            &format!(r"{MANIFESTS}\A1B2C3D4.item"),
            game_item_with(|v| v["DisplayName"] = "Thing 2".into()),
        );
        let second = epic.change_stamp(&host).unwrap();
        assert_ne!(second, first);
        // A manifest gone.
        host.remove(&format!(r"{MANIFESTS}\E5F6A7B8.item"));
        assert_ne!(epic.change_stamp(&host).unwrap(), second);
    }

    #[test]
    fn no_epic_gives_no_stamp() {
        let host = asobia_api::fake_host::FakeHost::new(asobia_api::HostOs::Windows);
        assert!(EpicProvider::default().change_stamp(&host).is_err());
    }
}
