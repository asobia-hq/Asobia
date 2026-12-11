//! The launch plan on the fake Epic. Nothing is ever started: the plan is
//! plain data.

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    CopyRecord, HostOs, HostPath, InstallState, LaunchStep, LibraryProvider, ProviderError,
    ScanRequest, TrackingHint,
};

use super::{LAUNCHER, MANIFESTS, windows_host};
use crate::{EpicConfig, EpicProvider};

fn copy_of(host: &FakeHost, id: &str) -> CopyRecord {
    EpicProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
        .copies
        .into_iter()
        .find(|c| c.external_id.0 == id)
        .unwrap_or_else(|| panic!("no copy {id}"))
}

#[test]
fn an_installed_game_is_started_by_the_launcher_through_its_url() {
    let host = windows_host();
    let game = copy_of(&host, "ThingApp");
    let plan = EpicProvider::default().launch_plan(&host, &game).unwrap();
    let [LaunchStep::ClientCommand { client, args }] = plan.steps.as_slice() else {
        panic!("not one client command: {:?}", plan.steps);
    };
    assert_eq!(client.as_str(), LAUNCHER);
    assert_eq!(
        args,
        &[
            "com.epicgames.launcher://apps/0123456789abcdef0123456789abcdef%3Afedcba9876543210fedcba9876543210%3AThingApp?action=launch&silent=true"
        ]
    );
    let TrackingHint::InstallDir { dirs, exclude } = &plan.tracking else {
        panic!("not followed by folder: {:?}", plan.tracking);
    };
    assert_eq!(dirs.len(), 1);
    assert_eq!(
        dirs[0].comparison_key(HostOs::Windows),
        HostPath::new(r"D:\Games\Thing").comparison_key(HostOs::Windows)
    );
    assert!(exclude.is_empty());
    assert!(plan.expect.client_may_prompt);
    assert!(plan.expect.start_timeout_secs >= 60);
}

#[test]
fn the_32_bit_launcher_is_found_when_there_is_no_64_bit_one() {
    let mut host = windows_host();
    host.remove(LAUNCHER);
    let old =
        r"C:\Program Files (x86)\Epic Games\Launcher\Portal\Binaries\Win32\EpicGamesLauncher.exe";
    host.add_file(old, b"MZ".to_vec());
    let game = copy_of(&host, "ThingApp");
    let plan = EpicProvider::default().launch_plan(&host, &game).unwrap();
    let [LaunchStep::ClientCommand { client, .. }] = plan.steps.as_slice() else {
        panic!("one step");
    };
    assert_eq!(client.as_str(), old.replace('/', r"\"));
}

#[test]
fn no_launcher_program_means_store_not_found() {
    let mut host = windows_host();
    host.remove(LAUNCHER);
    let game = copy_of(&host, "ThingApp");
    assert_eq!(
        EpicProvider::default().launch_plan(&host, &game),
        Err(ProviderError::StoreNotFound)
    );
}

#[test]
fn a_chosen_launcher_folder_is_the_only_place_looked_at() {
    let host = windows_host();
    let game = copy_of(&host, "ThingApp");
    let elsewhere = EpicProvider::new(EpicConfig {
        data_dir: None,
        v2_dir: None,
        launcher_dir: Some(HostPath::new(r"E:\Nowhere\Launcher")),
    });
    assert_eq!(
        elsewhere.launch_plan(&host, &game),
        Err(ProviderError::StoreNotFound)
    );
}

#[test]
fn dlc_plugins_and_broken_copies_are_not_launchable() {
    let host = windows_host();
    let provider = EpicProvider::default();
    for id in ["ThingDlc", "UEPluginThing"] {
        let copy = copy_of(&host, id);
        assert_eq!(
            provider.launch_plan(&host, &copy),
            Err(ProviderError::NotLaunchable),
            "{id}"
        );
    }
    let mut game = copy_of(&host, "ThingApp");
    game.install = InstallState::NotInstalled;
    assert_eq!(
        provider.launch_plan(&host, &game),
        Err(ProviderError::NotLaunchable)
    );
    // A copy the provider does not know.
    let mut stranger = copy_of(&host, "ThingApp");
    stranger.external_id.0 = "Unknown".into();
    assert_eq!(
        provider.launch_plan(&host, &stranger),
        Err(ProviderError::NotLaunchable)
    );
}

#[test]
fn an_incomplete_install_is_not_launched() {
    let mut host = windows_host();
    let item = include_str!("../../tests/fixtures/A1B2C3D4.item").replace(
        "\"bIsIncompleteInstall\": false",
        "\"bIsIncompleteInstall\": true",
    );
    host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
    let game = copy_of(&host, "ThingApp");
    assert_eq!(
        EpicProvider::default().launch_plan(&host, &game),
        Err(ProviderError::NotLaunchable)
    );
}

#[test]
fn a_manifest_without_catalog_ids_is_not_launchable() {
    let mut host = windows_host();
    let item = include_str!("../../tests/fixtures/A1B2C3D4.item")
        .replace("\"CatalogNamespace\"", "\"CatalogNamespaceX\"");
    host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
    let game = copy_of(&host, "ThingApp");
    assert_eq!(
        EpicProvider::default().launch_plan(&host, &game),
        Err(ProviderError::NotLaunchable)
    );
}

/// The URL ends up on the launcher's command line, so a hostile manifest
/// must not get anything but ids into it: not `&action=...`, not a space, not
/// an escape. Such an id makes the whole manifest unreadable, so the game
/// is not even listed.
#[test]
fn a_hostile_id_never_reaches_the_url() {
    for hostile in [
        "x%3Ay",
        "x&action=install",
        "x y",
        "x?y",
        "x/../y",
        "x\\\\y",
        "x\\ny",
    ] {
        let mut host = windows_host();
        let item = include_str!("../../tests/fixtures/A1B2C3D4.item").replace(
            "\"AppName\": \"ThingApp\"",
            &format!("\"AppName\": \"{hostile}\""),
        );
        host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
        let report = EpicProvider::default()
            .scan(&host, &ScanRequest::default())
            .unwrap();
        assert!(
            report.copies.iter().all(|c| c.external_id.0 != hostile),
            "{hostile}"
        );
    }
    // A hostile catalog id only makes that one game not launchable.
    for part in ["CatalogNamespace", "CatalogItemId"] {
        let mut host = windows_host();
        let item = include_str!("../../tests/fixtures/A1B2C3D4.item")
            .replace(&format!("\"{part}\": \""), &format!("\"{part}\": \"x%3A&"));
        host.add_file(&format!(r"{MANIFESTS}\A1B2C3D4.item"), item);
        let game = copy_of(&host, "ThingApp");
        assert_eq!(
            EpicProvider::default().launch_plan(&host, &game),
            Err(ProviderError::NotLaunchable),
            "{part}"
        );
    }
}

#[test]
fn the_url_comes_from_the_manifest_not_from_the_copy() {
    let host = windows_host();
    let mut game = copy_of(&host, "ThingApp");
    game.title = Some("x&action=install".into());
    let plan = EpicProvider::default().launch_plan(&host, &game).unwrap();
    let [LaunchStep::ClientCommand { args, .. }] = plan.steps.as_slice() else {
        panic!("one step");
    };
    assert!(!args[0].contains("install"));
}

#[test]
fn on_linux_it_is_unsupported() {
    // A Linux host that somehow has an Epic data folder (a copy of it).
    let mut host = FakeHost::new(HostOs::Linux);
    host.add_dir("/data/epic/EpicGamesLauncher/Data/Manifests");
    host.add_file(
        "/data/epic/EpicGamesLauncher/Data/Manifests/A.item",
        include_str!("../../tests/fixtures/A1B2C3D4.item")
            .replace(r"D:\\Games\\Thing", "/games/thing"),
    );
    host.add_dir("/games/thing");
    let provider = EpicProvider::new(EpicConfig {
        data_dir: Some(HostPath::new("/data/epic")),
        v2_dir: None,
        launcher_dir: None,
    });
    let report = provider.scan(&host, &ScanRequest::default()).unwrap();
    assert_eq!(report.copies.len(), 1, "{:?}", report.health);
    assert_eq!(
        provider.launch_plan(&host, &report.copies[0]),
        Err(ProviderError::Unsupported)
    );
}
