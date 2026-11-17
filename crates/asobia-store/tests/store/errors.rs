//! Error codes are a promise to the window and to plugins: each error has
//! the number and key the spec's table gives, and the table lists them all.

use asobia_store::StoreError;

const SPEC: &str = include_str!("../../../../docs/spec/store.md");

/// One value of every variant. A new variant must be added here (the
/// match below does not compile otherwise) and to the spec's table.
fn every_error() -> Vec<StoreError> {
    let sqlite = || rusqlite::Error::QueryReturnedNoRows;
    let all = vec![
        StoreError::Sqlite(sqlite()),
        StoreError::NewerSchema { found: 2, known: 1 },
        StoreError::NotAsobia,
        StoreError::Migration {
            to: 2,
            source: sqlite(),
        },
        StoreError::Backup("x".into()),
        StoreError::Setup("x".into()),
        StoreError::NotFound { what: "game" },
        StoreError::Invalid {
            what: "x",
            reason: "y".into(),
        },
        StoreError::BadRow {
            table: "game",
            reason: "y".into(),
        },
        StoreError::GameHasSnapshots,
        StoreError::WriterGone,
        StoreError::WriterPanicked,
        StoreError::Io {
            action: "read",
            file: "games.json",
            source: std::io::Error::other("x"),
        },
        StoreError::Vault(asobia_saves::SavesError::VaultBusy),
        StoreError::NestedWrite,
        StoreError::Closed,
        StoreError::AccountInUse,
        StoreError::Duplicate { what: "session" },
        StoreError::OtherVault,
        StoreError::MigrationBrokeKeys { to: 2 },
        StoreError::OtherDatabase,
        StoreError::BadExternalId,
    ];
    for e in &all {
        // Exhaustive on purpose: a new variant breaks this until it is
        // listed above.
        match e {
            StoreError::Sqlite(_)
            | StoreError::NewerSchema { .. }
            | StoreError::NotAsobia
            | StoreError::Migration { .. }
            | StoreError::Backup(_)
            | StoreError::Setup(_)
            | StoreError::NotFound { .. }
            | StoreError::Invalid { .. }
            | StoreError::BadRow { .. }
            | StoreError::GameHasSnapshots
            | StoreError::WriterGone
            | StoreError::WriterPanicked
            | StoreError::Io { .. }
            | StoreError::Vault(_)
            | StoreError::NestedWrite
            | StoreError::Closed
            | StoreError::AccountInUse
            | StoreError::Duplicate { .. }
            | StoreError::OtherVault
            | StoreError::MigrationBrokeKeys { .. }
            | StoreError::OtherDatabase
            | StoreError::BadExternalId => {}
        }
    }
    all
}

/// The `| 1101 | `store.sqlite` | ... |` rows of the spec's table.
fn spec_table() -> Vec<(i32, String)> {
    let section = SPEC.split("## Error codes").nth(1).unwrap();
    section
        .lines()
        .filter_map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            let code = cells.get(1)?.parse().ok()?;
            let key = cells.get(2)?.trim_matches('`').to_owned();
            Some((code, key))
        })
        .collect()
}

#[test]
fn every_error_has_the_code_and_key_the_spec_gives() {
    let from_code: Vec<(i32, String)> = every_error()
        .iter()
        .map(|e| (e.code(), e.key().to_owned()))
        .collect();
    assert_eq!(from_code, spec_table());
    let mut codes: Vec<i32> = from_code.iter().map(|(c, _)| *c).collect();
    codes.dedup();
    assert_eq!(
        codes.len(),
        from_code.len(),
        "codes are unique and in order"
    );
}

#[test]
fn messages_never_carry_a_path() {
    // Built at run time so this file holds no path piece itself.
    let windows = [":", "\\"].concat();
    let linux = ["/", "home", "/"].concat();
    for e in every_error() {
        let text = e.to_string();
        assert!(!text.contains(&windows) && !text.contains(&linux), "{text}");
    }
}
