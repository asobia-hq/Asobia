//! The new launcher (v2) on a fake computer. Every id, title and folder is
//! made up.
//!
//! | What | Where |
//! |---|---|
//! | the new launcher's data | `C:\Profiles\u\Local\com.epicgames.eglv2` |
//! | game `ThingApp` (same ids as the v1 fixture) | `D:\Games\Thing` |
//! | game `OtherApp` | `D:\Games\OtherFolder` |
//! | the new launcher's program | `C:\Profiles\u\Local\Epic Games\Launcher\EpicGamesLauncher.exe` |

use asobia_api::fake_host::FakeHost;
use asobia_api::{
    AppKind, AssetKind, ExternalId, HealthState, HostError, HostOs, HostPath, InstallState,
    IssueKind, KnownDir, LaunchStep, LibraryProvider, Permission, ProviderError, ScanReport,
    ScanRequest,
};
use serde_json::{Value, json};

use super::{LAUNCHER, windows_host};
use crate::sha1::sha1_hex;
use crate::{EpicConfig, EpicProvider};

const LOCAL: &str = r"C:\Profiles\u\Local";
const V2: &str = r"C:\Profiles\u\Local\com.epicgames.eglv2";
const V2_LAUNCHER: &str = r"C:\Profiles\u\Local\Epic Games\Launcher\EpicGamesLauncher.exe";
const NS: &str = "0123456789abcdef0123456789abcdef";
const THING_ITEM: &str = "fedcba9876543210fedcba9876543210";
const OTHER_ITEM: &str = "33333333333333333333333333333333";
const THING_INSTALL: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA1";
const OTHER_INSTALL: &str = "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA2";
const COVER_MD5: &str = "0123456789abcdef0123456789abcdef";
const HERO_URL: &str = "https://cdn1.epicgames.com/thing/wide.jpg";

fn header() -> Value {
    header_of(2)
}

fn header_of(entries: u64) -> Value {
    json!({"version": 1, "writtenAt": "2026-12-01T00:00:00Z", "entries": entries})
}

fn line(install: &str, app: &str, item: &str, dir: &str) -> Value {
    json!({
        "installationId": install,
        "complete": true,
        "dir": dir,
        "platform": "Windows",
        "namespace": NS,
        "itemId": item,
        "artifactId": app,
        "version": "1.0.0",
        "launchExecutable": "Thing.exe",
        "launchCommand": "",
        "tags": [],
        "sidecar": {"revision": 1},
        "writtenAt": "2026-12-01T00:00:00Z"
    })
}

fn thing() -> Value {
    line(THING_INSTALL, "ThingApp", THING_ITEM, r"D:\Games\Thing")
}

fn other() -> Value {
    line(
        OTHER_INSTALL,
        "OtherApp",
        OTHER_ITEM,
        r"D:\Games\OtherFolder",
    )
}

/// The text of an install list: one JSON value per line, each ending in a
/// line break.
fn list(lines: &[Value]) -> String {
    lines.iter().map(|l| format!("{l}\n")).collect()
}

fn catalog(items: &[(&str, Value)]) -> String {
    let items: serde_json::Map<String, Value> = items
        .iter()
        .map(|(id, item)| {
            (
                (*id).to_owned(),
                json!({"cachedAt": 1, "expiresAt": 2, "item": item}),
            )
        })
        .collect();
    json!({"schemaVersion": 1, "locale": "en-US", "items": items}).to_string()
}

fn thing_item() -> Value {
    json!({
        "id": THING_ITEM, "namespace": NS, "title": "Thing: The Game",
        "categories": [{"path": "games"}, {"path": "applications"}],
        "mainGameItem": null,
        "keyImages": [
            {"type": "DieselGameBoxTall", "url": "https://cdn1.epicgames.com/thing/tall.jpg",
             "md5": COVER_MD5, "width": 1200, "height": 1600},
            {"type": "DieselGameBox", "url": HERO_URL, "md5": "ffffffffffffffffffffffffffffffff"}
        ]
    })
}

fn other_item() -> Value {
    json!({"id": OTHER_ITEM, "namespace": NS, "title": "Other Game",
           "categories": [{"path": "games"}], "mainGameItem": null, "keyImages": []})
}

/// The fake computer with only the new launcher: two games, the catalog,
/// the launcher's program, and what must never be read beside the list.
fn v2_host() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profiles\u");
    host.set_known_dir(KnownDir::LocalAppData, LOCAL);
    host.set_known_dir(KnownDir::ProgramFilesX86, r"C:\Program Files (x86)");
    host.set_known_dir(KnownDir::ProgramFiles, r"C:\Program Files");
    host.set_known_dir(KnownDir::ProgramData, r"C:\ProgramData");
    host.add_file(
        &format!(r"{V2}\installations.jsonl"),
        list(&[header(), thing(), other()]),
    );
    host.add_file(
        &format!(r"{V2}\cache\prod\catalog-cache.json"),
        catalog(&[(THING_ITEM, thing_item()), (OTHER_ITEM, other_item())]),
    );
    host.add_file(&format!(r"{V2}\auth\token.json"), b"secret".to_vec());
    host.add_file(&format!(r"{V2}\device.json"), b"secret".to_vec());
    host.add_dir(r"D:\Games\Thing");
    host.add_dir(r"D:\Games\OtherFolder");
    host.add_file(V2_LAUNCHER, b"MZ".to_vec());
    host
}

fn set_list(host: &mut FakeHost, text: impl Into<Vec<u8>>) {
    host.add_file(&format!(r"{V2}\installations.jsonl"), text);
}

fn scan(host: &FakeHost) -> ScanReport {
    EpicProvider::default()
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

fn copy<'r>(report: &'r ScanReport, id: &str) -> &'r asobia_api::CopyRecord {
    report
        .copies
        .iter()
        .find(|c| c.external_id.0 == id)
        .unwrap_or_else(|| panic!("no copy {id}"))
}

fn has_issue(report: &ScanReport, kind: IssueKind, subject: &str) -> bool {
    report
        .health
        .issues
        .iter()
        .any(|i| i.kind == kind && i.subject.as_deref().is_some_and(|s| s.starts_with(subject)))
}

#[test]
fn two_games_of_the_new_launcher_are_read() {
    let report = scan(&v2_host());
    assert_eq!(report.health.state, HealthState::Ok, "{:?}", report.health);
    assert!(!report.incomplete);
    assert_eq!(ids(&report), ["OtherApp", "ThingApp"]);
    let game = copy(&report, "ThingApp");
    assert_eq!(game.kind, AppKind::Game);
    assert_eq!(game.title.as_deref(), Some("Thing: The Game"));
    let InstallState::Installed(installation) = &game.install else {
        panic!("installed: {:?}", game.install);
    };
    assert_eq!(installation.dir.as_str(), r"D:\Games\Thing");
    assert_eq!(installation.build.as_deref(), Some("1.0.0"));
    assert_eq!(
        game.save_roots.base.as_ref().map(HostPath::as_str),
        Some(r"D:\Games\Thing")
    );
    let page = game.store_page.as_ref().unwrap();
    assert_eq!(page.namespace, NS);
    assert_eq!(page.item_id.as_deref(), Some(THING_ITEM));
    assert_eq!(page.app_name.as_deref(), Some("ThingApp"));
    let kinds: Vec<AssetKind> = game.remote_assets.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [AssetKind::Cover, AssetKind::Hero]);
    assert_eq!(
        copy(&report, "OtherApp").title.as_deref(),
        Some("Other Game")
    );
}

#[test]
fn only_a_header_is_no_games_and_a_complete_scan() {
    let mut host = v2_host();
    set_list(&mut host, list(&[header_of(0)]));
    let report = scan(&host);
    assert!(report.copies.is_empty());
    assert!(!report.incomplete);
    assert_eq!(report.health.state, HealthState::Ok);
}

#[test]
fn fewer_installs_than_the_header_promises_is_a_doubt() {
    // A read that ended right after the header: no game may be taken as gone.
    let mut host = v2_host();
    set_list(&mut host, list(&[header_of(2)]));
    let report = scan(&host);
    assert!(report.copies.is_empty());
    assert!(report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::Missing,
        "installations.jsonl"
    ));
    set_list(&mut host, list(&[header_of(2), thing()]));
    assert!(scan(&host).incomplete);
    // More lines than promised (changes appended) are fine.
    set_list(&mut host, list(&[header_of(1), thing(), other()]));
    assert!(!scan(&host).incomplete);
}

#[test]
fn a_line_with_a_key_twice_is_refused_and_a_doubt() {
    // Two `deleted` keys: "the last one wins" would remove a game in a complete scan.
    let mut host = v2_host();
    let twice = format!(r#"{{"installationId":"{OTHER_INSTALL}","deleted":false,"deleted":true}}"#);
    let mut text = list(&[header_of(3), thing(), other()]);
    text.push_str(&twice);
    text.push('\n');
    set_list(&mut host, text);
    let report = scan(&host);
    assert_eq!(
        ids(&report),
        ["OtherApp", "ThingApp"],
        "the earlier line stands"
    );
    assert!(report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::Malformed,
        "installations.jsonl line 4"
    ));
    // A key twice deeper in a line counts too.
    let nested = other()
        .to_string()
        .replace(r#""revision":1"#, r#""revision":1,"revision":2"#);
    assert!(nested.contains(r#""revision":2"#));
    set_list(&mut host, format!("{}\n{}\n{nested}\n", header(), thing()));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(report.incomplete);
}

#[test]
fn a_line_that_cannot_be_an_install_here_is_a_doubt() {
    let edits: [fn(&mut Value); 6] = [
        |v| v["artifactId"] = json!("a%3Ab"),
        |v| v["itemId"] = json!("a b"),
        |v| v["namespace"] = json!(""),
        |v| v["installationId"] = json!("../x"),
        |v| v["installationId"] = json!(7),
        |v| v["dir"] = json!(r"\\attacker\share\Game"),
    ];
    for edit in edits {
        let mut host = v2_host();
        let mut line = other();
        edit(&mut line);
        set_list(&mut host, list(&[header(), thing(), line.clone()]));
        let report = scan(&host);
        assert_eq!(ids(&report), ["ThingApp"], "{line}");
        assert!(report.incomplete, "{line}");
    }
}

#[test]
fn more_installs_than_the_limit_are_cut_and_a_doubt() {
    let mut host = v2_host();
    let max = crate::limits::MAX_V2_INSTALLS;
    let mut text = format!("{}\n", header_of(max as u64 + 1));
    for n in 0..=max {
        let install = line(
            &format!("C{n:031}"),
            &format!("Many{n}"),
            OTHER_ITEM,
            r"D:\Games\OtherFolder",
        );
        text.push_str(&install.to_string());
        text.push('\n');
    }
    set_list(&mut host, text);
    let report = scan(&host);
    assert!(report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::TooLarge,
        "installations.jsonl"
    ));
    // All `AppName`s are distinct: exactly the limit, not one more.
    assert_eq!(report.copies.len(), max);
}

#[test]
fn a_later_line_of_one_install_replaces_an_earlier_one() {
    let mut host = v2_host();
    host.add_dir(r"D:\Games\Moved");
    let mut moved = thing();
    moved["dir"] = json!(r"D:\Games\Moved");
    set_list(&mut host, list(&[header(), thing(), other(), moved]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["OtherApp", "ThingApp"]);
    let InstallState::Installed(installation) = &copy(&report, "ThingApp").install else {
        panic!("installed");
    };
    assert_eq!(installation.dir.as_str(), r"D:\Games\Moved");
}

#[test]
fn a_tombstone_removes_the_install() {
    let mut host = v2_host();
    let gone = json!({"installationId": OTHER_INSTALL, "deleted": true});
    set_list(&mut host, list(&[header(), thing(), other(), gone]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(!report.incomplete, "a removal is a fact, not a doubt");
}

#[test]
fn an_unfinished_or_updating_install_is_incomplete() {
    let edits: [fn(&mut Value); 2] = [
        |v| v["complete"] = json!(false),
        |v| v["pendingVersion"] = json!("1.1.0"),
    ];
    for edit in edits {
        let mut host = v2_host();
        let mut line = thing();
        edit(&mut line);
        set_list(&mut host, list(&[header(), line]));
        let report = scan(&host);
        let game = copy(&report, "ThingApp");
        assert!(
            matches!(game.install, InstallState::Incomplete(_)),
            "{:?}",
            game.install
        );
        assert_eq!(
            EpicProvider::default().launch_plan(&host, game),
            Err(ProviderError::NotLaunchable)
        );
    }
    // `pendingVersion: null` is no update.
    let mut host = v2_host();
    let mut line = thing();
    line["pendingVersion"] = Value::Null;
    set_list(&mut host, list(&[header(), line]));
    assert!(matches!(
        copy(&scan(&host), "ThingApp").install,
        InstallState::Installed(_)
    ));
}

#[test]
fn an_add_on_install_is_no_card_and_names_its_game() {
    let mut host = v2_host();
    let mut addon = line(
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA3",
        "ThingDlc",
        "11111111111111111111111111111111",
        r"D:\Games\Thing",
    );
    addon["parentInstallationId"] = json!(THING_INSTALL);
    set_list(&mut host, list(&[header(), thing(), addon]));
    let report = scan(&host);
    let dlc = copy(&report, "ThingDlc");
    assert_eq!(dlc.kind, AppKind::Dlc);
    assert!(!dlc.kind.is_playable());
    assert_eq!(dlc.flags.parent, Some(ExternalId("ThingApp".into())));
    assert!(dlc.remote_assets.is_empty() && dlc.local_assets.is_empty());
    assert_eq!(dlc.store_page, None);
}

#[test]
fn an_install_for_another_system_is_left_out_on_windows() {
    let mut host = v2_host();
    let mut mac = other();
    mac["platform"] = json!("Mac");
    let mut windows = thing();
    windows["platform"] = json!("windows");
    set_list(&mut host, list(&[header(), windows, mac]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert_eq!(report.health.state, HealthState::Ok);
}

#[test]
fn a_line_cut_short_makes_the_scan_incomplete_and_keeps_the_rest() {
    let mut host = v2_host();
    let mut text = list(&[header(), thing()]);
    text.push_str(&other().to_string()[..40]);
    set_list(&mut host, text);
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::Malformed,
        "installations.jsonl line 3"
    ));
}

#[test]
fn a_list_that_is_no_list_fails_the_scan_and_never_falls_back_to_the_old_data() {
    let mut host = v2_host();
    // The old launcher's data is there too: it must not stand in.
    host.add_file(
        r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests\A1B2C3D4.item",
        include_str!("../../tests/fixtures/A1B2C3D4.item"),
    );
    for garbage in [
        &b"not json at all\n\x00\xff"[..],
        b"",
        b"\n\n",
        b"[1,2]\n7\n",
    ] {
        set_list(&mut host, garbage.to_vec());
        assert_eq!(
            EpicProvider::default().scan(&host, &ScanRequest::default()),
            Err(ProviderError::Host {
                cause: HostError::Io
            }),
            "{garbage:?}"
        );
        assert!(EpicProvider::default().list_installed(&host).is_err());
    }
}

#[test]
fn the_list_is_the_only_truth_and_its_prev_is_never_read() {
    let prev = format!(r"{V2}\installations.jsonl.prev");
    let main = format!(r"{V2}\installations.jsonl");
    let failed = |host: &FakeHost| EpicProvider::default().scan(host, &ScanRequest::default());
    // The list garbage, the one before it good: a failure, not the `.prev`.
    let mut host = v2_host();
    host.add_file(&prev, list(&[header(), thing(), other()]));
    set_list(&mut host, b"{{{".to_vec());
    assert_eq!(
        failed(&host),
        Err(ProviderError::Host {
            cause: HostError::Io
        })
    );
    // The list gone (a rewrite caught halfway), its `.prev` there: the new
    // launcher still counts as here, and the scan fails, never "no games".
    host.remove(&main);
    assert!(EpicProvider::default().is_present(&host));
    assert_eq!(
        failed(&host),
        Err(ProviderError::Host {
            cause: HostError::NotFound
        })
    );
    // A good list: read, and complete.
    set_list(&mut host, list(&[header(), thing(), other()]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["OtherApp", "ThingApp"]);
    assert!(!report.incomplete);
}

#[test]
fn anything_at_the_lists_name_means_the_new_launcher_and_only_a_file_is_read() {
    // The old launcher's manifests left beside: they must never make a
    // complete scan that would remove the new launcher's games.
    let mut host = v2_host();
    host.add_file(
        r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests\A1B2C3D4.item",
        include_str!("../../tests/fixtures/A1B2C3D4.item"),
    );
    let main = format!(r"{V2}\installations.jsonl");
    host.remove(&main);
    host.add_dir(&main);
    assert!(EpicProvider::default().is_present(&host));
    assert_eq!(
        EpicProvider::default().scan(&host, &ScanRequest::default()),
        Err(ProviderError::Host {
            cause: HostError::InvalidPath
        })
    );
    assert!(EpicProvider::default().list_installed(&host).is_err());
    // A link there: the fake follows it, the real host refuses it
    // (`invalid_path`); either way the old manifests are not read.
    host.remove(&main);
    host.add_link(&main, &format!(r"{V2}\device.json"));
    let read = EpicProvider::default().scan(&host, &ScanRequest::default());
    assert!(read.is_err(), "{read:?}");
}

#[test]
fn hostile_folders_and_ids_are_refused() {
    let mut host = v2_host();
    let mut lines = vec![header(), thing()];
    for (n, dir) in [
        r"Games\Relative",
        r"\\attacker\share\Game",
        r"D:\Games\..\..\Windows",
        r"D:\",
        r"C:\Profiles\u",
    ]
    .into_iter()
    .enumerate()
    {
        lines.push(line(
            &format!("BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB{n}"),
            &format!("Bad{n}"),
            OTHER_ITEM,
            dir,
        ));
    }
    let mut bad_id = other();
    bad_id["artifactId"] = json!("a%3Ab");
    lines.push(bad_id);
    let mut bad_install = other();
    bad_install["installationId"] = json!("../x");
    lines.push(bad_install);
    set_list(&mut host, list(&lines));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    let refused = report
        .health
        .issues
        .iter()
        .filter(|i| i.kind == IssueKind::RefusedPath)
        .count();
    assert_eq!(refused, 5, "{:?}", report.health.issues);
    assert!(has_issue(
        &report,
        IssueKind::EntrySkipped,
        "installations.jsonl"
    ));
    assert!(report.incomplete, "a skipped install is a doubt");
    for issue in &report.health.issues {
        let subject = issue.subject.as_deref().unwrap_or("");
        assert!(
            !subject.contains(':') && !subject.contains('\\'),
            "{subject}"
        );
    }
}

#[test]
fn a_line_without_a_required_field_is_an_issue_and_a_doubt() {
    for field in ["dir", "artifactId", "itemId", "namespace"] {
        let mut host = v2_host();
        let mut line = other();
        line.as_object_mut().unwrap().remove(field);
        set_list(&mut host, list(&[header(), thing(), line]));
        let report = scan(&host);
        assert_eq!(ids(&report), ["ThingApp"], "{field}");
        assert!(report.incomplete, "{field}");
        assert!(has_issue(
            &report,
            IssueKind::Malformed,
            "installations.jsonl"
        ));
    }
}

#[test]
fn an_overlong_line_is_too_large_and_a_doubt() {
    let mut host = v2_host();
    let mut long = other();
    long["padding"] = json!("x".repeat(crate::limits::MAX_V2_LINE_BYTES));
    set_list(&mut host, list(&[header(), thing(), long]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::TooLarge,
        "installations.jsonl line 3"
    ));
}

#[test]
fn unknown_keys_are_ignored_and_another_header_version_is_read_with_an_issue() {
    let mut host = v2_host();
    let mut extra = thing();
    extra["somethingNew"] = json!({"deep": [1, 2, {"x": null}]});
    extra["tags"] = json!("not a list");
    let mut head = header_of(1);
    head["version"] = json!(2);
    set_list(&mut host, list(&[head, extra]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(!report.incomplete);
    assert!(has_issue(
        &report,
        IssueKind::UnknownFormat,
        "installations.jsonl"
    ));
}

#[test]
fn both_launchers_data_the_new_one_wins_and_the_old_is_noted() {
    let mut host = windows_host();
    for (which, path) in [
        (KnownDir::Home, r"C:\Profiles\u"),
        (KnownDir::LocalAppData, LOCAL),
    ] {
        host.set_known_dir(which, path);
    }
    host.add_file(
        &format!(r"{V2}\installations.jsonl"),
        list(&[header(), other()]),
    );
    host.add_dir(r"D:\Games\OtherFolder");
    let report = scan(&host);
    assert_eq!(ids(&report), ["OtherApp"], "the old manifests are not read");
    assert!(has_issue(
        &report,
        IssueKind::EntrySkipped,
        "Manifests (old launcher"
    ));
    assert_eq!(
        EpicProvider::default().health(&host).state,
        HealthState::Degraded
    );
    // Without the new launcher's list: the old data, as before.
    host.remove(&format!(r"{V2}\installations.jsonl"));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp", "ThingDlc", "UEPluginThing"]);
    assert_eq!(report.health.state, HealthState::Ok);
}

#[test]
fn a_game_has_the_same_id_title_and_page_from_either_launcher() {
    let old = windows_host();
    let mut new = v2_host();
    set_list(&mut new, list(&[header(), thing()]));
    let from_v1 = copy(&scan(&old), "ThingApp").clone();
    let from_v2 = copy(&scan(&new), "ThingApp").clone();
    assert_eq!(from_v1.external_id, from_v2.external_id);
    assert_eq!(from_v1.title, from_v2.title);
    assert_eq!(from_v1.kind, from_v2.kind);
    assert_eq!(from_v1.store_page, from_v2.store_page);
    assert_eq!(from_v1.save_roots, from_v2.save_roots);
    // The launch URL too: the same three ids.
    let url = |host: &FakeHost, copy| {
        let plan = EpicProvider::default().launch_plan(host, copy).unwrap();
        let [LaunchStep::ClientCommand { args, .. }] = plan.steps.as_slice() else {
            panic!("one client command");
        };
        args.clone()
    };
    assert_eq!(url(&old, &from_v1), url(&new, &from_v2));
}

#[test]
fn a_cold_catalog_gives_a_game_named_by_its_folder_with_a_note() {
    let mut host = v2_host();
    host.remove(&format!(r"{V2}\cache\prod\catalog-cache.json"));
    let report = scan(&host);
    let other = copy(&report, "OtherApp");
    assert_eq!(
        other.kind,
        AppKind::Game,
        "never gone because the cache is cold"
    );
    assert_eq!(other.title.as_deref(), Some("OtherFolder"));
    assert!(other.remote_assets.is_empty());
    let noted = report.health.issues.iter().any(|i| {
        i.kind == IssueKind::Missing
            && i.subject.as_deref() == Some("catalog-cache.json")
            && i.external_id == Some(ExternalId("OtherApp".into()))
    });
    assert!(noted, "{:?}", report.health.issues);
    assert!(!report.incomplete);
}

#[test]
fn the_old_manifest_kept_from_the_import_names_and_sorts_a_game_the_catalog_lacks() {
    let mut host = v2_host();
    host.remove(&format!(r"{V2}\cache\prod\catalog-cache.json"));
    let item = |app: &str, title: &str, categories: Value| {
        json!({"AppName": app, "DisplayName": title, "AppCategories": categories,
               "InstallLocation": r"D:\Games\Elsewhere", "InstallSize": 77})
        .to_string()
    };
    host.add_file(
        &format!(r"{V2}\import-scan\v1-items\{OTHER_INSTALL}.item"),
        item("OtherApp", "Other: From The Import", json!(["games"])),
    );
    // The kind from the old manifest before "a game" (an application is no card).
    host.add_file(
        &format!(r"{V2}\import-scan\v1-items\{THING_INSTALL}.item"),
        item("ThingApp", "A Tool", json!(["applications"])),
    );
    let report = scan(&host);
    let other = copy(&report, "OtherApp");
    assert_eq!(other.title.as_deref(), Some("Other: From The Import"));
    assert_eq!(other.kind, AppKind::Game);
    let InstallState::Installed(installation) = &other.install else {
        panic!("installed");
    };
    assert_eq!(installation.size_bytes, Some(77));
    assert_eq!(
        installation.dir.as_str(),
        r"D:\Games\OtherFolder",
        "the folder is the list's, never the old manifest's"
    );
    assert_eq!(copy(&report, "ThingApp").kind, AppKind::Application);
    // An old manifest of another app says nothing.
    host.add_file(
        &format!(r"{V2}\import-scan\v1-items\{OTHER_INSTALL}.item"),
        item("SomeoneElse", "Wrong", json!(["games"])),
    );
    assert_eq!(
        copy(&scan(&host), "OtherApp").title.as_deref(),
        Some("OtherFolder")
    );
}

#[test]
fn the_launchers_own_copies_of_the_pictures_are_used_when_they_are_there() {
    let mut host = v2_host();
    let cover = format!(r"{V2}\images\{COVER_MD5}.jpg");
    let hero = format!(r"{V2}\images\heroes\{}.jpg", sha1_hex(HERO_URL.as_bytes()));
    host.add_file(&cover, b"\xFF\xD8\xFFpicture".to_vec());
    host.add_file(&hero, b"\xFF\xD8\xFFwide".to_vec());
    let report = scan(&host);
    let game = copy(&report, "ThingApp");
    let local: Vec<(AssetKind, &str)> = game
        .local_assets
        .iter()
        .map(|a| (a.kind, a.path.as_str()))
        .collect();
    assert_eq!(
        local,
        [
            (AssetKind::Cover, cover.as_str()),
            (AssetKind::Hero, hero.as_str())
        ]
    );
    assert_eq!(game.remote_assets.len(), 2, "the addresses stay as well");
    // A copy kept as WebP under its `.jpg` name (the launcher does that for wide
    // pictures): the window cannot draw it, so it is left out and the downloaded
    // address stands in. A PNG is drawn.
    host.add_file(&hero, b"RIFF\x10\0\0\0WEBPVP8 ".to_vec());
    host.add_file(&cover, b"\x89PNG\r\n\x1a\npicture".to_vec());
    let local: Vec<AssetKind> = copy(&scan(&host), "ThingApp")
        .local_assets
        .iter()
        .map(|a| a.kind)
        .collect();
    assert_eq!(local, [AssetKind::Cover]);
    // Not there, or empty: not used. (A link in their place is refused by
    // the real host and by the plugin's walk by handle; the plugin's own test
    // has the grant.)
    host.remove(&cover);
    host.add_file(&hero, Vec::new());
    assert!(copy(&scan(&host), "ThingApp").local_assets.is_empty());
}

#[test]
fn the_new_launchers_program_is_found_before_the_old_ones() {
    let mut host = v2_host();
    host.add_file(LAUNCHER, b"MZ".to_vec());
    let launcher = |host: &FakeHost| {
        crate::launch::find_launcher(host, &EpicConfig::default()).map(HostPath::into_string)
    };
    assert_eq!(launcher(&host).as_deref(), Ok(V2_LAUNCHER));
    host.remove(V2_LAUNCHER);
    assert_eq!(launcher(&host).as_deref(), Ok(LAUNCHER));
    host.remove(LAUNCHER);
    assert_eq!(launcher(&host), Err(ProviderError::StoreNotFound));
}

#[test]
fn a_v2_game_gets_the_launchers_url_through_the_new_launcher() {
    let host = v2_host();
    let report = scan(&host);
    let plan = EpicProvider::default()
        .launch_plan(&host, copy(&report, "ThingApp"))
        .unwrap();
    let [LaunchStep::ClientCommand { client, args }] = plan.steps.as_slice() else {
        panic!("one client command");
    };
    assert_eq!(client.as_str(), V2_LAUNCHER);
    assert_eq!(
        args.as_slice(),
        [format!(
            "com.epicgames.launcher://apps/{NS}%3A{THING_ITEM}%3AThingApp?action=launch&silent=true"
        )]
    );
}

#[test]
fn the_stamp_follows_the_list_only() {
    let mut host = v2_host();
    let epic = EpicProvider::default();
    let first = epic.change_stamp(&host).unwrap();
    assert_eq!(epic.change_stamp(&host).unwrap(), first);
    // The catalog is rewritten every half hour: no rescan for that.
    host.add_file(
        &format!(r"{V2}\cache\prod\catalog-cache.json"),
        catalog(&[(THING_ITEM, thing_item())]),
    );
    assert_eq!(epic.change_stamp(&host).unwrap(), first);
    set_list(&mut host, list(&[header(), thing()]));
    assert_ne!(epic.change_stamp(&host).unwrap(), first);
}

#[test]
fn a_chosen_v2_folder_is_the_only_place_looked_at() {
    let mut host = v2_host();
    let copied = r"E:\Copy\eglv2";
    host.add_file(
        &format!(r"{copied}\installations.jsonl"),
        list(&[header(), other()]),
    );
    let provider = EpicProvider::new(EpicConfig {
        v2_dir: Some(HostPath::new(copied)),
        ..EpicConfig::default()
    });
    let report = provider.scan(&host, &ScanRequest::default()).unwrap();
    assert_eq!(ids(&report), ["OtherApp"]);
    // A chosen old folder alone: the new launcher's real folder is not looked at.
    let old_only = EpicProvider::new(EpicConfig {
        data_dir: Some(HostPath::new(r"E:\Nothing")),
        ..EpicConfig::default()
    });
    assert_eq!(
        old_only.scan(&host, &ScanRequest::default()),
        Err(ProviderError::StoreNotFound)
    );
    assert!(!old_only.is_present(&host));
    assert!(EpicProvider::default().is_present(&host));
}

#[test]
fn the_grant_names_exact_files_and_never_the_whole_folder() {
    let permissions = crate::permissions();
    let mut files = Vec::new();
    for permission in &permissions {
        match permission {
            Permission::ReadFolders { roots } => {
                for root in roots {
                    if root.known == KnownDir::LocalAppData {
                        let path = root.path.trim_end_matches('/');
                        assert!(
                            path.starts_with("com.epicgames.eglv2/")
                                && path.len() > "com.epicgames.eglv2/".len(),
                            "a folder inside, never the whole: {path}"
                        );
                        for never in ["auth", "logs", "settings", "EBWebView", "account"] {
                            assert!(!path.contains(never), "{path}");
                        }
                    }
                }
            }
            Permission::ReadFiles { files: list } => {
                files.extend(list.iter().map(|f| f.path.clone()))
            }
            Permission::AccountFiles { root, files } => {
                // The one account grant (reviewed): exactly this folder and
                // exactly these three files of each account folder in it.
                assert_eq!(root.known, KnownDir::LocalAppData);
                assert_eq!(root.path, "com.epicgames.eglv2/cache/prod/account");
                assert_eq!(
                    files,
                    &[
                        "library-cache.json",
                        "platform-availability-cache.json",
                        "playtime-cache.json"
                    ]
                );
                for file in files {
                    for never in ["auth", "device", "logs", "settings", "token", "/", "\\"] {
                        assert!(!file.contains(never), "{file}");
                    }
                }
            }
            Permission::ReadStoreFolders => panic!("never any local path"),
            _ => {}
        }
    }
    files.sort();
    assert_eq!(
        files,
        [
            "com.epicgames.eglv2/cache/prod/catalog-cache.json",
            "com.epicgames.eglv2/installations.jsonl",
        ]
    );
    assert_eq!(
        permissions
            .iter()
            .filter(|p| matches!(p, Permission::AccountFiles { .. }))
            .count(),
        1
    );
}

#[test]
fn nothing_beside_the_list_is_read() {
    // A host that counts what is asked: the scan, the plan and the stamp of
    // the new launcher touch only the files of the grant (and `stat` of the
    // game folders and the launcher).
    use std::sync::Mutex;
    struct Counting {
        inner: FakeHost,
        asked: Mutex<Vec<String>>,
    }
    impl asobia_api::HostApi for Counting {
        fn os(&self) -> HostOs {
            self.inner.os()
        }
        fn known_dir(&self, which: KnownDir) -> Result<HostPath, HostError> {
            self.inner.known_dir(which)
        }
        fn stat(&self, path: &HostPath) -> Result<asobia_api::FsStat, HostError> {
            self.inner.stat(path)
        }
        fn list_dir(
            &self,
            dir: &HostPath,
            max: u32,
        ) -> Result<Vec<asobia_api::DirEntry>, HostError> {
            if let Ok(mut asked) = self.asked.lock() {
                asked.push(format!("list {}", dir.as_str()));
            }
            self.inner.list_dir(dir, max)
        }
        fn read_file(&self, path: &HostPath, max: u64) -> Result<Vec<u8>, HostError> {
            if let Ok(mut asked) = self.asked.lock() {
                asked.push(format!("read {}", path.as_str()));
            }
            self.inner.read_file(path, max)
        }
        fn read_registry(
            &self,
            key: &asobia_api::RegistryKey,
        ) -> Result<Option<asobia_api::RegistryValue>, HostError> {
            self.inner.read_registry(key)
        }
    }
    // An account folder (made-up id) with the owned list, and beside it
    // what is never read: other caches of the account, its play time (not
    // read yet), a login folder.
    let mut inner = v2_host();
    let account = format!(r"{V2}\cache\prod\account\{}", "c".repeat(32));
    inner.add_file(
        &format!(r"{account}\library-cache.json"),
        json!({"schemaVersion": 3, "items": []}).to_string(),
    );
    inner.add_file(
        &format!(r"{account}\platform-availability-cache.json"),
        json!({"platform": "Windows", "statuses": {}}).to_string(),
    );
    for never in [
        "playtime-cache.json",
        "collections-cache.json",
        r"auth\x.json",
    ] {
        inner.add_file(&format!(r"{account}\{never}"), b"never".to_vec());
    }
    let host = Counting {
        inner,
        asked: Mutex::new(Vec::new()),
    };
    let epic = EpicProvider::default();
    for include_not_installed in [false, true] {
        let request = ScanRequest {
            include_not_installed,
        };
        let report = epic.scan(&host, &request).unwrap();
        let _ = epic.launch_plan(&host, copy(&report, "ThingApp"));
    }
    let _ = epic.change_stamp(&host);
    let asked = host.asked.lock().unwrap().clone();
    assert!(!asked.is_empty());
    let accounts = format!(r"list {V2}\cache\prod\account");
    let owned_files = |call: &str| {
        let Some(rest) = call.strip_prefix(&format!(r"read {V2}\cache\prod\account\")) else {
            return false;
        };
        let Some((folder, file)) = rest.split_once('\\') else {
            return false;
        };
        asobia_api::is_account_folder_name(folder)
            && ["library-cache.json", "platform-availability-cache.json"].contains(&file)
    };
    for call in &asked {
        let allowed = call.ends_with(r"\installations.jsonl")
            || call.ends_with(r"\cache\prod\catalog-cache.json")
            || *call == accounts
            || owned_files(call);
        assert!(allowed, "{call}");
    }
    assert!(asked.iter().any(|c| owned_files(c)), "{asked:?}");
}

#[test]
fn the_new_launcher_gives_the_same_answers_through_json() {
    use asobia_api::loopback::LoopbackProvider;
    let mut host = v2_host();
    host.add_file(
        &format!(r"{V2}\images\{COVER_MD5}.jpg"),
        b"\xFF\xD8\xFFpicture".to_vec(),
    );
    let direct = EpicProvider::default();
    let looped = LoopbackProvider::new(EpicProvider::default());
    assert_eq!(direct.health(&host), looped.health(&host));
    let report = direct.scan(&host, &ScanRequest::default());
    assert_eq!(report, looped.scan(&host, &ScanRequest::default()));
    let report = report.unwrap();
    assert!(!copy(&report, "ThingApp").local_assets.is_empty());
    for copy in &report.copies {
        assert_eq!(
            direct.launch_plan(&host, copy),
            looped.launch_plan(&host, copy)
        );
    }
    assert_eq!(direct.change_stamp(&host), looped.change_stamp(&host));
}

#[test]
fn no_code_of_the_new_launcher_names_what_is_never_read() {
    // Comments may name them (to say they are never read); code may not.
    let never = [
        "auth",
        "device.json",
        "ebwebview",
        "api.json",
        "logs",
        "telemetry",
        "settings",
        "account",
        "launchdarkly",
        "playtime",
        "download",
        "played",
        "update-splash",
    ];
    // The reviewed exceptions (11.12.2026, with the grant `account_files`):
    // the names of the account folders' folder, of the play time file the
    // grant names (not read yet), of the account helpers of `asobia-api`, and
    // a copy's `account: None` (a copy of Epic has no account).
    // Nothing else may say "account" or "playtime".
    let allowed = [
        "accounts_dir",
        "\"cache/prod/account\"",
        "playtime_file",
        "\"playtime-cache.json\"",
        "max_account_folders",
        "is_account_folder_name",
        "account: none,",
    ];
    for (file, source) in [
        ("v2.rs", include_str!("../v2.rs")),
        ("catalog_v2.rs", include_str!("../catalog_v2.rs")),
        ("layout.rs", include_str!("../layout.rs")),
        ("owned.rs", include_str!("../owned.rs")),
        ("stamp.rs", include_str!("../stamp.rs")),
    ] {
        for line in source.lines().filter(|l| !l.trim_start().starts_with("//")) {
            let mut lower = line.to_ascii_lowercase();
            for token in allowed {
                lower = lower.replace(token, "");
            }
            for word in never {
                assert!(!lower.contains(word), "{file}: {line}");
            }
        }
    }
}
