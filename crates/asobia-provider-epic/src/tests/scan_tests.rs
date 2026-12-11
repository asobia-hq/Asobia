//! The scan on the fake Epic.

use asobia_api::{
    AppKind, ExternalId, HealthState, HostError, HostOs, HostPath, InstallState, IssueKind,
    LibraryProvider, ProviderError, ScanRequest,
};

use super::{EPIC, MANIFESTS, windows_host};
use crate::{EpicConfig, EpicProvider};

fn scan(host: &asobia_api::fake_host::FakeHost) -> asobia_api::ScanReport {
    EpicProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
}

#[test]
fn the_fake_epic_gives_a_game_a_dlc_and_a_plugin() {
    let report = scan(&windows_host());
    assert_eq!(report.health.state, HealthState::Ok, "{:?}", report.health);
    let ids: Vec<&str> = report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect();
    assert_eq!(ids, ["ThingApp", "ThingDlc", "UEPluginThing"], "sorted");
    let [game, dlc, plugin] = report.copies.as_slice() else {
        panic!("three copies");
    };

    assert_eq!(game.kind, AppKind::Game);
    assert_eq!(game.title.as_deref(), Some("Thing: The Game"));
    assert_eq!(game.account, None);
    let InstallState::Installed(installation) = &game.install else {
        panic!("installed: {:?}", game.install);
    };
    assert_eq!(installation.dir.as_str(), r"D:\Games\Thing");
    assert_eq!(installation.library.as_str(), r"D:\Games");
    assert_eq!(installation.size_bytes, Some(4_294_967_296));
    assert_eq!(installation.build.as_deref(), Some("1.2.3-live"));
    assert_eq!(
        game.save_roots.base.as_ref().map(HostPath::as_str),
        Some(r"D:\Games\Thing")
    );
    assert_eq!(game.save_roots.root, None);
    assert_eq!(game.flags.parent, None);

    // The store page's keys from the manifest (the daemon looks the page up).
    let page = game.store_page.as_ref().expect("a store page");
    assert_eq!(page.namespace, "0123456789abcdef0123456789abcdef");
    assert_eq!(
        page.item_id.as_deref(),
        Some("fedcba9876543210fedcba9876543210")
    );
    assert_eq!(page.app_name.as_deref(), Some("ThingApp"));

    assert_eq!(dlc.kind, AppKind::Dlc);
    assert!(!dlc.kind.is_playable());
    assert_eq!(dlc.store_page, None, "DLC has no page of its own here");
    assert_eq!(dlc.flags.parent, Some(ExternalId("ThingApp".into())));

    assert_eq!(plugin.kind, AppKind::Tool);
    assert!(!plugin.kind.is_playable());
}

#[test]
fn only_the_game_is_playable() {
    let report = scan(&windows_host());
    let playable: Vec<_> = report
        .copies
        .iter()
        .filter(|c| c.kind.is_playable())
        .collect();
    assert_eq!(playable.len(), 1);
    assert_eq!(playable[0].external_id.0, "ThingApp");
}

#[test]
fn two_scans_of_one_disk_are_equal() {
    let host = windows_host();
    assert_eq!(scan(&host), scan(&host));
}

#[test]
fn no_epic_means_needs_setup() {
    let mut host = windows_host();
    host.remove(EPIC);
    let provider = EpicProvider::default();
    assert_eq!(
        provider.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
    let health = provider.health(&host);
    assert_eq!(health.state, HealthState::NeedsSetup);
    assert_eq!(health.issues[0].kind, IssueKind::StoreNotFound);
}

#[test]
fn a_system_without_program_data_has_no_epic() {
    let host = asobia_api::fake_host::FakeHost::new(HostOs::Linux);
    let provider = EpicProvider::default();
    assert_eq!(
        provider.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
    assert_eq!(provider.health(&host).state, HealthState::NeedsSetup);
}

#[test]
fn a_refused_folder_is_unavailable_not_missing() {
    let mut host = windows_host();
    host.deny(MANIFESTS);
    let provider = EpicProvider::default();
    assert_eq!(
        provider.scan(&host, &ScanRequest::default()),
        Err(ProviderError::Host {
            cause: HostError::AccessDenied
        })
    );
    assert_eq!(provider.health(&host).state, HealthState::Unavailable);
}

#[test]
fn a_chosen_data_folder_is_the_only_place_looked_at() {
    let mut host = windows_host();
    host.add_dir(r"E:\Copy\EpicGamesLauncher\Data\Manifests");
    let provider = EpicProvider::new(EpicConfig {
        data_dir: Some(HostPath::new(r"E:\Copy")),
        v2_dir: None,
        launcher_dir: None,
    });
    let report = provider.scan(&host, &ScanRequest::default()).unwrap();
    assert!(report.copies.is_empty());
    // A chosen folder that is a network share is not opened at all.
    let share = EpicProvider::new(EpicConfig {
        data_dir: Some(HostPath::new(r"\\attacker\share")),
        v2_dir: None,
        launcher_dir: None,
    });
    assert_eq!(
        share.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
}

#[test]
fn a_game_whose_folder_is_gone_keeps_its_card_as_unavailable() {
    let mut host = windows_host();
    host.remove(r"D:\Games\Thing");
    let report = scan(&host);
    let game = &report.copies[0];
    assert_eq!(game.external_id.0, "ThingApp");
    assert_eq!(game.install, InstallState::Unavailable);
    assert_eq!(game.save_roots.base, None);
    assert!(report.health.issues.iter().any(|i| {
        i.kind == IssueKind::Missing && i.external_id == Some(ExternalId("ThingApp".into()))
    }));
    assert_eq!(report.health.state, HealthState::Degraded);
}

#[test]
fn an_incomplete_install_is_incomplete() {
    let mut host = windows_host();
    let item = include_str!("../../tests/fixtures/A1B2C3D4.item")
        .replace("\"bNeedsValidation\": false", "\"bNeedsValidation\": true");
    host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
    let report = scan(&host);
    assert!(matches!(
        report.copies[0].install,
        InstallState::Incomplete(_)
    ));
}

#[test]
fn a_game_in_the_launchers_list_without_a_manifest_is_an_issue() {
    let mut host = windows_host();
    host.remove(&format!(r"{MANIFESTS}\C9D0E1F2.item"));
    let report = scan(&host);
    assert_eq!(report.copies.len(), 2);
    assert!(report.health.issues.iter().any(|i| {
        i.kind == IssueKind::Missing && i.external_id == Some(ExternalId("UEPluginThing".into()))
    }));
}

#[test]
fn a_missing_or_broken_install_list_is_harmless_or_an_issue() {
    let mut host = windows_host();
    host.remove(&format!(r"{EPIC}\UnrealEngineLauncher"));
    assert_eq!(scan(&host).health.state, HealthState::Ok);
    host.add_file(
        &format!(r"{EPIC}\UnrealEngineLauncher\LauncherInstalled.dat"),
        b"not json".to_vec(),
    );
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3, "the manifests are the truth");
    assert!(
        report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::Malformed)
    );
}

#[test]
fn two_manifests_for_one_game_give_one_copy_and_an_issue() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{MANIFESTS}\FFFFFFFF.item"),
        include_str!("../../tests/fixtures/A1B2C3D4.item"),
    );
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3);
    assert!(
        report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::EntrySkipped)
    );
}

#[test]
fn other_files_in_the_folder_are_not_manifests() {
    let mut host = windows_host();
    host.add_file(&format!(r"{MANIFESTS}\readme.txt"), b"hi".to_vec());
    host.add_dir(&format!(r"{MANIFESTS}\Pending"));
    host.add_file(&format!(r"{MANIFESTS}\upper.ITEM"), b"{}".to_vec());
    let report = scan(&host);
    assert_eq!(report.copies.len(), 3);
    // `upper.ITEM` is a manifest by name, but empty of meaning: one issue.
    assert_eq!(report.health.issues.len(), 1);
}

#[test]
fn accounts_are_empty_in_layer_a() {
    let report = EpicProvider::default().accounts(&windows_host()).unwrap();
    assert!(report.accounts.is_empty());
}

#[test]
fn list_installed_keeps_what_a_copy_has_no_place_for() {
    let list = EpicProvider::default()
        .list_installed(&windows_host())
        .unwrap();
    let game = &list.games[0];
    assert_eq!(game.app_name, "ThingApp");
    assert_eq!(
        game.launch_executable.as_deref(),
        Some("Thing/Binaries/Win64/Thing.exe")
    );
    assert_eq!(
        game.catalog_item_id.as_deref(),
        Some("fedcba9876543210fedcba9876543210")
    );
}
