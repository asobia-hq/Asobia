//! The Epic store's pages on a fake store (made-up products, nothing from the network).

use std::collections::HashMap;

use serde_json::json;

use super::*;
use crate::trailers::switch::Switch;

pub(crate) const API: &str = "https://store-content-ipv4.ak.epicgames.com/api";
pub(crate) const CDN: &str = "https://cdn2.unrealengine.com";

/// A fake store: answers by URL, keeps every URL asked.
#[derive(Default)]
pub(crate) struct FakeEpic {
    answers: Mutex<HashMap<String, Result<Vec<u8>, NetError>>>,
    asked: Mutex<Vec<String>>,
    /// Every answer takes this long (ms).
    delay_ms: std::sync::atomic::AtomicU64,
    /// Turned off and on again while a page is fetched, when set.
    flip: Mutex<Option<Arc<Switch>>>,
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
        let delay = self.delay_ms.load(Ordering::Acquire);
        if delay > 0 {
            std::thread::sleep(Duration::from_millis(delay));
        }
        if url.as_str().contains("/products/")
            && let Some(switch) = self.flip.lock().unwrap().clone()
        {
            switch.set(false);
            switch.set(true);
        }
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
    online: Arc<Switch>,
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
    let online = Arc::new(Switch::new(true));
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

const SHOT_A: &str = "shot-a-1920x1080-1.jpg";
const SHOT_B: &str = "shot-b-1920x1080-2.jpg";

/// The id of a made-up screenshot: made from its URL.
fn sid(name: &str) -> String {
    format!("s{}", page::shot_number(&format!("{CDN}/{name}")))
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
    assert_eq!(ids, [sid(SHOT_A), sid(SHOT_B)]);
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
            .media(&other, None, &sid(SHOT_A), MediaSize::Thumb, false, &|| {
                false
            })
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
fn a_failure_is_unavailable_and_remembered_and_odd_answers_show_nothing() {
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
    // A body that is not the API's shape (and one nested past serde's limit): nothing to
    // show, an empty About (Codex review 9), asked again after 10 minutes.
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
            s.epic.about(&ours(), None, &|| false).unwrap(),
            EpicAbout::default()
        );
        s.epic.about(&ours(), None, &|| false).unwrap();
        assert_eq!(pages(&s), 1, "remembered");
    }
    // A map that is not one: nothing to show, no page asked.
    let s = setup();
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Ok(b"[1,2]".to_vec()),
    );
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap(),
        EpicAbout::default()
    );
    assert_eq!(pages(&s), 0);
}

#[test]
fn with_the_network_off_only_the_cache_answers() {
    let s = setup();
    s.online.set(false);
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap(),
        EpicAbout::default()
    );
    assert_eq!(
        s.epic
            .media(
                &ours(),
                None,
                &sid(SHOT_A),
                MediaSize::Thumb,
                false,
                &|| false
            )
            .unwrap_err()
            .kind,
        "net.unavailable"
    );
    assert!(s.epic.logo(&ours()).is_none());
    assert!(s.fake.asked().is_empty());
    s.online.set(true);
    s.epic.about(&ours(), None, &|| false).unwrap();
    let thumb = s
        .epic
        .media(
            &ours(),
            None,
            &sid(SHOT_A),
            MediaSize::Thumb,
            false,
            &|| false,
        )
        .unwrap();
    s.online.set(false);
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
            .media(
                &ours(),
                None,
                &sid(SHOT_A),
                MediaSize::Thumb,
                false,
                &|| false
            )
            .unwrap(),
        thumb
    );
    assert_eq!(
        s.epic
            .media(&ours(), None, &sid(SHOT_B), MediaSize::Full, false, &|| {
                false
            })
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
        .media(
            &ours(),
            None,
            &sid(SHOT_B),
            MediaSize::Thumb,
            false,
            &|| false,
        )
        .unwrap();
    let full = s
        .epic
        .media(&ours(), None, &sid(SHOT_B), MediaSize::Full, false, &|| {
            false
        })
        .unwrap();
    assert_ne!(thumb, full);
    for path in [&thumb, &full] {
        assert!(path.starts_with(s.dir.path().join("cache").join("epic-media")));
        assert!(path.is_file());
    }
    assert!(s.fake.asked().contains(&format!(
        "{CDN}/shot-b-1920x1080-2.jpg?resize=1&w=640&quality=medium"
    )));
    let near = format!(
        "s{}",
        page::shot_number(&format!("{CDN}/{SHOT_A}")).wrapping_add(1)
    );
    for id in [
        near.as_str(),
        "s0",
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
    let forged_map = json!({"v": 2, "fetched_at": now,
        "map": {"ns0001": "made-up-game", "ns0005": "../../x"}});
    std::fs::write(folder.join("productmapping.json"), forged_map.to_string()).unwrap();
    let forged_page = json!({"v": 2, "fetched_at": now, "kind": "page", "page": {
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
    // The number in the file is not believed: it is the URL's.
    assert_eq!(ids, [sid("ok.jpg")]);
    assert_eq!(
        s.epic
            .about(&copy("ns0005", None, None), None, &|| false)
            .unwrap(),
        EpicAbout::default()
    );
    assert!(s.fake.asked().is_empty(), "{:?}", s.fake.asked());
}

fn fresh_store(s: &Setup) -> Arc<EpicStore> {
    let log = Arc::new(Log::open(s.dir.path(), false));
    Arc::new(EpicStore::new(
        s.fake.clone(),
        s.online.clone(),
        Some(s.dir.path()),
        log,
    ))
}

fn count(s: &Setup, part: &str) -> usize {
    s.fake.asked().iter().filter(|u| u.contains(part)).count()
}

/// Red team M1: a map past its day still names the products while the switch is off, and a
/// refresh that fails keeps the good map (in memory and on disk) instead of hiding every page.
#[test]
fn an_old_map_still_serves_offline_and_a_failed_refresh_keeps_it() {
    let s = setup();
    s.epic.about(&ours(), None, &|| false).unwrap();
    // The map's file made two days old; a new run reads it.
    let file = s.dir.path().join("cache/epic-store/productmapping.json");
    let mut map: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    map["fetched_at"] = json!(unix_now() - 2 * 24 * 3600);
    std::fs::write(&file, map.to_string()).unwrap();
    let again = fresh_store(&s);
    s.online.set(false);
    assert!(
        again
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    // On again, and the store fails: the old map still names the product.
    s.online.set(true);
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Err(NetError::Timeout),
    );
    for _ in 0..3 {
        assert!(
            again
                .about(&ours(), None, &|| false)
                .unwrap()
                .about
                .is_some()
        );
    }
    assert_eq!(count(&s, "productmapping"), 2, "the failure is remembered");
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept["map"]["ns0001"], json!("made-up-game"));
}

#[test]
fn a_refusal_of_the_switch_is_never_remembered() {
    let s = setup();
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Err(NetError::SwitchedOff),
    );
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap_err().kind,
        "net.unavailable"
    );
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Ok(product("item0001", "MadeUpApp", "logo.png")),
    );
    assert!(
        s.epic
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    assert!(!s.dir.path().join("cache/epic-store").join("x").exists());
    // The map too.
    let s = setup();
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Err(NetError::SwitchedOff),
    );
    assert!(s.epic.about(&ours(), None, &|| false).is_err());
    s.fake
        .put(&format!("{API}/content/productmapping"), Ok(mapping()));
    assert!(
        s.epic
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
}

/// Codex review 1: many games' logos on a cold cache make one worker and a short line, not a
/// thread each.
#[test]
fn logos_wait_in_one_short_line_for_one_worker() {
    let s = setup();
    s.fake.delay_ms.store(100, Ordering::Release);
    for n in 0..200 {
        assert_eq!(s.epic.logo(&copy(&format!("ns{n}"), None, None)), None);
        // The same namespace again: not put twice.
        assert_eq!(s.epic.logo(&copy(&format!("ns{n}"), None, None)), None);
    }
    {
        let queue = lock(&s.epic.queue);
        assert!(queue.running);
        assert!(queue.jobs.len() <= MAX_QUEUE, "{}", queue.jobs.len());
        assert!(queue.names.len() <= MAX_QUEUE + 1);
    }
    s.fake.delay_ms.store(0, Ordering::Release);
    assert!(until(|| {
        let queue = lock(&s.epic.queue);
        !queue.running && queue.jobs.is_empty() && queue.names.is_empty()
    }));
    // The map was asked once (then kept), never once per game.
    assert_eq!(count(&s, "productmapping"), 1);
}

/// Red team L1, Codex 7: the logo comes from a page kept in any language, and the window's
/// last language is kept across runs.
#[test]
fn the_logo_comes_from_a_page_in_any_language_and_the_language_is_kept() {
    let s = setup();
    s.fake.put(
        &format!("{API}/ru/content/products/made-up-game"),
        Ok(product(
            "item0001",
            "MadeUpApp",
            "made-up-logo-2000x647-1.png",
        )),
    );
    s.epic.about(&ours(), Some("ru"), &|| false).unwrap();
    assert_eq!(
        std::fs::read_to_string(s.dir.path().join("cache/epic-store/last-locale.txt")).unwrap(),
        "ru"
    );
    let again = fresh_store(&s);
    assert_eq!(lock(&again.last_locale).0, "ru");
    // A run whose window spoke English last, with only the Russian page kept: no English
    // page is asked for the logo.
    std::fs::write(
        s.dir.path().join("cache/epic-store/last-locale.txt"),
        "en-US",
    )
    .unwrap();
    let english = fresh_store(&s);
    assert_eq!(english.logo(&ours()), None);
    assert!(until(|| english.logo(&ours()).is_some()));
    assert_eq!(count(&s, "/en-US/"), 0, "{:?}", s.fake.asked());
}

/// Red team L2: a page read from its file is kept in memory, not read again.
#[test]
fn a_page_read_from_its_file_is_kept_in_memory() {
    let s = setup();
    s.epic.about(&ours(), None, &|| false).unwrap();
    let again = fresh_store(&s);
    assert!(
        again
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    std::fs::remove_file(
        s.dir
            .path()
            .join("cache/epic-store/made-up-game-en-US.json"),
    )
    .unwrap();
    assert!(
        again
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    assert_eq!(count(&s, "/products/"), 1);
}

/// Codex review 8: a map just under the network's cap is written and read back.
#[test]
fn a_map_at_the_network_cap_is_read_back_from_its_file() {
    let s = setup();
    let mut map = serde_json::Map::new();
    let mut size = 2;
    let mut n = 0;
    while size < MAX_MAPPING_BYTES as usize - 200 {
        let (k, v) = (
            format!("ns{n:06}"),
            format!("product-{n:06}-{}", "x".repeat(40)),
        );
        size += k.len() + v.len() + 6;
        map.insert(k, json!(v));
        n += 1;
    }
    map.insert("ns0001".into(), json!("made-up-game"));
    let body = Value::Object(map).to_string().into_bytes();
    assert!(body.len() as u64 <= MAX_MAPPING_BYTES, "{}", body.len());
    s.fake
        .put(&format!("{API}/content/productmapping"), Ok(body));
    s.epic.about(&ours(), None, &|| false).unwrap();
    let again = fresh_store(&s);
    s.online.set(false);
    assert!(
        again
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
}

#[test]
fn a_page_whose_answer_names_another_namespace_shows_nothing() {
    let s = setup();
    let mut value: Value =
        serde_json::from_slice(&product("item0001", "MadeUpApp", "l.png")).unwrap();
    value["namespace"] = json!("ns0002");
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Ok(value.to_string().into_bytes()),
    );
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap(),
        EpicAbout::default()
    );
}

/// Codex review (fixes, 2): a page whose fetch the switch was turned under (off and on again)
/// is neither answered nor kept: nothing in the cache, asked again next time.
#[test]
fn a_page_the_switch_was_turned_under_is_not_kept() {
    let s = setup();
    *s.fake.flip.lock().unwrap() = Some(Arc::clone(&s.online));
    assert_eq!(
        s.epic.about(&ours(), None, &|| false).unwrap(),
        EpicAbout::default()
    );
    assert!(
        !s.dir
            .path()
            .join("cache/epic-store/made-up-game-en-US.json")
            .exists()
    );
    *s.fake.flip.lock().unwrap() = None;
    assert!(
        s.epic
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    assert_eq!(count(&s, "/products/"), 2);
}

/// Codex review (fixes, 7): a 200 with no product in it is no map: the last good one stays.
#[test]
fn an_answer_without_products_does_not_replace_the_map() {
    let s = setup();
    s.epic.about(&ours(), None, &|| false).unwrap();
    let file = s.dir.path().join("cache/epic-store/productmapping.json");
    let mut map: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    map["fetched_at"] = json!(unix_now() - 2 * 24 * 3600);
    std::fs::write(&file, map.to_string()).unwrap();
    s.fake.put(
        &format!("{API}/content/productmapping"),
        Ok(br#"{"error":true,"message":"Something went wrong","errorCode":5}"#.to_vec()),
    );
    let again = fresh_store(&s);
    assert!(
        again
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    let kept: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert_eq!(kept["map"]["ns0001"], json!("made-up-game"));
}

/// Codex review (fixes, 11): a failure is remembered in memory only.
#[test]
fn a_failure_is_not_written_to_disk() {
    let s = setup();
    s.fake.put(
        &format!("{API}/en-US/content/products/made-up-game"),
        Err(NetError::Timeout),
    );
    assert!(s.epic.about(&ours(), None, &|| false).is_err());
    assert!(
        !s.dir
            .path()
            .join("cache/epic-store/made-up-game-en-US.json")
            .exists()
    );
    // A failure file of an older build is no answer either.
    let folder = s.dir.path().join("cache/epic-store");
    std::fs::write(
        folder.join("made-up-game-de.json"),
        json!({"v": 2, "fetched_at": unix_now(), "kind": "failed"}).to_string(),
    )
    .unwrap();
    s.fake.put(
        &format!("{API}/de/content/products/made-up-game"),
        Ok(product("item0001", "MadeUpApp", "l.png")),
    );
    assert!(
        fresh_store(&s)
            .about(&ours(), Some("de"), &|| false)
            .unwrap()
            .about
            .is_some()
    );
}

/// Codex review (fixes, 13): a language the store has no page in does not end the search for
/// the logo; the English page has one.
#[test]
fn a_language_without_a_page_does_not_hide_the_english_logo() {
    let s = setup();
    s.epic.about(&ours(), None, &|| false).unwrap();
    // Russian: the store has none (404, the fake's default).
    s.epic.about(&ours(), Some("ru"), &|| false).unwrap();
    assert_eq!(lock(&s.epic.last_locale).0, "ru");
    assert_eq!(s.epic.logo(&ours()), None);
    assert!(until(|| s.epic.logo(&ours()).is_some()));
}

/// Codex review (fixes, 14): a logo held back by the rate limit waits for a token.
#[test]
fn a_logo_held_back_by_the_rate_limit_waits_for_a_token() {
    let s = setup();
    // The burst is spent elsewhere.
    while s.epic.limit.try_take() {}
    assert_eq!(s.epic.logo(&ours()), None);
    assert!(until(|| s.epic.logo(&ours()).is_some()));
}

/// Codex review (fixes, 5): asks that end together leave no lock behind.
#[test]
fn asks_that_end_together_leave_no_lock_behind() {
    let s = setup();
    s.fake.delay_ms.store(50, Ordering::Release);
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let epic = Arc::clone(&s.epic);
            std::thread::spawn(move || epic.about(&ours(), None, &|| false).is_ok())
        })
        .collect();
    for t in threads {
        assert!(t.join().unwrap());
    }
    assert!(lock(&s.epic.asking).is_empty());
}

/// Codex review 3: a page kept while the folder was too full is written once the folder takes
/// pages again (looked at again at most once a minute), not left in memory only.
#[test]
fn a_page_the_full_folder_refused_is_written_once_it_takes_pages() {
    let s = setup();
    let cache = s.epic.cache.as_ref().unwrap();
    cache.as_if_full();
    let file = s
        .dir
        .path()
        .join("cache/epic-store/made-up-game-en-US.json");
    assert!(
        s.epic
            .about(&ours(), None, &|| false)
            .unwrap()
            .about
            .is_some()
    );
    assert!(!file.exists());
    // Within the minute: from memory, the folder not looked at again.
    s.epic.about(&ours(), None, &|| false).unwrap();
    assert!(!file.exists());
    cache.as_if_a_minute_passed();
    s.epic.about(&ours(), None, &|| false).unwrap();
    assert!(file.is_file());
    assert_eq!(
        count(&s, "/products/"),
        1,
        "written from memory, not asked again"
    );
}

/// Codex review 3: under the switch's lock only the rename. A page waiting for the lock a
/// trim's deletion holds waits outside the switch's lock: a turn meanwhile does not wait for
/// the trim, and the page it refuses is not written.
#[test]
fn a_turn_never_waits_for_a_trims_deletion() {
    let s = setup();
    let epic = Arc::clone(&s.epic);
    let (held, release) = (
        std::sync::mpsc::channel::<()>(),
        std::sync::mpsc::channel::<()>(),
    );
    let trim = {
        let epic = Arc::clone(&epic);
        let (held_tx, release_rx) = (held.0, release.1);
        std::thread::spawn(move || {
            // As a trim deleting a file holds it.
            let busy = epic.cache.as_ref().unwrap().renames();
            held_tx.send(()).unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(2));
            drop(busy);
        })
    };
    held.1.recv().unwrap();
    let asking = std::thread::spawn(move || epic.about(&ours(), None, &|| false));
    // The ask reaches its first rename (the map's) and waits for the lock.
    std::thread::sleep(Duration::from_millis(300));
    let started = std::time::Instant::now();
    assert!(s.online.set(false));
    let waited = started.elapsed();
    release.0.send(()).unwrap();
    trim.join().unwrap();
    let answer = asking.join().unwrap();
    assert!(
        !matches!(answer, Ok(ref a) if a.about.is_some()),
        "refused by the turn"
    );
    assert!(waited < Duration::from_millis(500), "{waited:?}");
    assert!(
        !s.dir
            .path()
            .join("cache/epic-store/productmapping.json")
            .exists()
    );
}

/// Codex review 3: a logo the rate limit holds back waits its turn without spending tries
/// (it never reached the network), up to a bound on its wait.
#[test]
fn a_held_back_logo_waits_without_spending_tries() {
    let queued = Instant::now();
    let job = LogoJob {
        page: ours(),
        locale: "en-US",
        queued,
        due: queued,
    };
    // Far more held-back tries than the six of before: still in the line.
    let mut job = Some(job);
    for n in 1..=60 {
        let now = queued + RATE_EVERY * n;
        job = job.unwrap().again(true, now);
        assert_eq!(job.as_ref().map(|j| j.due), Some(now + RATE_EVERY));
    }
    let job = job.unwrap();
    // A try that went out ends it; so does waiting past the bound.
    assert!(clone_job(&job).again(false, queued + RATE_EVERY).is_none());
    assert!(job.again(true, queued + MAX_LOGO_WAIT).is_none());
    assert!(MAX_LOGO_WAIT >= RATE_EVERY * (MAX_QUEUE as u32 + RATE_BURST));
}

fn clone_job(job: &LogoJob) -> LogoJob {
    LogoJob {
        page: job.page.clone(),
        locale: job.locale,
        queued: job.queued,
        due: job.due,
    }
}
