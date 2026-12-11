//! Every repository: what goes in comes back out, the foreign keys hold,
//! and a failed write leaves nothing behind.

use std::collections::BTreeMap;

use asobia_api::{
    AccountId, CopyRecord, ExternalId, HostPath, InstallState, PlaytimeRecord, ProviderId,
};
use asobia_saves::{Exclusion, SaveRule, SnapshotKind};
use asobia_store::{
    CopyId, EndReason, Game, MAX_SESSION_SECONDS, Playtime, RestoreRecord, RestoreState,
    SaveConfig, SessionOrigin, SnapshotRow, StoreError,
};
use proptest::prelude::*;
use uuid::Uuid;

use crate::support::*;

fn add_game(store: &TempStore, key_text: &str) {
    let game = Game::new(key(key_text), format!("Title of {key_text}"), now());
    store.write(move |w| w.put_game(&game));
}

// ----- games -----------------------------------------------------------------

#[test]
fn a_game_round_trips_with_its_external_ids() {
    let s = TempStore::new();
    let game = Game {
        title_by_user: true,
        favorite: true,
        hidden: true,
        no_save: true,
        ext: BTreeMap::from([
            ("steam".into(), "1245620".into()),
            ("pcgw".into(), "Elden_Ring".into()),
        ]),
        ..Game::new(
            key("steam-1245620"),
            "ELDEN RING\u{2122}",
            at("2026-11-16T18:02:55.123456789Z"),
        )
    };
    let stored = game.clone();
    s.write(move |w| w.put_game(&stored));
    assert_eq!(
        s.read(|r| r.game(&key("steam-1245620"))),
        Some(game.clone())
    );

    // put_game replaces every field, external ids included.
    let changed = Game {
        title: "Elden Ring".into(),
        favorite: false,
        ext: BTreeMap::from([("steam".into(), "1245620".into())]),
        ..game
    };
    let stored = changed.clone();
    s.write(move |w| w.put_game(&stored));
    assert_eq!(s.read(|r| r.game(&key("steam-1245620"))), Some(changed));
}

#[test]
fn hidden_and_no_save_move_on_their_own_and_only_together_with_the_row() {
    let s = TempStore::new();
    add_game(&s, "steam-10");
    // The two flags of the user's word: each call moves only its own.
    let hidden = key("steam-10");
    s.write(move |w| w.set_hidden(&hidden, true));
    let no_save = key("steam-10");
    s.write(move |w| w.set_no_save(&no_save, true));
    let game = s.read(|r| r.game(&key("steam-10"))).unwrap();
    assert!(game.hidden && game.no_save);
    // A row read and written back whole (what a scan does) keeps both.
    let read_back = game.clone();
    s.write(move |w| w.put_game(&read_back));
    let unhidden = key("steam-10");
    s.write(move |w| w.set_hidden(&unhidden, false));
    let back = key("steam-10");
    s.write(move |w| w.set_no_save(&back, false));
    assert!(!s.read(|r| r.game(&key("steam-10"))).unwrap().hidden);
    assert!(!s.read(|r| r.game(&key("steam-10"))).unwrap().no_save);

    // A game that is not there is not found, not made.
    let missing = key("steam-nope");
    let err = s
        .store
        .write(move |w| w.set_hidden(&missing, true))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::NotFound { .. }), "{err}");
    let missing = key("steam-nope");
    let err = s
        .store
        .write(move |w| w.set_no_save(&missing, true))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::NotFound { .. }), "{err}");
}

#[test]
fn games_are_listed_by_sort_title() {
    let s = TempStore::new();
    for (k, title) in [
        ("local-b", "the Witcher 3"),
        ("local-a", "ZZZ"),
        ("local-c", "Portal\u{2122} 2"),
    ] {
        let game = Game::new(key(k), title, now());
        s.write(move |w| w.put_game(&game));
    }
    let titles: Vec<String> = s.read(|r| r.games()).into_iter().map(|g| g.title).collect();
    assert_eq!(titles, ["Portal\u{2122} 2", "the Witcher 3", "ZZZ"]);
}

#[test]
fn add_game_if_missing_keeps_the_existing_row_but_adds_external_ids() {
    let s = TempStore::new();
    let user = Game {
        title_by_user: true,
        ..Game::new(key("steam-10"), "My Name For It", now())
    };
    s.write(move |w| w.put_game(&user));
    let from_vault = Game::from_vault(&game_info("steam-10", "Store Name"), now());
    let inserted = s.write(move |w| w.add_game_if_missing(&from_vault));
    assert!(!inserted);
    let game = s.read(|r| r.game(&key("steam-10"))).unwrap();
    assert_eq!(game.title, "My Name For It");
    assert_eq!(game.ext.get("steam").map(String::as_str), Some("10"));
}

#[test]
fn an_empty_title_is_refused() {
    let s = TempStore::new();
    let game = Game::new(key("local-x"), "   ", now());
    let err = s.store.write(move |w| w.put_game(&game)).err().unwrap();
    assert!(matches!(err, StoreError::Invalid { .. }), "{err}");
}

// ----- accounts and copies ---------------------------------------------------

#[test]
fn an_account_round_trips_and_keeps_its_first_sighting() {
    let s = TempStore::new();
    s.write(|w| w.put_account(&steam(), &account("111"), at("2026-01-01T00:00:00Z")));
    let mut renamed = account("111");
    renamed.display_name = Some("Somebody Else".into());
    renamed.most_recent = false;
    renamed.avatar = Some(HostPath::new(
        r"C:\Steam\config\avatarcache\76561198083722517.png",
    ));
    let stored = renamed.clone();
    s.write(move |w| w.put_account(&steam(), &stored, at("2026-02-01T00:00:00Z")));

    let back = s
        .read(|r| r.account(&steam(), &AccountId("111".into())))
        .unwrap();
    assert_eq!(back.account, renamed);
    assert_eq!(back.first_seen_at, at("2026-01-01T00:00:00Z"));
    assert_eq!(back.last_seen_at, at("2026-02-01T00:00:00Z"));
    assert_eq!(s.read(|r| r.accounts(&steam())).len(), 1);

    // An account whose avatar went away keeps no old path.
    let mut gone = account("111");
    gone.avatar = None;
    let gone = gone;
    s.write(move |w| w.put_account(&steam(), &gone, at("2026-03-01T00:00:00Z")));
    let back = s
        .read(|r| r.account(&steam(), &AccountId("111".into())))
        .unwrap();
    assert_eq!(back.account.avatar, None);
}

#[test]
fn copies_round_trip_in_every_install_state() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    s.write(|w| w.put_account(&steam(), &account("111"), now()));

    let installed = installed_copy("1");
    let incomplete = {
        let mut c = installed_copy("2");
        c.install = match c.install {
            InstallState::Installed(i) => InstallState::Incomplete(i),
            other => other,
        };
        c.account = Some(AccountId("111".into()));
        c
    };
    let not_installed = bare_copy("3");
    let unavailable = CopyRecord {
        install: InstallState::Unavailable,
        ..bare_copy("4")
    };
    for record in [installed, incomplete, not_installed, unavailable] {
        let stored = record.clone();
        let id = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &stored, now()));
        let back = s.read(move |r| r.copy(id)).unwrap();
        assert_eq!(back.record, record);
        assert_eq!(back.game, key("steam-1"));
        assert_eq!(back.removed_at, None);
        let found = s
            .read(|r| r.find_copy(&steam(), record.account.as_ref(), &record.external_id))
            .unwrap();
        assert_eq!(found.id, id);
    }
    assert_eq!(s.read(|r| r.copies_of_game(&key("steam-1"))).len(), 4);
}

#[test]
fn a_rescan_updates_the_same_copy_and_keeps_its_game() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    add_game(&s, "local-other");
    let first = s.write(|w| {
        w.put_copy(
            &key("steam-1"),
            &steam(),
            &bare_copy("1"),
            at("2026-01-01T00:00:00Z"),
        )
    });
    // A later scan names another game: the copy stays where it is.
    let second = s.write(|w| {
        w.put_copy(
            &key("local-other"),
            &steam(),
            &installed_copy("1"),
            at("2026-02-01T00:00:00Z"),
        )
    });
    assert_eq!(first, second);
    let copy = s.read(move |r| r.copy(first)).unwrap();
    assert_eq!(copy.game, key("steam-1"));
    assert_eq!(copy.record, installed_copy("1"));
    assert_eq!(copy.first_seen_at, at("2026-01-01T00:00:00Z"));
}

#[test]
fn the_same_external_id_with_and_without_an_account_are_two_copies() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    s.write(|w| w.put_account(&steam(), &account("111"), now()));
    let shared = s.write(|w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("1"), now()));
    let mut owned = bare_copy("1");
    owned.account = Some(AccountId("111".into()));
    let owned_id = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &owned, now()));
    assert_ne!(shared, owned_id);
    // And a second copy without an account is the first one again.
    let again = s.write(|w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("1"), now()));
    assert_eq!(again, shared);
}

#[test]
fn copies_a_scan_did_not_see_are_marked_removed_and_come_back() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    let old = s.write(|w| {
        w.put_copy(
            &key("steam-1"),
            &steam(),
            &bare_copy("1"),
            at("2026-01-01T00:00:00Z"),
        )
    });
    let scan_start = at("2026-02-01T00:00:00Z");
    let seen = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("2"), scan_start));
    let marked = s.write(move |w| w.mark_unseen_copies_removed(&steam(), scan_start, scan_start));
    assert_eq!(marked, 1);
    assert_eq!(
        s.read(move |r| r.copy(old)).unwrap().removed_at,
        Some(scan_start)
    );
    assert_eq!(s.read(move |r| r.copy(seen)).unwrap().removed_at, None);
    // Seen again: no longer removed.
    s.write(|w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("1"), now()));
    assert_eq!(s.read(move |r| r.copy(old)).unwrap().removed_at, None);
}

#[test]
fn installed_copies_a_scan_did_not_see_become_not_installed_and_stay() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    let before = at("2026-01-01T00:00:00Z");
    let installed =
        s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &installed_copy("1"), before));
    let owned = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("2"), before));
    let scan_start = at("2026-02-01T00:00:00Z");
    let seen =
        s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &installed_copy("3"), scan_start));
    let marked = s.write(move |w| w.mark_unseen_copies_not_installed(&steam(), scan_start));
    assert_eq!(marked, 1, "only the installed one not seen");
    let copy = s.read(move |r| r.copy(installed)).unwrap();
    assert_eq!(copy.record.install, InstallState::NotInstalled);
    assert_eq!(copy.record.save_roots.base, None, "no folder of it is kept");
    assert_eq!(copy.removed_at, None, "never removed");
    assert_eq!(
        s.read(move |r| r.copy(owned)).unwrap().record.install,
        InstallState::NotInstalled
    );
    assert!(matches!(
        s.read(move |r| r.copy(seen)).unwrap().record.install,
        InstallState::Installed(_)
    ));
    // Nothing more to mark the second time.
    assert_eq!(
        s.write(move |w| w.mark_unseen_copies_not_installed(&steam(), scan_start)),
        0
    );
}

#[test]
fn copies_a_scan_kept_are_not_removed_and_the_others_are() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    let before = at("2026-01-01T00:00:00Z");
    let kept = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("1"), before));
    let gone = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("2"), before));
    let scan_start = at("2026-02-01T00:00:00Z");
    let seen = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("3"), scan_start));
    let marked = s.write(move |w| {
        w.mark_unseen_copies_removed_except(
            &steam(),
            scan_start,
            scan_start,
            &[ExternalId("1".into()), ExternalId("9".into())],
        )
    });
    assert_eq!(marked, 1);
    assert_eq!(s.read(move |r| r.copy(kept)).unwrap().removed_at, None);
    assert_eq!(
        s.read(move |r| r.copy(gone)).unwrap().removed_at,
        Some(scan_start)
    );
    assert_eq!(s.read(move |r| r.copy(seen)).unwrap().removed_at, None);
}

#[test]
fn a_copy_needs_its_game_and_its_account() {
    let s = TempStore::new();
    let err = s
        .store
        .write(|w| w.put_copy(&key("steam-404"), &steam(), &bare_copy("1"), now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "game" }),
        "{err}"
    );

    add_game(&s, "steam-1");
    let mut record = bare_copy("1");
    record.account = Some(AccountId("999".into()));
    let err = s
        .store
        .write(move |w| w.put_copy(&key("steam-1"), &steam(), &record, now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "account" }),
        "{err}"
    );

    let empty = ProviderId(String::new());
    let err = s
        .store
        .write(move |w| w.put_copy(&key("steam-1"), &empty, &bare_copy("1"), now()))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::Invalid { .. }), "{err}");
}

#[test]
fn an_account_a_copy_uses_cannot_be_deleted_and_its_playtime_goes_with_it() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    s.write(|w| w.put_account(&steam(), &account("111"), now()));
    s.write(|w| w.put_account(&steam(), &account("222"), now()));
    let mut owned = bare_copy("1");
    owned.account = Some(AccountId("111".into()));
    s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &owned, now()));
    let err = s
        .store
        .write(|w| w.delete_account(&steam(), &AccountId("111".into())))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::AccountInUse), "{err}");
    assert!(
        s.read(|r| r.account(&steam(), &AccountId("111".into())))
            .is_some()
    );

    // Account 222 played the shared install of app 1.
    s.write(|w| w.put_copy(&key("steam-1"), &steam(), &bare_copy("1"), now()));
    let record = PlaytimeRecord {
        account: AccountId("222".into()),
        external_id: ExternalId("1".into()),
        minutes: 10,
        last_played_unix: None,
    };
    s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    let stored = s.read(|r| r.imported_playtime(&steam(), &AccountId("222".into()), "1"));
    assert_eq!(stored, Some(600));
    s.write(|w| w.delete_account(&steam(), &AccountId("222".into())));
    let left = s.read(|r| r.imported_playtime(&steam(), &AccountId("222".into()), "1"));
    assert_eq!(left, None);
    let err = s
        .store
        .write(|w| w.delete_account(&steam(), &AccountId("222".into())))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "account" }),
        "{err}"
    );
}

// ----- save rules -------------------------------------------------------------

#[test]
fn save_rules_round_trip_in_order_and_are_replaced_whole() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    let config = SaveConfig {
        rules: vec![
            SaveRule::parse("<winAppData>/Game/*.sav").unwrap(),
            SaveRule::parse("<winDocuments>/My Games/Game").unwrap(),
        ],
        exclusions: vec![Exclusion::parse("**/*.log").unwrap()],
        ludusavi_entry: Some("Game".into()),
        ludusavi_confirmed: true,
    };
    let stored = config.clone();
    s.write(move |w| w.set_save_config(&key("local-x"), &stored, now()));
    assert_eq!(s.read(|r| r.save_config(&key("local-x"))), Some(config));

    let smaller = SaveConfig {
        rules: vec![SaveRule::parse("<winAppData>/Other").unwrap()],
        ..SaveConfig::default()
    };
    let stored = smaller.clone();
    s.write(move |w| w.set_save_config(&key("local-x"), &stored, now()));
    assert_eq!(s.read(|r| r.save_config(&key("local-x"))), Some(smaller));

    assert!(s.write(|w| w.clear_save_config(&key("local-x"))));
    assert_eq!(s.read(|r| r.save_config(&key("local-x"))), None);
}

#[test]
fn save_rules_need_their_game() {
    let s = TempStore::new();
    let err = s
        .store
        .write(|w| w.set_save_config(&key("local-x"), &SaveConfig::default(), now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "game" }),
        "{err}"
    );
}

// ----- snapshots --------------------------------------------------------------

#[test]
fn a_recorded_snapshot_reads_back_as_its_manifest_says() {
    let s = TempStore::new();
    let v = TempVault::new();
    let game = game_info("steam-1", "Game One");
    let manifest = v.snapshot(
        &game,
        at("2026-11-16T18:02:55.123456789Z"),
        SnapshotKind::PreLaunch,
        &[("a.sav", b"one"), ("b.sav", b"three")],
        &["c.sav"],
    );
    let stored = manifest.clone();
    v.record(&s, &stored);

    let row = s.read(|r| r.snapshot(manifest.id)).unwrap();
    assert_eq!(row, SnapshotRow::from_manifest(&manifest, false));
    assert_eq!((row.file_count, row.bytes, row.failed_count), (2, 8, 1));
    assert!(!row.complete);
    assert_eq!(row.created_at, manifest.created_at);
    assert_eq!(row.manifest_ref().file_name, manifest.file_name());
    // The game came with it, as the manifest names it.
    let card = s.read(|r| r.game(&key("steam-1"))).unwrap();
    assert_eq!(
        (card.title.as_str(), card.ext.clone()),
        ("Game One", game.ext)
    );

    // Recording again changes nothing.
    let again = manifest.clone();
    v.record(&s, &again);
    assert_eq!(s.read(|r| r.all_snapshots()).len(), 1);
}

#[test]
fn pins_verification_and_forgetting_change_one_row() {
    let s = TempStore::new();
    let v = TempVault::new();
    let game = game_info("steam-1", "Game One");
    let older = v.snapshot(
        &game,
        at("2026-11-16T10:00:00Z"),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    let newer = v.snapshot(
        &game,
        at("2026-11-16T11:00:00Z"),
        SnapshotKind::PostExit,
        &[("a", b"2")],
        &[],
    );
    for m in [older.clone(), newer.clone()] {
        v.record(&s, &m);
    }
    let id = older.id;
    s.write(move |w| w.set_snapshot_pinned(id, true));
    s.write(move |w| w.set_snapshot_verified(id, at("2026-11-17T00:00:00Z")));
    let row = s.read(move |r| r.snapshot(id)).unwrap();
    assert!(row.pinned);
    assert_eq!(row.verified_at, Some(at("2026-11-17T00:00:00Z")));
    assert_eq!(
        s.read(|r| r.latest_snapshot(&key("steam-1"))).unwrap().id,
        newer.id
    );

    assert!(s.write(move |w| w.forget_snapshot(id)));
    assert!(!s.write(move |w| w.forget_snapshot(id)));
    let missing = Uuid::from_u128(7);
    let err = s
        .store
        .write(move |w| w.set_snapshot_pinned(missing, true))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "snapshot" }),
        "{err}"
    );
}

#[test]
fn a_game_with_snapshots_cannot_be_deleted_but_one_without_can() {
    let s = TempStore::new();
    let v = TempVault::new();
    let manifest = v.snapshot(
        &game_info("steam-1", "One"),
        now(),
        SnapshotKind::Manual,
        &[("a", b"1")],
        &[],
    );
    v.record(&s, &manifest);
    let err = s
        .store
        .write(|w| w.delete_game(&key("steam-1")))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::GameHasSnapshots), "{err}");
    assert!(s.read(|r| r.has_game(&key("steam-1"))));

    // Without snapshots, everything that hangs on the game goes with it.
    add_game(&s, "local-x");
    let copy = s.write(|w| {
        w.put_copy(
            &key("local-x"),
            &ProviderId("manual".into()),
            &bare_copy("x"),
            now(),
        )
    });
    s.write(|w| w.set_save_config(&key("local-x"), &SaveConfig::default(), now()));
    let session = Uuid::now_v7();
    s.write(move |w| {
        w.start_session(
            session,
            &key("local-x"),
            Some(copy),
            SessionOrigin::Asobia,
            now(),
        )
    });
    s.write(|w| w.delete_game(&key("local-x")));
    assert!(s.read(move |r| r.copy(copy)).is_none());
    assert!(s.read(move |r| r.session(session)).is_none());
    assert!(s.read(|r| r.save_config(&key("local-x"))).is_none());
    assert!(s.store.check().unwrap().is_ok());
}

// ----- sessions and playtime --------------------------------------------------

#[test]
fn a_session_runs_from_start_to_end() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    let copy = s.write(|w| w.put_copy(&key("steam-1"), &steam(), &installed_copy("1"), now()));
    let id = Uuid::now_v7();
    let start = at("2026-11-18T10:00:00Z");
    s.write(move |w| {
        w.start_session(
            id,
            &key("steam-1"),
            Some(copy),
            SessionOrigin::Outside,
            start,
        )
    });
    assert_eq!(s.read(|r| r.open_sessions()).len(), 1);

    // A second open session of the same game is refused.
    let other = Uuid::now_v7();
    let err = s
        .store
        .write(move |w| w.start_session(other, &key("steam-1"), None, SessionOrigin::Asobia, start))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::Invalid { .. }), "{err}");

    s.write(move |w| w.touch_session(id, at("2026-11-18T10:01:00Z"), 60));
    s.write(move |w| w.end_session(id, at("2026-11-18T10:30:00Z"), 1700, EndReason::Exited));
    let session = s.read(move |r| r.session(id)).unwrap();
    assert_eq!(session.copy, Some(copy));
    assert_eq!(session.origin, SessionOrigin::Outside);
    assert_eq!(session.played_s, 1700);
    assert_eq!(session.ended_at, Some(at("2026-11-18T10:30:00Z")));
    assert_eq!(session.end_reason, Some(EndReason::Exited));
    assert!(s.read(|r| r.open_sessions()).is_empty());

    // An ended session takes no more heartbeats.
    let err = s
        .store
        .write(move |w| w.touch_session(id, now(), 1))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::NotFound { .. }), "{err}");
}

#[test]
fn open_sessions_are_closed_at_their_last_heartbeat() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    let id = Uuid::now_v7();
    s.write(move |w| {
        w.start_session(
            id,
            &key("steam-1"),
            None,
            SessionOrigin::Asobia,
            at("2026-11-18T10:00:00Z"),
        )
    });
    s.write(move |w| w.touch_session(id, at("2026-11-18T11:00:00Z"), 3600));
    assert_eq!(s.write(|w| w.close_open_sessions()), 1);
    let session = s.read(move |r| r.session(id)).unwrap();
    assert_eq!(session.ended_at, Some(at("2026-11-18T11:00:00Z")));
    assert_eq!(session.end_reason, Some(EndReason::ClosedAtStart));
    assert_eq!(s.write(|w| w.close_open_sessions()), 0);
}

#[test]
fn closing_the_sessions_of_one_game_leaves_the_others_open() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    add_game(&s, "steam-2");
    let (one, two) = (Uuid::now_v7(), Uuid::now_v7());
    for (id, game) in [(one, "steam-1"), (two, "steam-2")] {
        s.write(move |w| {
            w.start_session(
                id,
                &key(game),
                None,
                SessionOrigin::Asobia,
                at("2026-11-18T10:00:00Z"),
            )
        });
    }
    s.write(move |w| w.touch_session(one, at("2026-11-18T10:30:00Z"), 1800));
    assert_eq!(
        s.write(|w| w.close_open_sessions_of_game(&key("steam-1"))),
        1
    );
    let closed = s.read(move |r| r.session(one)).unwrap();
    assert_eq!(closed.ended_at, Some(at("2026-11-18T10:30:00Z")));
    assert_eq!(closed.end_reason, Some(EndReason::ClosedAtStart));
    let other = s.read(move |r| r.session(two)).unwrap();
    assert_eq!(other.ended_at, None);
    assert_eq!(
        s.write(|w| w.close_open_sessions_of_game(&key("steam-1"))),
        0
    );
}

#[test]
fn playtime_is_the_larger_count_never_the_sum() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    s.write(|w| w.put_copy(&key("steam-1"), &steam(), &installed_copy("1"), now()));
    for acc in ["111", "222"] {
        s.write(move |w| w.put_account(&steam(), &account(acc), now()));
    }
    // The store counts 10 + 20 minutes over two accounts.
    for (acc, minutes) in [("111", 10), ("222", 20)] {
        let record = PlaytimeRecord {
            account: AccountId(acc.into()),
            external_id: ExternalId("1".into()),
            minutes,
            last_played_unix: Some(1_763_000_000),
        };
        s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    }
    // Asobia counted 20 minutes itself.
    let id = Uuid::now_v7();
    s.write(move |w| {
        w.start_session(
            id,
            &key("steam-1"),
            None,
            SessionOrigin::Asobia,
            at("2026-11-18T10:00:00Z"),
        )
    });
    s.write(move |w| w.end_session(id, at("2026-11-18T10:20:00Z"), 1200, EndReason::Exited));

    let playtime = s.read(|r| r.playtime(&key("steam-1")));
    assert_eq!(
        playtime,
        Playtime {
            own_seconds: 1200,
            imported_seconds: 1800,
            last_played_at: Some(at("2026-11-18T10:20:00Z")),
        }
    );
    assert_eq!(playtime.shown_seconds(), 1800);

    // A new import replaces the old one for that account.
    let record = PlaytimeRecord {
        account: AccountId("111".into()),
        external_id: ExternalId("1".into()),
        minutes: 0,
        last_played_unix: None,
    };
    s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    assert_eq!(
        s.read(|r| r.playtime(&key("steam-1"))).imported_seconds,
        1200
    );
}

/// An account the login list no longer names is kept, and the library can leave its
/// hours out: `playtime_counting` skips what `include` refuses, the rows stay.
#[test]
fn playtime_can_leave_out_accounts_without_deleting_their_counts() {
    let s = TempStore::new();
    add_game(&s, "steam-1");
    s.write(|w| w.put_copy(&key("steam-1"), &steam(), &installed_copy("1"), now()));
    for (acc, minutes, played) in [("111", 10, 1_763_000_000), ("222", 20, 1_764_000_000)] {
        s.write(move |w| w.put_account(&steam(), &account(acc), now()));
        let record = PlaytimeRecord {
            account: AccountId(acc.into()),
            external_id: ExternalId("1".into()),
            minutes,
            last_played_unix: Some(played),
        };
        s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    }
    let without_222 =
        s.read(|r| r.playtime_counting(&key("steam-1"), |_, account| account.0 != "222"));
    assert_eq!(without_222.imported_seconds, 600);
    assert_eq!(
        without_222.last_played_at.map(|t| t.as_second()),
        Some(1_763_000_000),
        "the left-out account's last play is left out too"
    );
    // Nothing is deleted, and counting everyone is `playtime`.
    assert_eq!(
        s.read(|r| r.playtime_counting(&key("steam-1"), |_, _| true)),
        s.read(|r| r.playtime(&key("steam-1")))
    );
    assert_eq!(
        s.read(|r| r.playtime(&key("steam-1"))).imported_seconds,
        1800
    );
}

/// `in_login_list` is stored as the scan said it; a scan that does not know it (`None`)
/// keeps what was known, so one unreadable login list does not undo the marks.
#[test]
fn the_login_list_mark_of_an_account_is_kept_when_a_scan_does_not_know_it() {
    let s = TempStore::new();
    let mark = |s: &TempStore, value: Option<bool>| {
        let mut a = account("111");
        a.in_login_list = value;
        s.write(move |w| w.put_account(&steam(), &a, now()));
        s.read(|r| r.account(&steam(), &AccountId("111".into())))
            .unwrap()
            .account
            .in_login_list
    };
    assert_eq!(mark(&s, None), None);
    assert_eq!(mark(&s, Some(false)), Some(false));
    assert_eq!(mark(&s, None), Some(false), "unknown keeps the mark");
    assert_eq!(mark(&s, Some(true)), Some(true), "named again");
}

#[test]
fn playtime_of_an_unknown_account_is_refused() {
    let s = TempStore::new();
    let record = PlaytimeRecord {
        account: AccountId("111".into()),
        external_id: ExternalId("1".into()),
        minutes: 1,
        last_played_unix: None,
    };
    let err = s
        .store
        .write(move |w| w.put_playtime_import(&steam(), &record, now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "account" }),
        "{err}"
    );
}

// ----- restores and settings --------------------------------------------------

#[test]
fn the_undo_point_is_the_newest_restore_that_did_not_fail() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    let record = |n: u128, state, time: &str| RestoreRecord {
        game: key("local-x"),
        target: Uuid::from_u128(100 + n),
        pre_restore: Uuid::from_u128(n),
        state,
        at: at(time),
    };
    let done = record(1, RestoreState::Done, "2026-11-18T10:00:00Z");
    let failed = record(2, RestoreState::Failed, "2026-11-18T11:00:00Z");
    for r in [done.clone(), failed] {
        s.write(move |w| w.put_restore(&r));
    }
    assert_eq!(s.read(|r| r.last_restore(&key("local-x"))), Some(done));

    // A started one is newer: undo must see it (and refuse).
    let started = record(3, RestoreState::Started, "2026-11-18T12:00:00Z");
    let stored = started.clone();
    s.write(move |w| w.put_restore(&stored));
    assert_eq!(
        s.read(|r| r.last_restore(&key("local-x"))),
        Some(started.clone())
    );
    // It finishes: the same record is updated in place.
    let finished = RestoreRecord {
        state: RestoreState::Done,
        ..started
    };
    let stored = finished.clone();
    s.write(move |w| w.put_restore(&stored));
    assert_eq!(s.read(|r| r.restore(Uuid::from_u128(3))), Some(finished));
}

#[test]
fn settings_hold_any_json_value() {
    let s = TempStore::new();
    s.write(|w| w.set_setting("saves.strict", &true, now()));
    s.write(|w| w.set_setting("saves.budget", &BTreeMap::from([("gb", 1)]), now()));
    assert_eq!(s.read(|r| r.setting::<bool>("saves.strict")), Some(true));
    assert_eq!(
        s.read(|r| r.setting::<BTreeMap<String, i32>>("saves.budget")),
        Some(BTreeMap::from([("gb".into(), 1)]))
    );
    assert!(s.write(|w| w.remove_setting("saves.strict")));
    assert_eq!(s.read(|r| r.setting::<bool>("saves.strict")), None);
    // A value of the wrong type is an error, not a silent default.
    let err = s
        .store
        .read(|r| r.setting::<String>("saves.budget"))
        .err()
        .unwrap();
    assert!(matches!(err, StoreError::BadRow { .. }), "{err}");
}

// ----- transactions -------------------------------------------------------------

#[test]
fn a_write_that_fails_leaves_nothing_behind() {
    let s = TempStore::new();
    let result = s.store.write(|w| {
        w.put_game(&Game::new(key("local-a"), "A", now()))?;
        // Fails after the first change.
        w.put_copy(&key("local-missing"), &steam(), &bare_copy("1"), now())
    });
    assert!(result.is_err());
    assert!(!s.read(|r| r.has_game(&key("local-a"))));
}

#[test]
fn a_write_that_panics_is_rolled_back_and_the_writer_goes_on() {
    let s = TempStore::new();
    let result: Result<(), StoreError> = s.store.write(|w| {
        w.put_game(&Game::new(key("local-a"), "A", now()))?;
        panic!("a bug in a write closure");
    });
    assert!(matches!(result, Err(StoreError::WriterPanicked)));
    assert!(!s.read(|r| r.has_game(&key("local-a"))));
    add_game(&s, "local-b");
    assert!(s.read(|r| r.has_game(&key("local-b"))));
}

#[test]
fn a_writer_sees_its_own_changes() {
    let s = TempStore::new();
    let seen = s.write(|w| {
        w.put_game(&Game::new(key("local-a"), "A", now()))?;
        w.reader().has_game(&key("local-a"))
    });
    assert!(seen);
}

#[test]
fn error_codes_and_keys_are_stable() {
    assert_eq!(StoreError::GameHasSnapshots.code(), 1110);
    assert_eq!(
        StoreError::GameHasSnapshots.key(),
        "store.game_has_snapshots"
    );
    assert_eq!(StoreError::WriterGone.code(), 1111);
}

// ----- properties ---------------------------------------------------------------

fn any_key() -> impl Strategy<Value = String> {
    "[a-z0-9]{1,8}(-[a-z0-9]{1,8}){0,3}"
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]

    #[test]
    fn any_game_round_trips(
        k in any_key(),
        title in "\\PC{1,40}",
        flags in any::<(bool, bool, bool)>(),
        ext in proptest::collection::btree_map("[a-z]{1,6}", "\\PC{0,12}", 0..4),
        nanos in 0i64..4_000_000_000_000_000_000,
    ) {
        prop_assume!(!title.trim().is_empty());
        let s = TempStore::new();
        let game = Game {
            title_by_user: flags.0,
            favorite: flags.1,
            hidden: flags.2,
            ext,
            ..Game::new(key(&k), title, jiff::Timestamp::from_nanosecond(i128::from(nanos)).unwrap())
        };
        let stored = game.clone();
        s.write(move |w| w.put_game(&stored));
        prop_assert_eq!(s.read(|r| r.game(&game.key)), Some(game));
    }

    #[test]
    fn any_copy_round_trips(
        app_id in "[0-9]{1,10}",
        title in proptest::option::of("\\PC{0,30}"),
        size in proptest::option::of(0u64..=i64::MAX as u64),
        build in proptest::option::of("\\PC{0,10}"),
        installed in any::<bool>(),
        cloud in proptest::option::of(any::<bool>()),
    ) {
        let s = TempStore::new();
        add_game(&s, "steam-1");
        let mut record = installed_copy(&app_id);
        record.title = title;
        if installed {
            if let InstallState::Installed(i) = &mut record.install {
                i.size_bytes = size;
                i.build = build;
            }
        } else {
            record.install = InstallState::NotInstalled;
        }
        record.cloud.store_cloud = cloud;
        let stored = record.clone();
        let id: CopyId = s.write(move |w| w.put_copy(&key("steam-1"), &steam(), &stored, now()));
        prop_assert_eq!(s.read(move |r| r.copy(id)).unwrap().record, record);
    }
}

// ----- sessions under a clock that jumps ------------------------------------------

#[test]
fn a_clock_set_back_never_moves_a_session_backwards() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    let id = Uuid::now_v7();
    s.write(move |w| {
        w.start_session(
            id,
            &key("local-x"),
            None,
            SessionOrigin::Asobia,
            at("2026-11-18T12:00:00Z"),
        )
    });
    s.write(move |w| w.touch_session(id, at("2026-11-18T13:00:00Z"), 3600));
    // The clock jumps back half an hour (an NTP fix) and the count is late.
    s.write(move |w| w.touch_session(id, at("2026-11-18T12:30:00Z"), 1800));
    let session = s.read(move |r| r.session(id)).unwrap();
    assert_eq!(session.last_seen_at, at("2026-11-18T13:00:00Z"));
    assert_eq!(session.played_s, 3600);

    // An end before the last heartbeat ends at the heartbeat.
    s.write(move |w| w.end_session(id, at("2026-11-18T12:10:00Z"), 10, EndReason::Exited));
    let session = s.read(move |r| r.session(id)).unwrap();
    assert_eq!(session.ended_at, Some(at("2026-11-18T13:00:00Z")));
    assert_eq!(session.last_seen_at, at("2026-11-18T13:00:00Z"));
    assert_eq!(session.played_s, 3600);
}

#[test]
fn a_session_started_with_the_clock_ahead_can_be_ended() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    let id = Uuid::now_v7();
    // The clock is a year ahead while the game runs...
    let ahead = at("2027-11-18T12:00:00Z");
    s.write(move |w| w.start_session(id, &key("local-x"), None, SessionOrigin::Asobia, ahead));
    s.write(move |w| w.touch_session(id, at("2027-11-18T13:00:00Z"), 3600));
    // ...and is fixed before the game exits.
    let real_end = at("2026-11-18T12:30:00Z");
    s.write(move |w| w.end_session(id, real_end, 3700, EndReason::Exited));

    let session = s.read(move |r| r.session(id)).unwrap();
    assert_eq!(session.started_at, real_end);
    assert_eq!(session.last_seen_at, real_end);
    assert_eq!(session.ended_at, Some(real_end));
    assert_eq!(session.played_s, 0, "the wrong clock's count is dropped");
    assert_eq!(session.end_reason, Some(EndReason::Exited));
    // No future time is left to show as "last played".
    let playtime = s.read(|r| r.playtime(&key("local-x")));
    assert_eq!(playtime.last_played_at, Some(real_end));
    assert_eq!(playtime.own_seconds, 0);
    assert!(s.store.check().unwrap().is_ok());
}

#[test]
fn a_session_id_is_used_once() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    let id = Uuid::now_v7();
    s.write(move |w| w.start_session(id, &key("local-x"), None, SessionOrigin::Asobia, now()));
    s.write(move |w| w.end_session(id, now(), 1, EndReason::Exited));
    let err = s
        .store
        .write(move |w| w.start_session(id, &key("local-x"), None, SessionOrigin::Asobia, now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::Duplicate { what: "session" }),
        "{err}"
    );
    assert_eq!(err.code(), 1118);
}

#[test]
fn a_huge_count_is_capped_and_never_breaks_the_playtime() {
    let s = TempStore::new();
    add_game(&s, "local-x");
    for hour in 0..3 {
        let id = Uuid::now_v7();
        let t = now() + jiff::SignedDuration::from_hours(hour);
        s.write(move |w| {
            w.start_session(id, &key("local-x"), None, SessionOrigin::Asobia, t)?;
            w.end_session(id, t, u64::MAX, EndReason::Exited)
        });
    }
    let playtime = s.read(|r| r.playtime(&key("local-x")));
    assert_eq!(playtime.own_seconds, 3 * MAX_SESSION_SECONDS);
    let sessions = s.read(|r| r.sessions_of_game(&key("local-x")));
    assert!(sessions.iter().all(|x| x.played_s == MAX_SESSION_SECONDS));
}

#[test]
fn sessions_of_a_game_are_its_own_in_order() {
    let s = TempStore::new();
    add_game(&s, "local-a");
    add_game(&s, "local-b");
    let mut mine = Vec::new();
    for (i, game) in ["local-a", "local-b", "local-a"].into_iter().enumerate() {
        let id = Uuid::now_v7();
        let t = now() + jiff::SignedDuration::from_hours(i as i64);
        s.write(move |w| {
            w.start_session(id, &key(game), None, SessionOrigin::Asobia, t)?;
            w.end_session(id, t, 1, EndReason::Exited)
        });
        if game == "local-a" {
            mine.push(id);
        }
    }
    let ids: Vec<Uuid> = s
        .read(|r| r.sessions_of_game(&key("local-a")))
        .into_iter()
        .map(|x| x.id)
        .collect();
    assert_eq!(ids, mine);
}

#[test]
fn the_history_page_is_newest_first_and_the_totals_cover_every_session() {
    let s = TempStore::new();
    add_game(&s, "local-a");
    add_game(&s, "local-b");
    let base = at("2026-11-01T10:00:00Z");
    for (i, game) in ["local-a", "local-a", "local-b", "local-a"]
        .into_iter()
        .enumerate()
    {
        let id = Uuid::now_v7();
        let t = base + jiff::SignedDuration::from_hours(i as i64 * 24);
        let played = [100u64, 900, 5, 40][i];
        let end = t + jiff::SignedDuration::from_secs(played as i64);
        s.write(move |w| {
            w.start_session(id, &key(game), None, SessionOrigin::Asobia, t)?;
            w.end_session(id, end, played, EndReason::Exited)
        });
    }
    let page = s.read(|r| r.recent_sessions_of_game(&key("local-a"), 2));
    let played: Vec<u64> = page.iter().map(|x| x.played_s).collect();
    assert_eq!(played, [40, 900]);
    let totals = s.read(|r| r.session_totals(&key("local-a")));
    assert_eq!(
        (totals.count, totals.total_s, totals.longest_s),
        (3, 1040, 900)
    );
    let other = s.read(|r| r.session_totals(&key("local-b")));
    assert_eq!((other.count, other.total_s), (1, 5));
}

#[test]
fn a_store_count_belongs_to_one_card_even_if_the_app_is_on_two() {
    // The same Steam app attached to two cards: the account's own copy on
    // one, the shared install on the other.
    let s = TempStore::new();
    add_game(&s, "local-a");
    add_game(&s, "local-b");
    s.write(|w| w.put_account(&steam(), &account("1"), now()));
    let mut owned = installed_copy("10");
    owned.account = Some(AccountId("1".into()));
    s.write(move |w| w.put_copy(&key("local-a"), &steam(), &owned, now()));
    s.write(|w| w.put_copy(&key("local-b"), &steam(), &installed_copy("10"), now()));
    let record = PlaytimeRecord {
        account: AccountId("1".into()),
        external_id: ExternalId("10".into()),
        minutes: 60,
        last_played_unix: None,
    };
    s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    let a = s.read(|r| r.playtime(&key("local-a"))).imported_seconds;
    let b = s.read(|r| r.playtime(&key("local-b"))).imported_seconds;
    assert_eq!((a, b), (3600, 0));
    assert_eq!(
        s.read(|r| r.imported_playtime(&steam(), &AccountId("1".into()), "10")),
        Some(3600)
    );
    assert_eq!(
        s.read(|r| r.imported_playtime(&steam(), &AccountId("1".into()), "11")),
        None
    );
}

#[test]
fn the_store_counts_of_a_game_come_one_per_account() {
    let s = TempStore::new();
    add_game(&s, "local-a");
    add_game(&s, "local-b");
    for id in ["2", "1"] {
        s.write(move |w| w.put_account(&steam(), &account(id), now()));
    }
    s.write(|w| w.put_copy(&key("local-a"), &steam(), &installed_copy("10"), now()));
    s.write(|w| w.put_copy(&key("local-b"), &steam(), &installed_copy("11"), now()));
    for (account, app, minutes, last) in [
        ("2", "10", 5, None),
        ("1", "10", 60, Some(1_700_000_000)),
        ("1", "11", 1, None),
    ] {
        let record = PlaytimeRecord {
            account: AccountId(account.into()),
            external_id: ExternalId(app.into()),
            minutes,
            last_played_unix: last,
        };
        s.write(move |w| w.put_playtime_import(&steam(), &record, now()));
    }
    let counts = s.read(|r| r.imported_playtimes_of_game(&key("local-a")));
    let seen: Vec<(&str, u64, Option<i64>)> = counts
        .iter()
        .map(|c| {
            (
                c.account.0.as_str(),
                c.seconds,
                c.last_played_at.map(|t| t.as_second()),
            )
        })
        .collect();
    assert_eq!(seen, [("1", 3600, Some(1_700_000_000)), ("2", 300, None)]);
    assert!(counts.iter().all(|c| c.provider == steam()));
    assert!(
        s.read(|r| r.imported_playtimes_of_game(&key("local-x")))
            .is_empty()
    );
}

#[test]
fn a_store_count_without_a_copy_is_refused() {
    let s = TempStore::new();
    s.write(|w| w.put_account(&steam(), &account("1"), now()));
    let record = PlaytimeRecord {
        account: AccountId("1".into()),
        external_id: ExternalId("10".into()),
        minutes: 1,
        last_played_unix: None,
    };
    let err = s
        .store
        .write(move |w| w.put_playtime_import(&steam(), &record, now()))
        .err()
        .unwrap();
    assert!(
        matches!(err, StoreError::NotFound { what: "copy" }),
        "{err}"
    );
}
