//! The Epic store's pages on a fake store (made-up products, nothing from the network).

use std::collections::HashMap;
use std::sync::atomic::AtomicBool;

use serde_json::json;

use super::*;

pub(crate) const API: &str = "https://store-content-ipv4.ak.epicgames.com/api";
pub(crate) const CDN: &str = "https://cdn2.unrealengine.com";

/// A fake store: answers by URL, keeps every URL asked.
#[derive(Default)]
pub(crate) struct FakeEpic {
    answers: Mutex<HashMap<String, Result<Vec<u8>, NetError>>>,
    asked: Mutex<Vec<String>>,
}

impl FakeEpic {
    pub(crate) fn put(&self, url: &str, body: Result<Vec<u8>, NetError>) {
        self.answers.lock().unwrap().insert(url.to_owned(), body);
    }

    pub(crate) fn asked(&self) -> Vec<String> {
        self.asked.lock().unwrap().clone()
    }
}

impl Fetch for FakeEpic {
    fn get(&self, url: &HttpsUrl, max: u64) -> Result<Vec<u8>, NetError> {
        self.asked.lock().unwrap().push(url.as_str().to_owned());
        let body = self
            .answers
            .lock()
            .unwrap()
            .get(url.as_str())
            .cloned()
            .unwrap_or(Err(NetError::Status(404)))?;
        if body.len() as u64 > max {
            return Err(NetError::TooLarge);
        }
        Ok(body)
    }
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

/// A PNG that says it is `w` x `h` (a header, some image data, the end).
pub(crate) fn png(w: u32, h: u32) -> Vec<u8> {
    let mut v = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = b"IHDR".to_vec();
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    v.extend_from_slice(&13u32.to_be_bytes());
    v.extend_from_slice(&ihdr);
    v.extend_from_slice(&crc32(&ihdr).to_be_bytes());
    v.extend_from_slice(&4u32.to_be_bytes());
    v.extend_from_slice(b"IDAT");
    v.extend_from_slice(&[1, 2, 3, 4, 0, 0, 0, 0]);
    v.extend_from_slice(&[0, 0, 0, 0, b'I', b'E', b'N', b'D', 0xAE, 0x42, 0x60, 0x82]);
    v
}

/// A made-up product page in the store's shape.
pub(crate) fn product(item: &str, app: &str, logo: &str) -> Vec<u8> {
    json!({"namespace": "ns0001", "pages": [{"_slug": "home",
        "item": {"catalogId": item, "appName": app, "namespace": "ns0001"},
        "data": {
            "about": {"shortDescription": "A made-up game.", "developerAttribution": "Made-Up Works"},
            "meta": {"releaseDate": "2025-03-19T04:00:00.000Z", "tags": ["PUZZLE"]},
            "gallery": {"galleryImages": [{"src": format!("{CDN}/shot-a-1920x1080-1.jpg")},
                                          {"src": format!("{CDN}/shot-b-1920x1080-2.jpg")}]},
            "hero": {"logoImage": {"src": format!("{CDN}/{logo}")}}}}]})
    .to_string()
    .into_bytes()
}

fn mapping() -> Vec<u8> {
    json!({"ns0001": "made-up-game", "ns0002": "other-made-up", "bad ns": "x",
           "ns0003": "Not/A/Product", "ns0004": 5})
    .to_string()
    .into_bytes()
}

struct Setup {
    dir: tempfile::TempDir,
    fake: Arc<FakeEpic>,
    online: Arc<AtomicBool>,
    epic: Arc<EpicStore>,
}

fn setup() -> Setup {
    let dir = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeEpic::default());
    fake.put(&format!("{API}/content/productmapping"), Ok(mapping()));
    fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Ok(product(
            "item0001",
            "MadeUpApp",
            "made-up-logo-2000x647-1.png",
        )),
    );
    fake.put(
        &format!("{CDN}/made-up-logo-2000x647-1.png"),
        Ok(png(2000, 647)),
    );
    for name in ["shot-a-1920x1080-1.jpg", "shot-b-1920x1080-2.jpg"] {
        fake.put(&format!("{CDN}/{name}"), Ok(png(1920, 1080)));
        fake.put(
            &format!("{CDN}/{name}?resize=1&w=640&quality=medium"),
            Ok(png(640, 360)),
        );
    }
    let online = Arc::new(AtomicBool::new(true));
    let log = Arc::new(Log::open(dir.path(), false));
    let epic = Arc::new(EpicStore::new(
        fake.clone(),
        Arc::clone(&online),
        Some(dir.path()),
        log,
    ));
    Setup {
        dir,
        fake,
        online,
        epic,
    }
}

fn copy(namespace: &str, item: Option<&str>, app: Option<&str>) -> StorePageRef {
    StorePageRef {
        namespace: namespace.into(),
        item_id: item.map(str::to_owned),
        app_name: app.map(str::to_owned),
    }
}

fn ours() -> StorePageRef {
    copy("ns0001", Some("item0001"), Some("MadeUpApp"))
}

fn log_of(dir: &Path) -> String {
    std::fs::read_to_string(dir.join("logs/daemon.log")).unwrap_or_default()
}

#[test]
fn the_page_gives_text_and_screenshots_and_is_cached() {
    let s = setup();
    let about = s.epic.about(&ours(), None, &|| false).unwrap();
    let text = about.about.unwrap();
    assert_eq!(text.description.as_deref(), Some("A made-up game."));
    assert_eq!(text.developers, ["Made-Up Works"]);
    assert_eq!(text.genres, ["Puzzle"]);
    let ids: Vec<&str> = about.screenshots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s0", "s1"]);
    assert_eq!(
        s.fake.asked(),
        [
            format!("{API}/content/productmapping"),
            format!("{API}/en-US/content/products/made-up-game")
        ]
    );
    // Again: from memory; a new run: from the files.
    s.epic.about(&ours(), None, &|| false).unwrap();
    let log = Arc::new(Log::open(s.dir.path(), false));
    let again = EpicStore::new(s.fake.clone(), s.online.clone(), Some(s.dir.path()), log);
    let read = again.about(&ours(), None, &|| false).unwrap();
    assert_eq!(read.screenshots.len(), 2);
    assert_eq!(s.fake.asked().len(), 2, "nothing asked again");
    assert!(
        s.dir
            .path()
            .join("cache/epic-store/made-up-game-en-US.json")
            .is_file()
    );
    // The log names no game, product, host or text.
    let log = log_of(s.dir.path());
    assert!(log.contains("epic store: page fetched"), "{log}");
    for secret in ["made-up", "ns0001", "unrealengine", "epicgames", "MadeUp"] {
        assert!(!log.contains(secret), "{log}");
    }
}

#[test]
fn the_window_language_picks_the_stores_locale() {
    for (tag, locale) in [
        (None, "en-US"),
        (Some("ru"), "ru"),
        (Some("de-AT"), "de"),
        (Some("es-419"), "es-MX"),
        (Some("es"), "es-ES"),
        (Some("pt-PT"), "pt-BR"),
        (Some("zh-TW"), "zh-Hant"),
        (Some("zh"), "zh-CN"),
        (Some("ja"), "ja"),
        (Some("ko"), "ko"),
        (Some("fr"), "fr"),
        (Some("xx"), "en-US"),
        (Some("../../x"), "en-US"),
    ] {
        assert_eq!(epic_locale(tag), locale, "{tag:?}");
    }
    let s = setup();
    s.fake.put(
        &format!("{API}/ru/content/products/made-up-game"),
        Ok(product("item0001", "MadeUpApp", "logo.png")),
    );
    let about = s.epic.about(&ours(), Some("ru-RU"), &|| false).unwrap();
    // The tags are machine words: not shown in another language.
    assert!(about.about.unwrap().genres.is_empty());
    assert!(
        s.fake
            .asked()
            .contains(&format!("{API}/ru/content/products/made-up-game"))
    );
}

#[test]
fn another_game_of_the_namespace_or_an_unknown_one_shows_nothing() {
    let s = setup();
    // A namespace shared by several games: the page names another item and app.
    let other = copy("ns0001", Some("item0009"), Some("OtherApp"));
    assert_eq!(
        s.epic.about(&other, None, &|| false).unwrap(),
        EpicAbout::default()
    );
    assert_eq!(
        s.epic
            .media(&other, None, "s0", MediaSize::Thumb, false, &|| false)
            .unwrap_err()
            .kind,
        "rpc.invalid_params"
    );
    // A namespace the map does not name, or one that is not plain: nothing asked.
    let before = s.fake.asked().len();
    for ns in ["ns9999", "../ns0001", "bad ns", "ns0003", "ns0004"] {
        assert_eq!(
            s.epic
                .about(&copy(ns, None, None), None, &|| false)
                .unwrap(),
            EpicAbout::default(),
            "{ns}"
        );
    }
    assert_eq!(s.fake.asked().len(), before);
    // A product the store has no page of (404): nothing, and not asked again for a day.
    let missing = copy("ns0002", None, None);
    assert_eq!(
        s.epic.about(&missing, None, &|| false).unwrap(),
        EpicAbout::default()
    );
    s.epic.about(&missing, None, &|| false).unwrap();
    let asked: Vec<String> = s
        .fake
        .asked()
        .into_iter()
        .filter(|u| u.contains("other-made-up"))
        .collect();
    assert_eq!(asked.len(), 1);
}

#[test]
fn a_failure_is_unavailable_and_remembered_and_odd_answers_are_failures() {
    let s = setup();
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Err(NetError::Timeout),
    );
    for _ in 0..2 {
        assert_eq!(
            s.epic.about(&ours(), None, &|| false).unwrap_err().kind,
            "net.unavailable"
        );
    }
    let pages = |s: &Setup| {
        s.fake
            .asked()
            .iter()
            .filter(|u| u.contains("/products/"))
            .count()
    };
    assert_eq!(pages(&s), 1);
    // A body that is not the API's shape (and one nested past serde's limit): a failure too.
    for body in [
        b"<html>busy</html>".to_vec(),
        format!("{}{}", "[".repeat(10_000), "]".repeat(10_000)).into_bytes(),
    ] {
        let s = setup();
        s.fake.put(
            &format!("{API}/en-US/content/products/made-up-game"),
            Ok(body),
        );
        assert_eq!(
            s.epic.about(&ours(), None, &|| false).unwrap_err().kind,
            "net.unavailable"
        );
    }
    // A map that is not one: unavailable, no page asked.
    let s = setup();
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Ok(b"[1,2]".to_vec()),
    );
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap_err().kind,
        "net.unavailable"
    );
    assert_eq!(pages(&s), 0);
}

#[test]
fn with_the_network_off_only_the_cache_answers() {
    let s = setup();
    s.online.store(false, Ordering::Release);
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap(),
        EpicAbout::default()
    );
    assert_eq!(
        s.epic
            .media(&ours(), None, "s0", MediaSize::Thumb, false, &|| false)
            .unwrap_err()
            .kind,
        "net.unavailable"
    );
    assert!(s.epic.logo(&ours()).is_none());
    assert!(s.fake.asked().is_empty());
    s.online.store(true, Ordering::Release);
    s.epic.about(&ours(), None, &|| false).unwrap();
    let thumb = s
        .epic
        .media(&ours(), None, "s0", MediaSize::Thumb, false, &|| false)
        .unwrap();
    s.online.store(false, Ordering::Release);
    let asked = s.fake.asked().len();
    assert_eq!(
        s.epic
            .about(&ours(), None, &|| false)
            .unwrap()
            .screenshots
            .len(),
        2
    );
    assert_eq!(
        s.epic
            .media(&ours(), None, "s0", MediaSize::Thumb, false, &|| false)
            .unwrap(),
        thumb
    );
    assert_eq!(
        s.epic
            .media(&ours(), None, "s1", MediaSize::Full, false, &|| false)
            .unwrap_err()
            .kind,
        "net.unavailable"
    );
    assert_eq!(s.fake.asked().len(), asked);
}

#[test]
fn screenshots_are_local_files_found_by_id_only() {
    let s = setup();
    let thumb = s
        .epic
        .media(&ours(), None, "s1", MediaSize::Thumb, false, &|| false)
        .unwrap();
    let full = s
        .epic
        .media(&ours(), None, "s1", MediaSize::Full, false, &|| false)
        .unwrap();
    assert_ne!(thumb, full);
    for path in [&thumb, &full] {
        assert!(path.starts_with(s.dir.path().join("cache").join("epic-media")));
        assert!(path.is_file());
    }
    assert!(s.fake.asked().contains(&format!(
        "{CDN}/shot-b-1920x1080-2.jpg?resize=1&w=640&quality=medium"
    )));
    for id in [
        "s2",
        "s01",
        "t0",
        "m0",
        "s-1",
        "s",
        "",
        "../s0",
        "s0/..",
        "https://x/a.jpg",
    ] {
        assert_eq!(
            s.epic
                .media(&ours(), None, id, MediaSize::Thumb, false, &|| false)
                .unwrap_err()
                .kind,
            "rpc.invalid_params",
            "{id:?}"
        );
    }
}

/// Waits (at most some seconds) until `f` holds.
pub(crate) fn until(mut f: impl FnMut() -> bool) -> bool {
    let started = std::time::Instant::now();
    while started.elapsed() < Duration::from_secs(10) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[test]
fn the_logo_comes_from_the_cache_and_is_fetched_in_the_background_first() {
    let s = setup();
    // Nothing yet: none now, the page and the picture fetched behind.
    assert_eq!(s.epic.logo(&ours()), None);
    let mut logo = None;
    assert!(until(|| {
        logo = s.epic.logo(&ours());
        logo.is_some()
    }));
    let logo = logo.unwrap();
    assert!(Path::new(&logo).starts_with(s.dir.path().join("cache").join("epic-media")));
    assert!(logo.ends_with(".png"));
    // Another game of the namespace: never this logo.
    assert_eq!(
        s.epic
            .logo(&copy("ns0001", Some("item0009"), Some("OtherApp"))),
        None
    );
}

#[test]
fn a_logo_that_is_square_by_its_own_header_is_no_logo() {
    let s = setup();
    // The name says nothing of the size; the picture is a square icon.
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Ok(product("item0001", "MadeUpApp", "icon.png")),
    );
    s.fake.put(&format!("{CDN}/icon.png"), Ok(png(400, 400)));
    assert_eq!(s.epic.logo(&ours()), None);
    assert!(until(|| s
        .fake
        .asked()
        .contains(&format!("{CDN}/icon.png"))));
    // Downloaded, and still never given.
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!(s.epic.logo(&ours()), None);
    // A name that says it is square: never downloaded at all.
    let s = setup();
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Ok(product("item0001", "MadeUpApp", "x-ic1-400x400-1.png")),
    );
    s.epic.about(&ours(), None, &|| false).unwrap();
    assert_eq!(s.epic.logo(&ours()), None);
    std::thread::sleep(Duration::from_millis(200));
    assert!(!s.fake.asked().iter().any(|u| u.contains("400x400")));
}

#[test]
fn the_rate_limit_holds_back_a_burst() {
    let s = setup();
    for n in 0..10 {
        s.fake.put(
            &format!("{API}/en-US/content/products/game-{n}"),
            Ok(product("i", "a", "l.png")),
        );
    }
    let map: serde_json::Map<String, Value> = (0..10)
        .map(|n| (format!("ns{n}"), json!(format!("game-{n}"))))
        .collect();
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Ok(Value::Object(map).to_string().into_bytes()),
    );
    let results: Vec<_> = (0..10)
        .map(|n| {
            s.epic
                .about(&copy(&format!("ns{n}"), Some("i"), None), None, &|| false)
        })
        .collect();
    // The map and three pages, then held back.
    assert_eq!(s.fake.asked().len(), RATE_BURST as usize);
    assert!(results.iter().take(3).all(Result::is_ok));
    assert_eq!(results[3].as_ref().unwrap_err().kind, "net.rate_limited");
}

#[test]
fn a_cache_file_that_was_changed_is_checked_again() {
    let s = setup();
    let folder = s.dir.path().join("cache/epic-store");
    std::fs::create_dir_all(&folder).unwrap();
    let now = unix_now();
    // A map that points a namespace at a path, and a page with a foreign picture.
    let forged_map = json!({"v": 1, "fetched_at": now, "ok": true,
        "map": {"ns0001": "made-up-game", "ns0005": "../../x"}});
    std::fs::write(folder.join("productmapping.json"), forged_map.to_string()).unwrap();
    let forged_page = json!({"v": 1, "fetched_at": now, "kind": "page", "page": {
        "keys": {}, "shots": [{"n": 0, "url": "https://evil.test/a.jpg"},
                              {"n": 1, "url": format!("{CDN}/ok.jpg")}],
        "logo": "https://evil.test/logo.png"}});
    std::fs::write(
        folder.join("made-up-game-en-US.json"),
        forged_page.to_string(),
    )
    .unwrap();
    let about = s.epic.about(&ours(), None, &|| false).unwrap();
    let ids: Vec<&str> = about.screenshots.iter().map(|s| s.id.as_str()).collect();
    assert_eq!(ids, ["s1"]);
    assert_eq!(
        s.epic
            .about(&copy("ns0005", None, None), None, &|| false)
            .unwrap(),
        EpicAbout::default()
    );
    assert!(s.fake.asked().is_empty(), "{:?}", s.fake.asked());
}
