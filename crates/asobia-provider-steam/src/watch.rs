//! A cheap look at whether anything a scan reads has changed.
//!
//! The daemon asks the provider's `change_stamp` (the contract's
//! `LibraryProvider::change_stamp`, answered by `SteamProvider::stamp`) every few seconds and scans
//! again only when the number moved (`docs/spec/providers.md`, "Noticing
//! changes"). The stamp is a hash of what `stat` and listings say, never of file
//! contents, so it costs a listing per library folder and a `stat` per manifest:
//! a few milliseconds for hundreds of games, no file is opened except
//! `libraryfolders.vdf`, which the library list itself needs.
//!
//! What goes in:
//!
//! - which Steam folder was found, and the library folders with whether each can
//!   be reached (a drive plugged in or out changes the stamp);
//! - `steamapps/libraryfolders.vdf`, `config/loginusers.vdf`;
//! - each library's `appmanifest_<id>.acf` names, sizes and change times;
//! - each account's `userdata/<id>/config/localconfig.vdf` (the play time).
//!
//! The same host rules as a scan apply, since it goes through the same host and
//! library reading: a link where a folder or file should be is treated as the scan
//! treats it (Windows: refused, it counts as missing; Linux: followed), a link
//! among a folder's entries is never a manifest, and a library path the scan
//! refuses is not looked at. A change that keeps a file's
//! size and its change time (to the second) is not seen; the next change is.

use std::hash::{DefaultHasher, Hash, Hasher};

use asobia_api::{EntryKind, HostApi, HostPath};

use crate::SteamProvider;
use crate::accounts::{LOGIN_USERS_FILE, userdata_ids};
use crate::issues::Issues;
use crate::libraries::{LIBRARY_FOLDERS_FILE, read_libraries};
use crate::limits::MAX_DIR_ENTRIES;
use crate::locate::find_steam;
use crate::manifests::manifest_files;

impl SteamProvider {
    /// A number that is the same while nothing a scan reads changes and
    /// (nearly always) differs after a change; see the module docs for what is
    /// read. It only compares with other stamps of the same build: it is not
    /// stable across versions (the same build gives the same stamp in another
    /// process, so a provider process started again does not look like a
    /// change). A Steam folder that is not there gives a stamp too, so Steam
    /// appearing later is a change.
    pub(crate) fn stamp(&self, host: &dyn HostApi) -> u64 {
        let mut hasher = DefaultHasher::new();
        let mut issues = Issues::default();
        let Ok(steam) = find_steam(host, self.config.steam_dir.as_ref()) else {
            "no steam".hash(&mut hasher);
            return hasher.finish();
        };
        steam.comparison_key(host.os()).hash(&mut hasher);
        stamp_file(host, &steam.join(LIBRARY_FOLDERS_FILE), &mut hasher);
        stamp_file(host, &steam.join(LOGIN_USERS_FILE), &mut hasher);
        for library in read_libraries(host, &steam, &mut issues) {
            library.path.comparison_key(host.os()).hash(&mut hasher);
            library.reachable.hash(&mut hasher);
            if !library.reachable {
                continue;
            }
            let steamapps = library.path.join("steamapps");
            let Ok(entries) = host.list_dir(&steamapps, MAX_DIR_ENTRIES) else {
                "unlisted".hash(&mut hasher);
                continue;
            };
            for (appid, file) in manifest_files(&entries) {
                appid.hash(&mut hasher);
                stamp_file(host, &steamapps.join(file), &mut hasher);
            }
        }
        for id in userdata_ids(host, &steam, &mut issues) {
            id.hash(&mut hasher);
            let path = steam.join(&format!("userdata/{id}/config/localconfig.vdf"));
            stamp_file(host, &path, &mut hasher);
        }
        hasher.finish()
    }
}

/// Size and change time of a plain file; a missing one, a link or a refused
/// one hash as "none".
fn stamp_file(host: &dyn HostApi, path: &HostPath, hasher: &mut DefaultHasher) {
    match host.stat(path) {
        Ok(stat) if stat.kind == EntryKind::File => {
            (stat.size, stat.modified_unix).hash(hasher);
        }
        _ => "none".hash(hasher),
    }
}

#[cfg(test)]
mod tests {
    use asobia_api::fake_host::FakeHost;

    use crate::tests::{LIBRARY_D, STEAM, windows_host};
    use crate::{SteamConfig, SteamProvider};

    fn stamp(host: &FakeHost) -> u64 {
        SteamProvider::new(SteamConfig::default()).stamp(host)
    }

    #[test]
    fn the_stamp_holds_while_nothing_changes() {
        let host = windows_host();
        assert_eq!(stamp(&host), stamp(&host));
    }

    #[test]
    fn a_new_manifest_moves_it_and_taking_it_back_restores_it() {
        let mut host = windows_host();
        let before = stamp(&host);
        let path = format!(r"{LIBRARY_D}\steamapps\appmanifest_777.acf");
        host.add_file(&path, b"\"AppState\" { }".to_vec());
        let with = stamp(&host);
        assert_ne!(before, with);
        host.remove(&path);
        assert_eq!(before, stamp(&host));
    }

    #[test]
    fn a_rewritten_manifest_login_file_and_play_time_file_each_move_it() {
        for file in [
            format!(r"{LIBRARY_D}\steamapps\appmanifest_20.acf"),
            format!(r"{STEAM}\config\loginusers.vdf"),
            format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
            format!(r"{STEAM}\userdata\1002\config\localconfig.vdf"),
        ] {
            let mut host = windows_host();
            let before = stamp(&host);
            host.add_file(
                &file,
                b"a different length of text than before, surely".to_vec(),
            );
            assert_ne!(before, stamp(&host), "{file}");
        }
    }

    #[test]
    fn files_the_scan_does_not_read_do_not_move_it() {
        let mut host = windows_host();
        let before = stamp(&host);
        host.add_file(&format!(r"{LIBRARY_D}\steamapps\notes.txt"), b"x".to_vec());
        host.add_file(&format!(r"{STEAM}\logs\content_log.txt"), b"x".to_vec());
        host.add_file(
            &format!(r"{STEAM}\userdata\1002\config\other.vdf"),
            b"x".to_vec(),
        );
        assert_eq!(before, stamp(&host));
    }

    #[test]
    fn a_link_where_a_manifest_should_be_is_not_followed() {
        let mut host = windows_host();
        let before = stamp(&host);
        // The target's size is not part of the stamp: a link counts as nothing.
        host.add_file(r"D:\elsewhere\big.acf", vec![b'x'; 500]);
        host.add_link(
            &format!(r"{LIBRARY_D}\steamapps\appmanifest_555.acf"),
            r"D:\elsewhere\big.acf",
        );
        assert_eq!(before, stamp(&host));
    }

    #[test]
    fn steam_missing_is_a_stamp_of_its_own() {
        let host = FakeHost::new(asobia_api::HostOs::Windows);
        let none = stamp(&host);
        assert_ne!(none, stamp(&windows_host()));
        assert_eq!(none, stamp(&host));
    }
}
