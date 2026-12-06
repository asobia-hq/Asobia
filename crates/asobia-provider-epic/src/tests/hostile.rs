//! Hostile and broken files: the provider never panics, never opens a path
//! it should not, and says what it skipped.

use asobia_api::fake_host::FakeHost;
use asobia_api::{HealthState, HostOs, InstallState, IssueKind, LibraryProvider, ScanRequest};
use proptest::prelude::*;

use super::{MANIFESTS, windows_host};
use crate::EpicProvider;

fn scan(host: &FakeHost) -> asobia_api::ScanReport {
    EpicProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
}

fn kinds(report: &asobia_api::ScanReport) -> Vec<IssueKind> {
    report.health.issues.iter().map(|i| i.kind).collect()
}

#[test]
fn garbage_manifests_are_issues_and_the_rest_still_loads() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{MANIFESTS}\0.item"),
        b"\x00\x01\x02garbage".to_vec(),
    );
    host.add_file(&format!(r"{MANIFESTS}\1.item"), b"[1,2,3]".to_vec());
    host.add_file(&format!(r"{MANIFESTS}\2.item"), Vec::new());
    host.add_file(&format!(r"{MANIFESTS}\3.item"), b"{\"AppName\":".to_vec());
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3, "the three good ones");
    assert_eq!(report.health.state, HealthState::Degraded);
    assert_eq!(
        kinds(&report)
            .iter()
            .filter(|k| **k == IssueKind::Malformed)
            .count(),
        4
    );
}

#[test]
fn hostile_install_locations_are_refused_and_never_opened() {
    for bad in [
        r"\\attacker\share\Game",
        r"\\?\C:\Windows",
        r"\\.\pipe\x",
        r"Games\Thing",
        r"D:\Games\..\..\Windows",
        r"D:\Games\NUL",
        r"C:Games",
    ] {
        let mut host = windows_host();
        let item = super::game_item_with(|v| v["InstallLocation"] = serde_json::json!(bad));
        host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
        let report = scan(&host);
        assert!(
            report.copies.iter().all(|c| c.external_id.0 != "ThingApp"),
            "{bad}"
        );
        assert!(kinds(&report).contains(&IssueKind::RefusedPath), "{bad}");
    }
}

/// A drive root, and the user's home or a folder above it, are never a game's folder:
/// as `<base>` its saves would be the whole drive or the whole profile. The game is
/// refused in the scan, so no launch, base or install folder comes from it either.
#[test]
fn a_drive_root_or_the_home_as_install_location_is_refused() {
    for bad in [
        r"C:\",
        r"D:\",
        r"C:\Profiles\Someone",
        r"c:\profiles\someone\",
        r"C:\Profiles",
    ] {
        let mut host = windows_host();
        host.set_known_dir(asobia_api::KnownDir::Home, r"C:\Profiles\Someone");
        host.add_dir(r"C:\Profiles\Someone");
        let item = super::game_item_with(|v| v["InstallLocation"] = serde_json::json!(bad));
        host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
        let report = scan(&host);
        assert!(
            report.copies.iter().all(|c| c.external_id.0 != "ThingApp"),
            "{bad}"
        );
        assert!(kinds(&report).contains(&IssueKind::RefusedPath), "{bad}");
        let epic = crate::EpicProvider::default();
        assert!(epic.install_folder(&host, "ThingApp").is_err(), "{bad}");
        assert!(epic.launch_command(&host, "ThingApp").is_err(), "{bad}");
    }
}

#[test]
fn an_oversized_manifest_is_too_large_not_read() {
    let mut host = windows_host();
    let mut big = b"{\"AppName\":\"Big\",\"Pad\":\"".to_vec();
    big.resize(2 * 1024 * 1024, b'x');
    host.add_file(&format!(r"{MANIFESTS}\B16.item"), big);
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3);
    assert!(kinds(&report).contains(&IssueKind::TooLarge));
}

#[test]
fn a_folder_of_endless_manifests_is_cut() {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(asobia_api::KnownDir::ProgramData, r"C:\ProgramData");
    host.add_dir(MANIFESTS);
    for i in 0..(crate::limits::MAX_ITEMS + 10) {
        host.add_file(&format!(r"{MANIFESTS}\{i:05}.item"), b"{}".to_vec());
    }
    let report = scan(&host);
    assert!(report.copies.is_empty());
    assert!(kinds(&report).contains(&IssueKind::TooLarge));
    assert!(report.incomplete, "cut: what was not read may be there");
    // The issues are capped: 5000 broken manifests do not make a 5000-line report.
    assert!(report.health.issues.len() <= crate::limits::MAX_ISSUES + 2);
}

#[test]
fn a_manifest_that_is_a_link_is_not_followed() {
    let mut host = windows_host();
    host.add_link(&format!(r"{MANIFESTS}\LINK.item"), r"C:\Windows\win.ini");
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3);
    assert!(kinds(&report).contains(&IssueKind::EntrySkipped));
}

#[test]
fn odd_names_of_manifest_files_are_ignored() {
    let mut host = windows_host();
    host.add_file(&format!(r"{MANIFESTS}\a .item"), b"{}".to_vec());
    host.add_file(&format!(r"{MANIFESTS}\.item"), b"{}".to_vec());
    let report = scan(&host);
    // `a .item` is a plain name; `.item` alone is not a manifest name.
    assert_eq!(report.copies.len(), 3);
}

#[test]
fn a_game_that_claims_to_be_installed_on_a_file_is_unavailable() {
    let mut host = windows_host();
    host.remove(r"D:\Games\Thing");
    host.add_file(r"D:\Games\Thing", b"not a folder".to_vec());
    let report = scan(&host);
    assert_eq!(report.copies[0].install, InstallState::Unavailable);
}

proptest! {
    /// Any bytes in a manifest and in the install list: no panic, and the
    /// answer is a normal scan.
    #[test]
    fn arbitrary_bytes_never_panic(
        item in proptest::collection::vec(any::<u8>(), 0..2048),
        list in proptest::collection::vec(any::<u8>(), 0..2048),
    ) {
        let mut host = windows_host();
        host.add_file(&format!(r"{MANIFESTS}\FUZZ.item"), item);
        host.add_file(
            &format!(r"{}\UnrealEngineLauncher\LauncherInstalled.dat", super::EPIC),
            list,
        );
        let report = EpicProvider::default().scan(&host, &ScanRequest::default());
        prop_assert!(report.is_ok());
    }

    /// Arbitrary JSON-ish text in the fields that matter: never a panic,
    /// and a copy that comes out always has an id safe for a URL.
    #[test]
    fn arbitrary_field_values_never_give_an_unsafe_id(
        app in ".{0,40}",
        loc in ".{0,40}",
        exe in ".{0,40}",
    ) {
        let item = serde_json::json!({
            "AppName": app,
            "InstallLocation": loc,
            "LaunchExecutable": exe,
            "CatalogNamespace": app,
            "CatalogItemId": app,
            "AppCategories": ["games"],
        });
        let mut host = windows_host();
        host.add_file(&format!(r"{MANIFESTS}\FUZZ.item"), item.to_string());
        let list = EpicProvider::default().list_installed(&host).unwrap();
        for game in list.games {
            prop_assert!(crate::names::is_epic_id(&game.app_name));
            prop_assert!(crate::names::is_safe_folder_path(
                &game.install_location,
                HostOs::Windows
            ));
            if let Some(exe) = &game.launch_executable {
                prop_assert!(crate::names::is_safe_relative_path(exe));
            }
        }
    }
}

/// A host whose listing of the manifest folder fails with `error`; everything else is
/// the fake computer's.
struct FailingList {
    inner: FakeHost,
    error: asobia_api::HostError,
}

impl asobia_api::HostApi for FailingList {
    fn os(&self) -> HostOs {
        self.inner.os()
    }
    fn known_dir(
        &self,
        which: asobia_api::KnownDir,
    ) -> Result<asobia_api::HostPath, asobia_api::HostError> {
        self.inner.known_dir(which)
    }
    fn stat(
        &self,
        path: &asobia_api::HostPath,
    ) -> Result<asobia_api::FsStat, asobia_api::HostError> {
        self.inner.stat(path)
    }
    fn list_dir(
        &self,
        _dir: &asobia_api::HostPath,
        _max_entries: u32,
    ) -> Result<Vec<asobia_api::DirEntry>, asobia_api::HostError> {
        Err(self.error)
    }
    fn read_file(
        &self,
        path: &asobia_api::HostPath,
        max_bytes: u64,
    ) -> Result<Vec<u8>, asobia_api::HostError> {
        self.inner.read_file(path, max_bytes)
    }
    fn read_registry(
        &self,
        key: &asobia_api::RegistryKey,
    ) -> Result<Option<asobia_api::RegistryValue>, asobia_api::HostError> {
        self.inner.read_registry(key)
    }
}

/// A manifest folder that cannot be listed (an I/O error, more entries than the limit)
/// fails the scan: an empty answer would say every Epic game is gone.
#[test]
fn a_folder_that_cannot_be_listed_fails_the_scan_never_empties_it() {
    for error in [
        asobia_api::HostError::Io,
        asobia_api::HostError::TooManyEntries,
    ] {
        let host = FailingList {
            inner: windows_host(),
            error,
        };
        assert_eq!(
            EpicProvider::default().scan(&host, &ScanRequest::default()),
            Err(asobia_api::ProviderError::Host { cause: error }),
            "{error:?}"
        );
    }
    // The real limit, on the fake computer: one entry more than it allows.
    let mut host = windows_host();
    for i in 0..crate::limits::MAX_DIR_ENTRIES {
        host.add_file(&format!(r"{MANIFESTS}\x{i}.txt"), Vec::new());
    }
    assert_eq!(
        EpicProvider::default().scan(&host, &ScanRequest::default()),
        Err(asobia_api::ProviderError::Host {
            cause: asobia_api::HostError::TooManyEntries
        })
    );
}

/// A manifest that cannot be read, or reads as garbage, makes the scan incomplete: the
/// caller must not take the games it did not see as gone.
#[test]
fn an_unreadable_or_broken_manifest_makes_the_scan_incomplete() {
    let mut host = windows_host();
    assert!(!scan(&host).incomplete);
    host.deny(&format!(r"{MANIFESTS}\E5F6A7B8.item"));
    let report = scan(&host);
    assert!(report.incomplete);
    assert!(kinds(&report).contains(&IssueKind::Unreadable));
    let mut host = windows_host();
    host.add_file(
        &format!(r"{MANIFESTS}\A1B2C3D4.item"),
        b"{\"AppName\":".to_vec(),
    );
    assert!(scan(&host).incomplete);
}
