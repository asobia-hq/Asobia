//! Importing the command line's `games.json` and `restores.json`.

use asobia_saves::SaveRule;
use asobia_store::{
    CliData, CliRestore, ImportReport, RestoreRecord, RestoreState, SaveConfig, StoreError,
};
use uuid::Uuid;

use crate::support::*;

const VAULT: &str = "0193a5e2-7c1d-7000-8000-000000000001";

fn write_cli_files(dir: &std::path::Path) {
    std::fs::write(
        dir.join("games.json"),
        r#"{
          "format": 1,
          "games": {
            "local-mygame": {"title": "My Game", "rules": ["<winAppData>/MyGame"], "exclusions": ["**/*.log"]},
            "steam-10": {"title": "Ten", "rules": ["<winDocuments>/Ten"]}
          }
        }"#,
    )
    .unwrap();
    std::fs::write(
        dir.join("restores.json"),
        format!(
            r#"{{
              "format": 1,
              "restores": [
                {{"vault": "{VAULT}", "game": "local-mygame", "target": "{t}", "pre_restore": "{p1}", "state": "done", "at": "2026-11-17T10:00:00Z"}},
                {{"vault": "{other}", "game": "local-mygame", "target": "{t}", "pre_restore": "{p2}", "state": "done", "at": "2026-11-17T11:00:00Z"}},
                {{"vault": "{VAULT}", "game": "local-unknown", "target": "{t}", "pre_restore": "{p3}", "state": "done", "at": "2026-11-17T12:00:00Z"}}
              ]
            }}"#,
            t = Uuid::from_u128(1),
            p1 = Uuid::from_u128(11),
            p2 = Uuid::from_u128(12),
            p3 = Uuid::from_u128(13),
            other = Uuid::from_u128(99),
        ),
    )
    .unwrap();
}

#[test]
fn games_rules_and_restores_come_over_and_a_second_import_changes_nothing() {
    let s = TempStore::new();
    let data_dir = tempfile::tempdir().unwrap();
    write_cli_files(data_dir.path());
    let data = CliData::read(data_dir.path()).unwrap();
    let vault = Uuid::parse_str(VAULT).unwrap();

    let first = data.clone();
    let report = s.write(move |w| w.import_cli_data(&first, vault, now()));
    assert_eq!(
        report,
        ImportReport {
            games_added: 2,
            rules_set: 2,
            rules_kept: 0,
            restores_imported: 1,
            restores_skipped: 2,
            restores_refused: vec![],
            games_skipped: vec![],
        }
    );
    let game = s.read(|r| r.game(&key("local-mygame"))).unwrap();
    assert_eq!(game.title, "My Game");
    assert!(game.title_by_user);
    let config = s.read(|r| r.save_config(&key("local-mygame"))).unwrap();
    assert_eq!(
        config.rules,
        [SaveRule::parse("<winAppData>/MyGame").unwrap()]
    );
    assert_eq!(config.exclusions.len(), 1);
    let undo = s.read(|r| r.last_restore(&key("local-mygame"))).unwrap();
    assert_eq!(
        (undo.pre_restore, undo.state),
        (Uuid::from_u128(11), RestoreState::Done)
    );

    let report = s.write(move |w| w.import_cli_data(&data, vault, now()));
    assert_eq!(report.games_added, 0);
    assert_eq!(s.read(|r| r.games()).len(), 2);
    // The files are left as they were.
    assert!(data_dir.path().join("games.json").exists());
}

#[test]
fn missing_files_mean_nothing_to_import() {
    let empty = tempfile::tempdir().unwrap();
    let data = CliData::read(empty.path()).unwrap();
    assert!(data.games.is_empty() && data.restores.is_empty());
}

#[test]
fn another_format_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("games.json"),
        r#"{"format": 2, "games": {}}"#,
    )
    .unwrap();
    assert!(matches!(
        CliData::read(dir.path()),
        Err(StoreError::Invalid { .. })
    ));
}

#[test]
fn a_game_the_store_refuses_is_skipped_and_the_others_come_over() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("games.json"),
        r#"{"format": 1, "games": {
            "local-a": {"title": "A", "rules": ["<winAppData>/A"]},
            "local-x": {"title": "X", "rules": ["no placeholder"]},
            "local-y": {"title": "", "rules": ["<winAppData>/Y"]}
        }}"#,
    )
    .unwrap();
    let data = CliData::read(dir.path()).unwrap();
    let s = TempStore::new();
    let report = s.write(move |w| w.import_cli_data(&data, Uuid::nil(), now()));
    assert_eq!(report.games_skipped, [key("local-x")]);
    assert_eq!((report.games_added, report.rules_set), (2, 2));
    // The refused game left nothing behind, not even its card.
    assert!(!s.read(|r| r.has_game(&key("local-x"))));
    // An empty title falls back to the game key.
    assert_eq!(
        s.read(|r| r.game(&key("local-y"))).unwrap().title,
        "local-y"
    );
}

#[test]
fn errors_never_quote_the_files_values() {
    // A value that looks like a user folder must not reach the message.
    let secret = "SomeUserName";
    // A Windows profile folder as JSON text (`\\` per backslash), built at
    // run time so this file holds no user path itself.
    let folder = format!("C:\\\\{}\\\\{secret}", ["Us", "ers"].concat());
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("games.json"),
        format!(r#"{{"format": 1, "games": {{"{folder}": {{"title": "X", "rules": []}}}}}}"#),
    )
    .unwrap();
    let err = CliData::read(dir.path()).err().unwrap();
    let text = err.to_string();
    assert!(!text.contains(secret), "{text}");
    assert!(text.contains("line 1 column"), "{text}");

    std::fs::write(
        dir.path().join("games.json"),
        format!(r#"{{"format": 1, "games": {{"local-x": {{"title": "X", "rules": ["{folder}\\\\Saves"]}}}}}}"#),
    )
    .unwrap();
    let data = CliData::read(dir.path()).unwrap();
    let s = TempStore::new();
    let report = s.write(move |w| w.import_cli_data(&data, Uuid::nil(), now()));
    assert!(!format!("{report:?}").contains(secret));
}

#[test]
fn a_second_import_never_undoes_what_the_app_changed() {
    let dir = tempfile::tempdir().unwrap();
    let vault = Uuid::parse_str(VAULT).unwrap();
    let pre = Uuid::from_u128(21);
    std::fs::write(
        dir.path().join("games.json"),
        r#"{"format": 1, "games": {"local-x": {"title": "X", "rules": ["<winAppData>/X"]}}}"#,
    )
    .unwrap();
    std::fs::write(
        dir.path().join("restores.json"),
        format!(
            r#"{{"format": 1, "restores": [{{"vault": "{VAULT}", "game": "local-x", "target": "{t}", "pre_restore": "{pre}", "state": "started", "at": "2026-11-18T10:00:00Z"}}]}}"#,
            t = Uuid::from_u128(20),
        ),
    )
    .unwrap();
    let data = CliData::read(dir.path()).unwrap();
    let s = TempStore::new();
    let first = data.clone();
    s.write(move |w| w.import_cli_data(&first, vault, now()));

    // The app learns that the restore finished, and the user edits rules.
    s.write(move |w| {
        w.put_restore(&RestoreRecord {
            game: key("local-x"),
            target: Uuid::from_u128(20),
            pre_restore: pre,
            state: RestoreState::Done,
            at: at("2026-11-18T10:00:00Z"),
        })
    });
    let edited = SaveConfig {
        rules: vec![SaveRule::parse("<winAppData>/Y").unwrap()],
        ..SaveConfig::default()
    };
    let stored = edited.clone();
    s.write(move |w| w.set_save_config(&key("local-x"), &stored, now()));
    let mut card = s.read(|r| r.game(&key("local-x"))).unwrap();
    card.title = "Renamed".into();
    s.write(move |w| w.put_game(&card));

    let report = s.write(move |w| w.import_cli_data(&data, vault, now()));
    assert_eq!(
        (report.games_added, report.rules_set, report.rules_kept),
        (0, 0, 1)
    );
    assert_eq!(report.restores_imported, 0);
    assert_eq!(
        s.read(move |r| r.restore(pre)).unwrap().state,
        RestoreState::Done
    );
    assert_eq!(s.read(|r| r.save_config(&key("local-x"))), Some(edited));
    assert_eq!(
        s.read(|r| r.game(&key("local-x"))).unwrap().title,
        "Renamed"
    );
}

#[test]
fn an_import_moves_a_restore_forward() {
    let s = TempStore::new();
    let game = asobia_store::Game::new(key("local-x"), "X", now());
    s.write(move |w| w.put_game(&game));
    let pre = Uuid::from_u128(31);
    s.write(move |w| {
        w.put_restore(&RestoreRecord {
            game: key("local-x"),
            target: Uuid::from_u128(30),
            pre_restore: pre,
            state: RestoreState::Started,
            at: at("2026-11-18T10:00:00Z"),
        })
    });
    let vault = Uuid::parse_str(VAULT).unwrap();
    let data = CliData {
        games: Default::default(),
        restores: vec![CliRestore {
            vault,
            game: key("local-x"),
            target: Uuid::from_u128(30),
            pre_restore: pre,
            state: RestoreState::Failed,
            at: at("2026-11-18T10:00:00Z"),
        }],
    };
    let report = s.write(move |w| w.import_cli_data(&data, vault, now()));
    assert_eq!(report.restores_imported, 1);
    assert_eq!(
        s.read(move |r| r.restore(pre)).unwrap().state,
        RestoreState::Failed
    );
}

#[test]
fn a_restore_record_the_store_refuses_is_skipped_and_the_rest_imports() {
    let s = TempStore::new();
    let game = asobia_store::Game::new(key("local-x"), "X", now());
    s.write(move |w| w.put_game(&game));
    let vault = Uuid::parse_str(VAULT).unwrap();
    let record = |n: u128, time: &str| CliRestore {
        vault,
        game: key("local-x"),
        target: Uuid::from_u128(40),
        pre_restore: Uuid::from_u128(n),
        state: RestoreState::Done,
        at: at(time),
    };
    let data = CliData {
        games: Default::default(),
        // The middle one has a time the index cannot store.
        restores: vec![
            record(41, "2026-11-18T10:00:00Z"),
            record(42, "2300-01-01T00:00:00Z"),
            record(43, "2026-11-18T11:00:00Z"),
        ],
    };
    let report = s.write(move |w| w.import_cli_data(&data, vault, now()));
    assert_eq!(report.restores_imported, 2);
    assert_eq!(report.restores_refused, [Uuid::from_u128(42)]);
    assert!(s.read(|r| r.restore(Uuid::from_u128(43))).is_some());
    assert!(s.read(|r| r.restore(Uuid::from_u128(42))).is_none());
}
