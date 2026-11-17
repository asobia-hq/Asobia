//! What the provider finds on the fake Steam.

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AppKind, AssetKind, CopyRecord, HealthState, HostError, HostOs, HostPath, InstallState,
    IssueKind, KnownDir, LibraryProvider, ScanRequest, UserIdForm,
};

use super::{LIBRARY_D, STEAM, windows_host};
use crate::locate::steam_path_key;
use crate::{SteamConfig, SteamProvider};

fn scan(host: &FakeHost, request: ScanRequest) -> asobia_api::ScanReport {
    SteamProvider::default().scan(host, &request).unwrap()
}

fn copy<'a>(copies: &'a [CopyRecord], id: &str) -> &'a CopyRecord {
    copies
        .iter()
        .find(|c| c.external_id.0 == id)
        .unwrap_or_else(|| panic!("no copy {id}"))
}

fn issue_set(report: &asobia_api::ScanReport) -> Vec<(IssueKind, String)> {
    let mut issues: Vec<_> = report
        .health
        .issues
        .iter()
        .map(|i| (i.kind, i.subject.clone().unwrap_or_default()))
        .collect();
    issues.sort_by(|a, b| a.1.cmp(&b.1));
    issues
}

#[test]
fn finds_every_copy_with_its_kind_and_state() {
    let report = scan(&windows_host(), ScanRequest::default());
    let ids: Vec<&str> = report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect();
    assert_eq!(
        ids,
        ["10", "20", "40", "50", "60", "228980"],
        "sorted by number"
    );

    let kinds: Vec<AppKind> = report.copies.iter().map(|c| c.kind).collect();
    use AppKind::*;
    assert_eq!(kinds, [Game, Game, Tool, Game, Unknown, Tool]);

    let ten = copy(&report.copies, "10");
    assert_eq!(
        ten.title.as_deref(),
        Some("Game Ten"),
        "the manifest's name wins"
    );
    let InstallState::Installed(install) = &ten.install else {
        panic!("10 is installed");
    };
    assert_eq!(install.library.as_str(), STEAM);
    assert_eq!(
        install.dir.as_str(),
        format!(r"{STEAM}\steamapps\common\Game Ten")
    );
    assert_eq!(install.size_bytes, Some(123_456));
    assert_eq!(install.build.as_deref(), Some("9001"));
    assert_eq!(ten.cloud.store_cloud, Some(true));

    let twenty = copy(&report.copies, "20");
    assert_eq!(twenty.title.as_deref(), Some("Игра двадцать"));
    assert_eq!(twenty.cloud.store_cloud, None);

    assert!(matches!(
        copy(&report.copies, "40").install,
        InstallState::Incomplete(_)
    ));
    assert_eq!(
        copy(&report.copies, "50").install,
        InstallState::Unavailable
    );
    assert_eq!(
        copy(&report.copies, "50").title.as_deref(),
        Some("Game Fifty")
    );
    assert_eq!(copy(&report.copies, "60").title, None);
}

#[test]
fn reports_what_it_skipped() {
    let report = scan(&windows_host(), ScanRequest::default());
    assert_eq!(report.health.state, HealthState::Degraded);
    let mut expected = vec![
        (IssueKind::EntrySkipped, "app 10".to_owned()),
        (
            IssueKind::EntrySkipped,
            "library 0: steamapps/appmanifest_98.acf".to_owned(),
        ),
        (
            IssueKind::Malformed,
            "library 0: steamapps/appmanifest_99.acf".to_owned(),
        ),
        (IssueKind::LibraryMissing, "library 2".to_owned()),
        (IssueKind::EntrySkipped, "config/loginusers.vdf".to_owned()),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(issue_set(&report), expected);
    for issue in &report.health.issues {
        let subject = issue.subject.as_deref().unwrap_or_default();
        assert!(
            !subject.contains(':') || subject.starts_with("library "),
            "no paths: {subject}"
        );
    }
}

#[test]
fn save_roots_fill_every_placeholder() {
    let report = scan(&windows_host(), ScanRequest::default());
    let twenty = copy(&report.copies, "20");
    let roots: Vec<&str> = twenty
        .save_roots
        .roots
        .iter()
        .map(HostPath::as_str)
        .collect();
    assert_eq!(
        roots,
        [STEAM, LIBRARY_D],
        "<root>: Steam folder first, then the library"
    );
    assert_eq!(
        twenty.save_roots.base.as_ref().map(HostPath::as_str),
        Some(format!(r"{LIBRARY_D}\steamapps\common\Game Twenty").as_str())
    );
    assert_eq!(twenty.save_roots.store_game_id.as_deref(), Some("20"));
    let ids: Vec<(&str, UserIdForm)> = twenty
        .save_roots
        .store_user_ids
        .iter()
        .map(|u| (u.value.as_str(), u.form))
        .collect();
    assert_eq!(
        ids,
        [
            ("1001", UserIdForm::StoreFolder),
            ("76561197960266729", UserIdForm::StoreGlobal),
            ("1002", UserIdForm::StoreFolder),
            ("76561197960266730", UserIdForm::StoreGlobal),
            ("1003", UserIdForm::StoreFolder),
            ("76561197960266731", UserIdForm::StoreGlobal),
        ]
    );

    let ten = copy(&report.copies, "10");
    assert_eq!(
        ten.save_roots.roots.len(),
        1,
        "library 0 is the Steam folder"
    );
    assert_eq!(copy(&report.copies, "50").save_roots.base, None);
}

#[test]
fn local_pictures_are_listed_with_their_language() {
    let report = scan(&windows_host(), ScanRequest::default());
    let assets: Vec<(AssetKind, Option<&str>, String)> = copy(&report.copies, "10")
        .local_assets
        .iter()
        .map(|a| {
            let rel = a.path.as_str().trim_start_matches(STEAM).to_owned();
            (a.kind, a.language.as_deref(), rel)
        })
        .collect();
    assert_eq!(
        assets,
        [
            (
                AssetKind::Hero,
                None,
                r"\appcache\librarycache\10\abc123\library_hero.jpg".to_owned()
            ),
            (
                AssetKind::Cover,
                None,
                r"\appcache\librarycache\10\library_600x900.jpg".to_owned()
            ),
            (
                AssetKind::Cover,
                Some("russian"),
                r"\appcache\librarycache\10\library_600x900_russian.jpg".to_owned()
            ),
            (
                AssetKind::Logo,
                None,
                r"\appcache\librarycache\10\logo.png".to_owned()
            ),
        ]
    );
}

#[test]
fn not_installed_games_come_only_on_request_and_only_games() {
    let report = scan(
        &windows_host(),
        ScanRequest {
            include_not_installed: true,
        },
    );
    let seventy = copy(&report.copies, "70");
    assert_eq!(seventy.install, InstallState::NotInstalled);
    assert_eq!(seventy.title.as_deref(), Some("Game Seventy"));
    assert_eq!(seventy.local_assets.len(), 1);
    assert!(
        report.copies.iter().all(|c| c.external_id.0 != "80"),
        "a tool is not a game"
    );
    let default = scan(&windows_host(), ScanRequest::default());
    assert!(default.copies.iter().all(|c| c.external_id.0 != "70"));
}

#[test]
fn accounts_merge_folders_and_logins() {
    let report = SteamProvider::default().accounts(&windows_host()).unwrap();
    let summary: Vec<(&str, bool, bool, Option<&str>)> = report
        .accounts
        .iter()
        .map(|a| {
            (
                a.id.0.as_str(),
                a.has_local_data,
                a.most_recent,
                a.display_name.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            ("1001", true, false, Some("Player One")),
            ("1002", true, true, Some("Player Two")),
            ("1003", false, false, Some("Player Three")),
        ]
    );
    let debug = format!("{:?}", report.accounts);
    assert!(!debug.contains("Player"), "Debug hides persona names");
    assert_eq!(
        report.health.state,
        HealthState::Degraded,
        "one bad login entry"
    );
}

#[test]
fn without_a_most_recent_flag_the_newest_login_wins() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{STEAM}\config\loginusers.vdf"),
        br#""users" { "76561197960266729" { "Timestamp" "5" } "76561197960266730" { "Timestamp" "9" } }"#.to_vec(),
    );
    let accounts = SteamProvider::default().accounts(&host).unwrap().accounts;
    let recent: Vec<&str> = accounts
        .iter()
        .filter(|a| a.most_recent)
        .map(|a| a.id.0.as_str())
        .collect();
    assert_eq!(recent, ["1002"]);
}

#[test]
fn playtime_comes_from_localconfig() {
    let report = SteamProvider::default().playtime(&windows_host()).unwrap();
    let records: Vec<(&str, &str, u64, Option<u64>)> = report
        .records
        .iter()
        .map(|r| {
            (
                r.account.0.as_str(),
                r.external_id.0.as_str(),
                r.minutes,
                r.last_played_unix,
            )
        })
        .collect();
    assert_eq!(
        records,
        [
            ("1001", "10", 97, Some(1_700_000_000)),
            ("1001", "20", 5, None)
        ]
    );
    assert_eq!(
        report.health.state,
        HealthState::Degraded,
        "the bad login entry again"
    );
}

#[test]
fn health_says_whether_steam_is_there() {
    let provider = SteamProvider::default();
    assert_eq!(provider.health(&windows_host()).state, HealthState::Ok);

    let empty = FakeHost::new(HostOs::Windows);
    let health = provider.health(&empty);
    assert_eq!(health.state, HealthState::NeedsSetup);
    assert_eq!(health.issues[0].kind, IssueKind::StoreNotFound);
    assert_eq!(
        provider.scan(&empty, &ScanRequest::default()),
        Err(asobia_api::ProviderError::StoreNotFound)
    );

    let mut refused = FakeHost::new(HostOs::Windows);
    refused.set_known_dir(KnownDir::ProgramFilesX86, r"C:\Program Files (x86)");
    refused.deny(r"C:\Program Files (x86)\Steam");
    let health = provider.health(&refused);
    assert_eq!(health.state, HealthState::Unavailable);
    assert_eq!(health.issues[1].cause, Some(HostError::AccessDenied));
}

#[test]
fn falls_back_to_program_files_without_the_registry_value() {
    let mut host = windows_host();
    host.set_registry(
        &steam_path_key(),
        asobia_api::RegistryValue::String("  ".into()),
    );
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.copies.len(), 6);
}

#[test]
fn a_configured_folder_is_the_only_place_searched() {
    let elsewhere = SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(r"F:\NoSteamHere")),
    });
    assert_eq!(
        elsewhere.scan(&windows_host(), &ScanRequest::default()),
        Err(asobia_api::ProviderError::StoreNotFound)
    );
    let here = SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(STEAM)),
    });
    assert_eq!(
        here.scan(&windows_host(), &ScanRequest::default())
            .unwrap()
            .copies
            .len(),
        6
    );
}

#[test]
fn linux_finds_steam_through_the_home_link() {
    let home = "/srv/fake-home";
    let steam = format!("{home}/.local/share/Steam");
    let mut host = FakeHost::new(HostOs::Linux);
    host.set_known_dir(KnownDir::Home, home);
    host.add_link(&format!("{home}/.steam/steam"), &steam);
    host.add_file(
        &format!("{steam}/steamapps/libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ "0" {{ "path" "{steam}" }} }}"#),
    );
    host.add_file(
        &format!("{steam}/steamapps/appmanifest_10.acf"),
        br#""AppState" { "appid" "10" "name" "Game Ten" "StateFlags" "4" "installdir" "Game Ten" }"#.to_vec(),
    );
    host.add_file(
        &format!("{steam}/appcache/appinfo.vdf"),
        super::appinfo_file(28),
    );
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.health.issues, []);
    let ten = copy(&report.copies, "10");
    assert_eq!(ten.kind, AppKind::Game);
    assert_eq!(
        ten.install.installation().map(|i| i.dir.as_str()),
        Some(format!("{steam}/steamapps/common/Game Ten").as_str()),
        "the library path from the file is used, not the link"
    );
}
