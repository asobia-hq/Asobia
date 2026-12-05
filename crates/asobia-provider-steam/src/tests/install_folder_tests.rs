//! `SteamProvider::install_folder`: the daemon's own answer to "where is
//! this game installed", chosen as the scan chooses (`pick_installed_copy`).

use asobia_api::{HostPath, LibraryProvider, ScanRequest};

use super::{LIBRARY_D, STEAM, windows_host};
use crate::SteamProvider;

#[test]
fn it_is_the_folder_the_scan_gives_for_every_installed_copy() {
    let host = windows_host();
    let steam = SteamProvider::default();
    let report = steam.scan(&host, &ScanRequest::default()).unwrap();
    let mut seen = 0;
    for copy in &report.copies {
        if matches!(copy.install, asobia_api::InstallState::Installed(_)) {
            assert_eq!(
                steam.install_folder(&host, &copy.external_id.0).unwrap(),
                copy.save_roots.base,
                "app {}",
                copy.external_id.0
            );
            seen += 1;
        }
    }
    assert!(seen >= 2, "{seen}");
    // Game 10 also has a leftover manifest in library D (no folder): the
    // listing library's wins.
    assert_eq!(
        steam.install_folder(&host, "10").unwrap(),
        Some(HostPath::new(format!(r"{STEAM}\steamapps\common\Game Ten")))
    );
}

/// Codex, third pass: game 20 moved from C: to D:. Steam lists it in D's
/// library; D's manifest is good but its folder is not there (yet, or
/// any more); C: still has the old manifest and folder. The scan makes the
/// copy incomplete in D; the install folder is none, never the old C: one.
#[test]
fn a_game_moved_to_another_drive_never_resolves_to_its_old_folder() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{STEAM}\steamapps\appmanifest_20.acf"),
        b"\"AppState\"\n{\n\"appid\" \"20\"\n\"installdir\" \"Game Twenty\"\n\"StateFlags\" \"4\"\n}\n"
            .to_vec(),
    );
    host.add_dir(&format!(r"{STEAM}\steamapps\common\Game Twenty"));
    host.remove(&format!(r"{LIBRARY_D}\steamapps\common\Game Twenty\.keep"));
    host.remove(&format!(r"{LIBRARY_D}\steamapps\common\Game Twenty"));
    let steam = SteamProvider::default();
    assert_eq!(steam.install_folder(&host, "20").unwrap(), None);
    let report = steam.scan(&host, &ScanRequest::default()).unwrap();
    let twenty = report
        .copies
        .iter()
        .find(|c| c.external_id.0 == "20")
        .unwrap();
    assert_eq!(twenty.save_roots.base, None, "the scan agrees");
}

#[test]
fn an_id_that_is_not_one_is_refused() {
    let host = windows_host();
    assert!(
        SteamProvider::default()
            .install_folder(&host, "+20")
            .is_err()
    );
}
