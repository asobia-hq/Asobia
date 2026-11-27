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

fn parse(yaml: &str) -> LudusaviManifest {
    LudusaviManifest::parse(yaml.as_bytes()).unwrap()
}

/// The problem that refused the only game of `yaml`.
fn only_refusal(yaml: &str) -> GameProblem {
    let manifest = parse(yaml);
    assert!(manifest.is_empty(), "the game should be refused: {yaml}");
    match manifest.refused_games() {
        [refused] => refused.problem,
        other => panic!("expected one refused game, got {other:?}"),
    }
}

fn bad_yaml_message(yaml: &str) -> String {
    match LudusaviManifest::parse(yaml.as_bytes()) {
        Err(SavesError::BadLudusavi(message)) => message,
        other => panic!("expected BadLudusavi for {yaml:?}, got {other:?}"),
    }
}

// ----- reading games ---------------------------------------------------------

#[test]
fn file_paths_become_rules_with_tags_and_conditions() {
    let manifest = sample();
    let game = manifest.game("Lantern Valley").unwrap();
    let texts: Vec<&str> = game.files.iter().map(|f| f.rule.as_str()).collect();
    assert_eq!(
        texts,
        [
            "<winAppData>/Lantern Valley/save*.dat",
            "<base>/settings.ini"
        ],
        "file order is kept"
    );
    assert_eq!(game.files[0].tags, [Tag::Save]);
    assert_eq!(
        game.files[0].when,
        [Condition {
            os: Some(Os::Windows),
            store: None
        }]
    );
    assert_eq!(game.files[1].tags, [Tag::Config]);
    assert!(game.files[1].when.is_empty());
}

#[test]
fn refused_paths_are_kept_with_the_reason() {
    let manifest = sample();
    let game = manifest.game("Lantern Valley").unwrap();
    let refused: Vec<(&str, &str)> = game
        .refused_files
        .iter()
        .map(|r| (r.text.as_str(), r.error.reason))
        .collect();
    assert_eq!(
        refused,
        [
            (
                "C:/Lantern/profile.sav",
                "must start with a folder placeholder such as <winAppData>"
            ),
            ("<winDocuments>/../Lantern", "'.' and '..' are not allowed"),
        ]
    );
    assert_eq!(game.refused_files[0].tags, [Tag::Save]);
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
    assert!(game.files.is_empty() && game.refused_files.is_empty());
    assert_eq!(
        game.registry,
        [RegistryRule {
            key: "HKEY_CURRENT_USER/Software/Paper Kite".into(),
            tags: vec![Tag::Save, Tag::Config],
            when: vec![Condition {
                os: None,
                store: Some(Store::Steam)
            }],
            listed_under_files: false,
        }]
    );
}

#[test]
fn registry_keys_listed_under_files_count_as_registry() {
    let yaml = "A:\n  files:\n    HKEY_CURRENT_USER/Software/A:\n      tags: [save]\n";
    let game = parse(yaml).game("A").unwrap().clone();
    assert!(game.files.is_empty() && game.refused_files.is_empty());
    assert_eq!(game.registry.len(), 1);
    assert!(game.registry[0].listed_under_files);
    assert_eq!(game.registry[0].tags, [Tag::Save]);
    let stats = parse(yaml).stats();
    assert_eq!(stats.registry_keys_under_files, 1);
    assert_eq!(stats.registry_only, 1);
    assert_eq!(stats.file_paths, 0);
    assert!(stats.refusals.is_empty());
}

#[test]
fn usable_rules_and_listed_locations_are_told_apart() {
    let manifest = sample();
    let with_rules = manifest.game("Lantern Valley").unwrap();
    assert!(with_rules.lists_any_location() && with_rules.has_usable_rules());
    let registry_only = manifest.game("Paper Kite").unwrap();
    assert!(registry_only.lists_any_location());
    assert!(!registry_only.has_usable_rules());
    let empty = manifest.game("Empty Shelf").unwrap();
    assert!(!empty.lists_any_location() && !empty.has_usable_rules());

    let only_refused = parse("A:\n  files:\n    C:/x: {}\n");
    let game = only_refused.game("A").unwrap();
    assert!(game.lists_any_location() && !game.has_usable_rules());
}

#[test]
fn the_game_placeholder_is_the_install_dir_or_the_name() {
    let yaml = "A:\n  installDir:\n    A1: {}\n    A2: {}\nB: {}\n";
    let manifest = parse(yaml);
    assert_eq!(
        manifest.game("A").unwrap().game_placeholder_values(),
        ["A1", "A2"]
    );
    assert_eq!(manifest.game("B").unwrap().game_placeholder_values(), ["B"]);
}

#[test]
fn numbers_in_text_places_stay_text() {
    let yaml = "1942:\n  installDir:\n    007: {}\n    2.0: {}\nOld:\n  alias: 1942\n";
    let manifest = parse(yaml);
    let game = manifest.game("1942").unwrap();
    assert_eq!(
        game.install_dirs,
        ["007", "2.0"],
        "keys keep their spelling"
    );
    assert_eq!(manifest.game("Old").unwrap().name, "1942");
}

// ----- lookup ----------------------------------------------------------------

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
    let manifest = parse("B:\n  id:\n    steamExtra: [5]\nA:\n  steam:\n    id: 5\n");
    let names: Vec<&str> = manifest
        .games_by_steam_id(5)
        .map(|g| g.name.as_str())
        .collect();
    assert_eq!(names, ["A", "B"], "in name order");
    assert_eq!(manifest.stats().shared_steam_ids, 1);
}

#[test]
fn an_alias_leads_to_its_game_one_step_only() {
    let manifest = sample();
    let alias = manifest.entries().find(|g| g.name == "Paper Kite Classic");
    assert_eq!(alias.unwrap().alias_of.as_deref(), Some("Paper Kite"));
    assert_eq!(
        manifest.game("Paper Kite Classic").unwrap().name,
        "Paper Kite"
    );
    assert!(manifest.game("No Such Game").is_none());
    assert!(manifest.game("paper kite").is_none(), "letter case counts");

    let looped = parse("A:\n  alias: B\nB:\n  alias: A\nC:\n  alias: Missing\n");
    assert!(looped.game("A").is_none(), "an alias chain must not loop");
    assert!(looped.game("C").is_none());
}

// ----- ids: no repeats, a cap, no copies per id -------------------------------

#[test]
fn ids_lose_repeats_and_keep_their_order() {
    let manifest = parse("A:\n  steam:\n    id: 3\n  id:\n    steamExtra: [9, 3, 7, 9, 1]\n");
    assert_eq!(manifest.game("A").unwrap().steam_ids, [3, 9, 7, 1]);
}

#[test]
fn many_ids_read_quickly_and_too_many_refuse_the_game() {
    // At the cap: read, without repeats, and fast (the old code compared
    // every id with every other one).
    let ids: Vec<String> = (0..MAX_IDS_PER_GAME)
        .map(|i| (i % 1000).to_string())
        .collect();
    let at_cap = format!("A:\n  id:\n    steamExtra: [{}]\n", ids.join(", "));
    let manifest = parse(&at_cap);
    assert_eq!(manifest.game("A").unwrap().steam_ids.len(), 1000);
    assert_eq!(manifest.games_by_steam_id(999).count(), 1);

    let over = format!("A:\n  id:\n    gogExtra: [{}, 1]\n", ids.join(", "));
    assert_eq!(
        only_refusal(&over),
        GameProblem {
            field: "gogExtra",
            problem: "lists too many ids"
        }
    );
}

#[test]
fn a_long_name_with_many_ids_is_indexed_without_copies() {
    let name = "N".repeat(MAX_NAME_BYTES);
    let ids: Vec<String> = (0..2000).map(|i| i.to_string()).collect();
    // `? name` is YAML's long-key form: plain keys stop at 1024 characters.
    let yaml = format!("? {name}\n:\n  id:\n    steamExtra: [{}]\n", ids.join(", "));
    let manifest = parse(&yaml);
    assert_eq!(manifest.games_by_steam_id(1999).next().unwrap().name, name);
    assert!(
        manifest
            .by_steam_id
            .values()
            .all(|positions| positions == &[0]),
        "the index holds positions, not names"
    );
}

#[test]
fn a_too_long_name_refuses_the_game_and_is_shortened() {
    let name = "N".repeat(MAX_NAME_BYTES + 1);
    let manifest = parse(&format!("? {name}\n:\n  steam:\n    id: 1\nOk: {{}}\n"));
    assert_eq!(manifest.len(), 1);
    let refused = &manifest.refused_games()[0];
    assert_eq!(refused.problem.field, "name");
    assert_eq!(refused.name.chars().count(), SHORT_NAME_CHARS + 3);
}

// ----- tolerance: what costs nothing, a game, or the file ---------------------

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
  launch: "now a string"
  steam:
    id: 7
    branch: beta
"#;
    let manifest = parse(yaml);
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
fn null_means_empty_everywhere() {
    let yaml = r#"
Bare:
  files:
    <base>/save:
    <base>/cfg: {}
    <base>/x:
      tags:
      when:
        -
        - os:
  registry:
  installDir:
  steam:
  id:
    steamExtra: [~, 5]
  cloud:
    steam:
  alias:
  notes:
    - message:
    - message: kept
Nothing:
"#;
    let manifest = parse(yaml);
    assert!(manifest.refused_games().is_empty());
    let game = manifest.game("Bare").unwrap();
    assert_eq!(game.files.len(), 3);
    assert!(game.files.iter().all(|f| f.tags.is_empty()));
    assert_eq!(
        game.files[2].when,
        [Condition::default(), Condition::default()]
    );
    assert_eq!(game.steam_ids, [5]);
    assert!(game.cloud.is_empty());
    assert_eq!(game.notes, ["kept"]);
    assert!(!manifest.game("Nothing").unwrap().lists_any_location());

    for empty in ["", "# only a comment\n", "---\n"] {
        assert!(parse(empty).is_empty(), "{empty:?}");
    }
}

#[test]
fn a_wrong_value_refuses_only_its_game() {
    for (bad, field, problem) in [
        (
            "cloud:\n    steam: partial",
            "cloud",
            "has a flag that is not true or false",
        ),
        (
            "steam:\n    id: -5",
            "steam",
            "has an id that is negative or too large",
        ),
        (
            "steam:\n    id: \"123\"",
            "steam",
            "has an id that is not a whole number",
        ),
        (
            "files:\n    <base>/a: {}\n    <base>/a: {}",
            "files",
            "lists the same key twice",
        ),
        ("files: [<base>/a]", "files", "is not a map"),
        ("files:\n    <base>/a: save", "entry", "is not a map"),
        (
            "files:\n    <base>/a:\n      tags: save",
            "tags",
            "is not a list",
        ),
        ("notes: [just text]", "notes", "is not a map"),
        ("alias: [A, B]", "alias", "is not text"),
        ("[1, 2]", "game", "is not a map"),
    ] {
        let yaml = format!("Broken:\n  {bad}\nFine:\n  steam:\n    id: 1\n");
        let manifest = parse(&yaml);
        assert_eq!(manifest.len(), 1, "{bad}");
        assert!(manifest.game("Fine").is_some(), "{bad}");
        let refused = &manifest.refused_games()[0];
        assert_eq!(refused.name, "Broken");
        assert_eq!(refused.problem, GameProblem { field, problem }, "{bad}");
    }
    let stats = parse("A:\n  cloud: 5\nB:\n  cloud: 6\n").stats();
    assert_eq!(stats.refused_games, 2);
    assert_eq!(stats.game_problems[0].count, 2);
    assert_eq!(stats.game_problems[0].examples, ["A", "B"]);
}

#[test]
fn structural_problems_refuse_the_whole_file() {
    for (bad, why) in [
        ("A:\n  files: [1, 2\n", "not YAML"),
        ("A: {}\nA: {}\n", "a game listed twice"),
        ("- just\n- a list\n", "not a map of games"),
        (
            "A:\n  files:\n    ? [a, b]\n    : {}\n",
            "a key that is not text",
        ),
    ] {
        let message = bad_yaml_message(bad);
        assert!(!message.is_empty(), "{why}");
    }
    let huge = vec![b'#'; MAX_MANIFEST_BYTES + 1];
    assert!(matches!(
        LudusaviManifest::parse(&huge),
        Err(SavesError::LudusaviTooLarge { .. })
    ));
}

#[test]
fn yaml_errors_say_where_without_library_advice() {
    let message = bad_yaml_message("A:\n  files: [1, 2\n");
    assert!(message.starts_with("line 2, column "), "{message}");
    let twice = bad_yaml_message("A: {}\nA: {}\n");
    assert!(twice.contains("listed twice"), "{twice}");
    for message in [message, twice] {
        assert!(!message.contains("Options"), "{message}");
        assert!(!message.contains("set "), "{message}");
        assert!(message.chars().count() <= MAX_REASON_CHARS + 40);
    }
}

#[test]
fn a_reader_is_cut_one_byte_past_the_limit() {
    // An endless source: the old way (read everything, then check) would
    // never return.
    let endless = std::io::repeat(b'#');
    assert!(matches!(
        LudusaviManifest::from_reader(endless),
        Err(SavesError::LudusaviTooLarge { .. })
    ));
    let manifest = LudusaviManifest::from_reader(SAMPLE.as_bytes()).unwrap();
    assert_eq!(manifest.len(), 4);
}

// ----- conditions --------------------------------------------------------------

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
    assert!(
        conditions_hold(&[Condition::default()], &Os::Windows, None),
        "a condition with no known field holds everywhere"
    );
}

#[test]
fn rules_for_other_systems_do_not_apply_on_windows() {
    let yaml = r#"
A:
  files:
    <home>/.local/share/a:
      when:
        - os: linux
        - os: mac
    <winAppData>/A:
      when:
        - os: windows
    <home>/Saved:
      when:
        - arch: arm
"#;
    let manifest = parse(yaml);
    let applies: Vec<bool> = manifest
        .game("A")
        .unwrap()
        .files
        .iter()
        .map(|f| f.applies_on(&Os::Windows, None))
        .collect();
    assert_eq!(applies, [false, true, true]);
    assert_eq!(manifest.stats().rules_not_for_windows, 1);
}

// ----- stats -------------------------------------------------------------------

#[test]
fn stats_count_games_rules_and_refusals() {
    let stats = sample().stats();
    assert_eq!(stats.entries, 4);
    assert_eq!(stats.aliases, 1);
    assert_eq!(stats.games, 3);
    assert_eq!(stats.refused_games, 0);
    assert_eq!(stats.with_files, 1);
    assert_eq!(stats.with_usable_rules, 1);
    assert_eq!(stats.without_usable_rules, 2);
    assert_eq!(stats.only_refused_files, 0);
    assert_eq!(stats.with_registry, 1);
    assert_eq!(stats.registry_only, 1);
    assert_eq!(stats.nothing_listed, 1);
    assert_eq!(stats.with_steam_id, 3);
    assert_eq!(stats.steam_ids, 4, "1001, 1002, 2001, 3001");
    assert_eq!(stats.shared_steam_ids, 0);
    assert_eq!(stats.with_gog_id, 1);
    assert_eq!(stats.file_paths, 4);
    assert_eq!(stats.usable_rules, 2);
    assert_eq!(stats.refused_paths, 2);
    assert_eq!(stats.registry_keys, 1);
    assert_eq!(stats.registry_keys_under_files, 0);
    assert_eq!(stats.rules_not_for_windows, 0);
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
    let stats = parse(yaml).stats();
    assert_eq!(stats.rules_with_store_user_id, 1);
    assert_eq!(stats.rules_with_brackets, 1);
    assert_eq!(stats.only_refused_files, 1);
    assert_eq!(stats.without_usable_rules, 1);
    assert_eq!(stats.refusals.len(), 1);
    assert_eq!(stats.refusals[0].count, 2);
    assert_eq!(stats.refusals[0].examples, ["C:/Games/x", "D:/Games/y"]);
}

#[test]
fn loose_keys_ignore_case_marks_and_punctuation() {
    assert_eq!(loose_key("DOOM™ Eternal"), "doom eternal");
    assert_eq!(loose_key("  Doom: Eternal!! "), "doom eternal");
    assert_eq!(
        loose_key("Ori & the Blind Forest"),
        "ori and the blind forest"
    );
    assert_eq!(loose_key("Ведьмак 3"), "ведьмак 3");
    assert_eq!(loose_key("™®"), "");
}

#[test]
fn games_are_found_by_a_loose_name_and_by_install_folder() {
    let yaml = r#"
Lantern Valley™:
  files:
    <base>/save.dat: {}
  installDir:
    LanternValley: {}
    Lantern Valley Demo: {}
Lantern: {alias: Lantern Valley™}
"#;
    let manifest = parse(yaml);
    let names = |found: Vec<&GameEntry>| found.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
    assert_eq!(
        names(manifest.games_by_loose_name("lantern valley").collect()),
        ["Lantern Valley™"]
    );
    assert_eq!(
        names(manifest.games_by_install_dir("LANTERNVALLEY").collect()),
        ["Lantern Valley™"]
    );
    assert_eq!(
        names(
            manifest
                .games_by_install_dir("lantern valley demo")
                .collect()
        ),
        ["Lantern Valley™"]
    );
    // Aliases are not indexed (their target is), and nothing else matches.
    assert_eq!(manifest.games_by_loose_name("Lantern").count(), 0);
    assert_eq!(manifest.games_by_install_dir("Valley").count(), 0);
}
