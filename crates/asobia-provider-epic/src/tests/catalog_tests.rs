//! The pictures from the launcher's catalog cache, on the fake Epic.
//!
//! Every catalog cache here is made up by the test (a made-up id, made-up
//! addresses): never a copy of a real one, which lists someone's library.

use std::collections::BTreeSet;

use asobia_api::fake_host::FakeHost;
use asobia_api::{AssetKind, HealthState, IssueKind, LibraryProvider, ScanRequest};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use proptest::prelude::*;
use serde_json::{Value, json};

use super::{EPIC, windows_host};
use crate::EpicProvider;
use crate::catalog::{Wanted, is_cdn_url, pictures_in};

const CATALOG: &str = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Catalog\catcache.bin";
/// The ids of the fake game's manifest.
const ITEM: &str = "fedcba9876543210fedcba9876543210";
const NAMESPACE: &str = "0123456789abcdef0123456789abcdef";
const COVER: &str = "https://cdn1.epicgames.com/item/made-up/tall.jpg";
const HERO: &str = "https://cdn1.epicgames.com/item/made-up/wide.jpg";

fn image(kind: &str, url: &str) -> Value {
    json!({"type": kind, "url": url, "width": 1200, "height": 1600, "size": 123, "md5": "x"})
}

fn item(id: &str, namespace: &str, images: Vec<Value>) -> Value {
    json!({"id": id, "namespace": namespace, "title": "Made Up", "keyImages": images,
           "longDescription": "x".repeat(100)})
}

fn good_item() -> Value {
    item(
        ITEM,
        NAMESPACE,
        vec![
            image(
                "Thumbnail",
                "https://cdn1.epicgames.com/item/made-up/thumb.jpg",
            ),
            image("DieselGameBoxTall", COVER),
            image("DieselGameBox", HERO),
        ],
    )
}

fn encode(items: &[Value]) -> Vec<u8> {
    STANDARD
        .encode(serde_json::to_vec(items).unwrap())
        .into_bytes()
}

fn key() -> Wanted {
    Wanted {
        item_id: ITEM.into(),
        namespace: Some(NAMESPACE.into()),
    }
}

fn wanted() -> BTreeSet<Wanted> {
    BTreeSet::from([key()])
}

fn host_with(file: impl Into<Vec<u8>>) -> FakeHost {
    let mut host = windows_host();
    host.add_file(CATALOG, file);
    host
}

fn scan(host: &FakeHost) -> asobia_api::ScanReport {
    EpicProvider::default()
        .scan(host, &ScanRequest::default())
        .unwrap()
}

fn game_of(report: &asobia_api::ScanReport) -> &asobia_api::CopyRecord {
    report
        .copies
        .iter()
        .find(|c| c.external_id.0 == "ThingApp")
        .unwrap()
}

#[test]
fn an_installed_game_gets_its_tall_cover_and_its_wide_hero() {
    let report = scan(&host_with(encode(&[
        item("someoneelsesgame", "ns", vec![image("DieselGameBox", HERO)]),
        good_item(),
    ])));
    assert_eq!(report.health.state, HealthState::Ok, "{:?}", report.health);
    let game = game_of(&report);
    let got: Vec<(AssetKind, &str)> = game
        .remote_assets
        .iter()
        .map(|a| (a.kind, a.url.as_str()))
        .collect();
    assert_eq!(
        got,
        [(AssetKind::Cover, COVER), (AssetKind::Hero, HERO)],
        "the thumbnail is not used"
    );
    assert_eq!(game.remote_assets[0].width, Some(1200));
    assert_eq!(game.remote_assets[0].height, Some(1600));
    // The DLC and the engine plugin are not games to show: no pictures.
    for other in report
        .copies
        .iter()
        .filter(|c| c.external_id.0 != "ThingApp")
    {
        assert!(other.remote_assets.is_empty(), "{:?}", other.external_id);
    }
}

#[test]
fn the_catalog_lists_more_than_is_installed_and_none_of_it_becomes_a_game() {
    let mut items: Vec<Value> = (0..200)
        .map(|n| {
            item(
                &format!("other{n}"),
                "ns",
                vec![image("DieselGameBoxTall", COVER)],
            )
        })
        .collect();
    items.push(good_item());
    let report = scan(&host_with(encode(&items)));
    assert_eq!(
        report.copies.len(),
        3,
        "the three installed entries, no more"
    );
    let all: usize = report.copies.iter().map(|c| c.remote_assets.len()).sum();
    assert_eq!(all, 2);
}

#[test]
fn no_catalog_file_means_no_pictures_and_no_issue() {
    let report = scan(&windows_host());
    assert_eq!(report.health.state, HealthState::Ok);
    assert!(game_of(&report).remote_assets.is_empty());
}

#[test]
fn a_catalog_that_is_not_a_catalog_is_one_issue_without_a_path_and_the_scan_goes_on() {
    let many = encode(
        &(0..50_100)
            .map(|n| json!({"id": format!("i{n}")}))
            .collect::<Vec<_>>(),
    );
    for bad in [
        b"not base64 at all !!!".to_vec(),
        b"".to_vec(),
        b"\x00\x01\x02\x03".to_vec(),
        STANDARD.encode(b"{\"id\": 1}").into_bytes(),
        STANDARD.encode(b"[{\"id\":").into_bytes(),
        STANDARD.encode(b"[] trailing").into_bytes(),
        many,
    ] {
        let head = String::from_utf8_lossy(&bad[..bad.len().min(12)]).into_owned();
        let report = scan(&host_with(bad));
        assert_eq!(report.copies.len(), 3);
        assert!(game_of(&report).remote_assets.is_empty());
        let issues: Vec<_> = report
            .health
            .issues
            .iter()
            .filter(|i| i.subject.as_deref() == Some("Catalog/catcache.bin"))
            .collect();
        assert_eq!(issues.len(), 1, "{head}: {:?}", report.health.issues);
        assert_eq!(issues[0].kind, IssueKind::Malformed);
        let text = format!("{issues:?}");
        assert!(
            !text.contains("ProgramData") && !text.contains(EPIC),
            "{text}"
        );
    }
}

#[test]
fn nesting_without_end_is_read_past_without_a_deep_stack_or_a_tree() {
    // The typed reader skips what it does not keep iteratively: a hundred
    // thousand brackets neither overflow a small stack nor build anything.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    let wide_deep = format!(
        r#"[{{"id":"{ITEM}","namespace":"{NAMESPACE}","other":{deep},"keyImages":[{deep},{{"type":"DieselGameBox","url":"{HERO}","x":{deep}}}]}},{deep}]"#
    );
    let unbalanced = format!("[{}", "[".repeat(100_000));
    let run = std::thread::Builder::new()
        .stack_size(256 * 1024)
        .spawn(move || {
            let found = pictures_in(STANDARD.encode(wide_deep).as_bytes(), &wanted());
            let broken = pictures_in(STANDARD.encode(unbalanced).as_bytes(), &wanted());
            (found, broken)
        })
        .unwrap();
    let (found, broken) = run.join().unwrap();
    assert_eq!(found.unwrap()[&key()].len(), 1, "the hero is still found");
    assert!(broken.is_none());
}

#[test]
fn a_catalog_over_the_size_limit_is_refused_unread() {
    let report = scan(&host_with(vec![b'A'; 16 * 1024 * 1024 + 1]));
    assert_eq!(report.copies.len(), 3);
    assert!(game_of(&report).remote_assets.is_empty());
    assert!(
        report
            .health
            .issues
            .iter()
            .any(|i| i.kind == IssueKind::TooLarge
                && i.subject.as_deref() == Some("Catalog/catcache.bin"))
    );
}

#[test]
fn only_https_addresses_on_the_epic_cdn_are_taken() {
    for bad in [
        "http://cdn1.epicgames.com/a.jpg",
        "HTTP://cdn1.epicgames.com/a.jpg",
        "https://evil.example/a.jpg",
        "https://cdn1.epicgames.com.evil.example/a.jpg",
        "https://cdn1.epicgames.com@evil.example/a.jpg",
        "https://user:pw@cdn1.epicgames.com/a.jpg",
        "https://cdn1.epicgames.com:8443/a.jpg",
        "https://cdn1.epicgames.com:443/a.jpg",
        "https://127.0.0.1/a.jpg",
        "https://[::1]/a.jpg",
        "https://cdn2.epicgames.com/a.jpg",
        "https://cdn1.epicgames.com",
        "https://cdn1.epicgames.com/",
        "https://cdn1.epicgames.com/a b.jpg",
        "https://cdn1.epicgames.com/a\n.jpg",
        "https://cdn1.epicgames.com/a\\b.jpg",
        "https://cdn1.epicgames.com/a#frag",
        "https://cdn1.epicgames.com/\u{43f}.jpg",
        "//cdn1.epicgames.com/a.jpg",
        "file:///C:/Windows/win.ini",
        "\\\\attacker\\share\\a.jpg",
        "",
    ] {
        assert!(!is_cdn_url(bad), "{bad:?}");
    }
    assert!(is_cdn_url(COVER));
    assert!(is_cdn_url("https://cdn1.epicgames.com/a/b.jpg"));
    // The real cache has no query; one would be a way to a parameter of the server's.
    assert!(!is_cdn_url("https://cdn1.epicgames.com/a/b.jpg?w=1&h=2"));
    assert!(!is_cdn_url("https://cdn1.epicgames.com/a/b.jpg?"));
    assert!(!is_cdn_url(&format!(
        "https://cdn1.epicgames.com/{}",
        "a".repeat(2100)
    )));

    // And a catalog that offers only such addresses gives no picture.
    let hostile = item(
        ITEM,
        NAMESPACE,
        vec![
            image("DieselGameBoxTall", "http://cdn1.epicgames.com/a.jpg"),
            image("DieselGameBox", "https://evil.example/a.jpg"),
        ],
    );
    let found = pictures_in(&encode(&[hostile]), &wanted()).unwrap();
    assert!(found.is_empty());
}

#[test]
fn a_bad_first_picture_does_not_hide_a_good_later_one() {
    let it = item(
        ITEM,
        NAMESPACE,
        vec![
            image("DieselGameBoxTall", "http://cdn1.epicgames.com/a.jpg"),
            image("DieselGameBoxTall", COVER),
        ],
    );
    let found = pictures_in(&encode(&[it]), &wanted()).unwrap();
    assert_eq!(found[&key()].len(), 1);
    assert_eq!(found[&key()][0].url, COVER);
}

#[test]
fn an_item_of_another_namespace_is_not_this_game() {
    let it = item(
        ITEM,
        "ffffffffffffffffffffffffffffffff",
        vec![image("DieselGameBox", HERO)],
    );
    assert!(pictures_in(&encode(&[it]), &wanted()).unwrap().is_empty());
}

#[test]
fn unknown_types_and_odd_fields_are_skipped_and_never_an_error() {
    let weird = json!([
        1, "x", null, true, [1, 2, [3]], {"id": 5, "keyImages": 7},
        {"id": ITEM, "namespace": NAMESPACE, "keyImages": [
            "text", 3, null, [], {"type": 5, "url": {"a": 1}},
            {"type": "Unheard", "url": COVER},
            {"type": "DieselGameBoxTall", "url": COVER, "width": "wide", "height": -4},
            {"type": "DieselGameBox", "url": HERO, "width": 99999999999u64, "height": 2.5},
        ]},
    ]);
    let found = pictures_in(STANDARD.encode(weird.to_string()).as_bytes(), &wanted()).unwrap();
    let pictures = &found[&key()];
    assert_eq!(pictures.len(), 2);
    assert_eq!((pictures[0].width, pictures[0].height), (None, None));
    assert_eq!((pictures[1].width, pictures[1].height), (None, None));
}

#[test]
fn ten_thousand_pictures_give_at_most_the_two_this_provider_uses() {
    let images: Vec<Value> = (0..10_000)
        .map(|n| {
            image(
                "DieselGameBoxTall",
                &format!("https://cdn1.epicgames.com/p/{n}.jpg"),
            )
        })
        .collect();
    let found = pictures_in(&encode(&[item(ITEM, NAMESPACE, images)]), &wanted()).unwrap();
    assert_eq!(found[&key()].len(), 1, "one cover");
    // The first 64 are looked at; a hero after that is not found.
    let mut images: Vec<Value> = (0..100)
        .map(|n| image("Other", &format!("https://cdn1.epicgames.com/p/{n}.jpg")))
        .collect();
    images.push(image("DieselGameBox", HERO));
    let found = pictures_in(&encode(&[item(ITEM, NAMESPACE, images)]), &wanted()).unwrap();
    assert!(found.is_empty());
}

#[test]
fn a_byte_order_mark_a_line_break_and_no_padding_are_fine() {
    let plain = encode(&[good_item()]);
    let mut with_marks = b"\xEF\xBB\xBF".to_vec();
    with_marks.extend_from_slice(&plain);
    with_marks.push(b'\n');
    assert!(!pictures_in(&with_marks, &wanted()).unwrap().is_empty());
    let unpadded: Vec<u8> = plain.iter().copied().filter(|b| *b != b'=').collect();
    assert!(!pictures_in(&unpadded, &wanted()).unwrap().is_empty());
}

#[test]
fn the_browser_cache_is_never_looked_at() {
    // A host that has the launcher's web cache in reach: the provider must not
    // list or read it, whatever it holds.
    let mut host = windows_host();
    host.add_file(
        r"C:\Profiles\u\Local\EpicGamesLauncher\Saved\webcache_4430\Cookies",
        b"cookies".to_vec(),
    );
    let report = scan(&host);
    assert_eq!(report.health.state, HealthState::Ok);
    let source = include_str!("../catalog.rs");
    let uses_it = source
        .lines()
        .filter(|l| !l.trim_start().starts_with("//"))
        .any(|l| l.to_ascii_lowercase().contains("webcache"));
    assert!(!uses_it, "no code names the browser cache");
}

proptest! {
    #[test]
    fn random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = pictures_in(&bytes, &wanted());
    }

    #[test]
    fn random_base64_of_random_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
        let _ = pictures_in(STANDARD.encode(&bytes).as_bytes(), &wanted());
    }

    #[test]
    fn random_json_shapes_never_panic(text in "[\\[\\]{}\":,a-z0-9 ]{0,400}") {
        let _ = pictures_in(STANDARD.encode(text.as_bytes()).as_bytes(), &wanted());
    }

    #[test]
    fn whatever_is_taken_is_on_the_epic_cdn(urls in proptest::collection::vec("[ -~]{0,80}", 0..8)) {
        let images: Vec<Value> = urls
            .iter()
            .flat_map(|u| [image("DieselGameBoxTall", u), image("DieselGameBox", u)])
            .collect();
        let found = pictures_in(&encode(&[item(ITEM, NAMESPACE, images)]), &wanted()).unwrap();
        for picture in found.values().flatten() {
            prop_assert!(is_cdn_url(&picture.url));
        }
    }
}

#[test]
fn the_pictures_survive_the_trip_through_the_plugin_protocol_json() {
    use asobia_api::loopback::LoopbackProvider;
    let host = host_with(encode(&[good_item()]));
    let direct = EpicProvider::default().scan(&host, &ScanRequest::default());
    let looped =
        LoopbackProvider::new(EpicProvider::default()).scan(&host, &ScanRequest::default());
    assert_eq!(direct, looped);
    assert_eq!(game_of(&direct.unwrap()).remote_assets.len(), 2);
}

#[test]
fn the_same_id_in_two_namespaces_is_two_items_and_the_pair_picks_one() {
    let other_ns = "ffffffffffffffffffffffffffffffff";
    let a = item(ITEM, NAMESPACE, vec![image("DieselGameBox", HERO)]);
    let b = item(
        ITEM,
        other_ns,
        vec![image(
            "DieselGameBox",
            "https://cdn1.epicgames.com/item/other/wide.jpg",
        )],
    );
    let file = encode(&[b, a]);
    let found = pictures_in(&file, &wanted()).unwrap();
    assert_eq!(found[&key()][0].url, HERO);
    let theirs = BTreeSet::from([Wanted {
        item_id: ITEM.into(),
        namespace: Some(other_ns.into()),
    }]);
    let found = pictures_in(&file, &theirs).unwrap();
    assert_eq!(
        found.values().next().unwrap()[0].url,
        "https://cdn1.epicgames.com/item/other/wide.jpg"
    );
}

#[test]
fn without_a_namespace_only_a_single_item_of_that_id_will_do() {
    let no_ns = BTreeSet::from([Wanted {
        item_id: ITEM.into(),
        namespace: None,
    }]);
    let one = encode(&[good_item()]);
    assert_eq!(pictures_in(&one, &no_ns).unwrap().len(), 1);
    let two = encode(&[
        good_item(),
        item(
            ITEM,
            "ffffffffffffffffffffffffffffffff",
            vec![image("DieselGameBox", HERO)],
        ),
    ]);
    assert!(pictures_in(&two, &no_ns).unwrap().is_empty(), "ambiguous");
    // A game that names a namespace never takes an item that names none.
    let bare = json!({"id": ITEM, "keyImages": [image("DieselGameBox", HERO)]});
    assert!(pictures_in(&encode(&[bare]), &wanted()).unwrap().is_empty());
}

#[test]
fn images_past_the_limit_are_read_past_not_built() {
    let mut images: Vec<Value> = (0..200_000)
        .map(|_| json!({"type": "Other", "url": "x"}))
        .collect();
    images.insert(0, image("DieselGameBox", HERO));
    let found = pictures_in(&encode(&[item(ITEM, NAMESPACE, images)]), &wanted()).unwrap();
    assert_eq!(found[&key()].len(), 1);
}
