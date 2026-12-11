//! Which appinfo files a scan reads, on the fake Steam of `crate::tests`.

use asobia_api::fake_host::FakeHost;
use asobia_api::{AppKind, CopyRecord, HostOs, LibraryProvider, ScanReport, ScanRequest};

use super::*;
use crate::SteamProvider;
use crate::appinfo::writer::{app, file, shard_name, shard_of};
use crate::tests::{STEAM, appinfo_records, windows_host, windows_host_with_shards};

fn scan(host: &FakeHost) -> ScanReport {
    SteamProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
}

fn copy<'r>(report: &'r ScanReport, id: &str) -> &'r CopyRecord {
    report
        .copies
        .iter()
        .find(|c| c.external_id.0 == id)
        .unwrap()
}

/// The appinfo issues of a report, as (kind, subject).
fn appinfo_issues(report: &ScanReport) -> Vec<(IssueKind, String)> {
    report
        .health
        .issues
        .iter()
        .filter_map(|i| Some((i.kind, i.subject.clone()?)))
        .filter(|(_, s)| s.starts_with("appcache/appinfo"))
        .collect()
}

/// The fake path of a shard file.
fn shard_path(index: u32) -> String {
    format!(r"{STEAM}\appcache\appinfo\{}", shard_name(index))
}

fn shard_subject(index: u32) -> String {
    format!("appcache/appinfo/{}", shard_name(index))
}

/// The bytes of a shard file of the fake Steam.
fn shard_bytes(host: &FakeHost, index: u32) -> Vec<u8> {
    host.read_file(&HostPath::new(shard_path(index)), u64::MAX)
        .unwrap()
}

#[test]
fn shards_give_the_same_scan_as_the_single_file() {
    let single = scan(&windows_host());
    let sharded = scan(&windows_host_with_shards());
    assert_eq!(sharded.copies, single.copies);
    assert_eq!(sharded.health, single.health);
    assert!(appinfo_issues(&sharded).is_empty());
    // And something was really read from them.
    assert_eq!(copy(&sharded, "10").kind, AppKind::Game);
    assert_eq!(copy(&sharded, "10").cloud.store_cloud, Some(true));
    // The store's art comes out of the shards (v42) as out of the single file.
    let art = copy(&sharded, "10").store_art.clone().unwrap();
    assert_eq!(
        art.cover.as_deref(),
        Some("0123456789abcdef0123456789abcdef01234567/library_600x900.jpg")
    );
    assert_eq!(art.logo.as_deref(), Some("logo.png"));
    assert_eq!(
        art.logo_position,
        Some(asobia_api::LogoPosition {
            pin: asobia_api::LogoPin::CenterCenter,
            width_pct: Some(45),
            height_pct: Some(60),
        }),
        "a percent as text (rounded half away from zero) and as a number"
    );
    assert_eq!(
        copy(&sharded, "20").store_art,
        None,
        "an app without art has none"
    );
}

#[test]
fn the_old_file_wins_over_shards() {
    // Steam half way through converting, or an older client after a
    // newer one: the old file is the one to trust.
    let mut host = windows_host_with_shards();
    let old = file(41, &[app(228_980, "Old Name", "Game")]);
    host.add_file(&format!(r"{STEAM}\appcache\appinfo.vdf"), old);
    let report = scan(&host);
    let redist = copy(&report, "228980");
    assert_eq!(
        redist.kind,
        AppKind::Game,
        "the old file's kind, not the shards'"
    );
    assert_eq!(
        copy(&report, "10").kind,
        AppKind::Unknown,
        "nothing taken from the shards"
    );
    assert!(appinfo_issues(&report).is_empty());
}

#[test]
fn an_old_file_that_cannot_be_read_does_not_fall_back_to_shards() {
    let mut host = windows_host_with_shards();
    host.deny(&format!(r"{STEAM}\appcache\appinfo.vdf"));
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(IssueKind::Unreadable, APPINFO_FILE.to_owned())]
    );
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
}

#[test]
fn the_old_file_is_read_whatever_the_folder_holds() {
    // An empty folder, and a folder of other files only.
    for extra in [&[][..], &["appinfo_1.vdf", "appinfo.vdf", "notes.txt"][..]] {
        let mut host = windows_host();
        host.add_dir(&format!(r"{STEAM}\appcache\appinfo"));
        for name in extra {
            host.add_file(&format!(r"{STEAM}\appcache\appinfo\{name}"), b"x".to_vec());
        }
        let report = scan(&host);
        assert_eq!(copy(&report, "10").kind, AppKind::Game);
        assert!(appinfo_issues(&report).is_empty(), "{extra:?}");
    }
}

#[test]
fn neither_shards_nor_the_old_file_is_one_issue() {
    let mut host = windows_host();
    host.remove(&format!(r"{STEAM}\appcache\appinfo.vdf"));
    host.add_dir(&format!(r"{STEAM}\appcache\appinfo"));
    let report = scan(&host);
    let issues = appinfo_issues(&report);
    assert_eq!(issues, [(IssueKind::Unreadable, APPINFO_FILE.to_owned())]);
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
}

#[test]
fn stray_files_beside_the_shards_are_ignored() {
    let mut host = windows_host_with_shards();
    for name in [
        "appinfo_1.vdf",
        "appinfo_100.vdf",
        "appinfo_0g.vdf",
        "appinfo_+a.vdf",
        "appinfo_00.vdf.tmp",
        "appinfo_00.vdf~",
        "appinfo_ä0.vdf",
        "desktop.ini",
    ] {
        host.add_file(
            &format!(r"{STEAM}\appcache\appinfo\{name}"),
            b"junk".to_vec(),
        );
    }
    host.add_dir(&format!(r"{STEAM}\appcache\appinfo\old"));
    let report = scan(&host);
    assert!(appinfo_issues(&report).is_empty());
    assert_eq!(report.copies, scan(&windows_host_with_shards()).copies);
}

#[test]
fn shard_names_in_upper_case_are_read() {
    let mut host = windows_host_with_shards();
    let index = shard_of(10);
    let bytes = shard_bytes(&host, index);
    host.remove(&shard_path(index));
    let upper = shard_name(index).to_ascii_uppercase();
    host.add_file(&format!(r"{STEAM}\appcache\appinfo\{upper}"), bytes);
    let report = scan(&host);
    assert_eq!(copy(&report, "10").kind, AppKind::Game);
    assert!(appinfo_issues(&report).is_empty());
}

#[test]
fn missing_shards_are_one_issue_and_the_others_still_count() {
    let mut host = windows_host_with_shards();
    for appid in [10, 40] {
        host.remove(&shard_path(shard_of(appid)));
    }
    host.remove(&shard_path(0));
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(
            IssueKind::Missing,
            "appcache/appinfo: 3 of 256 shards".into()
        )]
    );
    let ten = copy(&report, "10");
    assert_eq!(ten.kind, AppKind::Unknown);
    assert_eq!(ten.title.as_deref(), Some("Game Ten"), "from the manifest");
    assert_eq!(copy(&report, "228980").kind, AppKind::Tool);
}

#[test]
fn a_shard_with_a_bad_checksum_is_skipped_alone() {
    let mut host = windows_host_with_shards();
    let index = shard_of(10);
    let mut bytes = shard_bytes(&host, index);
    bytes[HEADER_INDEX_START] ^= 0x01;
    host.add_file(&shard_path(index), bytes);
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(IssueKind::Malformed, shard_subject(index))]
    );
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
    assert_eq!(copy(&report, "228980").kind, AppKind::Tool);
}

/// The first byte of a shard's index (after the 44-byte header).
const HEADER_INDEX_START: usize = 44;

#[test]
fn a_cut_off_shard_is_skipped_alone() {
    let mut host = windows_host_with_shards();
    let index = shard_of(228_980);
    let bytes = shard_bytes(&host, index);
    host.add_file(&shard_path(index), bytes[..bytes.len() - 3].to_vec());
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(IssueKind::Malformed, shard_subject(index))]
    );
    assert_eq!(copy(&report, "228980").kind, AppKind::Unknown);
    assert_eq!(copy(&report, "10").kind, AppKind::Game);
}

#[test]
fn a_broken_record_in_a_shard_is_an_issue() {
    let mut host = windows_host_with_shards();
    let index = shard_of(10);
    let mut bytes = shard_bytes(&host, index);
    // App 10 is the only app of its shard, so its data entry starts the
    // data, which ends the file: break its first type byte, right after
    // its sha1. The data has no checksum, so only the record breaks.
    let data_at = bytes.len() - data_len(&bytes);
    bytes[data_at + 20] = 0x42;
    host.add_file(&shard_path(index), bytes);
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(IssueKind::Malformed, shard_subject(index))]
    );
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
}

/// The data size field of a shard header.
fn data_len(shard: &[u8]) -> usize {
    u32::from_le_bytes(shard[32..36].try_into().unwrap()) as usize
}

#[test]
fn a_newer_format_in_every_shard_is_one_clear_issue() {
    let mut host = windows_host_with_shards();
    for index in 0..256 {
        let mut bytes = shard_bytes(&host, index);
        bytes[0] = 0x2B; // version 43
        host.add_file(&shard_path(index), bytes);
    }
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(
            IssueKind::UnknownFormat,
            "appcache/appinfo/appinfo_00.vdf and 255 more shards".into()
        )]
    );
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
    assert_eq!(copy(&report, "10").title.as_deref(), Some("Game Ten"));
}

#[test]
fn a_shard_name_on_a_folder_or_a_link_is_skipped() {
    let mut host = windows_host_with_shards();
    host.remove(&shard_path(shard_of(10)));
    host.add_dir(&shard_path(shard_of(10)));
    host.remove(&shard_path(shard_of(40)));
    host.add_link(&shard_path(shard_of(40)), &shard_path(0));
    let report = scan(&host);
    let mut issues = appinfo_issues(&report);
    issues.sort_by(|a, b| a.1.cmp(&b.1));
    let mut expected = vec![
        (IssueKind::EntrySkipped, shard_subject(shard_of(10))),
        (IssueKind::EntrySkipped, shard_subject(shard_of(40))),
    ];
    expected.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(issues, expected, "skipped, not also counted as missing");
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
}

#[test]
fn an_unreadable_shard_is_skipped_alone() {
    let mut host = windows_host_with_shards();
    host.deny(&shard_path(shard_of(10)));
    let report = scan(&host);
    let issue = report
        .health
        .issues
        .iter()
        .find(|i| i.subject.as_deref() == Some(shard_subject(shard_of(10)).as_str()))
        .unwrap();
    assert_eq!(issue.kind, IssueKind::Unreadable);
    assert_eq!(issue.cause, Some(HostError::AccessDenied));
    assert_eq!(copy(&report, "228980").kind, AppKind::Tool);
}

#[test]
fn a_shard_folder_that_cannot_be_listed() {
    // With the old file there, the folder is not even looked at.
    let mut host = windows_host();
    host.deny(&format!(r"{STEAM}\appcache\appinfo"));
    let report = scan(&host);
    assert!(appinfo_issues(&report).is_empty());
    assert_eq!(copy(&report, "10").kind, AppKind::Game);
    // Without it, the folder's issue is the only one.
    host.remove(&format!(r"{STEAM}\appcache\appinfo.vdf"));
    let report = scan(&host);
    assert_eq!(
        appinfo_issues(&report),
        [(IssueKind::Unreadable, SHARD_DIR.to_owned())]
    );
    assert_eq!(copy(&report, "10").kind, AppKind::Unknown);
}

#[test]
fn two_spellings_of_one_shard_on_a_case_sensitive_disk() {
    let steam = "/srv/steam";
    let mut host = FakeHost::new(HostOs::Linux);
    let a = file(41, &[]); // the bytes do not matter for the listing
    host.add_file(
        &format!("{steam}/appcache/appinfo/appinfo_0a.vdf"),
        a.clone(),
    );
    host.add_file(&format!("{steam}/appcache/appinfo/appinfo_0A.vdf"), a);
    let mut issues = Issues::default();
    let found = list_shards(&host, &HostPath::new(steam), &mut issues).unwrap();
    // Sorted by name, upper case first: the same one wins every time.
    assert_eq!(
        found.files.get(&10).map(String::as_str),
        Some("appinfo_0A.vdf")
    );
    let issues = issues.into_vec();
    assert_eq!(issues.len(), 1);
    assert_eq!(issues[0].kind, IssueKind::EntrySkipped);
    assert_eq!(
        issues[0].subject.as_deref(),
        Some("appcache/appinfo/appinfo_0a.vdf")
    );
}

#[test]
fn a_shard_over_its_own_limit_is_skipped_alone() {
    let host = windows_host_with_shards();
    let steam = HostPath::new(STEAM);
    let mut issues = Issues::default();
    let shards = list_shards(&host, &steam, &mut issues).unwrap();
    let size = |appid: u32| shard_bytes(&host, shard_of(appid)).len() as u64;
    let limits = ShardLimits {
        per_shard: size(10) - 1,
        total: u64::MAX,
    };
    let apps = read_shards(&host, &steam, &shards, limits, &mut issues);
    for record in appinfo_records() {
        let fits = size(record.appid) <= limits.per_shard;
        assert_eq!(
            apps.contains_key(&record.appid),
            fits,
            "app {}",
            record.appid
        );
    }
    assert!(apps.len() > 1, "the test must keep some shards");
    let issues = issues.into_vec();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::TooLarge);
    assert_eq!(issues[0].cause, Some(HostError::TooLarge));
}

#[test]
fn the_total_limit_stops_reading_with_one_issue() {
    let host = windows_host_with_shards();
    let steam = HostPath::new(STEAM);
    let mut issues = Issues::default();
    let shards = list_shards(&host, &steam, &mut issues).unwrap();
    // Enough for the shards up to the one of app 10. App 228980 is in a
    // later shard (151 against 144).
    let last = shard_of(10);
    assert!(shard_of(228_980) > last);
    let total = (0..=last).map(|i| shard_bytes(&host, i).len() as u64).sum();
    let limits = ShardLimits {
        per_shard: u64::MAX,
        total,
    };
    let apps = read_shards(&host, &steam, &shards, limits, &mut issues);
    assert!(apps.contains_key(&10));
    assert!(!apps.contains_key(&228_980));
    assert!(apps.keys().all(|&appid| shard_of(appid) <= last));
    let issues = issues.into_vec();
    assert_eq!(issues.len(), 1, "{issues:?}");
    assert_eq!(issues[0].kind, IssueKind::TooLarge);
    assert_eq!(issues[0].subject.as_deref(), Some(SHARD_DIR));
}

#[test]
fn shard_names() {
    for (name, index) in [
        ("appinfo_00.vdf", Some(0)),
        ("appinfo_ff.vdf", Some(255)),
        ("APPINFO_FF.VDF", Some(255)),
        ("appinfo_0A.vdf", Some(10)),
        ("appinfo_0.vdf", None),
        ("appinfo_100.vdf", None),
        ("appinfo_+f.vdf", None),
        ("appinfo_-1.vdf", None),
        ("appinfo_ 1.vdf", None),
        ("appinfo_0g.vdf", None),
        ("appinfo_00.vdf.tmp", None),
        ("appinfo.vdf", None),
        ("appinfo_ä.vdf", None),
        ("", None),
    ] {
        assert_eq!(shard_index(name), index, "{name:?}");
    }
}
