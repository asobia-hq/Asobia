//! Tests with small hand-written manifests. The real manifest is never
//! copied here (its data is CC BY-NC-SA, decision D10).

use super::*;

const SAMPLE: &str = r#"
Lantern Valley:
  files:
    <winAppData>/Lantern Valley/save*.dat:
      tags:
        - save
      when:
        - os: windows
    <base>/settings.ini:
      tags:
        - config
    "C:/Lantern/profile.sav":
      tags:
        - save
    <winDocuments>/../Lantern:
      tags:
        - save
  installDir:
    LanternValley: {}
  launch:
    <base>/lantern.exe:
      - when:
          - os: windows
            store: steam
  steam:
    id: 1001
  id:
    steamExtra:
      - 1002
  gog:
    id: 77
  cloud:
    steam: true
    gog: false
  notes:
    - message: Saves sync through the store.
Paper Kite:
  registry:
    HKEY_CURRENT_USER/Software/Paper Kite:
      tags:
        - save
        - config
      when:
        - store: steam
  steam:
    id: 2001
Paper Kite Classic:
  alias: Paper Kite
  steam:
    id: 9999
Empty Shelf:
  steam:
    id: 3001
"#;

fn sample() -> LudusaviManifest {
    LudusaviManifest::parse(SAMPLE.as_bytes()).unwrap()
}

#[test]
fn file_paths_become_rules_with_tags_and_conditions() {
    let manifest = sample();
    let game = manifest.game("Lantern Valley").unwrap();
    let texts: Vec<&str> = game.files.iter().map(|f| f.rule.as_str()).collect();
    assert_eq!(
        texts,
        [
            "<base>/settings.ini",
            "<winAppData>/Lantern Valley/save*.dat"
        ]
    );
    let save = &game.files[1];
    assert_eq!(save.tags, [Tag::Save]);
    assert_eq!(
        save.when,
        [Condition {
            os: Some(Os::Windows),
            store: None
        }]
    );
    assert_eq!(game.files[0].tags, [Tag::Config]);
    assert!(game.files[0].when.is_empty());
}

#[test]
fn refused_paths_are_kept_with_the_reason() {
    let manifest = sample();
    let game = manifest.game("Lantern Valley").unwrap();
    let refused: Vec<(&str, &str)> = game
        .refused
        .iter()
        .map(|r| (r.text.as_str(), r.error.reason))
        .collect();
    assert_eq!(
        refused,
        [
            ("<winDocuments>/../Lantern", "'.' and '..' are not allowed"),
            (
                "C:/Lantern/profile.sav",
                "must start with a folder placeholder such as <winAppData>"
            ),
        ]
    );
    assert_eq!(game.refused[0].tags, [Tag::Save]);
}

#[test]
fn ids_dirs_cloud_and_notes_are_read() {
    let manifest = sample();
    let game = manifest.game("Lantern Valley").unwrap();
    assert_eq!(game.install_dirs, ["LanternValley"]);
    assert_eq!(game.steam_ids, [1001, 1002]);
    assert_eq!(game.gog_ids, [77]);
    assert_eq!(game.cloud, [Store::Steam], "gog: false is not a cloud");
    assert_eq!(game.notes, ["Saves sync through the store."]);
}

#[test]
fn registry_keys_are_recognised_not_turned_into_rules() {
    let manifest = sample();
    let game = manifest.game("Paper Kite").unwrap();
    assert!(game.files.is_empty() && game.refused.is_empty());
    assert_eq!(
        game.registry,
        [RegistryRule {
            key: "HKEY_CURRENT_USER/Software/Paper Kite".into(),
            tags: vec![Tag::Save, Tag::Config],
            when: vec![Condition {
                os: None,
                store: Some(Store::Steam)
            }],
        }]
    );
    assert!(game.has_any_rules());
    assert!(!manifest.game("Empty Shelf").unwrap().has_any_rules());
}

#[test]
fn lookup_by_steam_id_covers_extra_ids() {
    let manifest = sample();
    let names = |id| {
        manifest
            .games_by_steam_id(id)
            .map(|g| g.name.as_str())
            .collect::<Vec<_>>()
    };
    assert_eq!(names(1001), ["Lantern Valley"]);
    assert_eq!(names(1002), ["Lantern Valley"]);
    assert_eq!(names(2001), ["Paper Kite"]);
    assert!(names(5).is_empty());
    assert!(
        names(9999).is_empty(),
        "the other fields of an alias are ignored"
    );
}

#[test]
fn steam_ids_listed_twice_find_both_games() {
    let yaml = "A:\n  steam:\n    id: 5\nB:\n  id:\n    steamExtra: [5]\n";
    let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
    let names: Vec<&str> = manifest
        .games_by_steam_id(5)
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(names, ["A", "B"]);
    assert_eq!(manifest.stats().shared_steam_ids, 1);
}

#[test]
fn an_alias_leads_to_its_game_one_step_only() {
    let manifest = sample();
    let alias = manifest.games().find(|g| g.name == "Paper Kite Classic");
    assert_eq!(alias.unwrap().alias_of.as_deref(), Some("Paper Kite"));
    assert_eq!(
        manifest.game("Paper Kite Classic").unwrap().name,
        "Paper Kite"
    );
    assert!(manifest.game("No Such Game").is_none());

    let yaml = "A:\n  alias: B\nB:\n  alias: A\nC:\n  alias: Missing\n";
    let looped = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
    assert!(looped.game("A").is_none(), "an alias chain must not loop");
    assert!(looped.game("C").is_none());
}

#[test]
fn unknown_fields_and_values_are_tolerated() {
    let yaml = r#"
Future Game:
  files:
    <home>/future:
      tags: [save, screenshots]
      when:
        - os: plan9
          store: itch
          arch: riscv
      priority: 3
  brandNewField:
    nested: [1, {deep: true}]
  steam:
    id: 7
    branch: beta
"#;
    let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
    let rule = &manifest.game("Future Game").unwrap().files[0];
    assert_eq!(rule.tags, [Tag::Save, Tag::Other("screenshots".into())]);
    assert_eq!(
        rule.when,
        [Condition {
            os: Some(Os::Other("plan9".into())),
            store: Some(Store::Other("itch".into())),
        }]
    );
}

#[test]
fn empty_entries_and_empty_files_are_valid() {
    let yaml = "Bare:\n  files:\n    <base>/save:\n    <base>/cfg: {}\n";
    let manifest = LudusaviManifest::parse(yaml.as_bytes()).unwrap();
    let game = manifest.game("Bare").unwrap();
    assert_eq!(game.files.len(), 2);
    assert!(
        game.files
            .iter()
            .all(|f| f.tags.is_empty() && f.when.is_empty())
    );

    for empty in ["", "# only a comment\n", "---\n"] {
        let manifest = LudusaviManifest::parse(empty.as_bytes()).unwrap();
        assert!(manifest.is_empty(), "{empty:?}");
    }
}

#[test]
fn broken_files_are_refused_whole() {
    for (bad, why) in [
        ("A:\n  steam:\n    id: not-a-number\n", "wrong type"),
        ("A:\n  files: [1, 2\n", "not YAML"),
        ("A: {}\nA: {}\n", "a game listed twice"),
        ("- just\n- a list\n", "not a map of games"),
    ] {
        let err = LudusaviManifest::parse(bad.as_bytes()).unwrap_err();
        assert!(matches!(err, SavesError::BadLudusavi(_)), "{why}: {err}");
    }
    let huge = vec![b'#'; MAX_MANIFEST_BYTES + 1];
    assert!(matches!(
        LudusaviManifest::parse(&huge),
        Err(SavesError::LudusaviTooLarge { .. })
    ));
}

#[test]
fn conditions_follow_the_manifest_meaning() {
    let windows_steam = Condition {
        os: Some(Os::Windows),
        store: Some(Store::Steam),
    };
    let linux = Condition {
        os: Some(Os::Linux),
        store: None,
    };
    let steam = Some(&Store::Steam);
    let only_windows_steam = std::slice::from_ref(&windows_steam);
    assert!(
        conditions_hold(&[], &Os::Mac, None),
        "no conditions: always"
    );
    assert!(conditions_hold(only_windows_steam, &Os::Windows, steam));
    assert!(!conditions_hold(only_windows_steam, &Os::Windows, None));
    assert!(!conditions_hold(only_windows_steam, &Os::Linux, steam));
    assert!(
        conditions_hold(&[windows_steam, linux], &Os::Linux, None),
        "any one condition is enough"
    );
}

#[test]
fn stats_count_games_rules_and_refusals() {
    let stats = sample().stats();
    assert_eq!(stats.entries, 4);
    assert_eq!(stats.aliases, 1);
    assert_eq!(stats.games, 3);
    assert_eq!(stats.with_files, 1);
    assert_eq!(stats.with_usable_files, 1);
    assert_eq!(stats.only_refused_files, 0);
    assert_eq!(stats.with_registry, 1);
    assert_eq!(stats.registry_only, 1);
    assert_eq!(stats.nothing_to_back_up, 1);
    assert_eq!(stats.with_steam_id, 3);
    assert_eq!(stats.steam_ids, 4, "1001, 1002, 2001, 3001");
    assert_eq!(stats.shared_steam_ids, 0);
    assert_eq!(stats.with_gog_id, 1);
    assert_eq!(stats.file_paths, 4);
    assert_eq!(stats.usable_rules, 2);
    assert_eq!(stats.refused_rules, 2);
    assert_eq!(stats.registry_keys, 1);
    assert_eq!(
        stats.rules_by_placeholder,
        BTreeMap::from([("base", 1), ("winAppData", 1)])
    );
    assert_eq!(stats.refusals.len(), 2);
    assert!(stats.refusals.iter().all(|g| g.count == 1));
    assert_eq!(stats.refusals[0].examples, ["<winDocuments>/../Lantern"]);
}

#[test]
fn stats_flag_store_user_ids_brackets_and_games_with_only_refusals() {
    let yaml = r#"
Odd Paths:
  files:
    <root>/userdata/<storeUserId>/1/remote: {}
    <base>/save[1-3].dat: {}
Only Bad:
  files:
    C:/Games/x: {}
    D:/Games/y: {}
"#;
    let stats = LudusaviManifest::parse(yaml.as_bytes()).unwrap().stats();
    assert_eq!(stats.rules_with_store_user_id, 1);
    assert_eq!(stats.rules_with_brackets, 1);
    assert_eq!(stats.only_refused_files, 1);
    assert_eq!(stats.refusals.len(), 1);
    assert_eq!(stats.refusals[0].count, 2);
    assert_eq!(stats.refusals[0].examples, ["C:/Games/x", "D:/Games/y"]);
}
