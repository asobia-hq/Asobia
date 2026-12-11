//! One product page of the Epic store's public content API, read into what the game page
//! shows (`game.about`, `game.media`, the logo of `game.get`).
//!
//! ```text
//! {"namespace": "<ns>", "pages": [
//!   {"_slug": "home",                         (not always the first page)
//!    "item": {"namespace": "", "catalogId": "", "appName": ""},   (often empty)
//!    "data": {
//!      "about": {"shortDescription": "..", "description": "<Markdown>",
//!                "developerAttribution": "..", "publisherAttribution": ".."},
//!      "meta": {"releaseDate": "2019-03-19T04:00:00.000Z", "customReleaseDate": "",
//!               "developer": [".."], "publisher": [".."], "tags": ["OPEN_WORLD"]},
//!      "requirements": {"systems": [{"systemType": "Windows",
//!                        "details": [{"title": "OS", "minimum": "..", "recommended": ".."}]}]},
//!      "gallery": {"galleryImages": [{"src": "https://cdn2.unrealengine.com/..-1920x1080-...jpg"}]},
//!      "carousel": {"items": [{"image": {"src": ".."}, "video": {"type": "epicHosted",
//!                    "recipes": "<JSON in a string: {\"en-US\": [{\"recipe\": \"video-hls\",
//!                                \"outputs\": [{\"key\": \"thumbnail\", \"url\": \"..\"}]}]}>"}}]},
//!      "hero": {"logoImage": {"src": "https://cdn2.unrealengine.com/..-2000x647-...png"}}}}]}
//! ```
//!
//! (Shape checked on 09.12.2026 with live requests for a handful of games, no sign-in.)
//!
//! **Hostile JSON.** The body is capped before it is read; serde_json stops at 128 levels
//! of nesting; every list is looked at only a few times its cap deep; every text is made
//! plain text and cut (`plain_text.rs`); a value of the wrong type is a missing value. The
//! recipes of a video are JSON inside a string: read only when short.
//!
//! **Pictures** are kept as URLs only when they are `https` on [`PICTURE_HOST`], with no
//! query (the daemon adds its own for a thumbnail, [`thumb_url`]). Screenshots are the
//! gallery's pictures, then the stills of the carousel's videos (and its pictures), each URL
//! once, at most [`MAX_SCREENSHOTS`]. The videos themselves are not kept: Epic serves them as
//! MPEG-TS pieces cut out of one file by byte ranges, which the trailer download does not
//! take (`docs/spec/ipc.md`, "Epic store page").
//!
//! **The logo** is the hero's `logoImage`, unless its file name says it is about square
//! (many games put a square icon there): [`logo_shape_ok`]. The picture's own header is
//! looked at again once it is downloaded.

use asobia_net::HttpsUrl;
use asobia_rpc::methods::tabs::{AboutText, MAX_SCREENSHOTS, ScreenshotRef};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::plain_text::{
    MAX_ITEM_CHARS, MAX_LIST_ITEMS, MAX_TEXT_CHARS, clean_list, html_to_text, one_line,
    tidy_bounded,
};

/// The host of the store's pictures: a picture URL on any other host is dropped.
pub const PICTURE_HOST: &str = "cdn2.unrealengine.com";

/// The longest picture URL kept (the thumbnail's query is added to it).
const MAX_PICTURE_URL: usize = 1024;
/// The most pages of a product looked through for `home`.
const MAX_PAGES: usize = 64;
/// The longest recipes text read (a few kilobytes is usual).
const MAX_RECIPES_BYTES: usize = 64 * 1024;
/// The most carousel items looked at.
const MAX_CAROUSEL: usize = 40;
/// The most lines of one requirements block.
const MAX_REQUIREMENT_LINES: usize = 32;
/// The longest tag looked at (`ROGUE_LITE`).
const MAX_TAG_CHARS: usize = 40;
/// The longest key of the page's item kept as it is.
const MAX_KEY_CHARS: usize = 64;
/// What a key of the page's item that is not a plain id is kept as: no copy's key (plain,
/// see `trust::plain_page_key`) is ever equal to it, so the page is never this copy's game.
const FOREIGN_KEY: &str = "?";
/// The longest side a size read from a file name may have.
const MAX_SIDE: u32 = 16384;
/// A logo is at least this many times as wide as it is tall: a square icon is not one.
const LOGO_MIN_RATIO: f64 = 1.3;

/// The thumbnail size the store's picture host makes on request.
const THUMB_QUERY: &str = "?resize=1&w=640&quality=medium";

/// The page's own keys, to tell whether it is about a copy's game (see [`Page::is_for`]).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageKeys {
    /// The answer's own `namespace`, at its top (the product's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub product_namespace: Option<String>,
    /// The `home` page's `item.namespace`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub namespace: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app_name: Option<String>,
}

/// A screenshot as kept: its number (the id `s<n>`, made from its URL: [`shot_number`]), its
/// URL and the size its file name says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shot {
    pub n: u64,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u32>,
}

/// What the daemon keeps of one product page in one language.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Page {
    #[serde(default)]
    pub keys: PageKeys,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<AboutText>,
    #[serde(default)]
    pub shots: Vec<Shot>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logo: Option<String>,
}

impl Page {
    /// Whether this page is about the game of a copy with these keys: the answer's own
    /// namespace and its page's name none or the copy's, and when the page names an item id
    /// or an app name, one of them is the copy's (one namespace may hold several games,
    /// Fortnite's `fn` does). A page that names neither is taken on the namespace alone. A
    /// key of the wrong type was kept as [`FOREIGN_KEY`], so it never matches (Codex review
    /// 3, red team L3).
    pub fn is_for(&self, namespace: &str, item_id: Option<&str>, app_name: Option<&str>) -> bool {
        let keys = &self.keys;
        // Any identity field that is not a plain id (or not text) and the page is no copy's,
        // whatever the others say (Codex review: a matching app name passed a bad item id).
        let fields = [
            &keys.product_namespace,
            &keys.namespace,
            &keys.item_id,
            &keys.app_name,
        ];
        if fields.iter().any(|k| k.as_deref() == Some(FOREIGN_KEY)) {
            return false;
        }
        let other = |ns: &Option<String>| ns.as_deref().is_some_and(|ns| ns != namespace);
        if other(&keys.product_namespace) || other(&keys.namespace) {
            return false;
        }
        if keys.item_id.is_none() && keys.app_name.is_none() {
            return true;
        }
        let same = |page: &Option<String>, copy: Option<&str>| {
            page.as_deref().is_some_and(|p| Some(p) == copy)
        };
        same(&keys.item_id, item_id) || same(&keys.app_name, app_name)
    }

    /// The window's list: ids and sizes, no URL.
    pub fn refs(&self) -> Vec<ScreenshotRef> {
        self.shots
            .iter()
            .map(|s| ScreenshotRef {
                id: format!("s{}", s.n),
                w: s.w,
                h: s.h,
            })
            .collect()
    }

    /// The full picture of screenshot `n`, checked again.
    pub fn shot_url(&self, n: u64) -> Option<HttpsUrl> {
        let shot = self.shots.iter().find(|s| s.n == n)?;
        picture_url(&shot.url).and_then(|u| HttpsUrl::new(&u, &[PICTURE_HOST]))
    }

    /// The logo's URL, checked again.
    pub fn logo_url(&self) -> Option<HttpsUrl> {
        let url = picture_url(self.logo.as_deref()?)?;
        logo_shape_ok(size_of_name(&url))
            .then(|| HttpsUrl::new(&url, &[PICTURE_HOST]))
            .flatten()
    }

    /// The same page with every text cut to its bounds and every URL checked again (what
    /// is read back from a cache file the user may have changed).
    pub fn checked(self) -> Self {
        let mut seen = std::collections::BTreeSet::new();
        let shots = self
            .shots
            .into_iter()
            .filter_map(|s| {
                let url = picture_url(&s.url)?;
                // The number is the URL's, whatever the file says.
                Some(Shot {
                    n: shot_number(&url),
                    url,
                    w: s.w.filter(|w| (1..=MAX_SIDE).contains(w)),
                    h: s.h.filter(|h| (1..=MAX_SIDE).contains(h)),
                })
            })
            .filter(|s| seen.insert(s.n))
            .take(MAX_SCREENSHOTS)
            .collect();
        Self {
            keys: PageKeys {
                product_namespace: self.keys.product_namespace.map(key_of),
                namespace: self.keys.namespace.map(key_of),
                item_id: self.keys.item_id.map(key_of),
                app_name: self.keys.app_name.map(key_of),
            },
            about: self.about.map(bounded),
            shots,
            logo: self.logo.as_deref().and_then(picture_url),
        }
    }
}

/// The thumbnail of a picture: the store's picture host makes it 640 pixels wide on
/// request (some 30 to 60 KB instead of some hundreds).
pub fn thumb_url(full: &HttpsUrl) -> Option<HttpsUrl> {
    HttpsUrl::new(&format!("{}{THUMB_QUERY}", full.as_str()), &[PICTURE_HOST])
}

/// Whether a picture of this size may be a game's logo: clearly wider than tall. An unknown
/// size may.
pub fn logo_shape_ok(size: Option<(u32, u32)>) -> bool {
    size.is_none_or(|(w, h)| f64::from(w) >= f64::from(h) * LOGO_MIN_RATIO)
}

/// The number of a screenshot: the first eight bytes of its URL's BLAKE3, so `s<n>` names the
/// same picture whatever the page put before it (Codex review 4: by position, a picture the
/// store inserted at the front made `s0` another picture between two answers), and two of a
/// page's 30 pictures do not share one by chance (eight bytes, not four: Codex review).
pub fn shot_number(url: &str) -> u64 {
    let hash = blake3::hash(url.as_bytes());
    let mut first = [0u8; 8];
    first.copy_from_slice(&hash.as_bytes()[..8]);
    u64::from_be_bytes(first)
}

/// The number of a screenshot id `s<digits>`: plain digits (no sign, no leading zero but `0`
/// itself), at most 20, a `u64`; `None` for anything else (a `t<n>`, a movie, a path).
pub fn shot_id(id: &str) -> Option<u64> {
    let digits = id.strip_prefix('s')?;
    let plain = !digits.is_empty()
        && digits.len() <= 20
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    plain.then(|| digits.parse().ok()).flatten()
}

/// A product page's answer read; `None` when it is not the API's shape, `Some(None)` when
/// it has no `home` page or nothing to show.
pub fn page_of(body: &[u8], english: bool) -> Option<Option<Page>> {
    let value: Value = serde_json::from_slice(body).ok()?;
    let top = value.as_object()?;
    let pages = top.get("pages")?.as_array()?;
    let Some(home) = pages
        .iter()
        .take(MAX_PAGES)
        .filter_map(Value::as_object)
        .find(|p| p.get("_slug").and_then(Value::as_str) == Some("home"))
    else {
        return Some(None);
    };
    let Some(data) = home.get("data").and_then(Value::as_object) else {
        return Some(None);
    };
    // An item that is not an object names foreign keys: the page is no copy's.
    let item = match home.get("item") {
        None | Some(Value::Null) => None,
        Some(Value::Object(item)) => Some(Ok(item)),
        Some(_) => Some(Err(())),
    };
    let key = |name: &str| match item {
        None => None,
        Some(Err(())) => Some(FOREIGN_KEY.to_owned()),
        Some(Ok(item)) => identity(item.get(name)),
    };
    let keys = PageKeys {
        product_namespace: identity(top.get("namespace")),
        namespace: key("namespace"),
        item_id: key("catalogId"),
        app_name: key("appName"),
    };
    let about = about_of(data, english);
    let shots = shots_of(data);
    let logo = object(data, "hero")
        .and_then(|h| object(h, "logoImage"))
        .and_then(|l| text(l, "src"))
        .and_then(picture_url)
        .filter(|url| logo_shape_ok(size_of_name(url)));
    if about.is_none() && shots.is_empty() && logo.is_none() {
        return Some(None);
    }
    Some(Some(Page {
        keys,
        about,
        shots,
        logo,
    }))
}

fn object<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Map<String, Value>> {
    map.get(key).and_then(Value::as_object)
}

fn text<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    map.get(key).and_then(Value::as_str)
}

/// The strings of a list, at most a few times `cap` looked at.
fn strings<'a>(map: Option<&'a Map<String, Value>>, key: &str, cap: usize) -> Vec<&'a str> {
    map.and_then(|m| m.get(key))
        .and_then(Value::as_array)
        .map(|a| a.iter().take(cap * 4).filter_map(Value::as_str).collect())
        .unwrap_or_default()
}

/// An identity field of the answer: none when it is missing, null or empty; [`FOREIGN_KEY`]
/// when it is of another type than text (never "missing": a page that says something odd
/// about whose it is, is no copy's).
fn identity(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Null => None,
        Value::String(k) if k.is_empty() => None,
        Value::String(k) => Some(key_of(k.clone())),
        _ => Some(FOREIGN_KEY.to_owned()),
    }
}

/// A key of the page's item: itself when it is a plain id, else [`FOREIGN_KEY`].
fn key_of(key: String) -> String {
    let plain = key.len() <= MAX_KEY_CHARS
        && key
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_alphanumeric())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'));
    if plain { key } else { FOREIGN_KEY.to_owned() }
}

fn about_of(data: &Map<String, Value>, english: bool) -> Option<AboutText> {
    let about = object(data, "about");
    let meta = object(data, "meta");
    let short = about
        .and_then(|a| text(a, "shortDescription"))
        .map(|t| html_to_text(t, MAX_TEXT_CHARS));
    let long = about
        .and_then(|a| text(a, "description"))
        .map(|t| markdown_to_text(t, MAX_TEXT_CHARS));
    let description = [short, long].into_iter().flatten().find(|t| !t.is_empty());
    // The lists of the meta, else the about's one line.
    let names = |list: &str, attribution: &str| {
        let listed = clean_list(strings(meta, list, MAX_LIST_ITEMS));
        if listed.is_empty() {
            clean_list(about.and_then(|a| text(a, attribution)))
        } else {
            listed
        }
    };
    let release = meta.and_then(|m| {
        text(m, "releaseDate")
            .and_then(iso_date)
            .or_else(|| text(m, "customReleaseDate").and_then(|d| one_line(d, MAX_ITEM_CHARS)))
    });
    // The tags are the store's machine words in every language: shown in English only.
    let genres = if english {
        strings(meta, "tags", MAX_LIST_ITEMS)
            .into_iter()
            .filter_map(tag_words)
            .take(MAX_LIST_ITEMS)
            .collect()
    } else {
        Vec::new()
    };
    let (requirements_min, requirements_rec) = requirements_of(data);
    let about = AboutText {
        description,
        developers: names("developer", "developerAttribution"),
        publishers: names("publisher", "publisherAttribution"),
        release,
        genres,
        requirements_min,
        requirements_rec,
    };
    (about != AboutText::default()).then_some(about)
}

/// `2019-03-19T04:00:00.000Z` as `2019-03-19`; anything that does not start as a date of
/// this or the last few centuries is no date.
fn iso_date(text: &str) -> Option<String> {
    let date = text.get(..10)?;
    let b = date.as_bytes();
    let digits = |r: std::ops::Range<usize>| b[r].iter().all(u8::is_ascii_digit);
    let shaped = digits(0..4) && b[4] == b'-' && digits(5..7) && b[7] == b'-' && digits(8..10);
    if !shaped {
        return None;
    }
    let (year, month, day): (u32, u32, u32) = (
        date[..4].parse().ok()?,
        date[5..7].parse().ok()?,
        date[8..10].parse().ok()?,
    );
    ((1970..=2200).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day))
        .then(|| date.to_owned())
}

/// A tag as words: `ROGUE_LITE` is "Rogue Lite", `RPG` stays "RPG" (a word of three
/// letters or fewer is taken for an abbreviation). Anything but capitals, digits and `_` is
/// no tag.
fn tag_words(tag: &str) -> Option<String> {
    let plain = !tag.is_empty()
        && tag.len() <= MAX_TAG_CHARS
        && tag
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_');
    if !plain {
        return None;
    }
    let words: Vec<String> = tag
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            if w.len() <= 3 {
                w.to_owned()
            } else {
                let lower = w.to_ascii_lowercase();
                let (first, rest) = lower.split_at(1);
                format!("{}{rest}", first.to_ascii_uppercase())
            }
        })
        .collect();
    (!words.is_empty()).then(|| words.join(" "))
}

/// Windows' requirements as "Label: value" lines, the least and the recommended.
fn requirements_of(data: &Map<String, Value>) -> (Option<String>, Option<String>) {
    let Some(systems) = object(data, "requirements")
        .and_then(|r| r.get("systems"))
        .and_then(Value::as_array)
    else {
        return (None, None);
    };
    let Some(windows) = systems
        .iter()
        .take(16)
        .filter_map(Value::as_object)
        .find(|s| text(s, "systemType").is_some_and(|t| t.eq_ignore_ascii_case("windows")))
    else {
        return (None, None);
    };
    let details: Vec<&Map<String, Value>> = windows
        .get("details")
        .and_then(Value::as_array)
        .map(|d| {
            d.iter()
                .take(MAX_REQUIREMENT_LINES * 4)
                .filter_map(Value::as_object)
                .collect()
        })
        .unwrap_or_default();
    let block = |which: &str| {
        let lines: Vec<String> = details
            .iter()
            .filter_map(|d| {
                let value = one_line(text(d, which)?, MAX_TEXT_CHARS / 4)?;
                Some(
                    match text(d, "title").and_then(|t| one_line(t, MAX_ITEM_CHARS)) {
                        Some(title) => format!("{title}: {value}"),
                        None => value,
                    },
                )
            })
            .take(MAX_REQUIREMENT_LINES)
            .collect();
        let joined = tidy_bounded(&lines.join("\n"), MAX_TEXT_CHARS);
        (!joined.is_empty()).then_some(joined)
    };
    (block("minimum"), block("recommended"))
}

/// The gallery's pictures, then the stills of the carousel, each URL once.
fn shots_of(data: &Map<String, Value>) -> Vec<Shot> {
    let gallery = object(data, "gallery")
        .and_then(|g| g.get("galleryImages"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(MAX_SCREENSHOTS * 4)
                .filter_map(Value::as_object)
                .filter_map(|i| text(i, "src"))
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let carousel: Vec<String> = object(data, "carousel")
        .and_then(|c| c.get("items"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .take(MAX_CAROUSEL)
                .filter_map(Value::as_object)
                .filter_map(still_of)
                .collect()
        })
        .unwrap_or_default();
    let mut seen = std::collections::BTreeSet::new();
    gallery
        .into_iter()
        .map(str::to_owned)
        .chain(carousel)
        .filter_map(|raw| picture_url(&raw))
        // Each URL once; two URLs of one number (a clash of four bytes): the first.
        .filter(|url| seen.insert(shot_number(url)))
        .take(MAX_SCREENSHOTS)
        .map(|url| {
            let (w, h) = size_of_name(&url).map_or((None, None), |(w, h)| (Some(w), Some(h)));
            Shot {
                n: shot_number(&url),
                url,
                w,
                h,
            }
        })
        .collect()
}

/// The picture of a carousel item: the still of its video (`thumbnail` among the outputs
/// of its recipes), else its own picture.
fn still_of(item: &Map<String, Value>) -> Option<String> {
    let from_video = object(item, "video")
        .and_then(|v| text(v, "recipes"))
        .filter(|r| r.len() <= MAX_RECIPES_BYTES)
        .and_then(|r| serde_json::from_str::<Value>(r).ok())
        .and_then(|recipes| thumbnail_of(&recipes));
    from_video.or_else(|| {
        object(item, "image")
            .and_then(|i| text(i, "src"))
            .map(str::to_owned)
    })
}

/// `{"<locale>": [{"outputs": [{"key": "thumbnail", "url": ".."}]}]}`: the first thumbnail,
/// English first.
fn thumbnail_of(recipes: &Value) -> Option<String> {
    let recipes = recipes.as_object()?;
    let lists = recipes
        .get("en-US")
        .into_iter()
        .chain(recipes.values().take(8))
        .filter_map(Value::as_array);
    for list in lists {
        for recipe in list.iter().take(8).filter_map(Value::as_object) {
            let outputs = recipe.get("outputs").and_then(Value::as_array);
            let found = outputs.into_iter().flatten().take(8).find_map(|o| {
                let o = o.as_object()?;
                (text(o, "key") == Some("thumbnail")).then(|| text(o, "url"))?
            });
            if let Some(url) = found {
                return Some(url.to_owned());
            }
        }
    }
    None
}

/// `raw` if it is an `https` URL on [`PICTURE_HOST`] with no query, at most
/// [`MAX_PICTURE_URL`] long.
fn picture_url(raw: &str) -> Option<String> {
    if raw.len() > MAX_PICTURE_URL || raw.contains('?') {
        return None;
    }
    HttpsUrl::new(raw, &[PICTURE_HOST]).map(|u| u.as_str().to_owned())
}

/// The size a store file name carries: `...-1920x1080-027048640.jpg` (the last such part).
pub fn size_of_name(url: &str) -> Option<(u32, u32)> {
    let file = url.rsplit('/').next()?;
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    stem.split('-').rev().find_map(|part| {
        let (w, h) = part.split_once('x')?;
        let digits = |s: &str| (1..=5).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
        if !digits(w) || !digits(h) {
            return None;
        }
        let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
        ((1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)).then_some((w, h))
    })
}

/// The about text with every text cut to its bounds and cleaned again.
fn bounded(about: AboutText) -> AboutText {
    let text = |t: Option<String>| {
        t.map(|t| tidy_bounded(&t, MAX_TEXT_CHARS))
            .filter(|t| !t.is_empty())
    };
    let list = |items: Vec<String>| {
        items
            .iter()
            .map(|i| tidy_bounded(i, MAX_ITEM_CHARS).replace('\n', " "))
            .filter(|i| !i.is_empty())
            .take(MAX_LIST_ITEMS)
            .collect()
    };
    AboutText {
        description: text(about.description),
        developers: list(about.developers),
        publishers: list(about.publishers),
        release: about
            .release
            .map(|r| tidy_bounded(&r, MAX_ITEM_CHARS).replace('\n', " "))
            .filter(|r| !r.is_empty()),
        genres: list(about.genres),
        requirements_min: text(about.requirements_min),
        requirements_rec: text(about.requirements_rec),
    }
}

/// Epic's Markdown as plain text: headings lose their `#`, `**` and `__` go, a picture
/// (`![alt](url)`) goes whole, a link (`[text](url)`) keeps its text; then the rest is
/// cleaned as HTML is (a tag the text holds goes, entities are decoded once). Only the
/// first few times `max_chars` bytes are looked at.
fn markdown_to_text(markdown: &str, max_chars: usize) -> String {
    let budget = max_chars.saturating_mul(8).max(64);
    let mut end = markdown.len().min(budget);
    while !markdown.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end);
    for line in markdown[..end].lines() {
        let trimmed = line.trim_start();
        let line = if trimmed.starts_with('#') {
            trimmed.trim_start_matches('#').trim_start()
        } else {
            line
        };
        out.push_str(&without_links(line).replace("**", "").replace("__", ""));
        out.push('\n');
    }
    html_to_text(&out, max_chars)
}

/// A line with its Markdown pictures taken away and its links as their text.
fn without_links(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut rest = line;
    while let Some(open) = rest.find('[') {
        let picture = open > 0 && rest.as_bytes()[open - 1] == b'!';
        let Some(close) = rest[open..].find("](").map(|i| open + i) else {
            break;
        };
        let Some(end) = rest[close..].find(')').map(|i| close + i) else {
            break;
        };
        let before = if picture {
            &rest[..open - 1]
        } else {
            &rest[..open]
        };
        out.push_str(before);
        if !picture {
            out.push_str(&rest[open + 1..close]);
        }
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests;
