//! The pictures and movies an `appdetails` answer lists (`game.about`'s
//! `screenshots` and `movies`), as the daemon keeps them.
//!
//! ```text
//! {"data": {"screenshots": [{"id": 0,
//!              "path_thumbnail": "https://shared.akamai.steamstatic.com/.../ss_x.600x338.jpg?t=1",
//!              "path_full": "https://shared.akamai.steamstatic.com/.../ss_x.1920x1080.jpg?t=1"}],
//!           "movies": [{"id": 256, "name": "Launch trailer",
//!              "thumbnail": "https://shared.akamai.steamstatic.com/.../movie.293x165.jpg?t=1",
//!              "hls_h264": "https://video.akamai.steamstatic.com/.../hls_264_master.m3u8?t=1"}]}}
//! ```
//!
//! **No URL goes to the window.** It gets an id (`s<n>` for a screenshot,
//! `m<n>` for a movie, `t<n>` for a movie's still picture) and asks
//! `game.media` for the picture by id; the daemon looks the id up here and
//! only then has a URL. Every URL kept is `https` on one of
//! [`PICTURE_HOSTS`] (a movie's playlist: on the video hosts) and is
//! checked again when read back, because the cache file is the user's to
//! change. Lists and names are bounded.

use std::collections::BTreeSet;

use asobia_net::HttpsUrl;
use asobia_rpc::methods::tabs::{MAX_MOVIES, MAX_SCREENSHOTS, MediaSize, MovieRef, ScreenshotRef};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::video_url;
use crate::plain_text::{MAX_ITEM_CHARS, one_line};

/// Steam's own picture hosts: a picture URL on any other host is dropped.
pub const PICTURE_HOSTS: &[&str] = &[
    "shared.akamai.steamstatic.com",
    "cdn.akamai.steamstatic.com",
    "shared.fastly.steamstatic.com",
    "cdn.cloudflare.steamstatic.com",
    "shared.cloudflare.steamstatic.com",
];

/// The most digits in an id's number: ids are `u32`.
const MAX_ID_DIGITS: usize = 10;
/// The largest side a size read from a file name may have.
const MAX_SIDE: u32 = 16384;

/// A screenshot as kept: its number and the two checked URLs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct StoredShot {
    pub n: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub full: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub w: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub h: Option<u32>,
}

/// A movie as kept. `hls` is for the step that plays it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct StoredMovie {
    pub n: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumb: Option<String>,
    pub hls: String,
}

/// The pictures and movies of one answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredMedia {
    #[serde(default)]
    pub(super) screenshots: Vec<StoredShot>,
    #[serde(default)]
    pub(super) movies: Vec<StoredMovie>,
}

/// Which picture an id names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PictureId {
    Screenshot(u32),
    MovieThumb(u32),
}

impl PictureId {
    /// `s<digits>` or `t<digits>`, nothing else (no sign, no leading zero
    /// but `0` itself, at most [`MAX_ID_DIGITS`] digits, a `u32`).
    pub fn parse(text: &str) -> Option<Self> {
        let (kind, digits) = text.split_at_checked(1)?;
        let n = plain_number(digits)?;
        match kind {
            "s" => Some(Self::Screenshot(n)),
            "t" => Some(Self::MovieThumb(n)),
            _ => None,
        }
    }

    /// The file name part of the picture: `s3`, `t256`.
    pub fn key(self) -> String {
        match self {
            Self::Screenshot(n) => format!("s{n}"),
            Self::MovieThumb(n) => format!("t{n}"),
        }
    }
}

/// The store's number of a movie id `m<digits>` (`game.trailer`'s `movie`), by the same
/// rules as [`PictureId::parse`]; `None` for anything else.
pub fn movie_number(text: &str) -> Option<u32> {
    plain_number(text.strip_prefix('m')?)
}

fn plain_number(digits: &str) -> Option<u32> {
    let plain = !digits.is_empty()
        && digits.len() <= MAX_ID_DIGITS
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    plain.then(|| digits.parse().ok()).flatten()
}

/// The URLs a picture can be fetched from, small and large (either may be
/// missing; a movie's still has only the small one).
pub struct PictureUrls {
    pub thumb: Option<HttpsUrl>,
    pub full: Option<HttpsUrl>,
}

impl PictureUrls {
    /// The URL to fetch for `size`, and the size it is for: the one asked
    /// for, else the other that exists. A movie's still has one URL (thumb)
    /// whichever size is asked.
    pub fn pick(self, size: MediaSize) -> Option<(HttpsUrl, MediaSize)> {
        let thumb = |u: Option<HttpsUrl>| u.map(|u| (u, MediaSize::Thumb));
        let full = |u: Option<HttpsUrl>| u.map(|u| (u, MediaSize::Full));
        match size {
            MediaSize::Thumb => thumb(self.thumb).or_else(|| full(self.full)),
            MediaSize::Full => full(self.full).or_else(|| thumb(self.thumb)),
        }
    }
}

impl StoredMedia {
    pub fn is_empty(&self) -> bool {
        self.screenshots.is_empty() && self.movies.is_empty()
    }

    /// The window's list: ids and names, no URL.
    pub fn refs(&self) -> (Vec<ScreenshotRef>, Vec<MovieRef>) {
        let shots = self
            .screenshots
            .iter()
            .map(|s| ScreenshotRef {
                id: format!("s{}", s.n),
                w: s.w,
                h: s.h,
            })
            .collect();
        let movies = self
            .movies
            .iter()
            .map(|m| MovieRef {
                id: format!("m{}", m.n),
                name: m.name.clone(),
                thumb_id: m.thumb.as_ref().map(|_| format!("t{}", m.n)),
            })
            .collect();
        (shots, movies)
    }

    /// Where the picture `id` comes from, `None` when this game has no
    /// such picture.
    pub fn urls_of(&self, id: PictureId) -> Option<PictureUrls> {
        let url = |u: &Option<String>| u.as_deref().and_then(|u| HttpsUrl::new(u, PICTURE_HOSTS));
        match id {
            PictureId::Screenshot(n) => {
                let s = self.screenshots.iter().find(|s| s.n == n)?;
                Some(PictureUrls {
                    thumb: url(&s.thumb),
                    full: url(&s.full),
                })
            }
            PictureId::MovieThumb(n) => {
                let m = self.movies.iter().find(|m| m.n == n)?;
                Some(PictureUrls {
                    thumb: url(&m.thumb),
                    full: None,
                })
            }
        }
    }

    /// The HLS playlist of movie `n`, checked again (https, Steam's video
    /// hosts, `.m3u8`); `None` when this game lists no such movie.
    pub fn movie_hls(&self, n: u32) -> Option<String> {
        let m = self.movies.iter().find(|m| m.n == n)?;
        video_url(&m.hls, ".m3u8")
    }

    /// The same media with every URL checked again, the lists cut and the
    /// names cleaned (what is read back from a file the user may have
    /// changed).
    pub(super) fn checked(self) -> Self {
        let mut seen = BTreeSet::new();
        let screenshots = self
            .screenshots
            .into_iter()
            .filter(|s| seen.insert(s.n))
            .map(|s| StoredShot {
                thumb: s.thumb.and_then(picture_url),
                full: s.full.and_then(picture_url),
                w: s.w.filter(|w| (1..=MAX_SIDE).contains(w)),
                h: s.h.filter(|h| (1..=MAX_SIDE).contains(h)),
                ..s
            })
            .filter(|s| s.thumb.is_some() || s.full.is_some())
            .take(MAX_SCREENSHOTS)
            .collect();
        let mut seen = BTreeSet::new();
        let movies = self
            .movies
            .into_iter()
            .filter(|m| seen.insert(m.n))
            .filter_map(|m| {
                Some(StoredMovie {
                    hls: video_url(&m.hls, ".m3u8")?,
                    name: clean_name(&m.name),
                    thumb: m.thumb.and_then(picture_url),
                    ..m
                })
            })
            .take(MAX_MOVIES)
            .collect();
        Self {
            screenshots,
            movies,
        }
    }
}

/// `raw` if it is an `https` URL on one of [`PICTURE_HOSTS`].
fn picture_url(raw: String) -> Option<String> {
    HttpsUrl::new(&raw, PICTURE_HOSTS).map(|u| u.as_str().to_owned())
}

fn clean_name(name: &str) -> String {
    one_line(name, MAX_ITEM_CHARS).unwrap_or_default()
}

/// A number the store writes as a JSON number or as a string of digits.
fn number(v: Option<&Value>) -> Option<u32> {
    match v? {
        Value::Number(n) => n.as_u64().and_then(|n| u32::try_from(n).ok()),
        Value::String(s) => plain_number(s),
        _ => None,
    }
}

/// The size a store file name carries: `ss_<hash>.1920x1080.jpg`.
fn size_of_name(url: &str) -> Option<(u32, u32)> {
    let path = url.split('?').next()?;
    let file = path.rsplit('/').next()?;
    let mut parts = file.rsplit('.');
    let _extension = parts.next()?;
    let (w, h) = parts.next()?.split_once('x')?;
    let (w, h): (u32, u32) = (w.parse().ok()?, h.parse().ok()?);
    ((1..=MAX_SIDE).contains(&w) && (1..=MAX_SIDE).contains(&h)).then_some((w, h))
}

/// The media of the `data` object of an `appdetails` answer: at most
/// [`MAX_SCREENSHOTS`] and [`MAX_MOVIES`], those with no usable URL or no
/// plain id left out. Never fails: anything odd is left out.
pub(super) fn media_of(data: &Map<String, Value>) -> StoredMedia {
    // Looked at: a few times the cap, so a huge list costs little.
    let list = |key: &str, cap: usize| {
        data.get(key)
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_object)
                    .take(cap * 4)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default()
    };
    let text =
        |o: &Map<String, Value>, key: &str| o.get(key).and_then(Value::as_str).map(str::to_owned);
    let screenshots = list("screenshots", MAX_SCREENSHOTS)
        .into_iter()
        .filter_map(|s| {
            let n = number(s.get("id"))?;
            let thumb = text(s, "path_thumbnail").and_then(picture_url);
            let full = text(s, "path_full").and_then(picture_url);
            let (w, h) = full
                .as_deref()
                .and_then(size_of_name)
                .map_or((None, None), |(w, h)| (Some(w), Some(h)));
            Some(StoredShot {
                n,
                thumb,
                full,
                w,
                h,
            })
        })
        .collect();
    let movies = list("movies", MAX_MOVIES)
        .into_iter()
        .filter_map(|m| {
            Some(StoredMovie {
                n: number(m.get("id"))?,
                name: text(m, "name").map(|n| clean_name(&n)).unwrap_or_default(),
                thumb: text(m, "thumbnail").and_then(picture_url),
                hls: text(m, "hls_h264").and_then(|u| video_url(&u, ".m3u8"))?,
            })
        })
        .collect();
    StoredMedia {
        screenshots,
        movies,
    }
    .checked()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOT: &str =
        "https://shared.akamai.steamstatic.com/store_item_assets/steam/apps/1/ss_abc";
    const HLS: &str =
        "https://video.akamai.steamstatic.com/store_trailers/1/2/abc/1/hls_264_master.m3u8?t=1";

    fn media(json: serde_json::Value) -> StoredMedia {
        media_of(json.as_object().unwrap())
    }

    #[test]
    fn a_normal_answer_gives_ids_names_and_sizes_but_no_url() {
        let m = media(serde_json::json!({
            "screenshots": [
                {"id": 0, "path_thumbnail": format!("{SHOT}.600x338.jpg?t=1"),
                 "path_full": format!("{SHOT}.1920x1080.jpg?t=1")},
                {"id": "7", "path_full": format!("{SHOT}.jpg")}],
            "movies": [{"id": 256, "name": "<b>Launch</b> trailer",
                        "thumbnail": format!("{SHOT}.293x165.jpg?t=1"), "hls_h264": HLS}]
        }));
        let (shots, movies) = m.refs();
        assert_eq!(shots.len(), 2);
        assert_eq!(
            shots[0],
            ScreenshotRef {
                id: "s0".into(),
                w: Some(1920),
                h: Some(1080)
            }
        );
        assert_eq!((shots[1].id.as_str(), shots[1].w), ("s7", None));
        assert_eq!(movies.len(), 1);
        assert_eq!(movies[0].id, "m256");
        assert_eq!(movies[0].name, "Launch trailer");
        assert_eq!(movies[0].thumb_id.as_deref(), Some("t256"));
        // Nothing the window gets names a host or a path.
        let wire = serde_json::to_string(&(shots, movies)).unwrap();
        assert!(
            !wire.contains("steamstatic") && !wire.contains("http"),
            "{wire}"
        );
    }

    #[test]
    fn urls_are_found_by_id_only() {
        let m = media(serde_json::json!({"screenshots": [
            {"id": 3, "path_thumbnail": format!("{SHOT}.a.jpg"), "path_full": format!("{SHOT}.b.jpg")}]}));
        let u = m.urls_of(PictureId::Screenshot(3)).unwrap();
        assert!(u.thumb.unwrap().as_str().ends_with(".a.jpg"));
        assert!(u.full.unwrap().as_str().ends_with(".b.jpg"));
        assert!(m.urls_of(PictureId::Screenshot(4)).is_none());
        assert!(m.urls_of(PictureId::MovieThumb(3)).is_none());
    }

    #[test]
    fn the_url_and_its_size_follow_what_the_store_lists() {
        let m = media(serde_json::json!({
            "screenshots": [
                {"id": 1, "path_thumbnail": format!("{SHOT}.a.jpg"), "path_full": format!("{SHOT}.b.jpg")},
                {"id": 2, "path_full": format!("{SHOT}.c.jpg")},
                {"id": 3, "path_thumbnail": format!("{SHOT}.d.jpg")}],
            "movies": [{"id": 4, "thumbnail": format!("{SHOT}.e.jpg"), "hls_h264": HLS}]}));
        let pick = |id, size| {
            m.urls_of(id)
                .unwrap()
                .pick(size)
                .map(|(u, r)| (u.as_str().rsplit('.').nth(1).unwrap().to_owned(), r))
        };
        let (t, f) = (MediaSize::Thumb, MediaSize::Full);
        assert_eq!(pick(PictureId::Screenshot(1), t), Some(("a".into(), t)));
        assert_eq!(pick(PictureId::Screenshot(1), f), Some(("b".into(), f)));
        // Only a full URL: asked as a thumb, it is the full one, with the full cap.
        assert_eq!(pick(PictureId::Screenshot(2), t), Some(("c".into(), f)));
        assert_eq!(pick(PictureId::Screenshot(3), f), Some(("d".into(), t)));
        // A movie's still: one URL, one size, whichever is asked.
        assert_eq!(pick(PictureId::MovieThumb(4), t), Some(("e".into(), t)));
        assert_eq!(pick(PictureId::MovieThumb(4), f), Some(("e".into(), t)));
    }

    #[test]
    fn odd_and_hostile_entries_are_left_out() {
        let evil = [
            "http://shared.akamai.steamstatic.com/a.jpg",
            "https://evil.test/a.jpg",
            "https://shared.akamai.steamstatic.com@evil.test/a.jpg",
            "https://evil.test/@shared.akamai.steamstatic.com/a.jpg",
            "https://shared.akamai.steamstatic.com:444/a.jpg",
            "https://user:pw@shared.akamai.steamstatic.com/a.jpg",
            "https://shared.akamai.steamstatic.com.evil.test/a.jpg",
            "https://shared.akamai.steamstatic.com\\@evil.test/a.jpg",
            "https://video.akamai.steamstatic.com/a.jpg",
            "file:///c:/x.jpg",
            "//shared.akamai.steamstatic.com/a.jpg",
            "",
        ];
        for url in evil {
            let m = media(serde_json::json!({
                "screenshots": [{"id": 1, "path_thumbnail": url, "path_full": url}],
                "movies": [{"id": 2, "thumbnail": url, "hls_h264": HLS}]}));
            assert!(m.screenshots.is_empty(), "{url}");
            // The movie stays (its playlist is fine), without a still.
            assert_eq!(m.movies.len(), 1);
            assert!(m.movies[0].thumb.is_none(), "{url}");
        }
        // Wrong types and missing fields.
        let m = media(serde_json::json!({
            "screenshots": [1, "x", null, {}, {"id": -1, "path_full": format!("{SHOT}.jpg")},
                            {"id": 1.5, "path_full": format!("{SHOT}.jpg")},
                            {"id": "../x", "path_full": format!("{SHOT}.jpg")},
                            {"id": "01", "path_full": format!("{SHOT}.jpg")},
                            {"id": 99999999999u64, "path_full": format!("{SHOT}.jpg")},
                            {"id": 2, "path_full": 5}],
            "movies": [3, {"id": 1, "hls_h264": "https://evil.test/a.m3u8"}, {"name": "x", "hls_h264": HLS}]}));
        assert!(m.is_empty(), "{m:?}");
        // Not arrays at all.
        assert!(media(serde_json::json!({"screenshots": {"a": 1}, "movies": "no"})).is_empty());
    }

    #[test]
    fn lists_are_capped_and_duplicates_dropped() {
        let shots: Vec<_> = (0..500)
            .map(|i| serde_json::json!({"id": i, "path_full": format!("{SHOT}.{i}.jpg")}))
            .collect();
        let movies: Vec<_> = (0..500)
            .map(|i| serde_json::json!({"id": i, "name": "x".repeat(1000), "hls_h264": HLS}))
            .collect();
        let m = media(serde_json::json!({"screenshots": shots, "movies": movies}));
        assert_eq!(m.screenshots.len(), MAX_SCREENSHOTS);
        assert_eq!(m.movies.len(), MAX_MOVIES);
        assert!(
            m.movies
                .iter()
                .all(|m| m.name.chars().count() <= MAX_ITEM_CHARS)
        );
        let twice = media(serde_json::json!({"screenshots": [
            {"id": 5, "path_full": format!("{SHOT}.a.jpg")},
            {"id": 5, "path_full": format!("{SHOT}.b.jpg")}]}));
        assert_eq!(twice.screenshots.len(), 1);
    }

    #[test]
    fn ids_that_look_like_paths_are_not_ids() {
        for bad in [
            "",
            "s",
            "t",
            "x1",
            "s-1",
            "s+1",
            "s01",
            "s1.0",
            "s1/../x",
            "s..",
            "../s1",
            "s1 ",
            "s 1",
            "s\u{661}",
            "S1",
            "m1",
            "s4294967296",
            "s99999999999",
            "s1\0",
            "s\\1",
        ] {
            assert_eq!(PictureId::parse(bad), None, "{bad:?}");
        }
        assert_eq!(PictureId::parse("s0"), Some(PictureId::Screenshot(0)));
        assert_eq!(PictureId::parse("t256"), Some(PictureId::MovieThumb(256)));
        assert_eq!(
            PictureId::parse("s4294967295"),
            Some(PictureId::Screenshot(u32::MAX))
        );
    }

    #[test]
    fn movie_ids_are_m_and_plain_digits_only() {
        for bad in [
            "",
            "m",
            "m-1",
            "m+1",
            "m01",
            "m1.0",
            "m1/../x",
            "../m1",
            "m1 ",
            "M1",
            "s1",
            "t1",
            "m4294967296",
            "m1\0",
            "m\\1",
            "mm1",
            "m\u{661}",
        ] {
            assert_eq!(movie_number(bad), None, "{bad:?}");
        }
        assert_eq!(movie_number("m0"), Some(0));
        assert_eq!(movie_number("m256"), Some(256));
        let m = media(serde_json::json!({"movies": [
            {"id": 256, "hls_h264": HLS},
            {"id": 257, "hls_h264": "https://evil.test/hls_264_master.m3u8"}]}));
        assert_eq!(m.movie_hls(256).as_deref(), Some(HLS));
        // Dropped when read (not Steam's video host), so not a movie of the game.
        assert_eq!(m.movie_hls(257), None);
        assert_eq!(m.movie_hls(1), None);
    }

    #[test]
    fn a_changed_cache_file_is_checked_again() {
        let tampered = StoredMedia {
            screenshots: vec![StoredShot {
                n: 1,
                thumb: Some("https://evil.test/a.jpg".into()),
                full: Some(format!("{SHOT}.jpg")),
                w: Some(0),
                h: Some(u32::MAX),
            }],
            movies: vec![StoredMovie {
                n: 2,
                name: "a\u{202e}b\n".repeat(200),
                thumb: None,
                hls: "https://evil.test/x.m3u8".into(),
            }],
        }
        .checked();
        assert_eq!(tampered.screenshots.len(), 1);
        assert!(tampered.screenshots[0].thumb.is_none());
        assert_eq!(
            (tampered.screenshots[0].w, tampered.screenshots[0].h),
            (None, None)
        );
        assert!(tampered.movies.is_empty());
    }
}
