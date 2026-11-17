//! Hostile and broken files: Steam's files are user-writable, so any of
//! them can be garbage. The provider must never panic, must stay within
//! its limits, and must give what it can with a `degraded` health.

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AppKind, HealthState, HostError, IssueKind, LibraryProvider, ScanReport, ScanRequest,
};
use proptest::prelude::*;

use super::{STEAM, windows_host};
use crate::limits::{MAX_ISSUES, MAX_LIBRARIES, MAX_VDF_DEPTH, SMALL_VDF_MAX_BYTES};
use crate::{SteamProvider, appinfo, vdf_text};

fn scan(host: &FakeHost) -> ScanReport {
    SteamProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
}

fn ids(report: &ScanReport) -> Vec<&str> {
    report
        .copies
        .iter()
        .map(|c| c.external_id.0.as_str())
        .collect()
}

fn has_issue(report: &ScanReport, kind: IssueKind, subject: &str) -> bool {
    report
        .health
        .issues
        .iter()
        .any(|i| i.kind == kind && i.subject.as_deref() == Some(subject))
}

fn put(host: &mut FakeHost, rel: &str, bytes: impl Into<Vec<u8>>) {
    host.add_file(&format!(r"{STEAM}\{rel}"), bytes);
}

#[test]
fn a_broken_library_list_still_gives_the_steam_folder() {
    let mut host = windows_host();
    put(
        &mut host,
        r"steamapps\libraryfolders.vdf",
        b"\"libraryfolders\" { \"0\" {".to_vec(),
    );
    let report = scan(&host);
    assert_eq!(ids(&report), ["10", "228980"]);
    assert!(has_issue(
        &report,
        IssueKind::Malformed,
        "steamapps/libraryfolders.vdf"
    ));
    assert_eq!(report.health.state, HealthState::Degraded);
}

#[test]
fn a_broken_appinfo_leaves_kinds_unknown_and_names_from_manifests() {
    for (bytes, kind) in [
        (b"garbage!".to_vec(), IssueKind::UnknownFormat),
        (
            vec![0x29, 0x44, 0x56, 0x07, 1, 0, 0, 0, 0xFF, 0xFF],
            IssueKind::Malformed,
        ),
    ] {
        let mut host = windows_host();
        put(&mut host, r"appcache\appinfo.vdf", bytes);
        let report = scan(&host);
        assert!(has_issue(&report, kind, "appcache/appinfo.vdf"));
        let ten = report
            .copies
            .iter()
            .find(|c| c.external_id.0 == "10")
            .unwrap();
        assert_eq!(ten.kind, AppKind::Unknown);
        assert_eq!(ten.title.as_deref(), Some("Game Ten"));
    }
}

#[test]
fn a_missing_appinfo_is_an_issue_not_a_failure() {
    let mut host = windows_host();
    host.remove(&format!(r"{STEAM}\appcache\appinfo.vdf"));
    let report = scan(&host);
    assert_eq!(report.copies.len(), 6);
    let issue = report
        .health
        .issues
        .iter()
        .find(|i| i.subject.as_deref() == Some("appcache/appinfo.vdf"))
        .unwrap();
    assert_eq!(issue.cause, Some(HostError::NotFound));
}

#[test]
fn a_file_over_the_limit_is_not_read() {
    let mut host = windows_host();
    let mut big =
        br#""AppState" { "appid" "10" "installdir" "Game Ten" "StateFlags" "4" }"#.to_vec();
    big.resize(SMALL_VDF_MAX_BYTES as usize + 1, b' ');
    put(&mut host, r"steamapps\appmanifest_10.acf", big);
    let report = scan(&host);
    assert!(has_issue(
        &report,
        IssueKind::TooLarge,
        "library 0: steamapps/appmanifest_10.acf"
    ));
    // Library 0 lists app 10, so the leftover in library 1 does not take
    // its place; the issue names the game instead.
    assert!(report.copies.iter().all(|c| c.external_id.0 != "10"));
    let issue = report
        .health
        .issues
        .iter()
        .find(|i| i.kind == IssueKind::TooLarge)
        .unwrap();
    assert_eq!(issue.external_id.as_ref().map(|g| g.0.as_str()), Some("10"));
}

#[test]
fn deep_nesting_in_a_text_file_is_refused() {
    let mut host = windows_host();
    let deep = "\"k\" {".repeat(MAX_VDF_DEPTH * 10);
    put(&mut host, r"config\loginusers.vdf", deep);
    let report = SteamProvider::default().accounts(&host).unwrap();
    let ids: Vec<&str> = report.accounts.iter().map(|a| a.id.0.as_str()).collect();
    assert_eq!(
        ids,
        ["1001", "1002"],
        "accounts from userdata/ are still there"
    );
    assert_eq!(report.health.issues[0].kind, IssueKind::Malformed);
}

#[test]
fn folders_that_refuse_access_are_issues() {
    let mut host = windows_host();
    host.deny(&format!(r"{STEAM}\userdata"));
    host.deny(&format!(r"{STEAM}\appcache\librarycache\10"));
    let report = scan(&host);
    assert_eq!(report.copies.len(), 6);
    let denied: Vec<&str> = report
        .health
        .issues
        .iter()
        .filter(|i| i.cause == Some(HostError::AccessDenied))
        .filter_map(|i| i.subject.as_deref())
        .collect();
    assert_eq!(denied, ["userdata", "appcache/librarycache/10"]);
}

#[test]
fn too_many_libraries_are_cut_at_the_limit() {
    let mut host = windows_host();
    let mut text = String::from("\"libraryfolders\" {");
    for i in 0..1000 {
        text.push_str(&format!(
            r#" "{i}" {{ "path" "X:\\lib{i}" "apps" {{ "{}" "1" }} }}"#,
            100_000 + i
        ));
    }
    text.push('}');
    put(&mut host, r"steamapps\libraryfolders.vdf", text);
    let report = scan(&host);
    // 63 missing libraries (the Steam folder is the 64th), one app each,
    // plus the two installed in the Steam folder.
    assert_eq!(report.copies.len(), MAX_LIBRARIES - 1 + 2);
    assert!(has_issue(
        &report,
        IssueKind::TooLarge,
        "steamapps/libraryfolders.vdf"
    ));
}

#[test]
fn the_issue_list_is_capped_and_counts_the_rest() {
    let mut host = windows_host();
    for i in 0..(MAX_ISSUES + 50) {
        put(
            &mut host,
            &format!(r"steamapps\appmanifest_{}.acf", 1_000 + i),
            b"{".to_vec(),
        );
    }
    let report = scan(&host);
    assert_eq!(report.health.issues.len(), MAX_ISSUES + 1);
    let last = report.health.issues.last().unwrap();
    assert_eq!(last.kind, IssueKind::EntrySkipped);
    assert!(last.subject.as_deref().unwrap().ends_with("more issues"));
}

#[test]
fn odd_names_in_folders_are_ignored() {
    let mut host = windows_host();
    host.add_dir(&format!(r"{STEAM}\userdata\99999999999"));
    host.add_dir(&format!(r"{STEAM}\appcache\librarycache\not-an-id"));
    put(&mut host, r"steamapps\appmanifest_.acf", b"".to_vec());
    put(&mut host, r"steamapps\appmanifest_abc.acf", b"".to_vec());
    host.add_dir(&format!(r"{STEAM}\steamapps\appmanifest_5.acf"));
    let report = scan(&host);
    assert_eq!(report.copies.len(), 6);
    assert_eq!(report.accounts.len(), 3);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn the_text_parser_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = vdf_text::parse(&bytes);
    }

    #[test]
    fn the_text_parser_never_panics_on_vdf_like_text(
        text in "[\"{} a-z0-9\\\\\n/\\[\\]$]{0,300}"
    ) {
        let _ = vdf_text::parse(text.as_bytes());
    }

    #[test]
    fn the_appinfo_parser_never_panics(bytes in proptest::collection::vec(any::<u8>(), 0..512)) {
        let _ = appinfo::parse(&bytes);
    }

    #[test]
    fn a_scan_with_garbage_files_never_fails(
        folders in proptest::collection::vec(any::<u8>(), 0..256),
        manifest in "[\"{} a-zA-Z0-9\\\\]{0,200}",
        users in proptest::collection::vec(any::<u8>(), 0..256),
    ) {
        let mut host = windows_host();
        put(&mut host, r"steamapps\libraryfolders.vdf", folders);
        put(&mut host, r"steamapps\appmanifest_10.acf", manifest);
        put(&mut host, r"config\loginusers.vdf", users);
        let report = SteamProvider::default().scan(&host, &ScanRequest::default());
        prop_assert!(report.is_ok());
    }
}
