//! The store's art in appinfo: `library_assets_full`, the logo's place and the icons.

use asobia_api::{LogoPin, LogoPosition, StoreArt};

use super::writer::{Node, Record, app, file, tree, with_common, with_section};
use super::*;

fn s(text: &str) -> Node {
    Node::Str(text.into())
}

/// `{"<language>": "<file>", ...}`
fn by_language(pairs: &[(&str, &str)]) -> Node {
    tree(pairs.iter().map(|(lang, name)| (*lang, s(name))).collect())
}

/// `library_assets_full` as Steam writes it for an app with a hashed hero.
fn assets_full(position: Node) -> Node {
    tree(vec![
        (
            "library_capsule",
            tree(vec![
                (
                    "image",
                    by_language(&[
                        ("english", "library_600x900.jpg"),
                        ("german", "library_600x900_german.jpg"),
                    ]),
                ),
                (
                    "image2x",
                    by_language(&[("english", "library_600x900_2x.jpg")]),
                ),
            ]),
        ),
        (
            "library_hero",
            tree(vec![(
                "image",
                by_language(&[(
                    "english",
                    "5925343a8312ea07f234d48170963aafae4158bf/library_hero.jpg",
                )]),
            )]),
        ),
        (
            "library_hero_blur",
            tree(vec![("image", by_language(&[("english", "blur.jpg")]))]),
        ),
        (
            "library_header",
            tree(vec![(
                "image",
                by_language(&[("english", "library_header.jpg")]),
            )]),
        ),
        (
            "library_logo",
            tree(vec![
                ("logo_position", position),
                ("image", by_language(&[("english", "logo.png")])),
                ("image2x", by_language(&[("english", "logo_2x.png")])),
            ]),
        ),
    ])
}

fn position(pin: &str, width: Node, height: Node) -> Node {
    tree(vec![
        ("pinned_position", s(pin)),
        ("width_pct", width),
        ("height_pct", height),
    ])
}

fn with_art(record: Record, position: Node) -> Record {
    with_common(
        record,
        vec![
            ("library_assets_full", assets_full(position)),
            ("icon", s("f568912870a4684f9ec76277a1a404dda6bab213")),
            ("clienticon", s("0123456789abcdef0123456789abcdef01234567")),
        ],
    )
}

fn art_of(version: u32, record: Record) -> StoreArt {
    let parsed = parse(&file(version, &[record])).unwrap();
    assert_eq!(parsed.bad_records, 0);
    parsed.apps.into_values().next().unwrap().art
}

#[test]
fn the_cover_hero_logo_icons_and_the_logos_place_are_kept() {
    for version in [40, 41] {
        let art = art_of(
            version,
            with_art(
                app(220, "Hashed", "Game"),
                position("BottomLeft", s("36.06"), Node::I32(100)),
            ),
        );
        assert_eq!(
            art,
            StoreArt {
                cover: Some("library_600x900.jpg".into()),
                hero: Some("5925343a8312ea07f234d48170963aafae4158bf/library_hero.jpg".into()),
                logo: Some("logo.png".into()),
                icon: Some("f568912870a4684f9ec76277a1a404dda6bab213".into()),
                client_icon: Some("0123456789abcdef0123456789abcdef01234567".into()),
                logo_position: Some(LogoPosition {
                    pin: LogoPin::BottomLeft,
                    width_pct: Some(36),
                    height_pct: Some(100),
                }),
            },
            "v{version}"
        );
    }
}

#[test]
fn a_percent_may_be_text_or_a_number_and_is_rounded() {
    for (width, height, want) in [
        (s("100"), s("100"), (Some(100), Some(100))),
        (Node::I32(26), Node::I32(37), (Some(26), Some(37))),
        (s("13.606981254040079"), Node::I32(50), (Some(14), Some(50))),
        (
            Node::U64(150),
            s("150.53191254998237"),
            (Some(150), Some(151)),
        ),
        // Not a percent we keep: zero, negative, past the cap, not a number.
        (s("0"), Node::I32(-5), (None, None)),
        (s("1e9"), s("NaN"), (None, None)),
        (s("wide"), Node::Float(-1.0), (None, None)),
        // A float, as a newer Steam may write it.
        (Node::Float(36.06), Node::Float(99.6), (Some(36), Some(100))),
        (
            Node::Float(f32::NAN),
            Node::Float(f32::INFINITY),
            (None, None),
        ),
    ] {
        let art = art_of(
            41,
            with_art(app(1, "A", "Game"), position("CenterCenter", width, height)),
        );
        let place = art.logo_position.unwrap();
        assert_eq!(place.pin, LogoPin::CenterCenter);
        assert_eq!((place.width_pct, place.height_pct), want);
    }
}

#[test]
fn the_four_pins_are_known_and_another_word_is_no_place() {
    for (word, pin) in [
        ("BottomLeft", Some(LogoPin::BottomLeft)),
        ("UpperCenter", Some(LogoPin::UpperCenter)),
        ("CenterCenter", Some(LogoPin::CenterCenter)),
        ("BottomCenter", Some(LogoPin::BottomCenter)),
        ("bottomcenter", Some(LogoPin::BottomCenter)),
        ("UpperLeft", None),
        ("", None),
    ] {
        let art = art_of(
            41,
            with_art(app(1, "A", "Game"), position(word, s("50"), s("50"))),
        );
        assert_eq!(art.logo_position.map(|p| p.pin), pin, "{word:?}");
    }
    // Without a `pinned_position`, the percents alone are no place.
    let art = art_of(
        41,
        with_art(app(1, "A", "Game"), tree(vec![("width_pct", s("50"))])),
    );
    assert_eq!(art.logo_position, None);
}

#[test]
fn english_first_then_the_double_size_then_another_language() {
    let only = |image: Node, double: Node| {
        let record = with_common(
            app(1, "A", "Game"),
            vec![(
                "library_assets_full",
                tree(vec![(
                    "library_logo",
                    tree(vec![("image", image), ("image2x", double)]),
                )]),
            )],
        );
        art_of(41, record).logo
    };
    assert_eq!(
        only(
            by_language(&[("schinese", "logo_schinese.png"), ("english", "logo.png")]),
            by_language(&[("english", "logo_2x.png")])
        )
        .as_deref(),
        Some("logo.png"),
        "English wins over a language written before it"
    );
    assert_eq!(
        only(
            by_language(&[("schinese", "logo_schinese.png")]),
            by_language(&[("english", "logo_2x.png")])
        )
        .as_deref(),
        Some("logo_2x.png")
    );
    assert_eq!(
        only(
            by_language(&[
                ("japanese", "logo_japanese.png"),
                ("koreana", "logo_koreana.png")
            ]),
            tree(vec![])
        )
        .as_deref(),
        Some("logo_japanese.png"),
        "the first other language"
    );
    assert_eq!(
        only(
            tree(vec![]),
            by_language(&[("koreana", "logo_koreana_2x.png")])
        )
        .as_deref(),
        Some("logo_koreana_2x.png")
    );
    assert_eq!(only(tree(vec![]), tree(vec![])), None);
}

#[test]
fn names_too_long_or_empty_are_not_kept() {
    let long = "a".repeat(crate::limits::MAX_ART_NAME_BYTES + 1);
    let record = with_common(
        app(1, "A", "Game"),
        vec![
            (
                "library_assets_full",
                tree(vec![(
                    "library_hero",
                    tree(vec![("image", by_language(&[("english", &long)]))]),
                )]),
            ),
            ("icon", s("")),
        ],
    );
    let parsed = parse(&file(41, &[record])).unwrap();
    assert_eq!(parsed.apps[&1].art, StoreArt::default());
}

#[test]
fn art_outside_library_assets_full_is_not_taken() {
    // The older `library_assets` repeats the place, and other sections use the same
    // words; `oslist` (and a launch entry's) sit beside the art and change nothing.
    let record = with_common(
        app(1, "A", "Game"),
        vec![
            ("oslist", s("windows,macos,linux")),
            (
                "library_assets",
                tree(vec![
                    ("library_capsule", s("en")),
                    ("logo_position", position("CenterCenter", s("10"), s("10"))),
                ]),
            ),
            ("header_image", by_language(&[("english", "header.jpg")])),
        ],
    );
    let record = with_section(
        record,
        "config",
        tree(vec![(
            "launch",
            tree(vec![(
                "0",
                tree(vec![
                    ("executable", s("game.exe")),
                    ("config", tree(vec![("oslist", s("windows"))])),
                ]),
            )]),
        )]),
    );
    let record = with_section(
        record,
        "extended",
        tree(vec![
            ("icon", s("0000000000000000000000000000000000000000")),
            (
                "library_assets_full",
                assets_full(position("BottomLeft", s("1"), s("1"))),
            ),
        ]),
    );
    let parsed = parse(&file(41, &[record])).unwrap();
    assert_eq!(parsed.bad_records, 0);
    let app = &parsed.apps[&1];
    assert_eq!(app.art, StoreArt::default());
    assert_eq!(app.name.as_deref(), Some("A"));
}

#[test]
fn the_first_of_a_repeated_key_wins() {
    let record = with_common(
        app(1, "A", "Game"),
        vec![
            ("icon", s("1111111111111111111111111111111111111111")),
            ("icon", s("2222222222222222222222222222222222222222")),
        ],
    );
    assert_eq!(
        art_of(41, record).icon.as_deref(),
        Some("1111111111111111111111111111111111111111")
    );
}
