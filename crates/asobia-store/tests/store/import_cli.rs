//! Importing the command line's `games.json` and `restores.json`.

use asobia_saves::SaveRule;
use asobia_store::{CliData, ImportReport, RestoreState, StoreError};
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
            restores_imported: 1,
            restores_skipped: 2,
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
fn another_format_or_a_bad_rule_is_refused() {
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

    std::fs::write(
        dir.path().join("games.json"),
        r#"{"format": 1, "games": {"local-x": {"title": "X", "rules": ["no placeholder"]}}}"#,
    )
    .unwrap();
    let data = CliData::read(dir.path()).unwrap();
    let s = TempStore::new();
    let err = s
        .store
        .write(move |w| w.import_cli_data(&data, Uuid::nil(), now()))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::Invalid { .. }), "{err}");
    // All or nothing: the game did not stay without its rules.
    assert!(!s.read(|r| r.has_game(&key("local-x"))));
}
