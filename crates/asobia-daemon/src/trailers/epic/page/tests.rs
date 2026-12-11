//! The product page parser on made-up pages of the store's shape (no real store text).

use serde_json::{Value, json};

use super::*;

const CDN: &str = "https://cdn2.unrealengine.com";

/// Recipes as the store writes them: JSON in a string, outputs for a newer video.
fn recipes_with_outputs(id: &str) -> String {
    json!({"en-US": [
        {"recipe": "video-fmp4", "mediaRefId": "a1",
         "outputs": [{"contentType": "application/dash+xml", "key": "manifest",
                      "url": format!("https://media-cdn.epicgames.com/{id}/{id}.mpd")}]},
        {"recipe": "video-hls", "mediaRefId": "a2",
         "outputs": [{"contentType": "application/x-mpegURL", "key": "manifest",
                      "url": format!("https://media-cdn.epicgames.com/{id}/{id}.m3u8")},
                     {"contentType": "image/png", "key": "thumbnail",
                      "url": format!("{CDN}/still-{id}-1920x1080-abc.jpg")}]}]})
    .to_string()
}

/// A made-up product in the store's shape: a page before `home`, a game of its own.
fn product() -> Value {
    json!({
        "namespace": "ns0001",
        "_slug": "made-up-game",
        "pages": [
            {"_slug": "editions", "data": {"about": {"shortDescription": "not this page"}}},
            {"_slug": "home",
             "item": {"catalogId": "item0001", "appName": "MadeUpApp", "namespace": "ns0001",
                      "hasItem": true},
             "data": {
                "about": {
                    "shortDescription": "A <b>made-up</b> game &amp; its short text.",
                    "description": "# Heading\nA **bold** [link](https://evil.test/) and ![a picture](https://evil.test/a.png).",
                    "developerAttribution": "Made-Up Works",
                    "publisherAttribution": "Quiet Made-Up Games"
                },
                "meta": {
                    "releaseDate": "2025-03-19T04:00:00.000Z",
                    "customReleaseDate": "",
                    "developer": ["Made-Up Works"],
                    "publisher": ["Quiet Made-Up Games", "Second Made-Up Publisher"],
                    "tags": ["OPEN_WORLD", "RPG", "not a tag", 5]
                },
                "requirements": {"systems": [
                    {"systemType": "Mac", "details": [{"title": "OS", "minimum": "macOS"}]},
                    {"systemType": "Windows", "details": [
                        {"title": "OS", "minimum": "Windows 10 64-bit", "recommended": "Windows 11"},
                        {"title": "Memory", "minimum": "8 GB", "recommended": "16 GB"},
                        {"title": "Other", "recommended": "An SSD"}]}]},
                "gallery": {"galleryImages": [
                    {"src": format!("{CDN}/shot-00-1920x1080-0a1b2c.jpg"), "row": 1},
                    {"src": format!("{CDN}/shot-01-2560x1080-0a1b2d.png")},
                    {"src": format!("{CDN}/shot-02.jpg")}]},
                "carousel": {"items": [
                    {"video": {"type": "epicHosted", "recipes": recipes_with_outputs("v1")}},
                    // An older video: only media ids, no outputs. Its picture is the still.
                    {"image": {"src": format!("{CDN}/old-still-1920x1080-1.jpg")},
                     "video": {"type": "epicHosted",
                               "recipes": json!({"en-US": [{"recipe": "video-hls", "mediaRefId": "b"}]}).to_string()}},
                    // The same picture as the gallery's first: once.
                    {"image": {"src": format!("{CDN}/shot-00-1920x1080-0a1b2c.jpg")}}]},
                "hero": {"logoImage": {"src": format!("{CDN}/made-up-logo-2000x647-123.png")}}
             }}
        ]
    })
}

fn parse(value: &Value, english: bool) -> Option<Option<Page>> {
    page_of(value.to_string().as_bytes(), english)
}

fn home_data(value: &mut Value) -> &mut Value {
    &mut value["pages"][1]["data"]
}

#[test]
fn a_made_up_page_gives_text_screenshots_and_a_logo() {
    let page = parse(&product(), true).unwrap().unwrap();
    assert_eq!(
        page.keys,
        PageKeys {
            product_namespace: Some("ns0001".into()),
            namespace: Some("ns0001".into()),
            item_id: Some("item0001".into()),
            app_name: Some("MadeUpApp".into()),
        }
    );
    let about = page.about.clone().unwrap();
    assert_eq!(
        about.description.as_deref(),
        Some("A made-up game & its short text.")
    );
    assert_eq!(about.developers, ["Made-Up Works"]);
    assert_eq!(
        about.publishers,
        ["Quiet Made-Up Games", "Second Made-Up Publisher"]
    );
    assert_eq!(about.release.as_deref(), Some("2025-03-19"));
    assert_eq!(about.genres, ["Open World", "RPG"]);
    assert_eq!(
        about.requirements_min.as_deref(),
        Some("OS: Windows 10 64-bit\nMemory: 8 GB")
    );
    assert_eq!(
        about.requirements_rec.as_deref(),
        Some("OS: Windows 11\nMemory: 16 GB\nOther: An SSD")
    );
    // Gallery, then the video's still and the older video's picture; the repeat once.
    let urls: Vec<&str> = page.shots.iter().map(|s| s.url.as_str()).collect();
    assert_eq!(
        urls,
        [
            format!("{CDN}/shot-00-1920x1080-0a1b2c.jpg"),
            format!("{CDN}/shot-01-2560x1080-0a1b2d.png"),
            format!("{CDN}/shot-02.jpg"),
            format!("{CDN}/still-v1-1920x1080-abc.jpg"),
            format!("{CDN}/old-still-1920x1080-1.jpg"),
        ]
    );
    let refs = page.refs();
    let id_of = |name: &str| format!("s{}", shot_number(&format!("{CDN}/{name}")));
    assert_eq!(refs[1].id, id_of("shot-01-2560x1080-0a1b2d.png"));
    assert_eq!((refs[1].w, refs[1].h), (Some(2560), Some(1080)));
    assert_eq!((refs[2].w, refs[2].h), (None, None));
    // Nothing the window gets names a host or a path.
    let wire = serde_json::to_string(&refs).unwrap();
    assert!(
        !wire.contains("http") && !wire.contains("unrealengine"),
        "{wire}"
    );
    assert_eq!(
        page.logo_url().unwrap().as_str(),
        format!("{CDN}/made-up-logo-2000x647-123.png")
    );
    // The thumbnail is the store's own resize of the same picture.
    let full = page
        .shot_url(shot_number(&format!("{CDN}/shot-00-1920x1080-0a1b2c.jpg")))
        .unwrap();
    assert_eq!(
        thumb_url(&full).unwrap().as_str(),
        format!("{CDN}/shot-00-1920x1080-0a1b2c.jpg?resize=1&w=640&quality=medium")
    );
    assert!(page.shot_url(0).is_none() && page.shot_url(5).is_none());
}

#[test]
fn the_tags_are_english_words_only_in_english() {
    let page = parse(&product(), false).unwrap().unwrap();
    assert!(page.about.unwrap().genres.is_empty());
}

#[test]
fn the_long_description_is_markdown_made_plain_when_there_is_no_short_one() {
    let mut value = product();
    home_data(&mut value)["about"]["shortDescription"] = json!("");
    let about = parse(&value, true).unwrap().unwrap().about.unwrap();
    assert_eq!(
        about.description.as_deref(),
        Some("Heading\nA bold link and .")
    );
    // The attribution stands in for a meta without lists.
    let mut value = product();
    home_data(&mut value)["meta"] = json!({"developer": "not a list"});
    let about = parse(&value, true).unwrap().unwrap().about.unwrap();
    assert_eq!(about.developers, ["Made-Up Works"]);
    assert_eq!(about.release, None);
}

#[test]
fn a_page_of_one_namespace_is_matched_by_its_item_or_app() {
    let page = parse(&product(), true).unwrap().unwrap();
    assert!(page.is_for("ns0001", Some("item0001"), Some("Other")));
    assert!(page.is_for("ns0001", None, Some("MadeUpApp")));
    // A namespace shared by several games (as Fortnite's `fn`): another game's page.
    assert!(!page.is_for("ns0001", Some("item0002"), Some("OtherApp")));
    assert!(!page.is_for("ns0001", None, None));
    // Another namespace.
    assert!(!page.is_for("ns0002", Some("item0001"), Some("MadeUpApp")));
    // A page that names no item is taken on the namespace.
    let mut value = product();
    value["namespace"] = json!("");
    value["pages"][1]["item"] = json!({"catalogId": "", "appName": "", "namespace": ""});
    let page = parse(&value, true).unwrap().unwrap();
    assert!(page.is_for("ns0001", None, None));
    assert!(page.is_for("anything", Some("x"), None));
    // A key that is not a plain id never matches.
    let mut value = product();
    value["pages"][1]["item"] = json!({"catalogId": "../item0001", "appName": 7});
    let page = parse(&value, true).unwrap().unwrap();
    assert_eq!(page.keys.item_id.as_deref(), Some("?"));
    assert!(!page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")));
    // Codex review 3, red team L3: the answer's own namespace names another product; an
    // identity of the wrong type; an item that is no object.
    let mut value = product();
    value["namespace"] = json!("ns0002");
    let page = parse(&value, true).unwrap().unwrap();
    assert!(!page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")));
    for odd in [json!(7), json!(["ns0001"]), json!({"a": 1}), json!(true)] {
        let mut value = product();
        value["namespace"] = odd.clone();
        let page = parse(&value, true).unwrap().unwrap();
        assert!(
            !page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")),
            "{odd}"
        );
        let mut value = product();
        value["pages"][1]["item"]["catalogId"] = odd.clone();
        value["pages"][1]["item"]["appName"] = json!(null);
        let page = parse(&value, true).unwrap().unwrap();
        assert!(
            !page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")),
            "{odd}"
        );
        // An item that is no object (an object without the keys names nothing).
        if !odd.is_object() {
            let mut value = product();
            value["pages"][1]["item"] = odd.clone();
            let page = parse(&value, true).unwrap().unwrap();
            assert!(
                !page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")),
                "{odd}"
            );
        }
    }
    // Null is no value: taken as missing.
    let mut value = product();
    value["namespace"] = json!(null);
    value["pages"][1]["item"] = json!(null);
    let page = parse(&value, true).unwrap().unwrap();
    assert!(page.is_for("ns0001", None, None));
}

/// Codex review 4: a picture the store puts in front does not change what the others' ids
/// name.
#[test]
fn screenshot_ids_follow_the_picture_not_its_place() {
    let before = parse(&product(), true).unwrap().unwrap();
    let mut value = product();
    let shots = home_data(&mut value)["gallery"]["galleryImages"]
        .as_array_mut()
        .unwrap();
    shots.insert(
        0,
        json!({"src": format!("{CDN}/new-first-1920x1080-9.jpg")}),
    );
    let after = parse(&value, true).unwrap().unwrap();
    for shot in &before.shots {
        assert_eq!(after.shot_url(shot.n).unwrap().as_str(), shot.url);
    }
    assert_eq!(after.shots.len(), before.shots.len() + 1);
    assert_eq!(
        after.refs()[0].id,
        format!(
            "s{}",
            shot_number(&format!("{CDN}/new-first-1920x1080-9.jpg"))
        )
    );
}

#[test]
fn no_home_page_or_nothing_to_show_is_no_page_and_odd_answers_are_failures() {
    let mut value = product();
    value["pages"][1]["_slug"] = json!("dlc");
    assert_eq!(parse(&value, true), Some(None));
    let mut value = product();
    value["pages"][1]["data"] = json!({"about": {"title": "x"}});
    assert_eq!(parse(&value, true), Some(None));
    let mut value = product();
    value["pages"][1]["data"] = json!("text");
    assert_eq!(parse(&value, true), Some(None));
    // Not the API's shape.
    for odd in [
        b"<html>busy</html>".as_slice(),
        br#"{"error":true,"message":"Page was not found"}"#,
        br#"{"pages": {"home": 1}}"#,
        b"[]",
        b"",
    ] {
        assert_eq!(page_of(odd, true), None, "{}", String::from_utf8_lossy(odd));
    }
}

#[test]
fn recipes_that_are_not_json_or_videos_without_outputs_keep_only_their_picture() {
    let mut value = product();
    home_data(&mut value)["carousel"] = json!({"items": [
        {"image": {"src": format!("{CDN}/a-1920x1080-1.jpg")},
         "video": {"recipes": "{not json"}},
        {"image": {"src": format!("{CDN}/b-1920x1080-1.jpg")},
         "video": {"recipes": {"en-US": "an object, not a string"}}},
        {"image": {"src": format!("{CDN}/c-1920x1080-1.jpg")},
         "video": {"recipes": json!({"videoId": "x", "output": {"y": 1}}).to_string()}},
        // A still too long a text to read: its picture.
        {"image": {"src": format!("{CDN}/d-1920x1080-1.jpg")},
         "video": {"recipes": "x".repeat(MAX_RECIPES_BYTES + 1)}},
        // No picture at all.
        {"video": {"recipes": "{}"}}]});
    home_data(&mut value)["gallery"] = json!({});
    let page = parse(&value, true).unwrap().unwrap();
    let names: Vec<&str> = page
        .shots
        .iter()
        .map(|s| s.url.rsplit('/').next().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "a-1920x1080-1.jpg",
            "b-1920x1080-1.jpg",
            "c-1920x1080-1.jpg",
            "d-1920x1080-1.jpg"
        ]
    );
}

#[test]
fn a_square_logo_is_no_logo() {
    for square in [
        "made-up-ic1-400x400-5a2b.png",
        "made-up-icon-512x480-1.png",
        "tall-300x600-1.png",
    ] {
        let mut value = product();
        home_data(&mut value)["hero"]["logoImage"]["src"] = json!(format!("{CDN}/{square}"));
        let page = parse(&value, true).unwrap().unwrap();
        assert_eq!(page.logo, None, "{square}");
        assert_eq!(page.logo_url(), None, "{square}");
    }
    // A name without a size: the picture's own header decides later.
    let mut value = product();
    home_data(&mut value)["hero"]["logoImage"]["src"] = json!(format!("{CDN}/logo.png"));
    assert!(parse(&value, true).unwrap().unwrap().logo_url().is_some());
    assert!(logo_shape_ok(Some((350, 100))));
    assert!(!logo_shape_ok(Some((400, 400))));
    assert!(!logo_shape_ok(Some((120, 100))));
    assert!(logo_shape_ok(None));
}

#[test]
fn pictures_off_the_store_host_or_with_a_query_are_left_out() {
    let evil = [
        "http://cdn2.unrealengine.com/a.jpg",
        "https://evil.test/a.jpg",
        "https://cdn2.unrealengine.com.evil.test/a.jpg",
        "https://cdn2.unrealengine.com@evil.test/a.jpg",
        "https://cdn2.unrealengine.com:444/a.jpg",
        "https://user@cdn2.unrealengine.com/a.jpg",
        "https://cdn2.unrealengine.com/a.jpg?x=1",
        "https://cdn2.unrealengine.com/a.jpg#x",
        "https://cdn2.unrealengine.com\\@evil.test/a.jpg",
        "https://media-cdn.epicgames.com/a.jpg",
        "//cdn2.unrealengine.com/a.jpg",
        "file:///c:/a.jpg",
        "javascript:alert(1)",
        "",
    ];
    for url in evil {
        let mut value = product();
        let data = home_data(&mut value);
        data["gallery"] = json!({"galleryImages": [{"src": url}]});
        data["carousel"] = json!({"items": [{"image": {"src": url}}]});
        data["hero"] = json!({"logoImage": {"src": url}});
        let page = parse(&value, true).unwrap().unwrap();
        assert!(page.shots.is_empty(), "{url}");
        assert_eq!(page.logo, None, "{url}");
    }
    let long = format!("{CDN}/{}.jpg", "a".repeat(MAX_PICTURE_URL));
    assert_eq!(picture_url(&long), None);
}

#[test]
fn a_hostile_page_yields_no_data_and_no_crash() {
    // Huge strings and wrong types everywhere: nothing of them reaches the window but what
    // is cut to its bounds.
    let huge = "\u{202e}<script>x()</script>".repeat(100_000);
    let mut value = product();
    *home_data(&mut value) = json!({
        "about": {"shortDescription": huge, "description": 5,
                  "developerAttribution": ["x"], "publisherAttribution": null},
        "meta": {"releaseDate": "yesterday", "customReleaseDate": {"a": 1},
                 "developer": (0..10_000).map(|i| format!("dev {i}")).collect::<Vec<_>>(),
                 "publisher": 3, "tags": "RPG"},
        "requirements": {"systems": "Windows"},
        "gallery": {"galleryImages": (0..10_000).map(|i| json!({"src": format!("{CDN}/s{i}.jpg")})).collect::<Vec<_>>()},
        "carousel": {"items": {"a": 1}},
        "hero": {"logoImage": "not an object"}
    });
    let page = parse(&value, true).unwrap().unwrap();
    let about = page.about.unwrap();
    assert!(
        about
            .description
            .is_none_or(|d| d.chars().count() <= MAX_TEXT_CHARS)
    );
    assert_eq!(about.developers.len(), MAX_LIST_ITEMS);
    assert!(about.publishers.is_empty() && about.genres.is_empty());
    assert_eq!(about.release, None);
    assert_eq!(page.shots.len(), MAX_SCREENSHOTS);
    assert_eq!(page.logo, None);

    // Deep nesting: not read at all (serde_json's own limit), so a failure.
    let deep = format!("{}{}", "[".repeat(100_000), "]".repeat(100_000));
    assert_eq!(page_of(deep.as_bytes(), true), None);
    let deep_in_home = format!(
        r#"{{"pages":[{{"_slug":"home","data":{}{}}}]}}"#,
        "[".repeat(5000),
        "]".repeat(5000)
    );
    assert_eq!(page_of(deep_in_home.as_bytes(), true), None);
    // Wrong types at the top: no page or a failure, never a panic.
    for odd in [
        json!({"pages": [1, "home", null, {"_slug": 5}]}),
        json!({"pages": [{"_slug": "home", "data": {"about": [], "meta": [], "gallery": [],
                                                    "carousel": [], "hero": []}}]}),
        json!({"pages": [{"_slug": "home", "item": "x", "data": {"about": {"shortDescription": "Hi"}}}]}),
    ] {
        let _ = parse(&odd, true);
    }
}

#[test]
fn a_changed_cache_entry_is_checked_again() {
    let tampered = Page {
        keys: PageKeys {
            product_namespace: None,
            namespace: Some("a/b".into()),
            item_id: None,
            app_name: None,
        },
        about: Some(AboutText {
            description: Some(format!("a\u{0}b\u{202e}c{}", "x".repeat(5000))),
            developers: (0..40).map(|i| format!("d{i}")).collect(),
            ..AboutText::default()
        }),
        shots: vec![
            Shot {
                n: 1,
                url: "https://evil.test/a.jpg".into(),
                w: None,
                h: None,
            },
            Shot {
                n: 2,
                url: format!("{CDN}/b.jpg"),
                w: Some(0),
                h: Some(u32::MAX),
            },
            Shot {
                n: 2,
                url: format!("{CDN}/c.jpg"),
                w: None,
                h: None,
            },
        ],
        logo: Some("https://evil.test/logo.png".into()),
    }
    .checked();
    assert_eq!(tampered.keys.namespace.as_deref(), Some("?"));
    let about = tampered.about.unwrap();
    assert!(about.description.unwrap().starts_with("abcx"));
    assert_eq!(about.developers.len(), MAX_LIST_ITEMS);
    // Two good URLs, each its own number whatever the file said.
    assert_eq!(tampered.shots.len(), 2);
    assert_eq!(tampered.shots[0].n, shot_number(&format!("{CDN}/b.jpg")));
    assert_eq!((tampered.shots[0].w, tampered.shots[0].h), (None, None));
    assert_eq!(tampered.logo, None);
}

#[test]
fn sizes_come_from_the_file_names_last_size_part() {
    for (name, size) in [
        ("a-1920x1080-0a1b.jpg", Some((1920, 1080))),
        ("a-1200x1600-1200x1600-af.jpg", Some((1200, 1600))),
        ("a-400x400.png", Some((400, 400))),
        ("a.jpg", None),
        ("a-0x10-1.jpg", None),
        ("a-99999x10-1.jpg", None),
        ("a-x1080-1.jpg", None),
        ("a-1920x-1.jpg", None),
    ] {
        assert_eq!(size_of_name(&format!("{CDN}/{name}")), size, "{name}");
    }
}

#[test]
fn tags_become_words() {
    assert_eq!(tag_words("ROGUE_LITE").as_deref(), Some("Rogue Lite"));
    assert_eq!(tag_words("RPG").as_deref(), Some("RPG"));
    assert_eq!(tag_words("FIRST_PERSON").as_deref(), Some("First Person"));
    for bad in ["", "_", "lower", "A-B", "A B", &"A".repeat(41)] {
        assert_eq!(tag_words(bad), None, "{bad:?}");
    }
}

#[test]
fn dates_are_iso_dates_only() {
    assert_eq!(
        iso_date("2025-03-19T04:00:00.000Z").as_deref(),
        Some("2025-03-19")
    );
    for bad in [
        "",
        "2025",
        "25-03-19T",
        "2025-13-01",
        "2025-00-01",
        "1800-01-01",
        "2025-03-1é",
    ] {
        assert_eq!(iso_date(bad), None, "{bad:?}");
    }
}

/// Codex review (fixes, 8): a malformed identity field is not masked by a matching one.
#[test]
fn a_bad_identity_field_is_not_masked_by_a_matching_one() {
    let mut value = product();
    value["pages"][1]["item"]["catalogId"] = json!(5);
    let page = parse(&value, true).unwrap().unwrap();
    assert!(!page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")));
    let mut value = product();
    value["pages"][1]["item"]["appName"] = json!("../MadeUpApp");
    let page = parse(&value, true).unwrap().unwrap();
    assert!(!page.is_for("ns0001", Some("item0001"), Some("MadeUpApp")));
}

#[test]
fn screenshot_ids_are_plain_numbers_of_64_bits() {
    assert_eq!(shot_id("s0"), Some(0));
    assert_eq!(shot_id("s18446744073709551615"), Some(u64::MAX));
    for bad in [
        "",
        "s",
        "s01",
        "s-1",
        "s18446744073709551616",
        "t1",
        "m1",
        "s1 ",
        "s1/..",
        "S1",
    ] {
        assert_eq!(shot_id(bad), None, "{bad:?}");
    }
}
