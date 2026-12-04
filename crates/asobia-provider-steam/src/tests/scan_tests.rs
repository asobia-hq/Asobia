//! What the provider finds on the fake Steam.

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AppKind, AssetKind, CopyRecord, ExternalId, HealthState, HostError, HostOs, HostPath,
    InstallState, IssueKind, KnownDir, LibraryProvider, ProviderError, RegistryValue, ScanReport,
    ScanRequest, UserIdForm,
};

use super::{LIBRARY_D, STEAM, windows_host};
use crate::limits::{MAX_ACCOUNTS, MAX_AVATAR_BYTES, MAX_UNAVAILABLE_COPIES};
use crate::locate::steam_path_key;
use crate::{SteamConfig, SteamProvider};

fn scan(host: &FakeHost, request: ScanRequest) -> ScanReport {
    SteamProvider::default().scan(host, &request).unwrap()
}

fn copy<'a>(copies: &'a [CopyRecord], id: &str) -> &'a CopyRecord {
    copies
        .iter()
        .find(|c| c.external_id.0 == id)
        .unwrap_or_else(|| panic!("no copy {id}"))
}

fn ids(report: &ScanReport) -> Vec<&str> {
    report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect()
}

/// `(kind, subject, game)` of every issue, sorted by subject.
fn issue_set(report: &ScanReport) -> Vec<(IssueKind, String, Option<String>)> {
    let mut issues: Vec<_> = report
        .health
        .issues
        .iter()
        .map(|i| {
            let game = i.external_id.as_ref().map(|g| g.0.clone());
            (i.kind, i.subject.clone().unwrap_or_default(), game)
        })
        .collect();
    issues.sort_by(|a, b| a.1.cmp(&b.1));
    issues
}

/// No issue subject may hold a path of the computer: no drive, no root
/// `/`, no share, and none of the fake folders' own names.
pub(super) fn assert_no_paths_in_subjects(report: &ScanReport) {
    for issue in &report.health.issues {
        let subject = issue.subject.as_deref().unwrap_or_default();
        let has_path = subject.starts_with(['/', '\\'])
            || subject.contains(":\\")
            || subject.contains(":/")
            || subject.contains("\\\\")
            || ["Program Files", "SteamLibrary", "fake-home", "Unplugged"]
                .iter()
                .any(|name| subject.contains(name));
        assert!(!has_path, "a path in an issue: {subject}");
    }
}

#[test]
fn finds_every_copy_with_its_kind_and_state() {
    let report = scan(&windows_host(), ScanRequest::default());
    assert_eq!(
        ids(&report),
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
fn reports_what_it_skipped_with_the_game_it_was() {
    let report = scan(&windows_host(), ScanRequest::default());
    assert_eq!(report.health.state, HealthState::Degraded);
    let game = |id: &str| Some(id.to_owned());
    let mut expected = vec![
        (
            IssueKind::EntrySkipped,
            "library 1: steamapps/appmanifest_10.acf".to_owned(),
            game("10"),
        ),
        (
            IssueKind::EntrySkipped,
            "library 0: steamapps/appmanifest_98.acf".to_owned(),
            game("98"),
        ),
        (
            IssueKind::Malformed,
            "library 0: steamapps/appmanifest_99.acf".to_owned(),
            game("99"),
        ),
        (IssueKind::LibraryMissing, "library 2".to_owned(), None),
        (
            IssueKind::EntrySkipped,
            "config/loginusers.vdf".to_owned(),
            None,
        ),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(issue_set(&report), expected);
    assert_no_paths_in_subjects(&report);
}

#[test]
fn save_roots_fill_every_placeholder() {
    let report = scan(&windows_host(), ScanRequest::default());
    let twenty = copy(&report.copies, "20");
    assert_eq!(
        twenty.save_roots.root.as_ref().map(HostPath::as_str),
        Some(STEAM),
        "<root> is the Steam folder, also for a game in another library"
    );
    assert_eq!(
        twenty.save_roots.base.as_ref().map(HostPath::as_str),
        Some(format!(r"{LIBRARY_D}\steamapps\common\Game Twenty").as_str())
    );
    assert_eq!(twenty.save_roots.store_game_id.as_deref(), Some("20"));
    assert_eq!(copy(&report.copies, "50").save_roots.base, None);

    // `<storeUserId>`: once per scan, only accounts with a `userdata`
    // folder (1003 only logged in), the most recent one first.
    let values: Vec<(&str, UserIdForm)> = report
        .store_user_ids
        .iter()
        .map(|u| (u.value.as_str(), u.form))
        .collect();
    assert_eq!(
        values,
        [
            ("1002", UserIdForm::StoreFolder),
            ("76561197960266730", UserIdForm::StoreGlobal),
            ("1001", UserIdForm::StoreFolder),
            ("76561197960266729", UserIdForm::StoreGlobal),
        ]
    );
}

#[test]
fn an_installed_game_without_its_folder_gets_no_base() {
    let mut host = windows_host();
    host.remove(&format!(r"{STEAM}\steamapps\common\Game Ten"));
    let report = scan(&host, ScanRequest::default());
    let ten = copy(&report.copies, "10");
    assert!(matches!(ten.install, InstallState::Incomplete(_)));
    assert_eq!(ten.save_roots.base, None);
    let missing = report
        .health
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::Missing)
        .unwrap();
    assert_eq!(missing.external_id, Some(ExternalId("10".into())));
    assert_eq!(
        missing.subject.as_deref(),
        Some("library 0: steamapps/common/Game Ten")
    );
}

#[test]
fn a_duplicate_goes_to_the_library_that_lists_it() {
    let mut host = windows_host();
    // Library 1 now lists app 10 and library 0 does not: library 1's
    // manifest (the "old copy") is the real one.
    host.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{0}" "apps" {{ "228980" "1" }} }}
               "1" {{ "path" "{1}" "apps" {{ "10" "1" "20" "1" "40" "1" }} }} }}"#,
            STEAM.replace('\\', r"\\"),
            LIBRARY_D.replace('\\', r"\\"),
        ),
    );
    host.add_dir(&format!(r"{LIBRARY_D}\steamapps\common\Game Ten"));
    let report = scan(&host, ScanRequest::default());
    let ten = copy(&report.copies, "10");
    assert_eq!(ten.title.as_deref(), Some("Game Ten (old copy)"));
    assert_eq!(
        ten.install.installation().map(|i| i.library.as_str()),
        Some(LIBRARY_D)
    );
    assert!(issue_set(&report).contains(&(
        IssueKind::EntrySkipped,
        "library 0: steamapps/appmanifest_10.acf".to_owned(),
        Some("10".to_owned())
    )));
}

#[test]
fn a_listed_app_without_its_manifest_is_an_issue() {
    let mut host = windows_host();
    host.remove(&format!(r"{LIBRARY_D}\steamapps\appmanifest_20.acf"));
    let report = scan(&host, ScanRequest::default());
    assert!(!ids(&report).contains(&"20"));
    assert!(issue_set(&report).contains(&(
        IssueKind::Missing,
        "library 1: steamapps/appmanifest_20.acf".to_owned(),
        Some("20".to_owned())
    )));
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
    // Played on account 1002 (a last play time, 0 minutes), with pictures.
    let seventy = copy(&report.copies, "70");
    assert_eq!(seventy.install, InstallState::NotInstalled);
    assert_eq!(seventy.title.as_deref(), Some("Game Seventy"));
    assert_eq!(seventy.local_assets.len(), 1);
    // Played too (3 minutes), but a tool; 90 has neither time nor a kind.
    for id in ["80", "90"] {
        assert!(
            report.copies.iter().all(|c| c.external_id.0 != id),
            "{id} is not a game"
        );
    }
    let default = scan(&windows_host(), ScanRequest::default());
    assert!(default.copies.iter().all(|c| c.external_id.0 != "70"));
}

/// One real library listed about 1200 games that were never played
/// here (22.11.2026): Steam keeps pictures of what it showed, not of what
/// one owns. Pictures alone, or a `localconfig.vdf` entry with neither a
/// play time nor a last play time, make no card.
#[test]
fn pictures_alone_do_not_make_a_game() {
    use crate::appinfo::writer::{app, file};
    let mut host = windows_host();
    host.add_file(
        &format!(r"{STEAM}\appcache\appinfo.vdf"),
        file(
            29,
            &[
                app(70, "Game Seventy", "Game"),
                app(72, "Game Seventy-Two", "Game"),
                app(73, "Game Seventy-Three", "Game"),
                app(90, "Game Ninety", "Game"),
            ],
        ),
    );
    host.add_file(
        &format!(r"{STEAM}\appcache\librarycache\72\library_600x900.jpg"),
        b"x".to_vec(),
    );
    host.add_file(
        &format!(r"{STEAM}\userdata\1001\config\localconfig.vdf"),
        localconfig(&[("73", "0", "12")]),
    );
    let report = scan(
        &host,
        ScanRequest {
            include_not_installed: true,
        },
    );
    let ids = ids(&report);
    assert!(ids.contains(&"70"), "played on 1002");
    assert!(ids.contains(&"73"), "12 minutes on 1001, no last play time");
    assert!(!ids.contains(&"72"), "pictures only");
    assert!(!ids.contains(&"90"), "named, never played");
}

/// A `localconfig.vdf` of the given apps: `(app id, LastPlayed, Playtime)`.
fn localconfig(apps: &[(&str, &str, &str)]) -> Vec<u8> {
    let entries: String = apps
        .iter()
        .map(|(id, last, minutes)| {
            format!("\"{id}\" {{ \"LastPlayed\" \"{last}\" \"Playtime\" \"{minutes}\" }}\n")
        })
        .collect();
    format!(
        "\"UserLocalConfigStore\" {{ \"Software\" {{ \"Valve\" {{ \"Steam\" {{ \"apps\" {{\n\
         {entries}}} }} }} }} }}\n"
    )
    .into_bytes()
}

/// Red team H2: a link in the picture cache could lead to a network share
/// or a pipe. Only real folders count; a linked one gives no pictures.
#[test]
fn a_linked_picture_folder_is_not_followed() {
    use crate::appinfo::writer::{app, file};
    let mut host = windows_host();
    // App 71 is a game appinfo knows, played; only its picture folder is a link.
    host.add_file(
        &format!(r"{STEAM}\appcache\appinfo.vdf"),
        file(
            29,
            &[
                app(70, "Game Seventy", "Game"),
                app(71, "Game Seventy-One", "Game"),
            ],
        ),
    );
    host.add_file(
        &format!(r"{STEAM}\userdata\1002\config\localconfig.vdf"),
        localconfig(&[("70", "1700000100", "0"), ("71", "1700000200", "1")]),
    );
    host.add_link(
        &format!(r"{STEAM}\appcache\librarycache\71"),
        r"\\192.0.2.1\share\covers",
    );
    let report = scan(
        &host,
        ScanRequest {
            include_not_installed: true,
        },
    );
    assert!(copy(&report.copies, "71").local_assets.is_empty());
    assert_eq!(copy(&report.copies, "70").local_assets.len(), 1);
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
    for secret in ["Player", "1001", "76561197960266729"] {
        assert!(!debug.contains(secret), "Debug hides {secret}");
    }
    assert_eq!(
        report.health.state,
        HealthState::Degraded,
        "one bad login entry"
    );
}

/// An account with a `userdata` folder that `loginusers.vdf` does not name is gone (the
/// user deleted it from this computer); a list that cannot be read, or names nobody,
/// condemns nobody.
#[test]
fn an_account_the_login_list_does_not_name_is_marked_gone() {
    let mut host = windows_host();
    host.add_dir(&format!(r"{STEAM}\userdata\1004"));
    let listed = |host: &FakeHost| -> Vec<(String, Option<bool>)> {
        SteamProvider::default()
            .accounts(host)
            .unwrap()
            .accounts
            .iter()
            .map(|a| (a.id.0.clone(), a.in_login_list))
            .collect()
    };
    let want = vec![
        ("1001".to_owned(), Some(true)),
        ("1002".to_owned(), Some(true)),
        ("1003".to_owned(), Some(true)),
        ("1004".to_owned(), Some(false)),
    ];
    assert_eq!(listed(&host), want);
    // Something that is no list, a list without an account: unknown for everyone.
    for text in ["not a vdf {{{", "\"users\" { }"] {
        host.add_file(&format!(r"{STEAM}\config\loginusers.vdf"), text);
        let got = listed(&host);
        assert!(got.iter().all(|(_, v)| v.is_none()), "{text}: {got:?}");
    }
}

#[test]
fn accounts_are_capped_keeping_those_with_folders() {
    let mut host = windows_host();
    let mut users = String::from("\"users\" {");
    for id in 5_000..5_000 + MAX_ACCOUNTS as u64 + 10 {
        users.push_str(&format!(
            r#" "{}" {{ "Timestamp" "1" }}"#,
            76_561_197_960_265_728 + id
        ));
    }
    users.push('}');
    host.add_file(&format!(r"{STEAM}\config\loginusers.vdf"), users);
    let report = SteamProvider::default().accounts(&host).unwrap();
    assert_eq!(report.accounts.len(), MAX_ACCOUNTS);
    assert!(
        report.accounts.iter().filter(|a| a.has_local_data).count() == 2,
        "1001 and 1002 kept"
    );
    assert!(
        report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::TooLarge && i.subject.as_deref() == Some("accounts"))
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
fn avatars_come_from_the_cache_and_odd_files_are_skipped_quietly() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{STEAM}\config\avatarcache\76561197960266729.png"),
        b"a small picture",
    );
    // A link is never followed, a big file is never named, and the file of
    // an account nobody lists is not an account.
    host.add_link(
        &format!(r"{STEAM}\config\avatarcache\76561197960266730.png"),
        r"\\192.0.2.1\share\face.png",
    );
    host.add_file(
        &format!(r"{STEAM}\config\avatarcache\76561197960266731.png"),
        vec![0; MAX_AVATAR_BYTES as usize + 1],
    );
    host.add_file(
        &format!(r"{STEAM}\config\avatarcache\76561197960265728.png"),
        b"x",
    );
    let report = SteamProvider::default().accounts(&host).unwrap();
    let avatar = |id: &str| {
        report
            .accounts
            .iter()
            .find(|a| a.id.0 == id)
            .and_then(|a| a.avatar.as_ref())
            .map(|p| p.as_str())
    };
    assert_eq!(
        avatar("1001"),
        // The registry spells the Steam folder in lower case; the avatar
        // path is joined onto that spelling, like every other account path.
        Some(r"c:\program files (x86)\steam\config\avatarcache\76561197960266729.png")
    );
    assert_eq!(avatar("1002"), None, "a link is never followed");
    assert_eq!(avatar("1003"), None, "too big");
    assert!(
        report
            .health
            .issues
            .iter()
            .all(|i| i.subject.as_deref() != Some("config/avatarcache")),
        "a missing, linked or big avatar is not an issue: {report:?}"
    );
}

#[test]
fn without_an_avatar_cache_no_account_has_an_avatar() {
    let report = SteamProvider::default().accounts(&windows_host()).unwrap();
    assert!(report.accounts.iter().all(|a| a.avatar.is_none()));
    assert!(report.health.issues.iter().all(|i| {
        i.subject
            .as_deref()
            .is_some_and(|s| !s.contains("avatarcache"))
    }));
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
            ("1001", "20", 5, None),
            ("1002", "70", 0, Some(1_700_000_100)),
            ("1002", "80", 3, None),
            ("1002", "90", 0, None),
        ]
    );
    assert_eq!(
        report.health.state,
        HealthState::Degraded,
        "the bad login entry again"
    );
}

#[test]
fn health_and_errors_say_whether_steam_is_there() {
    let provider = SteamProvider::default();
    assert_eq!(provider.health(&windows_host()).state, HealthState::Ok);

    let empty = FakeHost::new(HostOs::Windows);
    let health = provider.health(&empty);
    assert_eq!(health.state, HealthState::NeedsSetup);
    assert_eq!(health.issues[0].kind, IssueKind::StoreNotFound);
    assert_eq!(
        provider.scan(&empty, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );

    // Access refused on the way: health `unavailable`, and the calls fail
    // with the matching code (4002), not "not found" (4001).
    let mut refused = FakeHost::new(HostOs::Windows);
    refused.set_known_dir(KnownDir::ProgramFilesX86, r"C:\Program Files (x86)");
    refused.deny(r"C:\Program Files (x86)\Steam");
    let health = provider.health(&refused);
    assert_eq!(health.state, HealthState::Unavailable);
    assert_eq!(health.issues[1].cause, Some(HostError::AccessDenied));
    let error = provider
        .scan(&refused, &ScanRequest::default())
        .unwrap_err();
    assert_eq!(
        error,
        ProviderError::Host {
            cause: HostError::AccessDenied
        }
    );
    assert_eq!(error.code(), 4002);
    assert_eq!(provider.accounts(&refused).unwrap_err(), error);
}

#[test]
fn falls_back_to_program_files_without_the_registry_value() {
    let mut host = windows_host();
    host.set_registry(&steam_path_key(), RegistryValue::String("  ".into()));
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.copies.len(), 6);
}

#[test]
fn a_network_share_in_the_registry_is_never_opened() {
    let mut host = windows_host();
    host.set_registry(
        &steam_path_key(),
        RegistryValue::String(r"\\attacker\share\Steam".into()),
    );
    host.add_dir(r"\\attacker\share\Steam\steamapps");
    // Program Files is still searched and found.
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.copies.len(), 6);
    let mut only_share = FakeHost::new(HostOs::Windows);
    only_share.set_registry(
        &steam_path_key(),
        RegistryValue::String(r"\\attacker\share\Steam".into()),
    );
    only_share.add_dir(r"\\attacker\share\Steam\steamapps");
    let health = SteamProvider::default().health(&only_share);
    assert_eq!(health.state, HealthState::NeedsSetup);
    assert_eq!(health.issues[1].kind, IssueKind::RefusedPath);
}

#[test]
fn library_paths_that_are_not_local_are_refused() {
    let mut host = windows_host();
    let bad = [
        r"\\\\attacker\\share",
        r"\\\\?\\GLOBALROOT\\Device\\HarddiskVolume9",
        r"relative\\Lib",
        r"D:\\Lib\\..\\..\\Windows",
        r"D:\\...\\Lib",
        r"D:\\NUL\\Lib",
        r"D:\\Lib. \\x",
    ];
    let mut text = String::from("\"libraryfolders\" {");
    for (i, path) in bad.iter().enumerate() {
        text.push_str(&format!(
            r#" "{}" {{ "path" "{path}" "apps" {{ "{}" "1" }} }}"#,
            i + 1,
            900 + i
        ));
    }
    text.push('}');
    host.add_file(&format!(r"{STEAM}\steamapps\libraryfolders.vdf"), text);
    // If the host were asked, these would exist.
    host.add_dir(r"\\attacker\share\steamapps");
    host.add_dir(r"relative\Lib\steamapps");
    let report = scan(&host, ScanRequest::default());
    let refused = report
        .health
        .issues
        .iter()
        .filter(|i| i.kind == IssueKind::RefusedPath)
        .count();
    assert_eq!(refused, bad.len());
    for id in ["900", "901", "902", "903", "904", "905", "906"] {
        assert_eq!(
            copy(&report.copies, id).install,
            InstallState::Unavailable,
            "app {id} stays visible"
        );
    }
    assert_no_paths_in_subjects(&report);
}

#[test]
fn unavailable_copies_are_capped() {
    let mut host = windows_host();
    let mut apps = String::new();
    for id in 0..MAX_UNAVAILABLE_COPIES + 100 {
        apps.push_str(&format!(r#" "{}" "1""#, 100_000 + id));
    }
    host.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ "1" {{ "path" "E:\\Gone" "apps" {{ {apps} }} }} }}"#),
    );
    let report = scan(&host, ScanRequest::default());
    let unavailable = report
        .copies
        .iter()
        .filter(|c| c.install == InstallState::Unavailable)
        .count();
    assert_eq!(unavailable, MAX_UNAVAILABLE_COPIES);
    assert!(
        report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::TooLarge
                && i.subject.as_deref() == Some("app lists of unreachable libraries"))
    );
}

#[test]
fn a_configured_folder_is_the_only_place_searched() {
    let elsewhere = SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(r"F:\NoSteamHere")),
    });
    assert_eq!(
        elsewhere.scan(&windows_host(), &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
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
fn a_configured_copy_of_steam_is_not_replaced_by_entry_zero() {
    // A copy of the Steam folder on F:. Its libraryfolders.vdf still
    // names the original C: folder as entry "0".
    let backup = r"F:\SteamBackup";
    let mut host = windows_host();
    host.add_file(
        &format!(r"{backup}\steamapps\libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{}" "apps" {{ "77" "1" }} }} }}"#,
            STEAM.replace('\\', r"\\")
        ),
    );
    host.add_file(
        &format!(r"{backup}\steamapps\appmanifest_77.acf"),
        br#""AppState" { "appid" "77" "name" "Backup Game" "StateFlags" "4" "installdir" "Backup Game" }"#.to_vec(),
    );
    host.add_dir(&format!(r"{backup}\steamapps\common\Backup Game"));
    let provider = SteamProvider::new(SteamConfig {
        steam_dir: Some(HostPath::new(backup)),
    });
    let report = provider.scan(&host, &ScanRequest::default()).unwrap();
    assert_eq!(ids(&report), ["77"], "only the configured folder's games");
    let game = copy(&report.copies, "77");
    assert_eq!(
        game.save_roots.root.as_ref().map(HostPath::as_str),
        Some(backup)
    );
    assert!(
        report.accounts.is_empty(),
        "C:'s accounts are not the backup's"
    );
}

#[test]
fn the_same_folder_spelled_differently_is_one_library() {
    let mut host = windows_host();
    host.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{0}" }} "1" {{ "path" "{1}" }} "2" {{ "path" "{1}\\" }}
               "3" {{ "path" "{2}" }} "4" {{ "path" "{0}\\\\" }} "5" {{ "path" "{1}." }}
               "6" {{ "path" "{1}\\." }} }}"#,
            STEAM.replace('\\', r"\\"),
            LIBRARY_D.replace('\\', r"\\"),
            LIBRARY_D.to_lowercase().replace('\\', "/"),
        ),
    );
    let report = scan(&host, ScanRequest::default());
    assert_eq!(ids(&report), ["10", "20", "40", "228980"]);
    assert!(
        !report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::RefusedPath),
        "a later odd spelling of an accepted library is a duplicate, not a refusal"
    );
    assert!(
        !report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::EntrySkipped
                && i.subject
                    .as_deref()
                    .is_some_and(|s| s.contains("appmanifest_20"))),
        "library 1 was not scanned twice"
    );
}

/// A Linux computer whose Steam lives in `home/<rel>`, with one game.
fn linux_host(home: &str, rel: &str) -> (FakeHost, String) {
    let steam = format!("{home}/{rel}");
    let mut host = FakeHost::new(HostOs::Linux);
    host.set_known_dir(KnownDir::Home, home);
    host.add_file(
        &format!("{steam}/steamapps/libraryfolders.vdf"),
        format!(r#""libraryfolders" {{ "0" {{ "path" "{steam}" }} }}"#),
    );
    host.add_file(
        &format!("{steam}/steamapps/appmanifest_10.acf"),
        br#""AppState" { "appid" "10" "name" "Game Ten" "StateFlags" "4" "installdir" "Game Ten" }"#.to_vec(),
    );
    host.add_dir(&format!("{steam}/steamapps/common/Game Ten"));
    host.add_file(
        &format!("{steam}/appcache/appinfo.vdf"),
        super::appinfo_file(40),
    );
    (host, steam)
}

#[test]
fn linux_steam_behind_the_home_link_is_scanned_once() {
    let home = "/srv/fake-home";
    let (mut host, steam) = linux_host(home, ".local/share/Steam");
    host.add_link(&format!("{home}/.steam/steam"), &steam);
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.health.issues, []);
    let ten = copy(&report.copies, "10");
    assert_eq!(ten.kind, AppKind::Game);
    assert_eq!(
        ten.install.installation().map(|i| i.dir.as_str()),
        Some(format!("{steam}/steamapps/common/Game Ten").as_str()),
    );
    assert_no_paths_in_subjects(&report);
}

#[test]
fn linux_snap_and_flatpak_steam_are_found() {
    for rel in [
        "snap/steam/common/.local/share/Steam",
        ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    ] {
        let (host, _) = linux_host("/srv/fake-home", rel);
        assert_eq!(ids(&scan(&host, ScanRequest::default())), ["10"], "{rel}");
    }
}

#[test]
fn issues_on_linux_carry_no_paths() {
    let (mut host, steam) = linux_host("/srv/fake-home", ".local/share/Steam");
    host.add_file(
        &format!("{steam}/steamapps/libraryfolders.vdf"),
        br#""libraryfolders" { "1" { "path" "/srv/fake-home/Unplugged" "apps" { "5" "1" } } }"#
            .to_vec(),
    );
    host.add_file(
        &format!("{steam}/steamapps/appmanifest_11.acf"),
        b"{".to_vec(),
    );
    host.deny(&format!("{steam}/userdata"));
    let report = scan(&host, ScanRequest::default());
    assert!(report.health.issues.len() >= 3);
    assert_no_paths_in_subjects(&report);
}

#[test]
fn accounts_past_the_value_limit_are_named_in_the_report() {
    let mut host = windows_host();
    // 1001 and 1002 from the fixtures, plus 38 more: 40 accounts with a
    // folder, 80 values; 32 accounts fit.
    for id in 2_001..2_039 {
        host.add_dir(&format!(r"{STEAM}\userdata\{id}"));
    }
    let report = scan(&host, ScanRequest::default());
    assert_eq!(report.store_user_ids.len(), 64);
    assert_eq!(report.accounts_left_out.len(), 8);
    let kept: std::collections::BTreeSet<&str> = report
        .store_user_ids
        .iter()
        .filter(|u| u.form == UserIdForm::StoreFolder)
        .map(|u| u.value.as_str())
        .collect();
    assert!(kept.contains("1002"), "the most recent account is kept");
    for left in &report.accounts_left_out {
        assert!(
            !kept.contains(left.0.as_str()),
            "an account is kept or left out, not both"
        );
    }
    assert!(
        !format!("{:?}", report.accounts_left_out).contains("20"),
        "Debug hides the ids"
    );
}

#[test]
fn a_broken_manifest_where_listed_is_not_replaced_by_a_leftover() {
    let mut host = windows_host();
    // Library 1 lists app 10, and its manifest of app 10 is broken.
    // Library 0 holds a good leftover manifest of app 10 (not listed).
    host.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "{0}" "apps" {{ "228980" "1" }} }}
               "1" {{ "path" "{1}" "apps" {{ "10" "1" "20" "1" "40" "1" }} }} }}"#,
            STEAM.replace('\\', r"\\"),
            LIBRARY_D.replace('\\', r"\\"),
        ),
    );
    host.add_file(
        &format!(r"{LIBRARY_D}\steamapps\appmanifest_10.acf"),
        b"{ broken".to_vec(),
    );
    let report = scan(&host, ScanRequest::default());
    assert!(
        !ids(&report).contains(&"10"),
        "no copy with the leftover's folder"
    );
    let issues = issue_set(&report);
    assert!(issues.contains(&(
        IssueKind::Malformed,
        "library 1: steamapps/appmanifest_10.acf".to_owned(),
        Some("10".to_owned())
    )));
    assert!(issues.contains(&(
        IssueKind::EntrySkipped,
        "library 0: steamapps/appmanifest_10.acf".to_owned(),
        Some("10".to_owned())
    )));
}

#[test]
fn entry_zero_naming_another_folder_is_left_out_with_its_apps() {
    let mut host = windows_host();
    // Entry "0" names another folder and lists app 555, which has no
    // manifest here. Its list is not ours: no "missing" issue for 555.
    host.add_file(
        &format!(r"{STEAM}\steamapps\libraryfolders.vdf"),
        format!(
            r#""libraryfolders" {{ "0" {{ "path" "F:\\OtherSteam" "apps" {{ "555" "1" "10" "1" }} }}
               "1" {{ "path" "{0}" "apps" {{ "20" "1" "40" "1" }} }} }}"#,
            LIBRARY_D.replace('\\', r"\\"),
        ),
    );
    let report = scan(&host, ScanRequest::default());
    assert!(
        !report
            .health
            .issues
            .iter()
            .any(|i| i.external_id == Some(ExternalId("555".into()))),
        "{:?}",
        report.health.issues
    );
    assert!(!ids(&report).contains(&"555"));
    // Library 0 keeps the registry's spelling: entry "0" did not name it.
    assert_eq!(
        copy(&report.copies, "10")
            .install
            .installation()
            .map(|i| i.library.as_str()),
        Some(STEAM.to_lowercase().as_str())
    );
}
