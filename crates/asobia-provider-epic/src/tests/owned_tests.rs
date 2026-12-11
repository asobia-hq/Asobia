//! The owned games of the new launcher (v2) on a fake computer. Every id,
//! title and folder is made up; the account folders' names are made-up
//! hex, standing in for personal ids.
//!
//! | What | Where |
//! |---|---|
//! | the new launcher's data | `C:\Profiles\u\Local\com.epicgames.eglv2` |
//! | game `ThingApp`, installed and owned | `D:\Games\Thing` |
//! | account folder `ACCOUNT` | `...\cache\prod\account\<ACCOUNT>` |
//! | owned, not installed: `OwnedGame` (a game), `OwnedDlc` (an add-on), `OwnedTool` (an engine), `UeThing` (namespace `ue`), `MacOnly` (not for Windows) | the owned list |

use asobia_api::fake_host::FakeHost;
use asobia_api::loopback::LoopbackProvider;
use asobia_api::{
    AppKind, AssetKind, HostOs, InstallState, IssueKind, KnownDir, LibraryProvider, ScanReport,
    ScanRequest,
};
use serde_json::{Value, json};

use crate::EpicProvider;
use crate::limits::MAX_OWNED_ENTRIES;

const LOCAL: &str = r"C:\Profiles\u\Local";
const V2: &str = r"C:\Profiles\u\Local\com.epicgames.eglv2";
const ACCOUNTS: &str = r"C:\Profiles\u\Local\com.epicgames.eglv2\cache\prod\account";
const ACCOUNT: &str = "a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1a1";
const SIBLING: &str = "b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2b2";
const NS: &str = "0123456789abcdef0123456789abcdef";
const THING_ITEM: &str = "fedcba9876543210fedcba9876543210";
const OWNED_ITEM: &str = "44444444444444444444444444444444";
const DLC_ITEM: &str = "55555555555555555555555555555555";
const TOOL_ITEM: &str = "66666666666666666666666666666666";
const UE_ITEM: &str = "77777777777777777777777777777777";
const MAC_ITEM: &str = "88888888888888888888888888888888";
const SIBLING_ITEM: &str = "99999999999999999999999999999999";
const OWNED_COVER_MD5: &str = "abcdefabcdefabcdefabcdefabcdefab";

fn install_list() -> String {
    let header = json!({"version": 1, "entries": 1});
    let thing = json!({
        "installationId": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA1", "complete": true,
        "dir": r"D:\Games\Thing", "platform": "Windows", "namespace": NS,
        "itemId": THING_ITEM, "artifactId": "ThingApp", "version": "1.0.0",
        "launchExecutable": "Thing.exe"
    });
    format!("{header}\n{thing}\n")
}

fn item(id: &str, ns: &str, title: &str, categories: &[&str], main: Option<&str>) -> Value {
    let categories: Vec<Value> = categories.iter().map(|c| json!({"path": c})).collect();
    json!({
        "id": id, "namespace": ns, "title": title, "categories": categories,
        "mainGameItem": main.map(|m| json!({"id": m})),
        "keyImages": [
            {"type": "DieselGameBoxTall", "url": format!("https://cdn1.epicgames.com/{id}/tall.jpg"),
             "md5": if id == OWNED_ITEM { OWNED_COVER_MD5 } else { "ffffffffffffffffffffffffffffffff" }},
            {"type": "DieselGameBox", "url": format!("https://cdn1.epicgames.com/{id}/wide.jpg")}
        ]
    })
}

fn catalog_of(items: &[Value]) -> String {
    let items: serde_json::Map<String, Value> = items
        .iter()
        .map(|item| {
            let id = item["id"].as_str().unwrap_or_default().to_owned();
            (id, json!({"cachedAt": 1, "expiresAt": 2, "item": item}))
        })
        .collect();
    json!({"schemaVersion": 1, "items": items}).to_string()
}

fn catalog() -> String {
    catalog_of(&[
        item(
            THING_ITEM,
            NS,
            "Thing: The Game",
            &["games", "applications"],
            None,
        ),
        item(
            OWNED_ITEM,
            NS,
            "Owned Game",
            &["games", "applications"],
            None,
        ),
        item(DLC_ITEM, NS, "Owned Extra", &["addons"], Some(OWNED_ITEM)),
        item(
            TOOL_ITEM,
            NS,
            "Some Engine",
            &["applications", "engines"],
            None,
        ),
        item(UE_ITEM, "ue", "Engine Sample", &["games"], None),
        item(MAC_ITEM, NS, "Mac Only", &["games"], None),
        item(SIBLING_ITEM, NS, "Sibling's Game", &["games"], None),
    ])
}

/// One owned item as the launcher writes it, with fields this provider
/// never reads beside the ones it does.
fn owned(app: &str, item: &str, ns: &str, title: &str) -> Value {
    json!({
        "relationshipId": "rel-made-up",
        "appId": {"namespaceId": ns, "itemId": item, "appName": app},
        "recordType": "APPLICATION",
        "acquisitionDate": "2026-01-01T00:00:00.000Z",
        "tags": [{"id": "1", "name": "Action", "groupName": "genre"}],
        "title": title,
        "owned": true
    })
}

fn library(items: &[Value]) -> String {
    json!({"items": items, "expiresAt": 1, "cachedAt": 1, "stateToken": "t", "schemaVersion": 3})
        .to_string()
}

fn full_library() -> String {
    library(&[
        owned("ThingApp", THING_ITEM, NS, "Thing"),
        owned("OwnedGame", OWNED_ITEM, NS, "Owned Game (list)"),
        owned("OwnedDlc", DLC_ITEM, NS, "Owned Extra"),
        owned("OwnedTool", TOOL_ITEM, NS, "Some Engine"),
        owned("UeThing", UE_ITEM, "ue", "Engine Sample"),
        owned("MacOnly", MAC_ITEM, NS, "Mac Only"),
    ])
}

fn availability(incompatible: &[(&str, &str)]) -> String {
    let statuses: serde_json::Map<String, Value> = incompatible
        .iter()
        .map(|(app, item)| {
            (
                format!("{NS}:{item}:{app}"),
                json!({"appId": {"namespaceId": NS, "itemId": item, "appName": app},
                       "status": "incompatible", "reason": null, "checkedAt": 1.5,
                       "platform": "Windows", "label": "Live"}),
            )
        })
        .collect();
    json!({"platform": "Windows", "label": "Live", "statuses": statuses}).to_string()
}

fn set_library(host: &mut FakeHost, account: &str, text: impl Into<Vec<u8>>) {
    host.add_file(&format!(r"{ACCOUNTS}\{account}\library-cache.json"), text);
}

/// The fake computer: the new launcher with one installed game, one account
/// folder with its owned list, and beside it what is never read.
fn owned_host() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profiles\u");
    host.set_known_dir(KnownDir::LocalAppData, LOCAL);
    host.add_file(&format!(r"{V2}\installations.jsonl"), install_list());
    host.add_file(&format!(r"{V2}\cache\prod\catalog-cache.json"), catalog());
    host.add_file(&format!(r"{V2}\auth\token.json"), b"secret".to_vec());
    host.add_file(&format!(r"{V2}\device.json"), b"secret".to_vec());
    set_library(&mut host, ACCOUNT, full_library());
    host.add_file(
        &format!(r"{ACCOUNTS}\{ACCOUNT}\platform-availability-cache.json"),
        availability(&[("MacOnly", MAC_ITEM)]),
    );
    host.add_file(
        &format!(r"{ACCOUNTS}\{ACCOUNT}\playtime-cache.json"),
        b"never read yet".to_vec(),
    );
    host.add_file(
        &format!(r"{ACCOUNTS}\{ACCOUNT}\collections-cache.json"),
        b"never read".to_vec(),
    );
    host.add_dir(r"D:\Games\Thing");
    host
}

fn all() -> ScanRequest {
    ScanRequest {
        include_not_installed: true,
    }
}

fn scan(host: &FakeHost) -> ScanReport {
    EpicProvider::default().scan(host, &all()).unwrap()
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
        .any(|i| i.kind == kind && i.subject.as_deref().is_some_and(|s| s.contains(subject)))
}

#[test]
fn an_owned_game_that_is_not_installed_is_a_copy_and_an_installed_one_stays_one_copy() {
    let report = scan(&owned_host());
    assert!(!report.incomplete);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
    assert_eq!(ids(&report), ["OwnedGame", "ThingApp"]);
    // Owned and installed: the install's copy, under the same key as before.
    let thing = copy(&report, "ThingApp");
    assert!(matches!(thing.install, InstallState::Installed(_)));
    assert_eq!(thing.account, None);
    // Owned only: not installed, its title, pictures and page from the catalog.
    let game = copy(&report, "OwnedGame");
    assert_eq!(game.install, InstallState::NotInstalled);
    assert_eq!(game.account, None, "the same key an install of it has");
    assert_eq!(game.kind, AppKind::Game);
    assert_eq!(game.title.as_deref(), Some("Owned Game"));
    assert_eq!(game.save_roots, asobia_api::SaveRoots::default());
    let kinds: Vec<AssetKind> = game.remote_assets.iter().map(|a| a.kind).collect();
    assert_eq!(kinds, [AssetKind::Cover, AssetKind::Hero]);
    let page = game.store_page.as_ref().unwrap();
    assert_eq!(
        (
            page.namespace.as_str(),
            page.item_id.as_deref(),
            page.app_name.as_deref()
        ),
        (NS, Some(OWNED_ITEM), Some("OwnedGame"))
    );
    // Left out, each with a word.
    assert!(has_issue(&report, IssueKind::EntrySkipped, "1 add-ons"));
    assert!(has_issue(&report, IssueKind::EntrySkipped, "2 not games"));
    assert!(has_issue(
        &report,
        IssueKind::EntrySkipped,
        "1 not for this system"
    ));
}

#[test]
fn without_the_not_installed_ones_asked_the_owned_list_is_not_read() {
    let host = owned_host();
    let report = EpicProvider::default()
        .scan(&host, &ScanRequest::default())
        .unwrap();
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(report.not_installed_incomplete, "not looked at");
    assert!(!report.incomplete);
}

#[test]
fn the_newest_account_folder_is_read_alone_and_never_merged() {
    let mut host = owned_host();
    set_library(
        &mut host,
        SIBLING,
        library(&[owned("SiblingGame", SIBLING_ITEM, NS, "Sibling's Game")]),
    );
    host.touch(&format!(r"{ACCOUNTS}\{ACCOUNT}\library-cache.json"), 100);
    host.touch(&format!(r"{ACCOUNTS}\{SIBLING}\library-cache.json"), 200);
    let report = scan(&host);
    assert_eq!(ids(&report), ["SiblingGame", "ThingApp"], "only the newest");
    assert!(has_issue(&report, IssueKind::EntrySkipped, "1 other Epic"));
    // The other one used the launcher later: its list alone.
    host.touch(&format!(r"{ACCOUNTS}\{ACCOUNT}\library-cache.json"), 300);
    let report = scan(&host);
    assert_eq!(ids(&report), ["OwnedGame", "ThingApp"]);
    // No account folder's name reaches the answer.
    let text = serde_json::to_string(&report).unwrap();
    assert!(!text.contains(ACCOUNT) && !text.contains(SIBLING), "{text}");
}

#[test]
fn a_folder_without_a_list_or_a_name_of_another_shape_is_no_account() {
    let mut host = owned_host();
    host.add_dir(&format!(r"{ACCOUNTS}\{SIBLING}"));
    host.add_file(
        &format!(r"{ACCOUNTS}\NOT-AN-ID\library-cache.json"),
        library(&[owned("SiblingGame", SIBLING_ITEM, NS, "x")]),
    );
    // Upper case hex is no account's name either.
    host.add_file(
        &format!(r"{ACCOUNTS}\{}\library-cache.json", "C".repeat(32)),
        library(&[owned("SiblingGame", SIBLING_ITEM, NS, "x")]),
    );
    host.touch(
        &format!(r"{ACCOUNTS}\{}\library-cache.json", "C".repeat(32)),
        i64::MAX,
    );
    let report = scan(&host);
    assert_eq!(ids(&report), ["OwnedGame", "ThingApp"]);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
}

/// Every way the owned list cannot be trusted: no not-installed copy is
/// taken as gone (`not_installed_incomplete`), the installed ones are
/// untouched, and the scan as a whole stays complete.
#[test]
fn an_owned_list_that_cannot_be_trusted_is_not_whole() {
    type Edit = Box<dyn Fn(&mut FakeHost)>;
    let list = format!(r"{ACCOUNTS}\{ACCOUNT}\library-cache.json");
    let many: Vec<Value> = (0..=MAX_OWNED_ENTRIES)
        .map(|i| owned(&format!("App{i}"), OWNED_ITEM, NS, "x"))
        .collect();
    let cases: Vec<(&str, Edit, Option<&str>)> = vec![
        ("nobody signed in", Box::new(|h| h.remove(ACCOUNTS)), None),
        (
            "the folder is empty",
            Box::new(|h| {
                h.remove(ACCOUNTS);
                h.add_dir(ACCOUNTS);
            }),
            None,
        ),
        (
            "the list is denied",
            Box::new({
                let list = list.clone();
                move |h| h.deny(&list)
            }),
            None,
        ),
        (
            "garbage",
            Box::new(|h| set_library(h, ACCOUNT, b"{\"items\": [".to_vec())),
            None,
        ),
        (
            "a key twice",
            Box::new(|h| {
                let text =
                    full_library().replacen("\"owned\":true", "\"owned\":true,\"owned\":true", 1);
                set_library(h, ACCOUNT, text);
            }),
            None,
        ),
        (
            "no items",
            Box::new(|h| set_library(h, ACCOUNT, json!({"schemaVersion": 3}).to_string())),
            None,
        ),
        (
            "another schema",
            Box::new(|h| {
                let text = full_library().replace("\"schemaVersion\":3", "\"schemaVersion\":4");
                set_library(h, ACCOUNT, text);
            }),
            Some("OwnedGame"),
        ),
        (
            "an id that is no plain id",
            Box::new(|h| {
                set_library(
                    h,
                    ACCOUNT,
                    library(&[
                        owned("OwnedGame", OWNED_ITEM, NS, "x"),
                        owned("../evil", OWNED_ITEM, NS, "x"),
                    ]),
                );
            }),
            Some("OwnedGame"),
        ),
        (
            "more items than the limit",
            Box::new(move |h| set_library(h, ACCOUNT, library(&many))),
            None,
        ),
        (
            "the list is an array (never its fields in order)",
            Box::new(|h| set_library(h, ACCOUNT, b"[3, []]".to_vec())),
            None,
        ),
        (
            "an item that is an array",
            Box::new(|h| {
                let text = library(&[json!([
                    [NS, OWNED_ITEM, "OwnedGame"],
                    "APPLICATION",
                    "x",
                    true
                ])]);
                set_library(h, ACCOUNT, text);
            }),
            None,
        ),
        (
            "an appId that is an array",
            Box::new(|h| {
                let mut odd = owned("OwnedGame", OWNED_ITEM, NS, "x");
                odd["appId"] = json!([NS, OWNED_ITEM, "OwnedGame"]);
                set_library(h, ACCOUNT, library(&[odd]));
            }),
            None,
        ),
        (
            "an owned that is no flag",
            Box::new(|h| {
                let mut odd = owned("MacOnly", MAC_ITEM, NS, "x");
                odd["owned"] = json!(1);
                let list = library(&[owned("OwnedGame", OWNED_ITEM, NS, "x"), odd]);
                set_library(h, ACCOUNT, list);
            }),
            Some("OwnedGame"),
        ),
        (
            "an item without owned",
            Box::new(|h| {
                let mut odd = owned("MacOnly", MAC_ITEM, NS, "x");
                odd.as_object_mut().map(|o| o.remove("owned"));
                set_library(h, ACCOUNT, library(&[odd]));
            }),
            None,
        ),
        (
            "two lists changed at the same time",
            Box::new(|h| {
                set_library(
                    h,
                    SIBLING,
                    library(&[owned("SiblingGame", SIBLING_ITEM, NS, "x")]),
                );
                h.touch(&format!(r"{ACCOUNTS}\{ACCOUNT}\library-cache.json"), 500);
                h.touch(&format!(r"{ACCOUNTS}\{SIBLING}\library-cache.json"), 500);
            }),
            None,
        ),
        (
            "more account folders than the limit",
            Box::new(|h| {
                for n in 0..asobia_api::MAX_ACCOUNT_FOLDERS {
                    set_library(h, &format!("{n:032x}"), library(&[]));
                }
            }),
            None,
        ),
    ];
    for (what, edit, shown) in cases {
        let mut host = owned_host();
        edit(&mut host);
        let report = scan(&host);
        assert!(report.not_installed_incomplete, "{what}");
        assert!(!report.incomplete, "{what}: installs are untouched");
        assert!(
            ids(&report).contains(&"ThingApp"),
            "{what}: {:?}",
            ids(&report)
        );
        if let Some(shown) = shown {
            assert!(ids(&report).contains(&shown), "{what}: the rest is read");
        }
        assert!(!report.health.issues.is_empty(), "{what}: never silent");
    }
}

#[test]
fn items_that_are_not_owned_apps_are_left_out_without_a_doubt() {
    let mut host = owned_host();
    let mut not_owned = owned("OwnedGame", OWNED_ITEM, NS, "x");
    not_owned["owned"] = json!(false);
    let mut bundle = owned("MacOnly", MAC_ITEM, NS, "x");
    bundle["recordType"] = json!("BUNDLE");
    set_library(&mut host, ACCOUNT, library(&[not_owned, bundle]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
    assert!(report.not_installed_kept.is_empty());
}

#[test]
fn a_record_type_in_another_case_is_still_an_app() {
    let mut host = owned_host();
    let mut lower = owned("OwnedGame", OWNED_ITEM, NS, "x");
    lower["recordType"] = json!("application");
    set_library(&mut host, ACCOUNT, library(&[lower]));
    let report = scan(&host);
    assert_eq!(ids(&report), ["OwnedGame", "ThingApp"]);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
}

/// An owned game that cannot be shown yet (not in the catalog cache, or of
/// no kind it names) is kept by its `AppName`: the list stays whole, so the
/// rest of it still decides what goes.
#[test]
fn an_owned_game_that_cannot_be_shown_yet_is_kept_and_the_list_stays_whole() {
    let mut host = owned_host();
    let mut items = vec![
        item(THING_ITEM, NS, "Thing: The Game", &["games"], None),
        item(DLC_ITEM, NS, "Owned Extra", &["addons"], Some(OWNED_ITEM)),
        item(TOOL_ITEM, NS, "Some Engine", &["engines"], None),
        item(UE_ITEM, "ue", "Engine Sample", &["games"], None),
        item(MAC_ITEM, NS, "Mac Only", &["games"], None),
    ];
    let report = {
        host.add_file(
            &format!(r"{V2}\cache\prod\catalog-cache.json"),
            catalog_of(&items),
        );
        scan(&host)
    };
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
    assert_eq!(ids(&report), ["ThingApp"]);
    assert_eq!(
        report.not_installed_kept,
        [asobia_api::ExternalId("OwnedGame".into())]
    );
    assert!(has_issue(&report, IssueKind::Missing, "1 unknown to"));
    // In the catalog with no kind it knows: kept as well.
    items.push(item(OWNED_ITEM, NS, "Owned Game", &[], None));
    host.add_file(
        &format!(r"{V2}\cache\prod\catalog-cache.json"),
        catalog_of(&items),
    );
    let report = scan(&host);
    assert!(!report.not_installed_incomplete, "{:?}", report.health);
    assert_eq!(
        report.not_installed_kept,
        [asobia_api::ExternalId("OwnedGame".into())]
    );
    assert!(has_issue(&report, IssueKind::UnknownFormat, "1 of no kind"));
    // Through JSON as well.
    let looped = LoopbackProvider::new(EpicProvider::default());
    assert_eq!(looped.scan(&host, &all()), Ok(report));
}

#[test]
fn a_doubt_about_the_installs_gives_no_owned_copy() {
    // An install line cut short may be one of the owned games: its copy must
    // not be given as not installed (it would replace the installed one).
    let mut host = owned_host();
    host.add_file(
        &format!(r"{V2}\installations.jsonl"),
        format!("{}{{\"installationId\": \"cut", install_list()),
    );
    let report = scan(&host);
    assert!(report.incomplete);
    assert!(report.not_installed_incomplete);
    assert_eq!(ids(&report), ["ThingApp"]);
}

#[test]
fn availability_for_another_system_or_garbage_hides_nothing() {
    let mut host = owned_host();
    let file = format!(r"{ACCOUNTS}\{ACCOUNT}\platform-availability-cache.json");
    let mut mac: Value = serde_json::from_str(&availability(&[("MacOnly", MAC_ITEM)])).unwrap();
    mac["platform"] = json!("Mac");
    host.add_file(&file, mac.to_string());
    let report = scan(&host);
    assert!(ids(&report).contains(&"MacOnly"), "{:?}", ids(&report));
    assert!(has_issue(
        &report,
        IssueKind::UnknownFormat,
        "platform-availability-cache.json"
    ));
    host.add_file(&file, b"[".to_vec());
    assert!(ids(&scan(&host)).contains(&"MacOnly"));
    host.remove(&file);
    let report = scan(&host);
    assert!(ids(&report).contains(&"MacOnly"));
    assert!(!report.not_installed_incomplete);
}

#[test]
fn the_launchers_own_cover_of_an_owned_game_is_used() {
    let mut host = owned_host();
    let cover = format!(r"{V2}\images\{OWNED_COVER_MD5}.jpg");
    host.add_file(&cover, b"\xFF\xD8\xFFpicture".to_vec());
    let report = scan(&host);
    let local: Vec<&str> = copy(&report, "OwnedGame")
        .local_assets
        .iter()
        .map(|a| a.path.as_str())
        .collect();
    assert_eq!(local, [cover.as_str()]);
}

#[test]
fn the_stamp_follows_the_owned_list_and_never_the_catalog() {
    let mut host = owned_host();
    let epic = EpicProvider::default();
    let first = epic.change_stamp(&host).unwrap();
    assert_eq!(epic.change_stamp(&host).unwrap(), first);
    host.add_file(
        &format!(r"{V2}\cache\prod\catalog-cache.json"),
        catalog_of(&[]),
    );
    assert_eq!(epic.change_stamp(&host).unwrap(), first);
    set_library(
        &mut host,
        ACCOUNT,
        library(&[owned("OwnedGame", OWNED_ITEM, NS, "x")]),
    );
    let second = epic.change_stamp(&host).unwrap();
    assert_ne!(second, first);
    set_library(&mut host, SIBLING, library(&[]));
    assert_ne!(epic.change_stamp(&host).unwrap(), second, "another folder");
}

#[test]
fn the_owned_games_give_the_same_answers_through_json() {
    let mut host = owned_host();
    host.add_file(
        &format!(r"{V2}\images\{OWNED_COVER_MD5}.jpg"),
        b"\xFF\xD8\xFFpicture".to_vec(),
    );
    let direct = EpicProvider::default();
    let looped = LoopbackProvider::new(EpicProvider::default());
    for include_not_installed in [false, true] {
        let request = ScanRequest {
            include_not_installed,
        };
        assert_eq!(direct.scan(&host, &request), looped.scan(&host, &request));
    }
    let report = looped.scan(&host, &all()).unwrap();
    assert_eq!(ids(&report), ["OwnedGame", "ThingApp"]);
    // A not-installed copy has no launch plan.
    assert_eq!(
        direct.launch_plan(&host, copy(&report, "OwnedGame")),
        Err(asobia_api::ProviderError::NotLaunchable)
    );
    assert_eq!(direct.change_stamp(&host), looped.change_stamp(&host));
}
