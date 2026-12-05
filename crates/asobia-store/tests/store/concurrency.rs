//! Several threads at once: writes from many threads all land, and a
//! reader never sees half of a write.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use asobia_store::{Game, Store, StoreError};

use crate::support::*;

/// One write: a game with three external ids. A reader that ever sees a
/// game with fewer saw half a transaction.
fn put_game_with_ids(store: &Store, name: String) -> Result<(), StoreError> {
    store.write(move |w| {
        let game = Game {
            ext: BTreeMap::from([
                ("a".into(), "1".into()),
                ("b".into(), "2".into()),
                ("c".into(), "3".into()),
            ]),
            ..Game::new(key(&name), name.clone(), now())
        };
        w.put_game(&game)
    })
}

#[test]
fn writes_from_many_threads_all_land() {
    let s = TempStore::new();
    let threads: Vec<_> = (0..4)
        .map(|t| {
            let store = s.store.clone();
            thread::spawn(move || {
                for i in 0..25 {
                    put_game_with_ids(&store, format!("local-t{t}-{i}")).unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert_eq!(s.read(|r| r.games()).len(), 100);
    assert!(s.store.check().unwrap().is_ok());
}

#[test]
fn readers_see_only_whole_writes_while_the_writer_works() {
    let s = TempStore::new();
    let done = Arc::new(AtomicBool::new(false));

    let readers: Vec<_> = (0..3)
        .map(|_| {
            let store = s.store.clone();
            let done = Arc::clone(&done);
            thread::spawn(move || {
                let mut reads = 0u32;
                let mut last_seen = 0usize;
                while !done.load(Ordering::Acquire) || reads < 5 {
                    let games = store.read(|r| r.games()).unwrap();
                    for game in &games {
                        assert_eq!(game.ext.len(), 3, "half a write is visible");
                    }
                    // Committed writes never disappear.
                    assert!(games.len() >= last_seen);
                    last_seen = games.len();
                    reads += 1;
                }
                reads
            })
        })
        .collect();

    for i in 0..150 {
        put_game_with_ids(&s.store, format!("local-g{i}")).unwrap();
    }
    done.store(true, Ordering::Release);
    for reader in readers {
        assert!(reader.join().unwrap() >= 5);
    }
    assert_eq!(s.read(|r| r.games()).len(), 150);
}

#[test]
fn a_read_inside_one_closure_sees_one_state() {
    // Two queries in one read closure must agree even if a write commits
    // between them: the read runs in one transaction.
    let s = TempStore::new();
    put_game_with_ids(&s.store, "local-first".into()).unwrap();
    let writer = s.store.clone();
    let (count_before, count_after) = s.read(move |r| {
        let before = r.games()?.len();
        // A write from another thread commits while this read is open.
        thread::spawn(move || put_game_with_ids(&writer, "local-second".into()))
            .join()
            .unwrap()?;
        let after = r.games()?.len();
        Ok((before, after))
    });
    assert_eq!((count_before, count_after), (1, 1));
    assert_eq!(s.read(|r| r.games()).len(), 2);
}

#[test]
fn a_second_store_on_the_same_file_waits_instead_of_failing() {
    // Another process (the command line) opening the same file: two
    // writers take turns through SQLite's lock and busy timeout.
    let s = TempStore::new();
    let other = Store::open(&s.db_path()).unwrap();
    let a = {
        let store = s.store.clone();
        thread::spawn(move || {
            for i in 0..30 {
                put_game_with_ids(&store, format!("local-a{i}")).unwrap();
            }
        })
    };
    for i in 0..30 {
        put_game_with_ids(&other, format!("local-b{i}")).unwrap();
    }
    a.join().unwrap();
    assert_eq!(s.read(|r| r.games()).len(), 60);
}

#[test]
fn a_write_started_inside_a_write_fails_instead_of_hanging() {
    let s = TempStore::new();
    let inner = s.store.clone();
    let store = s.store.clone();
    let (done, wait) = std::sync::mpsc::channel();
    thread::spawn(move || {
        let result = store.write(move |_w| Ok(inner.write(|_w| Ok(())).err().map(|e| e.code())));
        let _ = done.send(result.map_err(|e| e.code()));
    });
    let answer = wait
        .recv_timeout(std::time::Duration::from_secs(30))
        .expect("the nested write hung");
    assert_eq!(answer, Ok(Some(1115)));
    // The writer still works afterwards.
    put_game_with_ids(&s.store, "local-after".into()).unwrap();
}

#[test]
fn close_stops_every_clone_and_releases_the_file() {
    let s = TempStore::new();
    put_game_with_ids(&s.store, "local-a".into()).unwrap();
    let writer = s.store.clone();
    let reader = s.store.clone();
    reader.read(|r| r.games()).unwrap();
    s.store.clone().close().unwrap();

    let write = put_game_with_ids(&writer, "local-b".into()).err().unwrap();
    assert!(matches!(write, StoreError::Closed), "{write}");
    let read = reader.read(|r| r.games()).err().unwrap();
    assert!(matches!(read, StoreError::Closed), "{read}");
    // Nothing holds the file any more: it can be moved away (on Windows
    // an open handle would refuse this).
    let moved = s.dir.path().join("moved.db");
    std::fs::rename(s.db_path(), &moved).unwrap();
    // And what was written is in it.
    let reopened = Store::open(&moved).unwrap();
    assert_eq!(reopened.read(|r| r.games()).unwrap().len(), 1);
}

/// A write held up (a disk that does not answer) never holds up a close
/// with a time limit: the writer is let go, no new work is taken.
#[test]
fn a_close_with_a_limit_lets_a_stuck_write_go() {
    let temp = TempStore::new();
    let store = temp.store.clone();
    let started = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&started);
    let writer = store.clone();
    let stuck = thread::spawn(move || {
        writer.write(move |_| {
            flag.store(true, Ordering::Release);
            thread::sleep(std::time::Duration::from_secs(2));
            Ok(())
        })
    });
    while !started.load(Ordering::Acquire) {
        thread::sleep(std::time::Duration::from_millis(5));
    }
    let asked = std::time::Instant::now();
    let other = store.clone();
    assert_eq!(
        store
            .close_within(std::time::Duration::from_millis(100))
            .ok(),
        Some(false)
    );
    assert!(asked.elapsed() < std::time::Duration::from_secs(1));
    assert!(matches!(
        put_game_with_ids(&other, "late".into()),
        Err(StoreError::Closed)
    ));
    let _ = stuck.join();
}

#[test]
fn a_close_with_a_limit_ends_cleanly_when_nothing_is_stuck() {
    let temp = TempStore::new();
    put_game_with_ids(&temp.store, "one".into()).unwrap();
    assert_eq!(
        temp.store
            .clone()
            .close_within(std::time::Duration::from_secs(5))
            .ok(),
        Some(true)
    );
}
