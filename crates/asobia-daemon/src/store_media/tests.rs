//! The store media on a fake network: what is asked, what is kept, what is shown.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_api::fake_host::FakeHost;
use asobia_api::{AssetKind, HostOs, KnownDir, RemoteAsset};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_store::Store;

use super::*;
use crate::library::{Library, sync_store};

const HOST: &str = "cdn.example.test";
const COVER: &str = "https://cdn.example.test/g/tall.jpg";
const HERO: &str = "https://cdn.example.test/g/wide.jpg";

/// A JPEG the loader accepts: a frame header that says 100 x 100, a scan, ends as a JPEG does.
fn jpeg(len: usize) -> Vec<u8> {
    jpeg_sized(len, 100, 100)
}

fn jpeg_sized(len: usize, w: u16, h: u16) -> Vec<u8> {
    let mut v = vec![0xFF, 0xD8, 0xFF, 0xC0, 0, 11, 8];
    v.extend_from_slice(&h.to_be_bytes());
    v.extend_from_slice(&w.to_be_bytes());
    v.extend_from_slice(&[1, 1, 0x11, 0, 0xFF, 0xDA, 0, 8, 1, 1, 0, 0, 0x3F, 0]);
    v.resize(len.max(32) - 2, 7);
    v.extend_from_slice(&[0xFF, 0xD9]);
    v
}

/// Answers by URL; remembers what was asked and how many asks ran at once.
#[derive(Default)]
struct Cdn {
    files: Mutex<HashMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    running: AtomicUsize,
    most_running: AtomicUsize,
    slow: AtomicBool,
    /// Runs when a request arrives, before it is answered.
    on_get: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Cdn {
    fn put(&self, url: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(url.to_owned(), body);
    }

    fn during_get(&self, hook: Box<dyn Fn() + Send>) {
        *self.on_get.lock().unwrap() = Some(hook);
    }

    fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Fetch for Cdn {
    fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
        self.asked.lock().unwrap().push(url.as_str().to_owned());
        if let Some(hook) = self.on_get.lock().unwrap().as_ref() {
            hook();
        }
        let now = self.running.fetch_add(1, Ordering::AcqRel) + 1;
        self.most_running.fetch_max(now, Ordering::AcqRel);
        if self.slow.load(Ordering::Acquire) {
            std::thread::sleep(Duration::from_millis(40));
        }
        self.running.fetch_sub(1, Ordering::AcqRel);
        match self.files.lock().unwrap().get(url.as_str()).cloned() {
            Some(b) if b.len() as u64 > max => Err(NetError::TooLarge),
            Some(b) => Ok(b),
            None => Err(NetError::Status(404)),
        }
    }
}

struct Setup {
    dir: tempfile::TempDir,
    cdn: Arc<Cdn>,
    online: Arc<AtomicBool>,
    media: Arc<StoreMedia>,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let online = Arc::new(AtomicBool::new(true));
    let log = Arc::new(Log::open(dir.path(), false));
    let switch = Arc::clone(&online);
    let media = Arc::new(StoreMedia::new(
        cdn.clone(),
        dir.path(),
        log,
        Arc::new(move || switch.load(Ordering::Acquire)),
    ));
    media.set_hosts("epic", vec![HOST.to_owned()]);
    Setup {
        dir,
        cdn,
        online,
        media,
    }
}

fn asset(kind: AssetKind, url: &str) -> RemoteAsset {
    RemoteAsset {
        kind,
        url: url.to_owned(),
        language: None,
        width: None,
        height: None,
    }
}

fn files_under(dir: &std::path::Path, provider: &str) -> Vec<String> {
    let folder = dir.join("cache").join("store-media").join(provider);
    let Ok(read) = std::fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = read
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

fn standard_assets() -> Vec<RemoteAsset> {
    vec![asset(AssetKind::Hero, HERO), asset(AssetKind::Cover, COVER)]
}

#[test]
fn covers_and_heroes_are_downloaded_kept_by_their_bytes_and_shown_as_local_files() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    s.cdn.put(HERO, jpeg(80));
    let assets = standard_assets();
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Cover), None);
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 2);
    let cover = s.media.picture("epic", &assets, AssetKind::Cover).unwrap();
    let hero = s.media.picture("epic", &assets, AssetKind::Hero).unwrap();
    assert_ne!(cover, hero);
    assert_eq!(std::fs::read(&cover).unwrap(), jpeg(60));
    assert_eq!(std::fs::read(&hero).unwrap(), jpeg(80));
    assert!(
        cover.contains("store-media") && cover.ends_with(".jpg"),
        "{cover}"
    );
    // Nothing is asked twice: the second pass finds both in the cache.
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 0);
    assert_eq!(s.cdn.asked().len(), 2);
    assert_eq!(files_under(s.dir.path(), "epic").len(), 2);
}

#[test]
fn covers_are_asked_before_heroes() {
    let s = setup();
    let mut jobs = Vec::new();
    for n in 0..4 {
        let (cover, hero) = (
            format!("https://{HOST}/g{n}/tall.jpg"),
            format!("https://{HOST}/g{n}/wide.jpg"),
        );
        s.cdn.put(&cover, jpeg(40 + n));
        s.cdn.put(&hero, jpeg(50 + n));
        jobs.push((
            format!("game{n}"),
            vec![
                asset(AssetKind::Hero, &hero),
                asset(AssetKind::Cover, &cover),
            ],
        ));
    }
    assert_eq!(s.media.fetch("epic", &jobs), 8);
    let asked = s.cdn.asked();
    // Three run at once, so the order of arrival is only by start: the first three requests
    // are the three the workers took first, covers all (a hero is the fifth in the line, taken
    // after a cover has been; two requests of neighbours may swap).
    let first_three: Vec<&String> = asked.iter().take(3).collect();
    assert!(
        first_three.iter().all(|u| u.ends_with("tall.jpg")),
        "{asked:?}"
    );
    let covers_before_the_last_hero =
        asked
            .iter()
            .rposition(|u| u.ends_with("wide.jpg"))
            .map(|at| {
                asked[..at]
                    .iter()
                    .filter(|u| u.ends_with("tall.jpg"))
                    .count()
            });
    assert_eq!(covers_before_the_last_hero, Some(4), "{asked:?}");
}

#[test]
fn no_request_leaves_the_manifests_hosts() {
    let s = setup();
    let hostile = [
        "http://cdn.example.test/a.jpg",
        "https://evil.test/a.jpg",
        "https://cdn.example.test.evil.test/a.jpg",
        "https://cdn.example.test@evil.test/a.jpg",
        "https://user:pw@cdn.example.test/a.jpg",
        "https://cdn.example.test:8443/a.jpg",
        "https://127.0.0.1/a.jpg",
        "https://[::1]/a.jpg",
        "file:///C:/Windows/win.ini",
        "\\\\attacker\\share\\a.jpg",
        "https://cdn.example.test/a b.jpg",
        "https://cdn.example.test/\u{43f}.jpg",
    ];
    let long = format!("https://cdn.example.test/{}", "a".repeat(3000));
    let mut assets: Vec<RemoteAsset> = hostile.iter().map(|u| asset(AssetKind::Cover, u)).collect();
    assets.push(asset(AssetKind::Hero, &long));
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    assert_eq!(s.cdn.asked(), Vec::<String>::new());
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Cover), None);
}

#[test]
fn a_provider_without_hosts_or_with_an_odd_id_gets_no_request_and_no_folder() {
    let s = setup();
    let assets = standard_assets();
    s.cdn.put(COVER, jpeg(60));
    for provider in [
        "steam",
        "unknown",
        "",
        "..",
        "EPIC",
        "a/b",
        "a\\b",
        "epic.",
        &"x".repeat(40),
    ] {
        s.media.set_hosts(
            provider,
            if provider == "steam" {
                Vec::new()
            } else {
                vec![HOST.into()]
            },
        );
        let before = s.cdn.asked().len();
        let got = s.media.fetch(provider, &[("a".into(), assets.clone())]);
        if provider == "unknown" {
            // A plain id with hosts is a provider: it is asked, and its folder is its own.
            assert_eq!(got, 1);
        } else {
            assert_eq!(got, 0, "{provider:?}");
            assert_eq!(s.cdn.asked().len(), before, "{provider:?}");
        }
    }
    // Only the folder of the plain provider exists.
    let root = s.dir.path().join("cache").join("store-media");
    let made: Vec<String> = std::fs::read_dir(root)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert_eq!(made, ["unknown"]);
}

#[test]
fn what_the_server_sends_is_judged_by_its_bytes() {
    let s = setup();
    let mut cut = jpeg(80);
    cut.truncate(60);
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a",
            b"<html><script>alert(1)</script> and more text here</html>".to_vec(),
        ),
        ("b", cut),
        ("c", vec![b'x'; 40]),
        ("d", vec![0; 4]),
        ("e", jpeg(9 * 1024 * 1024)),
    ];
    let mut assets = Vec::new();
    for (name, body) in cases {
        let url = format!("https://{HOST}/{name}.jpg");
        s.cdn.put(&url, body);
        assets.push(asset(AssetKind::Cover, &url));
    }
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    assert!(
        files_under(s.dir.path(), "epic")
            .iter()
            .all(|n| !n.ends_with(".jpg"))
    );
    for a in &assets {
        let one = std::slice::from_ref(a);
        assert_eq!(s.media.picture("epic", one, AssetKind::Cover), None);
    }
}

#[test]
fn a_failed_picture_is_not_asked_again_at_once_and_a_missing_one_is_no_failure_of_others() {
    let s = setup();
    s.cdn.put(HERO, jpeg(60));
    // The cover is not on the server (404); the hero is.
    let assets = standard_assets();
    let jobs = [("a".to_owned(), assets.clone())];
    assert_eq!(s.media.fetch("epic", &jobs), 1);
    assert_eq!(s.cdn.asked().len(), 2);
    assert_eq!(s.media.fetch("epic", &jobs), 0);
    assert_eq!(s.cdn.asked().len(), 2, "the failed cover waits a minute");
}

#[test]
fn the_switch_off_asks_for_nothing_and_what_is_kept_still_shows() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    s.online.store(false, Ordering::Release);
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    assert!(s.cdn.asked().is_empty());
    s.online.store(true, Ordering::Release);
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 1);
    s.online.store(false, Ordering::Release);
    assert!(s.media.picture("epic", &assets, AssetKind::Cover).is_some());
    // Switched off again: a new picture is not fetched either.
    s.cdn.put(HERO, jpeg(70));
    let more = standard_assets();
    assert_eq!(s.media.fetch("epic", &[("a".into(), more)]), 0);
    assert_eq!(s.cdn.asked().len(), 1);
}

#[test]
fn three_downloads_at_once_and_one_url_is_one_download() {
    let s = setup();
    s.cdn.slow.store(true, Ordering::Release);
    let mut jobs = Vec::new();
    for n in 0..9 {
        let url = format!("https://{HOST}/g{n}.jpg");
        s.cdn.put(&url, jpeg(40 + n));
        jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
    }
    // Two copies naming one URL: one download.
    jobs.push(("again".into(), jobs[0].1.clone()));
    jobs.push(("again2".into(), jobs[0].1.clone()));
    assert_eq!(s.media.fetch("epic", &jobs), 11 - 2);
    assert_eq!(s.cdn.asked().len(), 9);
    let most = s.cdn.most_running.load(Ordering::Acquire);
    assert!((2..=WORKERS).contains(&most), "{most} at once");
}

#[test]
fn two_providers_share_the_three_places() {
    let s = setup();
    s.media.set_hosts("other", vec![HOST.into()]);
    s.cdn.slow.store(true, Ordering::Release);
    let mut by_provider = Vec::new();
    for provider in ["epic", "other"] {
        let mut jobs = Vec::new();
        for n in 0..6 {
            let url = format!("https://{HOST}/{provider}{n}.jpg");
            s.cdn.put(&url, jpeg(40 + n));
            jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
        }
        by_provider.push((provider, jobs));
    }
    std::thread::scope(|scope| {
        for (provider, jobs) in &by_provider {
            let media = &s.media;
            scope.spawn(move || media.fetch(provider, jobs));
        }
    });
    assert_eq!(s.cdn.asked().len(), 12);
    let most = s.cdn.most_running.load(Ordering::Acquire);
    assert!(most <= WORKERS, "{most} at once");
}

#[test]
fn only_the_first_eight_pictures_of_a_copy_are_looked_at() {
    let s = setup();
    let assets: Vec<RemoteAsset> = (0..20)
        .map(|n| {
            let url = format!("https://{HOST}/p{n}.jpg");
            s.cdn.put(&url, jpeg(40 + n));
            asset(AssetKind::Cover, &url)
        })
        .collect();
    assert_eq!(
        s.media.fetch("epic", &[("a".into(), assets)]),
        MAX_ASSETS_PER_COPY
    );
}

#[test]
fn other_kinds_are_not_downloaded() {
    let s = setup();
    let url = format!("https://{HOST}/logo.png");
    s.cdn.put(&url, jpeg(60));
    let assets = vec![asset(AssetKind::Logo, &url), asset(AssetKind::Icon, &url)];
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 0);
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn a_pass_asked_for_while_one_runs_runs_once_more_not_twice_at_once() {
    let s = setup();
    let mut pass = s.media.begin("epic").unwrap();
    assert!(s.media.begin("epic").is_none());
    assert!(s.media.begin("epic").is_none());
    let other = s.media.begin("other");
    assert!(other.is_some(), "another provider is its own");
    assert!(pass.again(), "one more pass");
    assert!(!pass.again(), "then idle");
    assert!(s.media.begin("epic").is_some());
    // A pass dropped without ending (a panic, a thread that never started) frees the provider.
    let lost = s.media.begin("third").unwrap();
    assert!(s.media.begin("third").is_none());
    drop(lost);
    assert!(s.media.begin("third").is_some());
}

#[test]
fn no_picture_is_asked_for_while_a_game_runs_and_a_running_pass_stops_at_the_next_one() {
    let s = setup();
    let playing = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&playing);
    s.media
        .set_busy(Arc::new(move || flag.load(Ordering::Acquire)));
    let mut jobs = Vec::new();
    for n in 0..12 {
        let url = format!("https://{HOST}/g{n}.jpg");
        s.cdn.put(&url, jpeg(40 + n));
        jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
    }
    assert_eq!(s.media.fetch("epic", &jobs), 0, "a game runs");
    assert!(s.cdn.asked().is_empty());
    playing.store(false, Ordering::Release);
    // The game starts while the pass runs: it ends before the next picture.
    s.cdn.slow.store(true, Ordering::Release);
    let flag = Arc::clone(&playing);
    let starter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        flag.store(true, Ordering::Release);
    });
    let kept = s.media.fetch("epic", &jobs);
    starter.join().unwrap();
    assert!((1..12).contains(&kept), "{kept} kept");
    assert!(s.cdn.asked().len() < 12);
}

#[test]
fn the_switch_turned_off_ends_a_running_pass_at_the_next_picture() {
    let s = setup();
    s.cdn.slow.store(true, Ordering::Release);
    let mut jobs = Vec::new();
    for n in 0..12 {
        let url = format!("https://{HOST}/g{n}.jpg");
        s.cdn.put(&url, jpeg(40 + n));
        jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
    }
    let online = Arc::clone(&s.online);
    let off = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        online.store(false, Ordering::Release);
    });
    let kept = s.media.fetch("epic", &jobs);
    off.join().unwrap();
    assert!(kept < 12 && s.cdn.asked().len() < 12, "{kept} kept");
}

#[test]
fn a_pass_takes_no_more_requests_or_bytes_than_its_budget() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true))
        .with_pass_limits(5, u64::MAX);
    media.set_hosts("epic", vec![HOST.to_owned()]);
    let mut jobs = Vec::new();
    for n in 0..20 {
        let url = format!("https://{HOST}/g{n}.jpg");
        cdn.put(&url, jpeg(300));
        jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
    }
    assert!(media.fetch("epic", &jobs) <= 5 + WORKERS);
    assert!(cdn.asked().len() <= 5 + WORKERS, "{}", cdn.asked().len());
    // By bytes: stops once the pass has kept this much.
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true))
        .with_pass_limits(1000, 1000);
    media.set_hosts("epic", vec![HOST.to_owned()]);
    for (_, assets) in &jobs {
        cdn.put(&assets[0].url, jpeg(300));
    }
    assert!(media.fetch("epic", &jobs) <= 4 + WORKERS);
}

#[test]
fn when_the_set_does_not_fit_the_cache_covers_come_first_then_heroes_stop_then_everything() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    // A cache for about four 1000 byte pictures.
    let caps = PictureCaps {
        cache_bytes: 4000,
        max_side: MAX_SIDE,
        max_pixels: MAX_PIXELS,
        ..PictureCaps::default()
    };
    let media = Arc::new(StoreMedia::with_caps(
        cdn.clone(),
        dir.path(),
        log,
        Arc::new(|| true),
        caps,
    ));
    media.set_hosts("epic", vec![HOST.to_owned()]);
    let mut jobs = Vec::new();
    for n in 0..6 {
        let (cover, hero) = (
            format!("https://{HOST}/c{n}.jpg"),
            format!("https://{HOST}/h{n}.jpg"),
        );
        cdn.put(&cover, jpeg(1000));
        cdn.put(&hero, jpeg(1000));
        jobs.push((
            format!("game{n}"),
            vec![
                asset(AssetKind::Hero, &hero),
                asset(AssetKind::Cover, &cover),
            ],
        ));
    }
    let kept = media.fetch("epic", &jobs);
    let asked = cdn.asked();
    let covers = asked.iter().filter(|u| u.contains("/c")).count();
    let heroes = asked.iter().filter(|u| u.contains("/h")).count();
    // Workers start before the first picture is counted: the cache may be passed by the
    // pictures in flight (at most WORKERS - 1 more), never by more.
    assert!((4..4 + WORKERS).contains(&covers), "{covers}: {asked:?}");
    assert_eq!(heroes, 0, "no hero once half the cache is used");
    assert_eq!(kept, covers);
    // None of the set is taken by the trim.
    let files = files_under(dir.path(), "epic");
    assert_eq!(files.len(), covers, "{files:?}");
}

#[test]
fn a_stale_picture_outside_the_set_goes_before_the_sets_own() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let caps = PictureCaps {
        cache_bytes: 2500,
        max_side: MAX_SIDE,
        max_pixels: MAX_PIXELS,
        ..PictureCaps::default()
    };
    let media = StoreMedia::with_caps(cdn.clone(), dir.path(), log, Arc::new(|| true), caps);
    media.set_hosts("epic", vec![HOST.to_owned()]);
    // An old picture of a game that is gone.
    let old = format!("https://{HOST}/old.jpg");
    cdn.put(&old, jpeg(1000));
    media.fetch(
        "epic",
        &[("gone".into(), vec![asset(AssetKind::Cover, &old)])],
    );
    assert_eq!(files_under(dir.path(), "epic").len(), 1);
    std::thread::sleep(Duration::from_millis(20));
    let mut jobs = Vec::new();
    for n in 0..2 {
        let url = format!("https://{HOST}/new{n}.jpg");
        cdn.put(&url, jpeg(1000));
        jobs.push((format!("game{n}"), vec![asset(AssetKind::Cover, &url)]));
    }
    media.fetch("epic", &jobs);
    for (_, assets) in &jobs {
        assert!(media.picture("epic", assets, AssetKind::Cover).is_some());
    }
    assert!(
        media
            .picture("epic", &[asset(AssetKind::Cover, &old)], AssetKind::Cover)
            .is_none()
    );
}

#[test]
fn a_huge_picture_by_its_own_header_is_never_kept() {
    let s = setup();
    let mut assets = Vec::new();
    for (n, (w, h)) in [(60000u16, 60000u16), (4097, 10), (4096, 4096)]
        .iter()
        .enumerate()
    {
        let url = format!("https://{HOST}/big{n}.jpg");
        s.cdn.put(&url, jpeg_sized(200, *w, *h));
        assets.push(asset(AssetKind::Cover, &url));
    }
    // 4096 x 4096 is 16.7 million pixels: over the limit too.
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    let ok = format!("https://{HOST}/fine.jpg");
    s.cdn.put(&ok, jpeg_sized(200, 4000, 4000));
    assert_eq!(
        s.media
            .fetch("epic", &[("a".into(), vec![asset(AssetKind::Cover, &ok)])]),
        1
    );
}

#[test]
fn a_failure_is_remembered_for_minutes_not_a_minute() {
    let s = setup();
    let assets = vec![asset(AssetKind::Cover, COVER)];
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    assert_eq!(s.cdn.asked().len(), 1);
    // The server has it now; the daemon still waits.
    s.cdn.put(COVER, jpeg(60));
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 0);
    assert_eq!(s.cdn.asked().len(), 1);
    assert!(FAIL_STEPS[0] >= Duration::from_secs(600));
    assert!(FAIL_STEPS[2] >= Duration::from_secs(24 * 3600));
}

/// A media with a small cache and its own fake network, for the cache's tests.
fn small(cache: u64, full: u64) -> (tempfile::TempDir, Arc<Cdn>, StoreMedia) {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let caps = PictureCaps {
        cache_bytes: cache,
        full_bytes: full,
        max_side: MAX_SIDE,
        max_pixels: MAX_PIXELS,
        ..PictureCaps::default()
    };
    let media = StoreMedia::with_caps(cdn.clone(), dir.path(), log, Arc::new(|| true), caps);
    media.set_hosts("epic", vec![HOST.to_owned()]);
    (dir, cdn, media)
}

fn game(cdn: &Cdn, n: usize, hero: bool) -> Job {
    let cover = format!("https://{HOST}/c{n}.jpg");
    cdn.put(&cover, jpeg(1000));
    let mut assets = vec![asset(AssetKind::Cover, &cover)];
    if hero {
        let url = format!("https://{HOST}/h{n}.jpg");
        cdn.put(&url, jpeg(1000));
        assets.push(asset(AssetKind::Hero, &url));
    }
    (format!("game{n}"), assets)
}

#[test]
fn pictures_that_wait_out_a_failure_cost_no_request_of_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true))
        .with_pass_limits(3, u64::MAX);
    media.set_hosts("epic", vec![HOST.to_owned()]);
    // Three pictures that are not on the server: they fail, and cost the whole budget.
    let missing: Vec<Job> = (0..3)
        .map(|n| {
            (
                format!("m{n}"),
                vec![asset(
                    AssetKind::Cover,
                    &format!("https://{HOST}/missing{n}.jpg"),
                )],
            )
        })
        .collect();
    assert_eq!(media.fetch("epic", &missing), 0);
    assert_eq!(cdn.asked().len(), 3);
    // The next pass lists them first and a good one last: the waiting ones are not asked
    // and not counted, so the good one still gets its request.
    let good = format!("https://{HOST}/good.jpg");
    cdn.put(&good, jpeg(60));
    let mut jobs = missing;
    jobs.push(("good".into(), vec![asset(AssetKind::Cover, &good)]));
    assert_eq!(media.fetch("epic", &jobs), 1);
    assert_eq!(cdn.asked().len(), 4, "only the good one went out");
}

#[test]
fn the_budget_in_bytes_is_reserved_before_the_request() {
    // A picture may be up to 1000 bytes here; a pass may take 2500: the third request
    // cannot be reserved while two are out or counted, whatever they turn out to weigh.
    let (_dir, cdn, media) = small(1_000_000, 1000);
    let media = media.with_pass_limits(100, 2500);
    cdn.slow.store(true, Ordering::Release);
    let jobs: Vec<Job> = (0..6).map(|n| game(&cdn, n, false)).collect();
    let kept = media.fetch("epic", &jobs);
    assert!(kept <= 2, "{kept} kept: 3 x 1000 reserved is over 2500");
    assert!(cdn.asked().len() <= 2, "{:?}", cdn.asked());
}

#[test]
fn a_new_games_cover_makes_room_by_evicting_a_hero() {
    // Room for four pictures of 1000, filled by hand: two games, a cover and a hero each,
    // no matter what order a pass would have fetched them in.
    let (dir, cdn, media) = small(4000, 1000);
    let old: Vec<Job> = (0..2).map(|n| game(&cdn, n, true)).collect();
    let folder = dir.path().join("cache").join("store-media").join("epic");
    std::fs::create_dir_all(&folder).unwrap();
    for (_, assets) in &old {
        for a in assets {
            let url = HttpsUrl::new(&a.url, &[HOST]).unwrap();
            let name = format!("{}.jpg", Pictures::stem(OWNER, &url));
            std::fs::write(folder.join(name), jpeg(1000)).unwrap();
        }
    }
    assert_eq!(files_under(dir.path(), "epic").len(), 4);
    // A third game is installed: its cover must come.
    let mut all = old.clone();
    all.push(game(&cdn, 2, true));
    let kept = media.fetch("epic", &all);
    assert!(kept >= 1, "{kept} changes");
    for (_, assets) in &all {
        assert!(
            media.picture("epic", assets, AssetKind::Cover).is_some(),
            "every cover is there"
        );
    }
    // The covers are 3000; one hero fits beside them, the other went to make room, and the
    // new game's hero is not asked for (a hero stops at half the cache).
    let heroes: Vec<bool> = all
        .iter()
        .map(|(_, a)| media.picture("epic", a, AssetKind::Hero).is_some())
        .collect();
    assert_eq!(heroes.iter().filter(|h| **h).count(), 1, "{heroes:?}");
    assert!(!heroes[2], "the new game's hero was not fetched");
}

#[test]
fn one_url_that_is_a_cover_for_a_game_and_a_hero_for_another_is_a_cover() {
    let (dir, cdn, media) = small(1_000_000, 1000);
    let url = format!("https://{HOST}/shared.jpg");
    cdn.put(&url, jpeg(500));
    let jobs = vec![
        ("a".to_owned(), vec![asset(AssetKind::Hero, &url)]),
        ("b".to_owned(), vec![asset(AssetKind::Cover, &url)]),
    ];
    assert_eq!(media.fetch("epic", &jobs), 1);
    assert_eq!(cdn.asked().len(), 1);
    assert_eq!(files_under(dir.path(), "epic").len(), 1);
    // As a cover it is pinned: a trim to nothing leaves it.
    let loader = media.loader("epic").unwrap();
    assert_eq!(
        loader.cached_len(
            OWNER,
            &HttpsUrl::new(&url, &[HOST]).unwrap(),
            MediaSize::Full
        ),
        Some(500)
    );
}

#[test]
fn the_cache_is_trimmed_when_the_pinned_set_changes_even_with_nothing_to_fetch() {
    let (dir, cdn, media) = small(2500, 1000);
    // Three games' covers are in: 3000 over a cache of 2500 (the trim of the third
    // download spared the pinned set).
    let jobs: Vec<Job> = (0..3).map(|n| game(&cdn, n, false)).collect();
    media.fetch("epic", &jobs);
    // One game goes: the pass for the other two has nothing to fetch, yet frees the third.
    let left = &jobs[..2];
    let changed = media.fetch("epic", left);
    assert!(changed > 0, "the trim took a file away: the pass says so");
    let files = files_under(dir.path(), "epic");
    assert!(files.len() <= 2, "{files:?}");
    for (_, assets) in left {
        assert!(media.picture("epic", assets, AssetKind::Cover).is_some());
    }
}

#[test]
fn a_game_that_starts_between_the_wait_and_the_request_stops_the_request() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    // Asked in order: the start of the pass, the worker's look, then the gate right before
    // the request: the game is "running" at the third.
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    s.media.set_busy(Arc::new(move || {
        counter.fetch_add(1, Ordering::AcqRel) == 2
    }));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets.clone())]), 0);
    assert!(s.cdn.asked().is_empty(), "no request went out");
    // The pass is remembered, and given back once the game is over.
    assert_eq!(s.media.take_resumable(), ["epic"]);
    assert!(s.media.take_resumable().is_empty(), "once");
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 1);
}

#[test]
fn a_pass_stopped_by_the_switch_or_a_game_waits_to_be_resumed_not_for_the_next_scan() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    let playing = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&playing);
    s.media
        .set_busy(Arc::new(move || flag.load(Ordering::Acquire)));
    let jobs = vec![("a".to_owned(), vec![asset(AssetKind::Cover, COVER)])];
    assert_eq!(s.media.fetch("epic", &jobs), 0);
    assert!(s.media.take_resumable().is_empty(), "the game still runs");
    playing.store(false, Ordering::Release);
    s.online.store(false, Ordering::Release);
    assert!(s.media.take_resumable().is_empty(), "the switch is off");
    s.online.store(true, Ordering::Release);
    assert_eq!(s.media.take_resumable(), ["epic"]);
    // Nothing to fetch: nothing to resume.
    assert_eq!(s.media.fetch("epic", &[]), 0);
    assert!(s.media.take_resumable().is_empty());
}

#[test]
fn a_host_that_is_an_address_in_any_notation_is_dropped_from_a_providers_hosts() {
    let s = setup();
    s.media.set_hosts(
        "epic",
        [
            "0x7f.0x1",
            "1.0x1",
            "127.1",
            "10.0.0.1",
            "cdn1.epicgames.com",
            "images.0xface",
        ]
        .map(String::from)
        .to_vec(),
    );
    assert_eq!(
        s.media.hosts_of("epic"),
        ["cdn1.epicgames.com", "images.0xface"]
    );
}

#[test]
fn a_request_waiting_for_other_reservations_is_not_the_end_of_the_pass() {
    // A picture may be 1000 bytes; a pass may take 2500; the pictures are 100. Two requests
    // out hold 2000 in reserve, so a third waits for room, and goes on when they are back.
    let (_dir, cdn, media) = small(1_000_000, 1000);
    let media = media.with_pass_limits(100, 2500);
    cdn.slow.store(true, Ordering::Release);
    let jobs: Vec<Job> = (0..6)
        .map(|n| {
            let url = format!("https://{HOST}/s{n}.jpg");
            cdn.put(&url, jpeg(100));
            (format!("game{n}"), vec![asset(AssetKind::Cover, &url)])
        })
        .collect();
    assert_eq!(
        media.fetch("epic", &jobs),
        6,
        "all six, though never three at once"
    );
    assert!(
        cdn.most_running.load(Ordering::Acquire) <= 2,
        "reservations kept to two"
    );
}

#[test]
fn a_hero_in_flight_is_pinned_before_the_request_and_after() {
    let (_dir, cdn, media) = small(1_000_000, 1000);
    let url = format!("https://{HOST}/lone-hero.jpg");
    cdn.put(&url, jpeg(300));
    let jobs = vec![("a".to_owned(), vec![asset(AssetKind::Hero, &url)])];
    let stem = Pictures::stem(OWNER, &HttpsUrl::new(&url, &[HOST]).unwrap());
    let loader = media.loader("epic").unwrap();
    let seen = Arc::new(AtomicBool::new(false));
    let (probe, flag) = (Arc::clone(&loader), Arc::clone(&seen));
    cdn.during_get(Box::new(move || {
        // The request is out: the file is not there yet, and its name is already pinned.
        flag.store(probe.is_pinned(&stem), Ordering::Release);
    }));
    assert_eq!(media.fetch("epic", &jobs), 1);
    assert!(
        seen.load(Ordering::Acquire),
        "pinned while the request was out"
    );
}

#[test]
fn a_list_of_jobs_that_cannot_be_read_leaves_the_pass_to_be_resumed() {
    let s = setup();
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(
        store.clone(),
        Arc::new(FakeHost::new(HostOs::Windows)),
    ));
    library.set_store_media(Arc::clone(&s.media));
    store.close().unwrap();
    library.fetch_store_media("epic");
    wait_for("the pass to end", || s.media.begin("epic").is_some());
    assert_eq!(s.media.take_resumable(), ["epic"], "not lost");
}

#[test]
fn a_thing_that_is_gone_counts_as_busy() {
    let held = Arc::new(AtomicBool::new(false));
    let weak = Arc::downgrade(&held);
    assert!(!busy_when_gone(&weak, |b| b.load(Ordering::Acquire)));
    held.store(true, Ordering::Release);
    assert!(busy_when_gone(&weak, |b| b.load(Ordering::Acquire)));
    drop(held);
    assert!(
        busy_when_gone(&weak, |_| false),
        "the daemon is stopping: no downloads"
    );
}

#[test]
fn the_most_hosts_are_counted_after_the_addresses_are_left_out() {
    let s = setup();
    let mut hosts: Vec<String> = (1..=6).map(|n| format!("10.0.0.{n}")).collect();
    hosts.extend((0..10).map(|n| format!("h{n}.example.com")));
    s.media.set_hosts("epic", hosts);
    let kept = s.media.hosts_of("epic");
    assert_eq!(kept.len(), asobia_plugin::MAX_MEDIA_HOSTS);
    assert!(kept.iter().all(|h| h.ends_with(".example.com")), "{kept:?}");
    assert_eq!(kept[0], "h0.example.com");
}

#[test]
fn a_stopped_daemon_starts_no_download() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    s.media.shutdown();
    let assets = vec![asset(AssetKind::Cover, COVER)];
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 0);
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn a_file_in_the_cache_that_was_swapped_for_another_is_not_shown() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    s.media.fetch("epic", &[("a".into(), assets.clone())]);
    let path = s.media.picture("epic", &assets, AssetKind::Cover).unwrap();
    std::fs::write(&path, b"MZ this is not a picture at all, not even close").unwrap();
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Cover), None);
}

// ---- through the library: a scan of the fake Epic to a cover in the view ------

const EPIC_COVER: &str = "https://cdn1.epicgames.com/item/made-up/tall.jpg";
const EPIC_HERO: &str = "https://cdn1.epicgames.com/item/made-up/wide.jpg";
const CATALOG: &str = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Catalog\catcache.bin";

/// A fake Epic with one installed game `MadeUp` and a catalog cache naming its pictures.
fn fake_epic_with_catalog(cover: &str, hero: &str) -> FakeHost {
    use base64::Engine;
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::ProgramData, r"C:\ProgramData");
    host.set_known_dir(KnownDir::Home, r"C:\Profiles\u");
    let manifests = r"C:\ProgramData\Epic\EpicGamesLauncher\Data\Manifests";
    host.add_dir(manifests);
    host.add_dir(r"D:\Games\MadeUp");
    let item = serde_json::json!({
        "AppName": "MadeUp", "DisplayName": "Made Up", "InstallLocation": r"D:\Games\MadeUp",
        "AppCategories": ["games"], "CatalogNamespace": "ns1", "CatalogItemId": "item1",
    });
    host.add_file(&format!(r"{manifests}\0.item"), item.to_string());
    let catalog = serde_json::json!([{
        "id": "item1", "namespace": "ns1",
        "keyImages": [
            {"type": "DieselGameBoxTall", "url": cover, "width": 1200, "height": 1600},
            {"type": "DieselGameBox", "url": hero, "width": 1920, "height": 1080},
        ],
    }]);
    host.add_file(
        CATALOG,
        base64::engine::general_purpose::STANDARD.encode(catalog.to_string()),
    );
    host
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let until = Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(Instant::now() < until, "waited for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_scan_of_epic_brings_the_cover_and_the_hero_into_the_library_in_the_background() {
    let s = setup();
    s.media.set_hosts(
        "epic",
        asobia_provider_epic::MEDIA_HOSTS.map(String::from).to_vec(),
    );
    s.cdn.put(EPIC_COVER, jpeg(60));
    s.cdn.put(EPIC_HERO, jpeg(90));
    let host = fake_epic_with_catalog(EPIC_COVER, EPIC_HERO);
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
    library.set_store_media(Arc::clone(&s.media));
    let announced = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&announced);
    s.media.set_announce(Arc::new(move || {
        counter.fetch_add(1, Ordering::AcqRel);
    }));

    sync_store(
        &store,
        &asobia_provider_epic::EpicProvider::default(),
        &host,
    )
    .unwrap();
    library.refresh().unwrap();
    let game = library.view().games[0].clone();
    assert_eq!(game.cover, None, "nothing downloaded yet");

    library.fetch_store_media("epic");
    wait_for("the cover", || {
        library
            .view()
            .games
            .first()
            .is_some_and(|g| g.cover.is_some())
    });
    wait_for("the announcement", || {
        announced.load(Ordering::Acquire) >= 1
    });
    let view = library.view();
    let cover = view.games[0].cover.clone().unwrap();
    assert_eq!(std::fs::read(&cover).unwrap(), jpeg(60));
    assert!(cover.contains("store-media"), "{cover}");
    // The game's page: the hero is the wide picture.
    let details = library.details(&view.games[0].id).unwrap();
    let hero = details.hero.unwrap();
    assert_eq!(std::fs::read(hero).unwrap(), jpeg(90));
    assert_eq!(details.logo, None, "the catalog cache has no logo");
}

#[test]
fn a_catalog_that_points_elsewhere_gives_no_cover_and_asks_nobody() {
    let s = setup();
    // The made-up CDN is not Epic's: the provider drops both, and the daemon would too.
    let host = fake_epic_with_catalog("https://evil.test/a.jpg", "http://cdn.example.test/b.jpg");
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
    library.set_store_media(Arc::clone(&s.media));
    sync_store(
        &store,
        &asobia_provider_epic::EpicProvider::default(),
        &host,
    )
    .unwrap();
    library.fetch_store_media("epic");
    // Idle again: the pass has ended.
    wait_for("the pass to end", || s.media.begin("epic").is_some());
    library.refresh().unwrap();
    assert_eq!(library.view().games[0].cover, None);
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn a_provider_that_says_other_hosts_than_its_manifest_is_not_followed() {
    // The catalog says a host the made-up provider's manifest does not list (the
    // provider's own check is the Epic CDN; here the daemon's check alone).
    let s = setup();
    s.media.set_hosts("epic", vec!["cdn1.epicgames.com".into()]);
    s.cdn.put(COVER, jpeg(60));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    assert_eq!(s.media.fetch("epic", &[("a".into(), assets)]), 0);
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn what_the_database_keeps_of_remote_assets_is_cut_to_size() {
    use asobia_api::{
        AppKind, CloudInfo, CopyFlags, CopyRecord, ExternalId, InstallState, SaveRoots,
    };
    let long = format!("https://{HOST}/{}", "a".repeat(3000));
    let mut assets: Vec<RemoteAsset> = (0..30)
        .map(|n| asset(AssetKind::Cover, &format!("https://{HOST}/{n}.jpg")))
        .collect();
    assets.insert(0, asset(AssetKind::Cover, &long));
    assets.insert(1, asset(AssetKind::Cover, "http://cdn.example.test/x.jpg"));
    assets.insert(2, asset(AssetKind::Cover, "ftp://cdn.example.test/x.jpg"));
    let mut odd_language = asset(AssetKind::Cover, COVER);
    odd_language.language = Some("../../etc".into());
    assets.insert(3, odd_language);
    let copy = CopyRecord {
        external_id: ExternalId("a".into()),
        account: None,
        title: None,
        kind: AppKind::Game,
        install: InstallState::NotInstalled,
        save_roots: SaveRoots::default(),
        local_assets: Vec::new(),
        remote_assets: assets,
        store_page: None,
        cloud: CloudInfo::default(),
        flags: CopyFlags::default(),
    };
    let sane = crate::trust::with_sane_remote_assets(&copy);
    assert_eq!(sane.remote_assets.len(), 8);
    assert!(
        sane.remote_assets
            .iter()
            .all(|a| a.url.starts_with("https://") && a.url.len() <= 2048)
    );
    assert!(sane.remote_assets.iter().all(|a| a.language.is_none()));
}

/// The new Epic launcher with one installed game (`ThingApp`) and one more the player
/// owns that is not installed (`OwnedGame`), each with a cover on Epic's picture host.
pub(crate) fn fake_epic_with_owned_game() -> FakeHost {
    let mut host = FakeHost::new(HostOs::Windows);
    host.set_known_dir(KnownDir::Home, r"C:\Profiles\u");
    host.set_known_dir(KnownDir::LocalAppData, r"C:\Profiles\u\Local");
    let v2 = r"C:\Profiles\u\Local\com.epicgames.eglv2";
    let ns = "0123456789abcdef0123456789abcdef";
    let (thing, owned) = (
        "11111111111111111111111111111111",
        "22222222222222222222222222222222",
    );
    host.add_dir(r"D:\Games\Thing");
    let line = serde_json::json!({
        "installationId": "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA1", "dir": r"D:\Games\Thing",
        "namespace": ns, "itemId": thing, "artifactId": "ThingApp", "platform": "Windows",
    });
    host.add_file(
        &format!(r"{v2}\installations.jsonl"),
        format!("{{\"version\":1,\"entries\":1}}\n{line}\n"),
    );
    let item = |id: &str, title: &str| {
        serde_json::json!({"item": {"id": id, "namespace": ns, "title": title,
            "categories": [{"path": "games"}],
            "keyImages": [{"type": "DieselGameBoxTall",
                           "url": format!("https://cdn1.epicgames.com/{id}/tall.jpg")}]}})
    };
    host.add_file(
        &format!(r"{v2}\cache\prod\catalog-cache.json"),
        serde_json::json!({"schemaVersion": 1,
            "items": {thing: item(thing, "Thing"), owned: item(owned, "Owned Game")}})
        .to_string(),
    );
    let entry = |app: &str, id: &str| {
        serde_json::json!({"appId": {"namespaceId": ns, "itemId": id, "appName": app},
                           "recordType": "APPLICATION", "owned": true})
    };
    host.add_file(
        &format!(
            r"{v2}\cache\prod\account\{}\library-cache.json",
            "a".repeat(32)
        ),
        serde_json::json!({"schemaVersion": 3,
            "items": [entry("ThingApp", thing), entry("OwnedGame", owned)]})
        .to_string(),
    );
    host
}

#[test]
fn an_owned_game_that_is_not_installed_gets_its_cover_after_the_installed_ones() {
    let s = setup();
    s.media.set_hosts(
        "epic",
        asobia_provider_epic::MEDIA_HOSTS.map(String::from).to_vec(),
    );
    let thing = "https://cdn1.epicgames.com/11111111111111111111111111111111/tall.jpg";
    let owned = "https://cdn1.epicgames.com/22222222222222222222222222222222/tall.jpg";
    s.cdn.put(thing, jpeg(60));
    s.cdn.put(owned, jpeg(70));
    let host = fake_epic_with_owned_game();
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
    library.set_store_media(Arc::clone(&s.media));
    sync_store(
        &store,
        &asobia_provider_epic::EpicProvider::default(),
        &host,
    )
    .unwrap();
    // The installed game's pictures first: a pass that runs out of its budget has done
    // the games one can play, and the next one goes on with the rest.
    let jobs = library.store_media_jobs("epic").unwrap();
    let order: Vec<&str> = jobs.iter().map(|(id, _)| id.as_str()).collect();
    assert_eq!(order, ["ThingApp", "OwnedGame"]);

    library.fetch_store_media("epic");
    wait_for("the pass to end", || s.media.begin("epic").is_some());
    let mut asked = s.cdn.asked();
    asked.sort();
    assert_eq!(asked, [thing, owned]);
    library.refresh().unwrap();
    let view = library.view();
    let game = view.games.iter().find(|g| g.title == "Owned Game").unwrap();
    assert!(!game.installed);
    let cover = game.cover.clone().unwrap();
    assert_eq!(std::fs::read(cover).unwrap(), jpeg(70));
}
