//! The store's text of a Steam app (`game.about`), next to its movie list.
//!
//! ```text
//! cache/steam-about/<appid>-<language>.json, while fresh (14 days)
//!   -> otherwise, one request per app and language at a time, under the
//!      same rate limit as the movie list:
//!      GET https://store.steampowered.com/api/appdetails?appids=<id>&l=<language>
//!      (`success: false`: asked once more with &cc=us, as the movie list is;
//!      the same cache file either way)
//!   -> description, developers, publishers, release date, genres and the
//!      PC requirements, each turned into plain text (`plain_text.rs`)
//!   -> cached: text 14 days, an app the store does not know 1 day, a
//!      failure 10 minutes
//! ```
//!
//! The same answer lists the game's screenshots and movies
//! (`media_list.rs`): they are kept in the same cache file, with no extra
//! request, and `game.media` looks a picture's URL up there.
//!
//! The request is made inside the call (a single answer of some kilobytes,
//! unlike a trailer, which downloads for minutes), so `pending` is never
//! sent. What the cache holds is plain text too: it is cut to its bounds
//! again when read, because the file is the user's to change.

use std::path::{Path, PathBuf};
use std::time::Duration;

use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::tabs::AboutText;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::super::switch::Token;
use super::media_list::{PictureId, PictureUrls, StoredMedia, media_of};
use super::{Asked, STORE_HOST, StoreData, strict_appid, unix_now};
use crate::plain_text::{
    MAX_TEXT_CHARS, clean_list, html_to_text, one_line, requirements_text, tidy_bounded,
};

/// How long a cached text is used.
pub const FRESH_ABOUT: Duration = Duration::from_secs(14 * 24 * 3600);
/// An app the store does not know: asked again after a day.
pub const FRESH_UNKNOWN: Duration = Duration::from_secs(24 * 3600);
/// A failure: asked again after 10 minutes (`net.unavailable` until then).
pub const FRESH_FAILED: Duration = Duration::from_secs(10 * 60);

/// The folder of the cache, under the data folder.
pub const CACHE_FOLDER: [&str; 2] = ["cache", "steam-about"];

/// The largest `appdetails` answer read: a whole answer for a game with
/// many languages and long texts runs to a few hundred kilobytes.
const MAX_ANSWER_BYTES: u64 = 2 * 1024 * 1024;
/// The largest cache file, written and read back (the same number, so a file
/// the daemon writes is one it reads). The text is some 30 KiB at most; the
/// media lists add at most 30 screenshots and 10 movies of two URLs of at most
/// 2048 characters each, about 170 KiB with all of them at the longest.
const MAX_CACHE_BYTES: u64 = 256 * 1024;
/// The most answers kept in memory (some kilobytes each).
const MEMO_ENTRIES: usize = 512;
/// The version of the cache files; another one is ignored.
const CACHE_VERSION: u32 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Kind {
    Text,
    /// The store does not know the app, or has no text of it.
    Unknown,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Entry {
    v: u32,
    /// Unix seconds.
    fetched_at: u64,
    kind: Kind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    about: Option<AboutText>,
    #[serde(default)]
    media: StoredMedia,
}

/// What `game.about` answers from one store answer: the text and the media
/// (ids only once it reaches the window).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AboutAnswer {
    pub about: Option<AboutText>,
    pub media: StoredMedia,
}

impl Entry {
    fn new(kind: Kind, about: Option<AboutText>, media: StoredMedia) -> Self {
        Self {
            v: CACHE_VERSION,
            fetched_at: unix_now(),
            kind,
            about,
            media,
        }
    }

    fn fresh(&self, now: u64) -> bool {
        let keep = match self.kind {
            Kind::Text => FRESH_ABOUT,
            Kind::Unknown => FRESH_UNKNOWN,
            Kind::Failed => FRESH_FAILED,
        };
        // A time from the future (a clock set back) is not trusted.
        self.v == CACHE_VERSION
            && self.fetched_at <= now.saturating_add(60)
            && now.saturating_sub(self.fetched_at) < keep.as_secs()
    }
}

/// The longest `lang` tag looked at (`zh-Hant-TW` is 10; room for extensions); a longer one
/// reads as English.
const MAX_LANG_TAG: usize = 35;

/// The store's name for the language a window asks in (a BCP 47 tag: the
/// primary part counts, with a few regions for the languages Steam splits).
/// Anything the window does not offer reads as English.
pub fn steam_language(tag: Option<&str>) -> &'static str {
    let tag = tag.unwrap_or_default();
    // A BCP 47 tag the window sends is a few bytes; a longer one is not one (and is not
    // worked on: the frame limit lets a request carry megabytes).
    if tag.len() > MAX_LANG_TAG {
        return "english";
    }
    let tag = tag.to_ascii_lowercase();
    let mut parts = tag.split(['-', '_']);
    let primary = parts.next().unwrap_or_default();
    let rest = || tag.split(['-', '_']).skip(1);
    let has = |names: &[&str]| rest().any(|r| names.contains(&r));
    match primary {
        "ru" => "russian",
        "zh" if has(&["tw", "hk", "mo", "hant"]) => "tchinese",
        "zh" => "schinese",
        "es" if has(&[
            "419", "mx", "ar", "cl", "co", "pe", "ve", "uy", "ec", "bo", "py",
        ]) =>
        {
            "latam"
        }
        "es" => "spanish",
        "pt" if has(&["pt"]) => "portuguese",
        "pt" => "brazilian",
        "de" => "german",
        "fr" => "french",
        "ja" => "japanese",
        "ko" => "koreana",
        _ => "english",
    }
}

impl StoreData {
    /// The text of a Steam app in `lang` (a BCP 47 tag), `None` for none (or
    /// an id that is not a strict Steam app id). `net.unavailable` when the
    /// store could not be asked now or a moment ago, `net.rate_limited` when
    /// asking would go over the limit, `rpc.cancelled` when `cancelled` says
    /// so while it waits for another lookup of the same app and language.
    pub fn about_of_steam_app(
        &self,
        appid: &str,
        lang: Option<&str>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<AboutAnswer, RpcError> {
        let Some(appid) = strict_appid(appid) else {
            return Ok(AboutAnswer::default());
        };
        let language = steam_language(lang);
        if let Some(entry) = self.about_cached(appid, language, unix_now()) {
            return answer(&entry);
        }
        self.exclusive((appid, language), cancelled, || {
            // Another lookup may have asked meanwhile.
            if let Some(entry) = self.about_cached(appid, language, unix_now()) {
                return answer(&entry);
            }
            if !self.limit.try_take() {
                self.log.line("store data: held back by the rate limit");
                return Err(RpcError::new(codes::NET_RATE_LIMITED));
            }
            let token = self.token();
            // Refused by the switch, before or after the answer came, a second ask held back
            // by the rate limit or given up: nothing remembered.
            let entry = self.ask_about(appid, language, token, cancelled)?;
            if !self.keep_about(token, appid, language, &entry) {
                return Err(RpcError::new(codes::NET_UNAVAILABLE));
            }
            answer(&entry)
        })
    }

    /// The text from the cache alone, nothing asked over the network: `None`
    /// when there is none that is fresh.
    pub fn about_cached_only(&self, appid: &str, lang: Option<&str>) -> Option<AboutAnswer> {
        let appid = strict_appid(appid)?;
        let entry = self.about_cached(appid, steam_language(lang), unix_now())?;
        answer(&entry).ok()
    }

    /// Where the picture `id` of a Steam app comes from, by the app's
    /// stored store answer: `Ok(None)` for an id the game does not have (or
    /// an app id that is not strict). With `network` false only a fresh
    /// cached answer is looked in (nothing is asked), and none is
    /// `net.unavailable`. Otherwise as [`StoreData::about_of_steam_app`].
    pub fn picture_urls(
        &self,
        appid: &str,
        lang: Option<&str>,
        id: PictureId,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<PictureUrls>, RpcError> {
        let answer = if network {
            self.about_of_steam_app(appid, lang, cancelled)?
        } else {
            self.about_cached_only(appid, lang)
                .ok_or_else(|| RpcError::new(codes::NET_UNAVAILABLE))?
        };
        Ok(answer.media.urls_of(id))
    }

    /// The HLS playlist of the store's movie `n` of a Steam app, looked up as
    /// [`StoreData::picture_urls`] looks up a picture: `Ok(None)` for a movie
    /// the game does not list, `net.unavailable` with `network` false and no
    /// fresh stored answer.
    pub fn movie_url(
        &self,
        appid: &str,
        lang: Option<&str>,
        n: u32,
        network: bool,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Option<String>, RpcError> {
        let answer = if network {
            self.about_of_steam_app(appid, lang, cancelled)?
        } else {
            self.about_cached_only(appid, lang)
                .ok_or_else(|| RpcError::new(codes::NET_UNAVAILABLE))?
        };
        Ok(answer.media.movie_hls(n))
    }

    /// The store's answer as an entry, asked under `token` (a `success: false` asked once
    /// more in another region, `StoreData::get_appdetails`). `net.unavailable` when the
    /// network switch refused it (`net.switched_off`), `net.rate_limited` when the second ask
    /// did not fit the limit, `rpc.cancelled` when `cancelled` said so before it: none is
    /// remembered.
    fn ask_about(
        &self,
        appid: u32,
        language: &str,
        token: Option<Option<Token>>,
        cancelled: &dyn Fn() -> bool,
    ) -> Result<Entry, RpcError> {
        let raw = format!("https://{STORE_HOST}/api/appdetails?appids={appid}&l={language}");
        let failed = |log: &crate::log::Log, key: &str| {
            log.line(&format!("store data: text request failed: {key}"));
            Entry::new(Kind::Failed, None, StoredMedia::default())
        };
        let body = match self.get_appdetails(&raw, appid, MAX_ANSWER_BYTES, token, cancelled) {
            Asked::Body(body) => body,
            Asked::Failed(key) => return Ok(failed(&self.log, key)),
            Asked::SwitchedOff => return Err(RpcError::new(codes::NET_UNAVAILABLE)),
            Asked::RateLimited => return Err(RpcError::new(codes::NET_RATE_LIMITED)),
            Asked::Cancelled => return Err(RpcError::cancelled()),
        };
        Ok(match about_of(&body, appid) {
            Some(Some((about, media))) => {
                self.log.line("store data: text fetched");
                Entry::new(Kind::Text, about, media)
            }
            Some(None) => {
                self.log.line("store data: text fetched, none");
                Entry::new(Kind::Unknown, None, StoredMedia::default())
            }
            None => failed(&self.log, "store.unreadable_answer"),
        })
    }

    fn about_path(&self, appid: u32, language: &str) -> Option<PathBuf> {
        let dir = self.dir.as_ref()?.parent()?;
        Some(
            dir.join(CACHE_FOLDER[1])
                .join(format!("{appid}-{language}.json")),
        )
    }

    /// The cached entry, if it is there, readable and fresh; its texts are
    /// cut to their bounds again.
    fn about_cached(&self, appid: u32, language: &'static str, now: u64) -> Option<Entry> {
        let remembered = self
            .about_memo
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(&(appid, language))
            .filter(|entry| entry.fresh(now))
            .cloned();
        if remembered.is_some() {
            return remembered;
        }
        let path = self.about_path(appid, language)?;
        let file = std::fs::File::open(&path).ok()?;
        let mut bytes = Vec::new();
        std::io::Read::read_to_end(
            &mut std::io::Read::take(file, MAX_CACHE_BYTES + 1),
            &mut bytes,
        )
        .ok()?;
        if bytes.len() as u64 > MAX_CACHE_BYTES {
            return None;
        }
        let entry: Entry = serde_json::from_slice(&bytes).ok()?;
        let entry = Entry {
            about: entry.about.map(bounded),
            media: entry.media.checked(),
            ..entry
        };
        entry.fresh(now).then_some(entry)
    }

    /// Writes the entry whole (a new file renamed over the old one). A
    /// cache that cannot be written is skipped: the next lookup asks again,
    /// under the rate limit.
    /// False when the switch refused it (see `StoreData::keep_file`).
    fn keep_about(
        &self,
        token: Option<Option<Token>>,
        appid: u32,
        language: &'static str,
        entry: &Entry,
    ) -> bool {
        let remember = || {
            let mut memo = self.about_memo.lock().unwrap_or_else(|p| p.into_inner());
            // Bounded: a long session over a big library starts the memory
            // over instead of growing (the files still hold the answers).
            if memo.len() >= MEMO_ENTRIES {
                memo.clear();
            }
            memo.insert((appid, language), entry.clone());
        };
        let path = self.about_path(appid, language);
        let Some(dir) = path.as_deref().and_then(Path::parent) else {
            return self.publish(token, remember);
        };
        let text = serde_json::to_vec(entry).ok().filter(|text| {
            // Not a file that reading would refuse (the memory still answers).
            let fits = text.len() as u64 <= MAX_CACHE_BYTES;
            if !fits {
                self.log
                    .line("store data: the text is too large for the cache");
            }
            fits
        });
        let name = format!("{appid}-{language}.json");
        self.keep_file(token, dir, &name, text.as_deref(), remember)
    }
}

/// The answer a cache entry gives.
fn answer(entry: &Entry) -> Result<AboutAnswer, RpcError> {
    match entry.kind {
        Kind::Failed => Err(RpcError::new(codes::NET_UNAVAILABLE)),
        Kind::Unknown => Ok(AboutAnswer::default()),
        Kind::Text => Ok(AboutAnswer {
            about: entry.about.clone(),
            media: entry.media.clone(),
        }),
    }
}

/// `about` with every text cut to its bounds and cleaned of control and
/// bidi characters (it is already plain, so no tag is looked for).
fn bounded(about: AboutText) -> AboutText {
    let text = |t: Option<String>| {
        t.map(|t| tidy_bounded(&t, MAX_TEXT_CHARS))
            .filter(|t| !t.is_empty())
    };
    let list = |items: Vec<String>| {
        items
            .iter()
            .map(|i| tidy_bounded(i, crate::plain_text::MAX_ITEM_CHARS).replace('\n', " "))
            .filter(|i| !i.is_empty())
            .take(crate::plain_text::MAX_LIST_ITEMS)
            .collect()
    };
    AboutText {
        description: text(about.description),
        developers: list(about.developers),
        publishers: list(about.publishers),
        release: about
            .release
            .map(|r| tidy_bounded(&r, crate::plain_text::MAX_ITEM_CHARS).replace('\n', " "))
            .filter(|r| !r.is_empty()),
        genres: list(about.genres),
        requirements_min: text(about.requirements_min),
        requirements_rec: text(about.requirements_rec),
    }
}

/// The text and media of an `appdetails` answer for `appid`, the text as
/// plain text; `None` when the answer is not what the store sends,
/// `Some(None)` for an app the store does not know or has neither of.
///
/// ```text
/// {"<appid>": {"success": true, "data": {
///    "short_description": "<html>", "about_the_game": "<html>",
///    "developers": ["..."], "publishers": ["..."],
///    "release_date": {"coming_soon": false, "date": "12 Nov, 2026"},
///    "genres": [{"id": "1", "description": "Action"}],
///    "pc_requirements": {"minimum": "<html>", "recommended": "<html>"}}}}
/// ```
///
/// `pc_requirements` is `[]` for an app that lists none.
fn about_of(body: &[u8], appid: u32) -> Option<Option<(Option<AboutText>, StoredMedia)>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let app = value.as_object()?.get(&appid.to_string())?.as_object()?;
    // `success: false` is the store's word that it does not know the app;
    // an answer without it is no answer of the store's shape (Codex review,
    // 02.12.2026: `{"10":{}}` read as "unknown" for a day, not a failure).
    match app.get("success").and_then(Value::as_bool) {
        Some(true) => {}
        Some(false) => return Some(None),
        None => return None,
    }
    let Some(data) = app.get("data").and_then(Value::as_object) else {
        return Some(None);
    };
    let str_of = |key: &str| data.get(key).and_then(Value::as_str);
    let names = |key: &str| -> Vec<String> {
        data.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    let description = [str_of("short_description"), str_of("about_the_game")]
        .into_iter()
        .flatten()
        .map(|html| html_to_text(html, MAX_TEXT_CHARS))
        .find(|text| !text.is_empty());
    let genres: Vec<&str> = data
        .get("genres")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_object)
                .filter_map(|g| g.get("description").and_then(Value::as_str))
                .collect()
        })
        .unwrap_or_default();
    let requirements = data.get("pc_requirements").and_then(Value::as_object);
    let requirement = |key: &str| {
        requirements
            .and_then(|r: &Map<String, Value>| r.get(key))
            .and_then(Value::as_str)
            .and_then(requirements_text)
    };
    let (developers, publishers) = (names("developers"), names("publishers"));
    let about = AboutText {
        description,
        developers: clean_list(developers.iter().map(String::as_str)),
        publishers: clean_list(publishers.iter().map(String::as_str)),
        release: data
            .get("release_date")
            .and_then(Value::as_object)
            .and_then(|r| r.get("date"))
            .and_then(Value::as_str)
            .and_then(|d| one_line(d, crate::plain_text::MAX_ITEM_CHARS)),
        genres: clean_list(genres),
        requirements_min: requirement("minimum"),
        requirements_rec: requirement("recommended"),
    };
    let about = (about != AboutText::default()).then_some(about);
    let media = media_of(data);
    Some((about.is_some() || !media.is_empty()).then_some((about, media)))
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::Ordering;

    use asobia_net::NetError;

    use super::super::fake::FakeStore;
    use super::*;
    use crate::log::Log;

    /// An answer in the shape Steam sends, with made-up text.
    fn answer_json(appid: u32) -> Vec<u8> {
        format!(
            r#"{{"{appid}":{{"success":true,"data":{{
              "short_description":"A <b>made-up</b> game &amp; more.<br>Second line.",
              "about_the_game":"<p>Long text</p>",
              "developers":["Maker One","<i>Maker Two</i>"],
              "publishers":["Pub"],
              "release_date":{{"coming_soon":false,"date":"12 Nov, 2026"}},
              "genres":[{{"id":"1","description":"Action"}},{{"id":"2","description":"Indie"}}],
              "pc_requirements":{{"minimum":"<strong>Minimum:</strong><br><ul><li><strong>OS:</strong> Windows 10</li></ul>",
                                  "recommended":"<strong>Recommended:</strong><br><ul><li><strong>OS:</strong> Windows 11</li></ul>"}}
            }}}}}}"#
        )
        .into_bytes()
    }

    fn setup() -> (tempfile::TempDir, Arc<FakeStore>, StoreData) {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(FakeStore::default());
        let log = Arc::new(Log::open(dir.path(), false));
        // No place in the rate limit comes back while a test runs, however slow the machine.
        let data = StoreData::new(store.clone(), Some(dir.path()), log)
            .with_rate_limit(super::super::RATE_BURST, Duration::from_secs(3600));
        (dir, store, data)
    }

    fn set(store: &FakeStore, appid: &str, answer: Result<Vec<u8>, NetError>) {
        store
            .answers
            .lock()
            .unwrap()
            .insert(appid.to_owned(), answer);
    }

    fn ask(
        data: &StoreData,
        appid: &str,
        lang: Option<&str>,
    ) -> Result<Option<AboutText>, RpcError> {
        data.about_of_steam_app(appid, lang, &|| false)
            .map(|a| a.about)
    }

    #[test]
    fn languages_map_to_steams_names() {
        for (tag, name) in [
            (Some("en"), "english"),
            (None, "english"),
            (Some("xx"), "english"),
            (Some("ru"), "russian"),
            (Some("RU"), "russian"),
            (Some("zh"), "schinese"),
            (Some("zh-CN"), "schinese"),
            (Some("zh-TW"), "tchinese"),
            (Some("zh-Hant"), "tchinese"),
            (Some("es"), "spanish"),
            (Some("es-ES"), "spanish"),
            (Some("es-419"), "latam"),
            (Some("es_MX"), "latam"),
            (Some("pt"), "brazilian"),
            (Some("pt-BR"), "brazilian"),
            (Some("pt-PT"), "portuguese"),
            (Some("de"), "german"),
            (Some("fr-CA"), "french"),
            (Some("ja"), "japanese"),
            (Some("ko"), "koreana"),
            (Some("../../x"), "english"),
        ] {
            assert_eq!(steam_language(tag), name, "{tag:?}");
        }
    }

    #[test]
    fn an_oversized_tag_reads_as_english_without_being_worked_on() {
        // A separator-heavy tag of megabytes (the frame limit is 16 MiB) that starts like a
        // known language: it is no tag, so English, and quickly.
        let huge = format!("zh{}", "-_".repeat(2 * 1024 * 1024));
        let started = std::time::Instant::now();
        assert_eq!(steam_language(Some(&huge)), "english");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // At the limit it still counts; one over does not.
        let at = format!("es-{}-419", "x".repeat(MAX_LANG_TAG - 7));
        assert_eq!(at.len(), MAX_LANG_TAG);
        assert_eq!(steam_language(Some(&at)), "latam");
        assert_eq!(steam_language(Some(&format!("{at}x"))), "english");
    }

    #[test]
    fn the_store_text_becomes_plain_text_and_is_cached() {
        let (dir, store, data) = setup();
        set(&store, "10", Ok(answer_json(10)));
        let about = ask(&data, "10", Some("de")).unwrap().unwrap();
        assert_eq!(
            about.description.as_deref(),
            Some("A made-up game & more.\nSecond line.")
        );
        assert_eq!(about.developers, ["Maker One", "Maker Two"]);
        assert_eq!(about.publishers, ["Pub"]);
        assert_eq!(about.release.as_deref(), Some("12 Nov, 2026"));
        assert_eq!(about.genres, ["Action", "Indie"]);
        assert_eq!(about.requirements_min.as_deref(), Some("OS: Windows 10"));
        assert_eq!(about.requirements_rec.as_deref(), Some("OS: Windows 11"));
        assert_eq!(
            store.last_url.lock().unwrap().as_deref(),
            Some("https://store.steampowered.com/api/appdetails?appids=10&l=german")
        );
        // From the cache now: the store is not asked again.
        assert_eq!(ask(&data, "10", Some("de")).unwrap().unwrap(), about);
        assert_eq!(store.asked.load(Ordering::Acquire), 1);
        assert!(
            dir.path()
                .join("cache/steam-about/10-german.json")
                .is_file()
        );
        // Another language is another entry.
        ask(&data, "10", Some("ru")).unwrap();
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
        // The log names neither the game nor the address nor the text.
        let log = std::fs::read_to_string(dir.path().join("logs/daemon.log")).unwrap();
        assert!(log.contains("store data: text fetched"), "{log}");
        for secret in ["appids", "steampowered", "made-up", "Maker"] {
            assert!(!log.contains(secret), "{log}");
        }
    }

    #[test]
    fn an_app_the_store_does_not_know_gives_no_text_and_is_remembered() {
        let (_dir, store, data) = setup();
        set(&store, "11", Ok(br#"{"11":{"success":false}}"#.to_vec()));
        assert_eq!(ask(&data, "11", None).unwrap(), None);
        assert_eq!(ask(&data, "11", None).unwrap(), None);
        // Asked once more as region us (it said the same), then remembered.
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
        // Nothing but empty fields is no text either.
        set(
            &store,
            "12",
            Ok(br#"{"12":{"success":true,"data":{"pc_requirements":[]}}}"#.to_vec()),
        );
        assert_eq!(ask(&data, "12", None).unwrap(), None);
    }

    fn set_us(store: &FakeStore, appid: &str, answer: Result<Vec<u8>, NetError>) {
        store
            .answers_us
            .lock()
            .unwrap()
            .insert(appid.to_owned(), answer);
    }

    /// The store hides some apps in the region it reads from the address: `success: false`,
    /// and with `cc=us` the whole page, text in the language asked. Asked once more so, kept
    /// under the same name.
    #[test]
    fn an_app_the_store_hides_here_gets_its_text_and_pictures_as_region_us() {
        let (dir, store, data) = setup();
        set(&store, "15", Ok(br#"{"15":{"success":false}}"#.to_vec()));
        let mut page: Value = serde_json::from_slice(&answer_json(15)).unwrap();
        page["15"]["data"]["screenshots"] = serde_json::json!([{"id": 0,
            "path_thumbnail": "https://shared.akamai.steamstatic.com/a/ss.600x338.jpg?t=1",
            "path_full": "https://shared.akamai.steamstatic.com/a/ss.1920x1080.jpg?t=1"}]);
        set_us(&store, "15", Ok(serde_json::to_vec(&page).unwrap()));
        let got = data
            .about_of_steam_app("15", Some("ru"), &|| false)
            .unwrap();
        assert!(got.about.is_some());
        assert!(
            !got.media.is_empty(),
            "the pictures come from the same answer"
        );
        assert_eq!(
            *store.urls.lock().unwrap(),
            [
                "https://store.steampowered.com/api/appdetails?appids=15&l=russian",
                "https://store.steampowered.com/api/appdetails?appids=15&l=russian&cc=us",
            ]
        );
        assert!(
            dir.path()
                .join("cache/steam-about/15-russian.json")
                .is_file()
        );
        // From the cache now, the picture's URL too.
        assert!(ask(&data, "15", Some("ru")).unwrap().is_some());
        let shot = PictureId::parse("s0").unwrap();
        assert!(
            data.picture_urls("15", Some("ru"), shot, false, &|| false)
                .unwrap()
                .is_some()
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
    }

    /// Opening a hidden game's page asks its movies and its text: once the one learned that
    /// the store hides the app here, the other asks only as region us (one request, not two).
    #[test]
    fn the_text_of_an_app_known_hidden_here_is_asked_as_region_us_at_once() {
        let (_dir, store, data) = setup();
        set(&store, "28", Ok(br#"{"28":{"success":false}}"#.to_vec()));
        set_us(&store, "28", Ok(answer_json(28)));
        assert_eq!(data.of_steam_app("28").unwrap(), None);
        assert!(ask(&data, "28", None).unwrap().is_some());
        assert_eq!(
            store.urls.lock().unwrap()[2..],
            ["https://store.steampowered.com/api/appdetails?appids=28&l=english&cc=us"]
        );
    }

    /// One second ask at most, only after `success: false`; it takes its own place in the
    /// rate limit (none: `net.rate_limited`, nothing kept).
    #[test]
    fn the_second_text_ask_is_the_last_and_needs_its_own_place() {
        let (dir, store, data) = setup();
        set(&store, "16", Ok(answer_json(16)));
        ask(&data, "16", None).unwrap();
        assert_eq!(
            store.asked.load(Ordering::Acquire),
            1,
            "a known app: one ask"
        );
        set(&store, "17", Ok(br#"{"17":{}}"#.to_vec()));
        assert!(ask(&data, "17", None).is_err());
        assert_eq!(
            store.asked.load(Ordering::Acquire),
            2,
            "no word of the store's: one ask"
        );
        set(&store, "18", Ok(answer_json(18)));
        ask(&data, "18", None).unwrap();
        set(&store, "19", Ok(br#"{"19":{"success":false}}"#.to_vec()));
        set_us(&store, "19", Ok(answer_json(19)));
        assert_eq!(
            ask(&data, "19", None).unwrap_err().kind,
            codes::NET_RATE_LIMITED.kind
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 4);
        assert!(
            !dir.path()
                .join("cache/steam-about/19-english.json")
                .exists()
        );
        assert!(
            store
                .urls
                .lock()
                .unwrap()
                .iter()
                .all(|u| !u.contains("cc=")),
            "{:?}",
            store.urls.lock().unwrap()
        );
    }

    /// A file kept before the second ask existed reads as it did (same name, same shape, no
    /// request); a switch turned off under the second ask leaves nothing behind.
    #[test]
    fn old_text_answers_still_read_and_a_refused_second_ask_is_not_kept() {
        let (dir, store, data) = setup();
        let folder = dir.path().join("cache/steam-about");
        std::fs::create_dir_all(&folder).unwrap();
        let now = unix_now();
        std::fs::write(
            folder.join("25-english.json"),
            format!(
                r#"{{"v":2,"fetched_at":{now},"kind":"text","about":{{"description":"Kept before","developers":["Maker"]}},"media":{{}}}}"#
            ),
        )
        .unwrap();
        std::fs::write(
            folder.join("26-english.json"),
            format!(r#"{{"v":2,"fetched_at":{now},"kind":"unknown"}}"#),
        )
        .unwrap();
        let old = ask(&data, "25", None).unwrap().unwrap();
        assert_eq!(old.description.as_deref(), Some("Kept before"));
        assert_eq!(ask(&data, "26", None).unwrap(), None);
        assert_eq!(store.asked.load(Ordering::Acquire), 0);
        set(&store, "27", Ok(br#"{"27":{"success":false}}"#.to_vec()));
        set_us(&store, "27", Err(NetError::SwitchedOff));
        assert_eq!(
            ask(&data, "27", None).unwrap_err().kind,
            codes::NET_UNAVAILABLE.kind
        );
        assert!(!folder.join("27-english.json").exists());
    }

    #[test]
    fn a_failure_is_net_unavailable_and_is_not_asked_again_at_once() {
        let (_dir, store, data) = setup();
        set(&store, "13", Err(NetError::Unreachable));
        for _ in 0..2 {
            let err = ask(&data, "13", None).unwrap_err();
            assert_eq!(err.kind, codes::NET_UNAVAILABLE.kind);
        }
        assert_eq!(store.asked.load(Ordering::Acquire), 1);
        // Not Steam's JSON: also a failure.
        set(&store, "14", Ok(b"<html>no</html>".to_vec()));
        assert_eq!(
            ask(&data, "14", None).unwrap_err().kind,
            codes::NET_UNAVAILABLE.kind
        );
    }

    #[test]
    fn the_rate_limit_is_the_movie_lists() {
        let (_dir, store, data) = setup();
        for id in 20..24 {
            set(&store, &id.to_string(), Ok(answer_json(id)));
            ask(&data, &id.to_string(), None).unwrap();
        }
        set(&store, "24", Ok(answer_json(24)));
        assert_eq!(
            ask(&data, "24", None).unwrap_err().kind,
            codes::NET_RATE_LIMITED.kind
        );
        // The movie list draws on the same allowance.
        assert_eq!(
            data.of_steam_app("24").unwrap_err().kind,
            codes::NET_RATE_LIMITED.kind
        );
        assert_eq!(store.asked.load(Ordering::Acquire), 4);
    }

    #[test]
    fn an_answer_with_every_list_at_its_longest_is_read_back_from_its_file() {
        // Codex review: such an entry was over the 128 KiB the cache read.
        let (dir, store, data) = setup();
        let long = |tag: &str, n: u32| {
            let pad = "x".repeat(2048 - 60 - tag.len());
            format!("https://shared.akamai.steamstatic.com/{tag}{n}/{pad}")
        };
        let video = |n: u32| {
            let pad = "x".repeat(2048 - 70);
            format!("https://video.akamai.steamstatic.com/m{n}/{pad}/a.m3u8")
        };
        let shots: Vec<_> = (0..30)
            .map(|n| serde_json::json!({"id": n, "path_thumbnail": long("t", n), "path_full": long("f", n)}))
            .collect();
        let movies: Vec<_> = (0..10)
            .map(|n| serde_json::json!({"id": n, "name": "n", "thumbnail": long("m", n), "hls_h264": video(n)}))
            .collect();
        let body = serde_json::json!({"80": {"success": true, "data": {
            "short_description": "x", "screenshots": shots, "movies": movies}}});
        set(&store, "80", Ok(body.to_string().into_bytes()));
        let answer = data.about_of_steam_app("80", None, &|| false).unwrap();
        assert_eq!(answer.media.refs().0.len(), 30);
        let file = dir.path().join("cache/steam-about/80-english.json");
        let size = std::fs::metadata(&file).unwrap().len();
        assert!(size > 128 * 1024 && size <= MAX_CACHE_BYTES, "{size}");
        // A new run reads the file, not the memory.
        let log = Arc::new(Log::open(dir.path(), false));
        let again = StoreData::new(store.clone(), Some(dir.path()), log);
        let asked = store.asked.load(Ordering::Acquire);
        let read = again.about_cached_only("80", None).unwrap();
        assert_eq!(read, answer);
        assert_eq!(store.asked.load(Ordering::Acquire), asked);
    }

    #[test]
    fn a_stale_entry_is_asked_again_and_a_tampered_one_is_cut_back() {
        let (dir, store, data) = setup();
        set(&store, "30", Ok(answer_json(30)));
        let folder = dir.path().join("cache/steam-about");
        std::fs::create_dir_all(&folder).unwrap();
        let old = format!(
            r#"{{"v":2,"fetched_at":{},"kind":"text","about":{{"description":"old","developers":[],"publishers":[],"genres":[]}}}}"#,
            unix_now() - 15 * 24 * 3600
        );
        std::fs::write(folder.join("30-english.json"), old).unwrap();
        let about = ask(&data, "30", None).unwrap().unwrap();
        assert_ne!(about.description.as_deref(), Some("old"));
        assert_eq!(store.asked.load(Ordering::Acquire), 1);

        // A fresh file the user edited: too long, with control characters.
        let long = "x".repeat(5000);
        let hostile = serde_json::json!({
            "v": 2, "fetched_at": unix_now(), "kind": "text",
            "about": {"description": format!("a\u{0}b\u{202e}c{long}"),
                      "developers": (0..40).map(|i| format!("d{i}")).collect::<Vec<_>>(),
                      "publishers": [], "genres": ["g\nh"]}
        });
        std::fs::write(folder.join("31-english.json"), hostile.to_string()).unwrap();
        let about = data.about_cached_only("31", None).unwrap().about.unwrap();
        let description = about.description.unwrap();
        assert!(description.starts_with("abcx"));
        assert_eq!(description.chars().count(), MAX_TEXT_CHARS);
        assert_eq!(about.developers.len(), crate::plain_text::MAX_LIST_ITEMS);
        assert_eq!(about.genres, ["g h"]);
        // Only the cache: an app never asked gives nothing and asks nothing.
        assert_eq!(data.about_cached_only("32", None), None);
        assert_eq!(store.asked.load(Ordering::Acquire), 1);
    }

    #[test]
    fn an_answer_without_success_is_a_failure_not_an_unknown_app() {
        // Codex review, 02.12.2026: it was "unknown" for a day.
        let (dir, store, data) = setup();
        set(&store, "60", Ok(br#"{"60":{}}"#.to_vec()));
        assert_eq!(
            ask(&data, "60", None).unwrap_err().kind,
            codes::NET_UNAVAILABLE.kind
        );
        let kept =
            std::fs::read_to_string(dir.path().join("cache/steam-about/60-english.json")).unwrap();
        assert!(kept.contains("\"failed\""), "{kept}");
    }

    #[test]
    fn a_refusal_of_the_switched_off_network_is_not_remembered() {
        // Codex review, 02.12.2026: switched off between the caller's look and
        // the request, the refusal was kept as the store's failure for 10 min.
        let (dir, store, data) = setup();
        let on = Arc::new(crate::trailers::switch::Switch::new(false));
        let data = data.with_switch(Arc::clone(&on));
        set(&store, "61", Err(NetError::Unreachable));
        assert!(ask(&data, "61", None).is_err());
        assert!(
            !dir.path()
                .join("cache/steam-about/61-english.json")
                .exists()
        );
        // On again: asked at once.
        on.set(true);
        set(&store, "61", Ok(answer_json(61)));
        assert!(ask(&data, "61", None).unwrap().is_some());
        // A failure while it is on is remembered as before.
        set(&store, "62", Err(NetError::Unreachable));
        assert!(ask(&data, "62", None).is_err());
        assert!(
            dir.path()
                .join("cache/steam-about/62-english.json")
                .exists()
        );
    }

    #[test]
    fn a_leftover_draft_linked_to_another_file_is_not_written_through() {
        // Codex review, 02.12.2026: `fs::write` truncated the linked file.
        let (dir, store, data) = setup();
        set(&store, "63", Ok(answer_json(63)));
        let folder = dir.path().join("cache/steam-about");
        std::fs::create_dir_all(&folder).unwrap();
        let other = dir.path().join("someone-elses.txt");
        std::fs::write(&other, "keep me").unwrap();
        std::fs::hard_link(&other, folder.join("63-english.json.draft")).unwrap();
        assert!(ask(&data, "63", None).unwrap().is_some());
        assert_eq!(std::fs::read_to_string(&other).unwrap(), "keep me");
        assert!(folder.join("63-english.json").is_file());
        assert!(!folder.join("63-english.json.draft").exists());
    }

    /// A junction on Windows, a symlink elsewhere (`make_dir_link`), so the test runs on
    /// every system without an OS `cfg` of its own (check-deps).
    #[test]
    fn a_cache_folder_that_is_a_link_is_not_written_into() {
        let (dir, store, data) = setup();
        set(&store, "64", Ok(answer_json(64)));
        let elsewhere = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("cache")).unwrap();
        asobia_platform::links::make_dir_link(
            elsewhere.path(),
            &dir.path().join("cache").join("steam-about"),
        )
        .unwrap();
        // Still answered (from memory), nothing written through the link.
        assert!(ask(&data, "64", None).unwrap().is_some());
        assert_eq!(std::fs::read_dir(elsewhere.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_unwritable_cache_still_asks_the_store_once() {
        // Red team, 02.12.2026: every About tab asked the store again.
        let (dir, store, data) = setup();
        set(&store, "50", Err(NetError::Unreachable));
        set(&store, "51", Ok(answer_json(51)));
        // A folder where the drafts go: no write succeeds.
        let folder = dir.path().join("cache/steam-about");
        for draft in ["50-english.json.draft", "51-english.json.draft"] {
            std::fs::create_dir_all(folder.join(draft)).unwrap();
        }
        for _ in 0..3 {
            assert_eq!(
                ask(&data, "50", None).unwrap_err().kind,
                codes::NET_UNAVAILABLE.kind
            );
            assert!(ask(&data, "51", None).unwrap().is_some());
        }
        assert_eq!(store.asked.load(Ordering::Acquire), 2);
        assert!(!folder.join("51-english.json").exists());
    }

    #[test]
    fn a_text_that_is_not_an_app_id_is_not_asked() {
        let (_dir, store, data) = setup();
        for bad in ["", "0", "01", "1a", "../1", "99999999999"] {
            assert_eq!(ask(&data, bad, None).unwrap(), None);
        }
        assert_eq!(store.asked.load(Ordering::Acquire), 0);
    }

    #[test]
    fn hostile_store_text_comes_out_plain() {
        let (_dir, store, data) = setup();
        let body = serde_json::json!({"40": {"success": true, "data": {
            "short_description": "<script>x()</script><img src=\"http://evil.test/a.png\">Hi &lt;b&gt;there&lt;/b&gt;\u{202e}!",
            "developers": ["<a href=\"http://evil.test\">Dev</a>", 5, null],
            "genres": [{"description": "<b>Action</b>"}, {"description": 7}, "x"],
            "release_date": {"date": "<i>Soon</i>"},
            "pc_requirements": {"minimum": "<script>x()</script>", "recommended": 3}
        }}});
        set(&store, "40", Ok(body.to_string().into_bytes()));
        let about = ask(&data, "40", None).unwrap().unwrap();
        assert_eq!(about.description.as_deref(), Some("Hi <b>there</b>!"));
        assert_eq!(about.developers, ["Dev"]);
        assert_eq!(about.genres, ["Action"]);
        assert_eq!(about.release.as_deref(), Some("Soon"));
        assert_eq!(about.requirements_min, None);
        assert_eq!(about.requirements_rec, None);
    }
}
