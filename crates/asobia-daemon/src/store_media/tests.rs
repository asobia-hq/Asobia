//! The store media on a fake network: what is asked, what is kept, what is shown.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use asobia_api::fake_host::FakeHost;
use asobia_api::{AssetKind, HostOs, KnownDir, RemoteAsset};
use asobia_net::{Fetch, HttpsUrl, NetError};
use asobia_store::Store;

use super::*;
use crate::library::{Library, PASS_PROGRESS_EVERY, sync_store};

/// What a pass downloads for one game, as most tests write it: the game and its pictures.
type Job = (String, Vec<RemoteAsset>);

/// A pass over jobs: each game's pictures become its wants, in order.
trait FetchJobs {
    fn fetch_jobs(&self, owner: &str, jobs: &[Job]) -> usize;
}

impl FetchJobs for StoreMedia {
    fn fetch_jobs(&self, owner: &str, jobs: &[Job]) -> usize {
        let wants: Vec<Want> = jobs
            .iter()
            .flat_map(|(game, assets)| assets.iter().map(|a| Want::of_asset(game, a)))
            .collect();
        self.fetch(owner, &wants)
    }
}

const HOST: &str = "cdn.example.test";
const COVER: &str = "https://cdn.example.test/g/tall.jpg";
const HERO: &str = "https://cdn.example.test/g/wide.jpg";

/// A JPEG the loader accepts: a frame header that says 100 x 100, a scan, ends as a JPEG does.
pub(crate) fn jpeg(len: usize) -> Vec<u8> {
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
pub(crate) struct Cdn {
    files: Mutex<HashMap<String, Vec<u8>>>,
    asked: Mutex<Vec<String>>,
    running: AtomicUsize,
    most_running: AtomicUsize,
    slow: AtomicBool,
    /// Runs when a request arrives, before it is answered.
    on_get: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Cdn {
    pub(crate) fn put(&self, url: &str, body: Vec<u8>) {
        self.files.lock().unwrap().insert(url.to_owned(), body);
    }

    fn during_get(&self, hook: Box<dyn Fn() + Send>) {
        *self.on_get.lock().unwrap() = Some(hook);
    }

    pub(crate) fn asked(&self) -> Vec<String> {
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

pub(crate) struct Setup {
    pub(crate) dir: tempfile::TempDir,
    pub(crate) cdn: Arc<Cdn>,
    pub(crate) online: Arc<AtomicBool>,
    pub(crate) media: Arc<StoreMedia>,
}

pub(crate) fn setup() -> Setup {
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
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        2
    );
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
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), assets)]), 0);
    assert_eq!(s.cdn.asked().len(), 2);
    assert_eq!(files_under(s.dir.path(), "epic").len(), 2);
}

#[test]
fn covers_are_asked_before_heroes() {
    // One worker: the requests go out in the order they are handed out (with three, a
    // worker that pauses after taking a cover lets the others reach a hero first).
    let (_dir, cdn, media) = one_worker();
    let mut jobs = Vec::new();
    for n in 0..4 {
        let (cover, hero) = (
            format!("https://{HOST}/g{n}/tall.jpg"),
            format!("https://{HOST}/g{n}/wide.jpg"),
        );
        cdn.put(&cover, jpeg(40 + n));
        cdn.put(&hero, jpeg(50 + n));
        jobs.push((
            format!("game{n}"),
            vec![
                asset(AssetKind::Hero, &hero),
                asset(AssetKind::Cover, &cover),
            ],
        ));
    }
    assert_eq!(media.fetch_jobs("epic", &jobs), 8);
    let order: Vec<String> = (0..4)
        .map(|n| format!("https://{HOST}/g{n}/tall.jpg"))
        .chain((0..4).map(|n| format!("https://{HOST}/g{n}/wide.jpg")))
        .collect();
    assert_eq!(cdn.asked(), order);
}

/// A media whose passes start one worker, on its own fake network.
fn one_worker() -> (tempfile::TempDir, Arc<Cdn>, StoreMedia) {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true)).with_one_worker();
    media.set_hosts("epic", vec![HOST.to_owned()]);
    (dir, cdn, media)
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
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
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
        let got = s
            .media
            .fetch_jobs(provider, &[("a".into(), assets.clone())]);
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
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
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

/// Only what the window can draw is kept: a PNG cover is, a WebP hero (whole, under a
/// `.jpg` address, as some stores send them) is not, and the game shows no hero rather
/// than a blank one.
#[test]
fn a_png_is_kept_and_a_webp_is_not() {
    let s = setup();
    let mut png = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    png.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
    let ihdr_at = png.len() - 4;
    png.extend_from_slice(&100u32.to_be_bytes());
    png.extend_from_slice(&100u32.to_be_bytes());
    png.extend_from_slice(&[8, 2, 0, 0, 0]);
    let crc = crc32(&png[ihdr_at..]);
    png.extend_from_slice(&crc.to_be_bytes());
    // An image data chunk with its own CRC (review: a CRC of 0 made the test's PNG a broken
    // one, which the loader's checks, that stop at the first `IDAT`, do not look at).
    let idat_at = png.len() + 4;
    png.extend_from_slice(&[0, 0, 0, 4, b'I', b'D', b'A', b'T', 1, 2, 3, 4]);
    let crc = crc32(&png[idat_at..]);
    png.extend_from_slice(&crc.to_be_bytes());
    png.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    let mut webp = b"RIFF\0\0\0\0WEBPVP8L".to_vec();
    let payload = [0x2F, 99, 0xC0, 0x18, 0, 0, 0, 0, 0];
    webp.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    webp.extend_from_slice(&payload);
    webp.push(0);
    let riff = (webp.len() - 8) as u32;
    webp[4..8].copy_from_slice(&riff.to_le_bytes());
    s.cdn.put(COVER, png);
    s.cdn.put(HERO, webp);
    let assets = standard_assets();
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        1
    );
    let cover = s.media.picture("epic", &assets, AssetKind::Cover).unwrap();
    assert!(cover.ends_with(".png"), "{cover}");
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Hero), None);
    assert!(
        files_under(s.dir.path(), "epic")
            .iter()
            .all(|n| n.ends_with(".png")),
        "{:?}",
        files_under(s.dir.path(), "epic")
    );
    assert_eq!(s.cdn.asked().len(), 2, "both were asked for once");
}

/// The WebP files an older daemon kept go as soon as the provider's folder is first used in
/// a run, also with the network off (no pass would trim it then); the window never saw them.
/// Files that are not the daemon's stay.
#[test]
fn old_webp_files_go_when_the_folder_is_first_used_even_offline() {
    let s = setup();
    let assets = standard_assets();
    let url = HttpsUrl::new(COVER, &[HOST]).unwrap();
    let stem = Pictures::stem(FILE_NUMBER, &url);
    let folder = s.dir.path().join("cache").join("store-media").join("epic");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(format!("{stem}.webp")), b"RIFF....WEBPVP8 ").unwrap();
    std::fs::write(folder.join("notes.webp"), b"mine").unwrap();
    s.online.store(false, Ordering::Release);
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Cover), None);
    assert_eq!(files_under(s.dir.path(), "epic"), ["notes.webp"]);
    assert!(s.cdn.asked().is_empty());
}

/// CRC-32 as PNG uses it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[test]
fn a_failed_picture_is_not_asked_again_at_once_and_a_missing_one_is_no_failure_of_others() {
    let s = setup();
    s.cdn.put(HERO, jpeg(60));
    // The cover is not on the server (404); the hero is.
    let assets = standard_assets();
    let jobs = [("a".to_owned(), assets.clone())];
    assert_eq!(s.media.fetch_jobs("epic", &jobs), 1);
    assert_eq!(s.cdn.asked().len(), 2);
    assert_eq!(s.media.fetch_jobs("epic", &jobs), 0);
    assert_eq!(s.cdn.asked().len(), 2, "the failed cover waits a minute");
}

#[test]
fn the_switch_off_asks_for_nothing_and_what_is_kept_still_shows() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    s.online.store(false, Ordering::Release);
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
    assert!(s.cdn.asked().is_empty());
    s.online.store(true, Ordering::Release);
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        1
    );
    s.online.store(false, Ordering::Release);
    assert!(s.media.picture("epic", &assets, AssetKind::Cover).is_some());
    // Switched off again: a new picture is not fetched either.
    s.cdn.put(HERO, jpeg(70));
    let more = standard_assets();
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), more)]), 0);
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
    assert_eq!(s.media.fetch_jobs("epic", &jobs), 11 - 2);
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
            scope.spawn(move || media.fetch_jobs(provider, jobs));
        }
    });
    assert_eq!(s.cdn.asked().len(), 12);
    let most = s.cdn.most_running.load(Ordering::Acquire);
    assert!(most <= WORKERS, "{most} at once");
}

#[test]
fn two_copies_of_one_game_have_all_their_pictures_looked_at() {
    // A provider's cap is per copy (the library's list): a game with two copies has the
    // pictures of both, as `picture` looks for them copy by copy.
    let s = setup();
    let urls: Vec<String> = (0..=MAX_WANTS_PER_GAME)
        .map(|n| {
            let url = format!("https://{HOST}/p{n}.jpg");
            s.cdn.put(&url, jpeg(40 + n));
            url
        })
        .collect();
    let first: Vec<RemoteAsset> = urls[..MAX_WANTS_PER_GAME]
        .iter()
        .map(|u| asset(AssetKind::Hero, u))
        .collect();
    let second = vec![asset(AssetKind::Cover, &urls[MAX_WANTS_PER_GAME])];
    let jobs = [("a".into(), first), ("a".into(), second.clone())];
    assert_eq!(s.media.fetch_jobs("epic", &jobs), MAX_WANTS_PER_GAME + 1);
    assert!(s.media.picture("epic", &second, AssetKind::Cover).is_some());
}

#[test]
fn logos_and_icons_are_downloaded_and_headers_are_not() {
    let s = setup();
    let (logo, icon, header) = (
        format!("https://{HOST}/logo.png"),
        format!("https://{HOST}/icon.jpg"),
        format!("https://{HOST}/header.jpg"),
    );
    s.cdn.put(&logo, jpeg(60));
    s.cdn.put(&icon, jpeg(61));
    s.cdn.put(&header, jpeg(62));
    let assets = vec![
        asset(AssetKind::Header, &header),
        asset(AssetKind::Logo, &logo),
        asset(AssetKind::Icon, &icon),
    ];
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        2
    );
    let mut asked = s.cdn.asked();
    asked.sort();
    assert_eq!(asked, [icon, logo], "the header is not asked for");
    assert!(s.media.picture("epic", &assets, AssetKind::Logo).is_some());
    assert!(s.media.picture("epic", &assets, AssetKind::Icon).is_some());
    assert_eq!(s.media.picture("epic", &assets, AssetKind::Header), None);
}

#[test]
fn covers_and_icons_are_asked_before_logos_and_heroes() {
    let (_dir, cdn, media) = one_worker();
    let mut jobs = Vec::new();
    for n in 0..3 {
        let mut assets = Vec::new();
        for (kind, word) in [
            (AssetKind::Hero, "hero"),
            (AssetKind::Logo, "logo"),
            (AssetKind::Icon, "icon"),
            (AssetKind::Cover, "cover"),
        ] {
            let url = format!("https://{HOST}/g{n}/{word}.jpg");
            cdn.put(&url, jpeg(40 + n));
            assets.push(asset(kind, &url));
        }
        jobs.push((format!("game{n}"), assets));
    }
    assert_eq!(media.fetch_jobs("epic", &jobs), 12);
    let order: Vec<String> = ["cover", "icon", "logo", "hero"]
        .iter()
        .flat_map(|word| (0..3).map(move |n| format!("https://{HOST}/g{n}/{word}.jpg")))
        .collect();
    assert_eq!(cdn.asked(), order);
}

#[test]
fn past_half_the_cache_icons_still_come_and_logos_do_not() {
    // Room for four pictures of 1000: two covers fill half of it.
    let (dir, cdn, media) = small(4000, 1000);
    let mut jobs = Vec::new();
    for n in 0..2 {
        let mut assets = Vec::new();
        for (kind, word) in [
            (AssetKind::Logo, "l"),
            (AssetKind::Icon, "i"),
            (AssetKind::Cover, "c"),
        ] {
            let url = format!("https://{HOST}/{word}{n}.jpg");
            cdn.put(&url, jpeg(1000));
            assets.push(asset(kind, &url));
        }
        jobs.push((format!("game{n}"), assets));
    }
    media.fetch_jobs("epic", &jobs);
    let asked = cdn.asked();
    let count = |word: &str| {
        asked
            .iter()
            .filter(|u| u.contains(&format!(".test/{word}")))
            .count()
    };
    assert_eq!(count("c"), 2, "{asked:?}");
    assert_eq!(count("i"), 2, "icons are kept like covers: {asked:?}");
    assert_eq!(
        count("l"),
        0,
        "no logo once half the cache is used: {asked:?}"
    );
    assert_eq!(files_under(dir.path(), "epic").len(), 4);
}

#[test]
fn a_new_games_cover_makes_room_by_evicting_a_logo_never_an_icon() {
    // Room for three pictures of 1000, filled by hand: one game's cover, icon and logo.
    let (dir, cdn, media) = small(3000, 1000);
    let folder = dir.path().join("cache").join("store-media").join("epic");
    std::fs::create_dir_all(&folder).unwrap();
    let mut old = Vec::new();
    for (kind, word) in [
        (AssetKind::Cover, "c0"),
        (AssetKind::Icon, "i0"),
        (AssetKind::Logo, "l0"),
    ] {
        let url = format!("https://{HOST}/{word}.jpg");
        let checked = HttpsUrl::new(&url, &[HOST]).unwrap();
        let name = format!("{}.jpg", Pictures::stem(FILE_NUMBER, &checked));
        std::fs::write(folder.join(name), jpeg(1000)).unwrap();
        old.push(asset(kind, &url));
    }
    let new_cover = format!("https://{HOST}/c1.jpg");
    cdn.put(&new_cover, jpeg(1000));
    let jobs = vec![
        ("game0".to_owned(), old.clone()),
        (
            "game1".to_owned(),
            vec![asset(AssetKind::Cover, &new_cover)],
        ),
    ];
    assert!(media.fetch_jobs("epic", &jobs) >= 1);
    assert_eq!(cdn.asked(), std::slice::from_ref(&new_cover));
    let new = [asset(AssetKind::Cover, &new_cover)];
    assert!(media.picture("epic", &new, AssetKind::Cover).is_some());
    assert!(media.picture("epic", &old, AssetKind::Cover).is_some());
    assert!(
        media.picture("epic", &old, AssetKind::Icon).is_some(),
        "an icon is pinned like a cover"
    );
    assert_eq!(
        media.picture("epic", &old, AssetKind::Logo),
        None,
        "the logo made room"
    );
}

// ---- owners: a provider's hosts, a daemon owner's hosts, the queue ------------------

const STEAM_LOGO: &str =
    "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/10/logo.png";
const STEAM_ICON: &str =
    "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/10/icon.jpg";

fn want(kind: AssetKind, url: &str, game: &str) -> Want {
    Want {
        kind,
        url: url.to_owned(),
        game: game.to_owned(),
    }
}

#[test]
fn a_foreign_host_is_refused_per_owner() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    s.cdn.put(STEAM_LOGO, jpeg(61));
    // Steam's CDN is not Epic's host, and Epic's (here the made-up one) is not Steam's.
    assert_eq!(
        s.media
            .fetch("epic", &[want(AssetKind::Logo, STEAM_LOGO, "steam-10")]),
        0
    );
    assert_eq!(
        s.media.fetch(
            STEAM_STORE_OWNER,
            &[want(AssetKind::Cover, COVER, "steam-10")]
        ),
        0
    );
    assert!(s.cdn.asked().is_empty());
    // Each on its own hosts is asked, into its own folder.
    assert_eq!(
        s.media.fetch(
            STEAM_STORE_OWNER,
            &[want(AssetKind::Logo, STEAM_LOGO, "steam-10")]
        ),
        1
    );
    assert_eq!(
        s.media
            .fetch("epic", &[want(AssetKind::Cover, COVER, "epic-a")]),
        1
    );
    assert_eq!(s.cdn.asked().len(), 2);
    assert_eq!(files_under(s.dir.path(), STEAM_STORE_OWNER).len(), 1);
    assert_eq!(files_under(s.dir.path(), "epic").len(), 1);
}

#[test]
fn a_plugin_cannot_name_hosts_for_a_daemon_owner_or_widen_them() {
    let s = setup();
    let elsewhere = "https://evil.test/logo.png";
    s.cdn.put(elsewhere, jpeg(60));
    s.media
        .set_hosts(STEAM_STORE_OWNER, vec!["evil.test".to_owned()]);
    assert_eq!(
        s.media.hosts_of(STEAM_STORE_OWNER),
        STEAM_STORE_HOSTS
            .iter()
            .map(|h| (*h).to_owned())
            .collect::<Vec<_>>()
    );
    assert_eq!(
        s.media.fetch(
            STEAM_STORE_OWNER,
            &[want(AssetKind::Logo, elsewhere, "steam-10")]
        ),
        0
    );
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn only_a_daemon_owner_holds_a_queue_and_a_game_named_again_replaces_its_wants() {
    let s = setup();
    assert_eq!(
        s.media
            .queue("epic", vec![want(AssetKind::Cover, COVER, "g")]),
        None
    );
    assert!(s.media.queued("epic").is_empty());
    assert_eq!(
        s.media.queue(
            STEAM_STORE_OWNER,
            vec![
                want(AssetKind::Logo, STEAM_LOGO, "steam-10"),
                want(AssetKind::Icon, STEAM_ICON, "steam-20"),
            ],
        ),
        Some(true)
    );
    // steam-10 named again: its logo goes, its icon comes; steam-20 stays. Named again, a
    // game's turn is the latest.
    assert_eq!(
        s.media.queue(
            STEAM_STORE_OWNER,
            vec![want(AssetKind::Icon, STEAM_ICON, "steam-10")],
        ),
        Some(true)
    );
    assert_eq!(
        s.media.queued(STEAM_STORE_OWNER),
        [
            want(AssetKind::Icon, STEAM_ICON, "steam-20"),
            want(AssetKind::Icon, STEAM_ICON, "steam-10"),
        ]
    );
    // The same again changes nothing (and starts no pass).
    assert_eq!(
        s.media.queue(
            STEAM_STORE_OWNER,
            vec![want(AssetKind::Icon, STEAM_ICON, "steam-10")],
        ),
        Some(false)
    );
    assert_eq!(s.media.queue(STEAM_STORE_OWNER, Vec::new()), Some(false));
    // At most eight of a game.
    let many: Vec<Want> = (0..20)
        .map(|n| {
            want(
                AssetKind::Cover,
                &format!("https://shared.akamai.steamstatic.com/{n}.jpg"),
                "steam-30",
            )
        })
        .collect();
    s.media.queue(STEAM_STORE_OWNER, many);
    let of_30 = s
        .media
        .queued(STEAM_STORE_OWNER)
        .into_iter()
        .filter(|w| w.game == "steam-30")
        .count();
    assert_eq!(of_30, MAX_WANTS_PER_GAME);
    // An address too long to ask for is not held, and the game it names still lets go of
    // what it had.
    let long = format!("https://shared.akamai.steamstatic.com/{}", "a".repeat(3000));
    assert_eq!(
        s.media.queue(
            STEAM_STORE_OWNER,
            vec![want(AssetKind::Logo, &long, "steam-10")],
        ),
        Some(true)
    );
    assert!(
        s.media
            .queued(STEAM_STORE_OWNER)
            .iter()
            .all(|w| w.game != "steam-10")
    );
    // Repeats take no place: eight of the same icon, then a cover, keep both.
    let mut repeated = vec![want(AssetKind::Icon, STEAM_ICON, "steam-50"); 8];
    repeated.push(want(AssetKind::Cover, STEAM_LOGO, "steam-50"));
    s.media.queue(STEAM_STORE_OWNER, repeated);
    let of_50: Vec<Want> = s
        .media
        .queued(STEAM_STORE_OWNER)
        .into_iter()
        .filter(|w| w.game == "steam-50")
        .collect();
    assert_eq!(
        of_50,
        [
            want(AssetKind::Icon, STEAM_ICON, "steam-50"),
            want(AssetKind::Cover, STEAM_LOGO, "steam-50"),
        ]
    );
    // A key the library could not have names no game.
    let odd = ["", "Steam-10", "steam/10", &"a".repeat(101)];
    for key in odd {
        assert_eq!(
            s.media.queue(
                STEAM_STORE_OWNER,
                vec![want(AssetKind::Logo, STEAM_LOGO, key)]
            ),
            Some(false),
            "{key:?}"
        );
    }
}

#[test]
fn a_daemon_owner_lets_go_of_a_games_wants_when_asked() {
    let s = setup();
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![
            want(AssetKind::Logo, STEAM_LOGO, "steam-10"),
            want(AssetKind::Icon, STEAM_ICON, "steam-20"),
        ],
    );
    assert_eq!(s.media.forget("epic", &["steam-10"]), None);
    assert_eq!(s.media.forget(STEAM_STORE_OWNER, &["steam-10"]), Some(true));
    assert_eq!(
        s.media.forget(STEAM_STORE_OWNER, &["steam-10"]),
        Some(false)
    );
    assert_eq!(
        s.media.queued(STEAM_STORE_OWNER),
        [want(AssetKind::Icon, STEAM_ICON, "steam-20")]
    );
}

#[test]
fn a_daemon_owner_holds_at_most_so_many_games_the_oldest_going_first() {
    let s = setup();
    let wants: Vec<Want> = (0..MAX_QUEUED_GAMES + 3)
        .map(|n| want(AssetKind::Logo, STEAM_LOGO, &format!("steam-{n}")))
        .collect();
    s.media.queue(STEAM_STORE_OWNER, wants);
    let queued = s.media.queued(STEAM_STORE_OWNER);
    assert_eq!(queued.len(), MAX_QUEUED_GAMES);
    assert_eq!(queued[0].game, "steam-3");
    // "Longest ago" is by the last time a game was named: steam-3, named again, stays, and
    // steam-4 is the one to go for a new game.
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Logo, STEAM_ICON, "steam-3")],
    );
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Logo, STEAM_LOGO, "steam-new")],
    );
    let games: HashSet<String> = s
        .media
        .queued(STEAM_STORE_OWNER)
        .into_iter()
        .map(|w| w.game)
        .collect();
    assert_eq!(games.len(), MAX_QUEUED_GAMES);
    assert!(games.contains("steam-3") && games.contains("steam-new"));
    assert!(!games.contains("steam-4"));
}

#[test]
fn a_queued_picture_is_shown_for_its_game_once_downloaded() {
    let s = setup();
    s.cdn.put(STEAM_LOGO, jpeg(60));
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Logo, STEAM_LOGO, "steam-10")],
    );
    assert_eq!(s.media.queued_picture("steam-10", AssetKind::Logo), None);
    let wants = s.media.queued(STEAM_STORE_OWNER);
    assert_eq!(s.media.fetch(STEAM_STORE_OWNER, &wants), 1);
    let path = s.media.queued_picture("steam-10", AssetKind::Logo).unwrap();
    assert_eq!(std::fs::read(path).unwrap(), jpeg(60));
    assert_eq!(s.media.queued_picture("steam-10", AssetKind::Cover), None);
    assert_eq!(s.media.queued_picture("steam-11", AssetKind::Logo), None);
}

#[test]
fn the_switch_off_means_zero_requests_for_every_owner_until_it_is_on() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    s.cdn.put(STEAM_LOGO, jpeg(61));
    s.online.store(false, Ordering::Release);
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Logo, STEAM_LOGO, "steam-10")],
    );
    let queued = s.media.queued(STEAM_STORE_OWNER);
    assert_eq!(s.media.fetch(STEAM_STORE_OWNER, &queued), 0);
    assert_eq!(
        s.media.fetch_jobs(
            "epic",
            &[("a".into(), vec![asset(AssetKind::Cover, COVER)])]
        ),
        0
    );
    assert!(s.cdn.asked().is_empty(), "{:?}", s.cdn.asked());
    assert!(
        s.media.take_resumable().is_empty(),
        "the switch is still off"
    );
    s.online.store(true, Ordering::Release);
    let mut resumed = s.media.take_resumable();
    resumed.sort();
    assert_eq!(resumed, ["epic", STEAM_STORE_OWNER]);
}

#[test]
fn a_running_game_pauses_the_queue_and_it_goes_on_after() {
    let s = setup();
    s.cdn.put(STEAM_LOGO, jpeg(60));
    s.cdn.put(STEAM_ICON, jpeg(61));
    let playing = Arc::new(AtomicBool::new(true));
    let flag = Arc::clone(&playing);
    s.media
        .set_busy(Arc::new(move || flag.load(Ordering::Acquire)));
    s.media.queue(
        STEAM_STORE_OWNER,
        vec![
            want(AssetKind::Logo, STEAM_LOGO, "steam-10"),
            want(AssetKind::Icon, STEAM_ICON, "steam-10"),
        ],
    );
    let queued = s.media.queued(STEAM_STORE_OWNER);
    assert_eq!(s.media.fetch(STEAM_STORE_OWNER, &queued), 0);
    assert!(s.cdn.asked().is_empty());
    assert!(s.media.take_resumable().is_empty(), "the game still runs");
    playing.store(false, Ordering::Release);
    assert_eq!(s.media.take_resumable(), [STEAM_STORE_OWNER]);
    // The queue is still held: the resumed pass finds it.
    let queued = s.media.queued(STEAM_STORE_OWNER);
    assert_eq!(s.media.fetch(STEAM_STORE_OWNER, &queued), 2);
}

#[test]
fn through_the_library_a_daemon_owners_logo_and_icon_reach_the_page_and_the_list() {
    let s = setup();
    s.media.set_hosts(
        "epic",
        asobia_provider_epic::MEDIA_HOSTS.map(String::from).to_vec(),
    );
    s.cdn.put(STEAM_LOGO, jpeg(60));
    s.cdn.put(STEAM_ICON, jpeg(61));
    let host = fake_epic_with_catalog(EPIC_COVER, EPIC_HERO);
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
    library.set_store_media(Arc::clone(&s.media));
    sync_store(
        &store,
        &asobia_provider_epic::EpicProvider::default(),
        &host,
    )
    .unwrap();
    library.refresh().unwrap();
    let id = library.view().games[0].id.clone();
    assert!(!library.queue_media("epic", vec![want(AssetKind::Logo, STEAM_LOGO, &id.0)]));
    assert!(library.queue_media(
        STEAM_STORE_OWNER,
        vec![
            want(AssetKind::Logo, STEAM_LOGO, &id.0),
            want(AssetKind::Icon, STEAM_ICON, &id.0),
        ],
    ));
    wait_for("the icon in the list", || {
        library
            .view()
            .games
            .first()
            .is_some_and(|g| g.icon.is_some())
    });
    wait_for("the logo on the page", || {
        library.details(&id).unwrap().logo.is_some()
    });
    let details = library.details(&id).unwrap();
    assert_eq!(std::fs::read(details.logo.unwrap()).unwrap(), jpeg(60));
    assert_eq!(
        std::fs::read(library.view().games[0].icon.clone().unwrap()).unwrap(),
        jpeg(61)
    );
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
    assert_eq!(s.media.fetch_jobs("epic", &jobs), 0, "a game runs");
    assert!(s.cdn.asked().is_empty());
    playing.store(false, Ordering::Release);
    // The game starts while the pass runs: it ends before the next picture.
    s.cdn.slow.store(true, Ordering::Release);
    let flag = Arc::clone(&playing);
    let starter = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(60));
        flag.store(true, Ordering::Release);
    });
    let kept = s.media.fetch_jobs("epic", &jobs);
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
    let kept = s.media.fetch_jobs("epic", &jobs);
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
    assert!(media.fetch_jobs("epic", &jobs) <= 5);
    assert!(cdn.asked().len() <= 5, "{}", cdn.asked().len());
    // The verdict and the reservation are one step: three workers that reach the gate
    // together never take more than the requests left (tried many times over).
    for _ in 0..40 {
        let dir = tempfile::tempdir().unwrap();
        let cdn = Arc::new(Cdn::default());
        let log = Arc::new(Log::open(dir.path(), false));
        let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true))
            .with_pass_limits(1, u64::MAX);
        media.set_hosts("epic", vec![HOST.to_owned()]);
        for (_, assets) in &jobs {
            cdn.put(&assets[0].url, jpeg(300));
        }
        media.fetch_jobs("epic", &jobs);
        assert_eq!(cdn.asked().len(), 1, "{:?}", cdn.asked());
    }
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
    assert!(media.fetch_jobs("epic", &jobs) <= 4 + WORKERS);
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
    let kept = media.fetch_jobs("epic", &jobs);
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
    media.fetch_jobs(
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
    media.fetch_jobs("epic", &jobs);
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
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
    let ok = format!("https://{HOST}/fine.jpg");
    s.cdn.put(&ok, jpeg_sized(200, 4000, 4000));
    assert_eq!(
        s.media
            .fetch_jobs("epic", &[("a".into(), vec![asset(AssetKind::Cover, &ok)])]),
        1
    );
}

#[test]
fn a_failure_is_remembered_for_minutes_not_a_minute() {
    let s = setup();
    let assets = vec![asset(AssetKind::Cover, COVER)];
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
    assert_eq!(s.cdn.asked().len(), 1);
    // The server has it now; the daemon still waits.
    s.cdn.put(COVER, jpeg(60));
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), assets)]), 0);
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
    assert_eq!(media.fetch_jobs("epic", &missing), 0);
    assert_eq!(cdn.asked().len(), 3);
    // The next pass lists them first and a good one last: the waiting ones are not asked
    // and not counted, so the good one still gets its request.
    let good = format!("https://{HOST}/good.jpg");
    cdn.put(&good, jpeg(60));
    let mut jobs = missing;
    jobs.push(("good".into(), vec![asset(AssetKind::Cover, &good)]));
    assert_eq!(media.fetch_jobs("epic", &jobs), 1);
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
    let kept = media.fetch_jobs("epic", &jobs);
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
            let name = format!("{}.jpg", Pictures::stem(FILE_NUMBER, &url));
            std::fs::write(folder.join(name), jpeg(1000)).unwrap();
        }
    }
    assert_eq!(files_under(dir.path(), "epic").len(), 4);
    // A third game is installed: its cover must come.
    let mut all = old.clone();
    all.push(game(&cdn, 2, true));
    let kept = media.fetch_jobs("epic", &all);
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
    assert_eq!(media.fetch_jobs("epic", &jobs), 1);
    assert_eq!(cdn.asked().len(), 1);
    assert_eq!(files_under(dir.path(), "epic").len(), 1);
    // As a cover it is pinned: a trim to nothing leaves it.
    let loader = media.loader("epic").unwrap();
    assert_eq!(
        loader.cached_len(
            FILE_NUMBER,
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
    media.fetch_jobs("epic", &jobs);
    // One game goes: the pass for the other two has nothing to fetch, yet frees the third.
    let left = &jobs[..2];
    let changed = media.fetch_jobs("epic", left);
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
    assert_eq!(
        s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]),
        0
    );
    assert!(s.cdn.asked().is_empty(), "no request went out");
    // The pass is remembered, and given back once the game is over.
    assert_eq!(s.media.take_resumable(), ["epic"]);
    assert!(s.media.take_resumable().is_empty(), "once");
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), assets)]), 1);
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
    assert_eq!(s.media.fetch_jobs("epic", &jobs), 0);
    assert!(s.media.take_resumable().is_empty(), "the game still runs");
    playing.store(false, Ordering::Release);
    s.online.store(false, Ordering::Release);
    assert!(s.media.take_resumable().is_empty(), "the switch is off");
    s.online.store(true, Ordering::Release);
    assert_eq!(s.media.take_resumable(), ["epic"]);
    // Nothing to fetch: nothing to resume.
    assert_eq!(s.media.fetch_jobs("epic", &[]), 0);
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
        media.fetch_jobs("epic", &jobs),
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
    let stem = Pictures::stem(FILE_NUMBER, &HttpsUrl::new(&url, &[HOST]).unwrap());
    let loader = media.loader("epic").unwrap();
    let seen = Arc::new(AtomicBool::new(false));
    let (probe, flag) = (Arc::clone(&loader), Arc::clone(&seen));
    cdn.during_get(Box::new(move || {
        // The request is out: the file is not there yet, and its name is already pinned.
        flag.store(probe.is_pinned(&stem), Ordering::Release);
    }));
    assert_eq!(media.fetch_jobs("epic", &jobs), 1);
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
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), assets)]), 0);
    assert!(s.cdn.asked().is_empty());
}

#[test]
fn a_file_in_the_cache_that_was_swapped_for_another_is_not_shown() {
    let s = setup();
    s.cdn.put(COVER, jpeg(60));
    let assets = vec![asset(AssetKind::Cover, COVER)];
    s.media.fetch_jobs("epic", &[("a".into(), assets.clone())]);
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

pub(crate) fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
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
    // The first announcement can arrive while the wide picture is still in flight.
    wait_for("the hero", || {
        library.details(&view.games[0].id).unwrap().hero.is_some()
    });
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
    assert_eq!(s.media.fetch_jobs("epic", &[("a".into(), assets)]), 0);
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
        store_art: None,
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

// ---- the review of the queue (two reviewers, A step 2) --------------------------------

/// A library with the fake Epic's one game, on `s`'s store media; the game's key.
fn epic_library(s: &Setup) -> (Arc<Library>, String) {
    s.media.set_hosts(
        "epic",
        asobia_provider_epic::MEDIA_HOSTS.map(String::from).to_vec(),
    );
    let host = fake_epic_with_catalog(EPIC_COVER, EPIC_HERO);
    let store = Store::open(&s.dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(store.clone(), Arc::new(host.clone())));
    library.set_store_media(Arc::clone(&s.media));
    sync_store(
        &store,
        &asobia_provider_epic::EpicProvider::default(),
        &host,
    )
    .unwrap();
    library.refresh().unwrap();
    let id = library.view().games[0].id.0.clone();
    (library, id)
}

fn list_icon(library: &Library) -> Option<Vec<u8>> {
    let icon = library.view().games.first()?.icon.clone()?;
    std::fs::read(icon).ok()
}

#[test]
fn a_queued_url_already_in_the_cache_reaches_the_list_without_a_download() {
    let s = setup();
    let (library, id) = epic_library(&s);
    let other = "https://cdn.cloudflare.steamstatic.com/steamcommunity/public/images/apps/10/b.jpg";
    s.cdn.put(STEAM_ICON, jpeg(61));
    s.cdn.put(other, jpeg(62));
    // The second icon is in the cache already (another game's, say).
    s.media.fetch(
        STEAM_STORE_OWNER,
        &[want(AssetKind::Icon, other, "steam-99")],
    );
    assert!(library.queue_media(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Icon, STEAM_ICON, &id)]
    ));
    wait_for("the first icon", || list_icon(&library) == Some(jpeg(61)));
    let asked = s.cdn.asked().len();
    // The game's icon is now the cached one: nothing is downloaded, the list still changes.
    assert!(library.queue_media(STEAM_STORE_OWNER, vec![want(AssetKind::Icon, other, &id)]));
    wait_for("the second icon", || list_icon(&library) == Some(jpeg(62)));
    // Let go of: the list has no icon for it any more.
    assert!(library.forget_media(STEAM_STORE_OWNER, &[&id]));
    wait_for("no icon", || list_icon(&library).is_none());
    assert_eq!(s.cdn.asked().len(), asked, "{:?}", s.cdn.asked());
}

#[test]
fn a_provider_with_a_daemon_owners_name_never_shows_the_daemons_pictures() {
    let s = setup();
    s.cdn.put(STEAM_LOGO, jpeg(60));
    s.media.fetch(
        STEAM_STORE_OWNER,
        &[want(AssetKind::Logo, STEAM_LOGO, "steam-10")],
    );
    assert!(
        s.media
            .queued_picture("steam-10", AssetKind::Logo)
            .is_none()
    );
    // In the cache; a copy of a provider by that name that names the same URL gets nothing.
    let assets = [asset(AssetKind::Logo, STEAM_LOGO)];
    assert_eq!(
        s.media.picture(STEAM_STORE_OWNER, &assets, AssetKind::Logo),
        None
    );
}

#[test]
fn a_pass_that_spent_its_budget_with_pictures_left_goes_on_later() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true))
        .with_pass_limits(2, u64::MAX);
    let wants: Vec<Want> = (0..4)
        .map(|n| {
            let url = format!("https://shared.akamai.steamstatic.com/c{n}.jpg");
            cdn.put(&url, jpeg(300));
            want(AssetKind::Cover, &url, &format!("steam-{n}"))
        })
        .collect();
    media.queue(STEAM_STORE_OWNER, wants);
    let queued = media.queued(STEAM_STORE_OWNER);
    assert_eq!(media.fetch(STEAM_STORE_OWNER, &queued), 2);
    assert_eq!(media.take_resumable(), [STEAM_STORE_OWNER]);
    // The resumed pass brings the rest, and is done: nothing left to resume.
    assert_eq!(media.fetch(STEAM_STORE_OWNER, &queued), 2);
    assert!(media.take_resumable().is_empty());
    assert_eq!(cdn.asked().len(), 4);
}

#[test]
fn wants_replaced_while_a_pass_runs_end_it_and_the_next_pass_has_the_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = Arc::new(
        StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true)).with_one_worker(),
    );
    let old: Vec<Want> = (0..4)
        .map(|n| {
            let url = format!("https://shared.akamai.steamstatic.com/old{n}.jpg");
            cdn.put(&url, jpeg(300));
            want(AssetKind::Cover, &url, "steam-10")
        })
        .collect();
    let new = "https://shared.akamai.steamstatic.com/new.jpg";
    cdn.put(new, jpeg(301));
    media.queue(STEAM_STORE_OWNER, old.clone());
    // The owner's pass, as the library runs it.
    let mut pass = media.begin(STEAM_STORE_OWNER).unwrap();
    // While the first picture downloads, a scan names the game's new picture.
    let held = Arc::downgrade(&media);
    let replaced = AtomicBool::new(false);
    cdn.during_get(Box::new(move || {
        if !replaced.swap(true, Ordering::AcqRel)
            && let Some(media) = held.upgrade()
        {
            media.queue(
                STEAM_STORE_OWNER,
                vec![want(AssetKind::Cover, new, "steam-10")],
            );
        }
    }));
    let (wants, _) = media.queued_for_pass(STEAM_STORE_OWNER);
    assert_eq!(wants, old);
    media.fetch(STEAM_STORE_OWNER, &wants);
    assert_eq!(cdn.asked(), [old[0].url.clone()], "the old ones stop");
    assert!(pass.again(), "one more pass");
    let (wants, unread) = media.queued_for_pass(STEAM_STORE_OWNER);
    assert!(unread);
    media.fetch(STEAM_STORE_OWNER, &wants);
    assert_eq!(cdn.asked(), [old[0].url.clone(), new.to_owned()]);
    assert!(!pass.again());
}

#[test]
fn an_icon_that_waits_out_a_failure_holds_no_room_from_a_logo() {
    // Room for four pictures of 1000: a game's cover and logo are there, three icons are
    // not on the server.
    let (dir, cdn, media) = small(4000, 1000);
    let folder = dir.path().join("cache").join("store-media").join("epic");
    std::fs::create_dir_all(&folder).unwrap();
    let mut assets = Vec::new();
    for (kind, word) in [(AssetKind::Cover, "c0"), (AssetKind::Logo, "l0")] {
        let url = format!("https://{HOST}/{word}.jpg");
        let checked = HttpsUrl::new(&url, &[HOST]).unwrap();
        let name = format!("{}.jpg", Pictures::stem(FILE_NUMBER, &checked));
        std::fs::write(folder.join(name), jpeg(1000)).unwrap();
        assets.push(asset(kind, &url));
    }
    for n in 1..=3 {
        assets.push(asset(AssetKind::Icon, &format!("https://{HOST}/i{n}.jpg")));
    }
    let jobs = [("game0".to_owned(), assets)];
    let logo = HttpsUrl::new(&format!("https://{HOST}/l0.jpg"), &[HOST]).unwrap();
    let logo = Pictures::stem(FILE_NUMBER, &logo);
    // The first pass keeps room for the three icons, which then fail.
    media.fetch_jobs("epic", &jobs);
    assert_eq!(cdn.asked().len(), 3);
    let loader = media.loader("epic").unwrap();
    assert!(!loader.is_pinned(&logo));
    // While they wait out the failure they are not asked, and hold no room: the logo is
    // pinned, so it counts toward half the cache and is not evicted and fetched again.
    media.fetch_jobs("epic", &jobs);
    assert_eq!(cdn.asked().len(), 3);
    assert!(loader.is_pinned(&logo));
}

#[test]
fn a_games_own_store_cover_comes_before_a_daemon_owners() {
    let s = setup();
    s.cdn.put(EPIC_COVER, jpeg(60));
    s.cdn.put(EPIC_HERO, jpeg(90));
    let steam_cover =
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/10/library_600x900.jpg";
    s.cdn.put(steam_cover, jpeg(70));
    let (library, id) = epic_library(&s);
    library.fetch_store_media("epic");
    wait_for("the Epic pass to end", || {
        files_under(s.dir.path(), "epic").len() == 2 && s.media.begin("epic").is_some()
    });
    assert!(library.queue_media(
        STEAM_STORE_OWNER,
        vec![want(AssetKind::Cover, steam_cover, &id)]
    ));
    wait_for("the Steam pass to end", || {
        files_under(s.dir.path(), STEAM_STORE_OWNER).len() == 1
            && s.media.begin(STEAM_STORE_OWNER).is_some()
    });
    library.refresh().unwrap();
    let cover = library.view().games[0].cover.clone().unwrap();
    assert_eq!(std::fs::read(cover).unwrap(), jpeg(60), "Epic's own cover");
    assert!(s.media.queued_picture(&id, AssetKind::Cover).is_some());
}

#[test]
fn a_long_pass_shows_its_first_picture_before_it_ends() {
    let dir = tempfile::tempdir().unwrap();
    let cdn = Arc::new(Cdn::default());
    let log = Arc::new(Log::open(dir.path(), false));
    let media = Arc::new(
        StoreMedia::new(cdn.clone(), dir.path(), log, Arc::new(|| true)).with_one_worker(),
    );
    let store = Store::open(&dir.path().join("asobia.db")).unwrap();
    let library = Arc::new(Library::new(
        store,
        Arc::new(FakeHost::new(HostOs::Windows)),
    ));
    library.set_store_media(Arc::clone(&media));
    let announced = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&announced);
    media.set_announce(Arc::new(move || {
        counter.fetch_add(1, Ordering::AcqRel);
    }));
    let wants: Vec<Want> = (0..3)
        .map(|n| {
            let url = format!("https://shared.akamai.steamstatic.com/c{n}.jpg");
            cdn.put(&url, jpeg(300));
            want(AssetKind::Cover, &url, &format!("steam-{n}"))
        })
        .collect();
    // How many times the windows had been told when each request went out.
    let told = Arc::new(Mutex::new(Vec::new()));
    let (told_at, count) = (Arc::clone(&told), Arc::clone(&announced));
    cdn.during_get(Box::new(move || {
        told_at.lock().unwrap().push(count.load(Ordering::Acquire));
    }));
    assert!(library.queue_media(STEAM_STORE_OWNER, wants));
    wait_for("the pass to end", || {
        told.lock().unwrap().len() == 3 && media.begin(STEAM_STORE_OWNER).is_some()
    });
    let told = told.lock().unwrap().clone();
    assert_eq!(told[0], 0);
    assert_eq!(
        told[1], 1,
        "the first cover is shown before the next request: {told:?}"
    );
    assert_eq!(
        told[2], 1,
        "then at most once every {PASS_PROGRESS_EVERY:?}: {told:?}"
    );
    wait_for("the end of the pass shown", || {
        announced.load(Ordering::Acquire) >= 2
    });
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
    let wants = library.store_media_wants("epic").unwrap();
    let order: Vec<&str> = wants.iter().map(|want| want.url.as_str()).collect();
    assert_eq!(order, [thing, owned]);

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
