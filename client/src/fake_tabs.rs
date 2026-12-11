//! The fake daemon's answers for the game page's History and About tabs (protocol 1.7):
//! made-up play sessions and made-up store text, and (1.8) made-up screenshots and trailers
//! with pictures it draws (`fake_media.rs`). Nothing is read from the network.
//!
//! | Game | `game.sessions` | `game.about` |
//! |---|---|---|
//! | Lantern Tide (`steam-900001`) | about 40 sessions over many months | text |
//! | Paper Comet (`steam-900002`) | one long session | text |
//! | Moss and Iron (`steam-900003`) | none | none (`{}`, the store does not know it) |
//! | `steam-900004` | one session that still runs (no `ended_at`) | text |
//! | Saltwind Harbor (`steam-900005`) | three short sessions | `net.unavailable` |
//! | Willow Pass (`epic-willowpass-...`, Epic) | three short sessions | text from the Epic store page (no genres, an ISO date); the hostile mode: none, as a daemon gives for a hostile page |
//! | the other games | three short sessions | Steam games: text; others: none |
//!
//! | Game | `game.about` media | `game.media` | `game.trailer` with `movie` (1.9) |
//! |---|---|---|---|
//! | Lantern Tide | 6 screenshots (one ultrawide) and 2 trailers | all answer; `s2` after 1.5 s | `m1` plays (a growing stream of its own, else the dusk clip) at 720p; at 480 (the ember clip) or 1080 (the pattern clip, pending for its first 1.2 s, as a download) when asked so (1.10, the param or the setting); `m2` is `net.unavailable` |
//! | Paper Comet | 3 screenshots, no trailer | `s1` is `net.unavailable`, `s2` `net.rate_limited` | `rpc.invalid_params` |
//! | Willow Pass (Epic) | 4 screenshots, no trailer (a daemon lists no Epic trailer) | all answer | `rpc.invalid_params` |
//! | the hostile mode's markup game | 30 screenshots and 10 trailers with odd names | all answer | a URL the window must not play |
//! | the other games | none | `rpc.invalid_params` | `rpc.invalid_params` |
//!
//! `game.open_folder` records the game it is asked about and opens nothing. An installed game
//! answers `{}`; a game that is not installed `library.not_installed`; in the `hostile` mode
//! the markup game's folder is `library.folder_missing`.
//!
//! The text is Russian when `lang` starts with `ru`, English otherwise. The hostile mode's
//! game with markup in its title gets sessions with odd but valid values (the epoch, a
//! zero-length one, 31 days played, one that runs since a year, one far in the future) and
//! text the window must show as plain text: markup-looking strings, a very long word, bidi
//! controls, a control character, full lists. A real daemon cleans all of that
//! (`crates/asobia-daemon/src/plain_text.rs`); the fake does not, on purpose.

use std::sync::{Arc, Mutex};

use asobia_rpc::error::codes;
use asobia_rpc::method::NoResult;
use asobia_rpc::methods::GameRef;
use asobia_rpc::methods::library::{
    GameOpenFolder, GameSummary, GameTrailerParams, GameTrailerResult,
};
use asobia_rpc::methods::tabs::{
    AboutText, GameAbout, GameAboutParams, GameAboutResult, GameMedia, GameMediaParams,
    GameMediaResult, GameSessions, GameSessionsParams, GameSessionsResult, MediaSize, MovieRef,
    PlaySession, ScreenshotRef,
};
use asobia_rpc::{Router, RpcError};
use jiff::{SignedDuration, Timestamp};

use crate::fake_daemon::{HOSTILE_MARKUP_ID, Mode};

/// The game that has no sessions at all.
const NO_SESSIONS: &str = "steam-900003";
/// The game with one long session.
const ONE_LONG: &str = "steam-900002";
/// The game with a session that still runs.
const RUNNING: &str = "steam-900004";
/// The game the store (made up) does not know.
const NO_ABOUT: &str = "steam-900003";
/// The game whose text cannot be fetched.
const ABOUT_FAILS: &str = "steam-900005";
/// The Epic game: its text and screenshots come from the Epic store page.
const EPIC_GAME: &str = "epic-willowpass-5c0f3a9d1e2b4c67";

/// The games `game.open_folder` was asked about, in order (the smoke test reads them).
static FOLDER_CALLS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The games the fake daemon was asked to show the folder of, in order.
pub fn folder_calls() -> Vec<String> {
    FOLDER_CALLS.lock().map(|c| c.clone()).unwrap_or_default()
}

/// `game.open_folder`: records the call of a game that is installed; opens nothing.
fn open_folder(
    library: &[GameSummary],
    mode: Mode,
    params: &GameRef,
) -> Result<NoResult, RpcError> {
    let game = find(library, &params.game.0)?;
    if !game.installed {
        return Err(RpcError::new(codes::NOT_INSTALLED));
    }
    if mode == Mode::Hostile && game.id.0 == HOSTILE_MARKUP_ID {
        return Err(RpcError::new(codes::FOLDER_MISSING));
    }
    if let Ok(mut calls) = FOLDER_CALLS.lock() {
        calls.push(game.id.0);
    }
    Ok(NoResult {})
}

/// Adds `game.sessions`, `game.about`, `game.open_folder` and `game.media` to `router`.
pub fn methods(router: Router, library: Arc<Vec<GameSummary>>, mode: Mode) -> Router {
    let sessions_library = Arc::clone(&library);
    let folder_library = Arc::clone(&library);
    let media_library = Arc::clone(&library);
    router
        .method::<GameMedia, _>(move |params: GameMediaParams, _| {
            let game = find(&media_library, &params.game.0)?;
            media(&game.id.0, mode, &params)
        })
        .method::<GameOpenFolder, _>(move |params: GameRef, _| {
            open_folder(&folder_library, mode, &params)
        })
        .method::<GameSessions, _>(move |params: GameSessionsParams, _| {
            let game = find(&sessions_library, &params.game.0)?;
            Ok(sessions(
                &game.id.0,
                mode,
                Timestamp::now(),
                params.page_size(),
            ))
        })
        .method::<GameAbout, _>(move |params: GameAboutParams, _| {
            let game = find(&library, &params.game.0)?;
            about(&game, mode, params.lang.as_deref())
        })
}

fn find(library: &[GameSummary], id: &str) -> Result<GameSummary, RpcError> {
    crate::fake_add::with_added(library)
        .into_iter()
        .find(|g| g.id.0 == id)
        .ok_or_else(|| RpcError::new(codes::UNKNOWN_GAME))
}

/// One session that started `ago` before `now` and was played for `played`.
fn session(now: Timestamp, ago: SignedDuration, played: SignedDuration) -> PlaySession {
    let started_at = now.checked_sub(ago).unwrap_or(Timestamp::UNIX_EPOCH);
    PlaySession {
        started_at,
        ended_at: started_at.checked_add(played).ok(),
        played_s: u64::try_from(played.as_secs()).unwrap_or(0),
    }
}

/// Every made-up session of a game, newest first.
fn all_sessions(id: &str, mode: Mode, now: Timestamp) -> Vec<PlaySession> {
    let minutes = SignedDuration::from_mins;
    let days = |d: i64| SignedDuration::from_hours(24 * d);
    if mode == Mode::Hostile && id == HOSTILE_MARKUP_ID {
        let far_future: Timestamp = "9999-01-01T00:00:00Z".parse().unwrap_or(now);
        return vec![
            PlaySession {
                started_at: far_future,
                ended_at: None,
                played_s: 1,
            },
            // Runs since a year, no end.
            PlaySession {
                started_at: now.checked_sub(days(365)).unwrap_or(now),
                ended_at: None,
                played_s: 31 * 24 * 3600,
            },
            // Zero-length: started and ended in one second, nothing played.
            session(now, days(2), SignedDuration::ZERO),
            // The most a session counts (31 days).
            session(now, days(40), days(31)),
            // Played more than the clock between start and end shows (sleep is left out,
            // the other way round, but a clock set back looks like this). 100 days back is
            // past History's shortest period (3 calendar months, at most 92 days) on any date.
            PlaySession {
                started_at: now.checked_sub(days(100)).unwrap_or(now),
                ended_at: now.checked_sub(days(101)).ok(),
                played_s: 3600,
            },
            PlaySession {
                started_at: Timestamp::UNIX_EPOCH,
                ended_at: Some(Timestamp::UNIX_EPOCH),
                played_s: 0,
            },
        ];
    }
    match id {
        NO_SESSIONS => Vec::new(),
        ONE_LONG => vec![session(now, days(21), SignedDuration::from_hours(9))],
        RUNNING => vec![
            PlaySession {
                started_at: now.checked_sub(minutes(25)).unwrap_or(now),
                ended_at: None,
                played_s: 25 * 60,
            },
            session(now, days(3), minutes(95)),
            session(now, days(9), minutes(40)),
        ],
        "steam-900001" => (0..40i64)
            .map(|i| {
                // Every 3 or 4 days, back for about four months; 20 minutes to 3 hours.
                let ago = days(i * 3 + i % 2) + SignedDuration::from_hours(i % 5);
                let played = minutes(20 + (i * 37) % 160);
                session(now, ago, played)
            })
            .collect(),
        _ => vec![
            session(now, days(2), minutes(35)),
            session(now, days(11), minutes(120)),
            session(now, days(30), minutes(10)),
        ],
    }
}

/// `game.sessions`: the newest `limit` sessions, and the totals over all of them.
fn sessions(id: &str, mode: Mode, now: Timestamp, limit: u32) -> GameSessionsResult {
    let all = all_sessions(id, mode, now);
    let total_s = all.iter().fold(0u64, |t, s| t.saturating_add(s.played_s));
    GameSessionsResult {
        count: u32::try_from(all.len()).unwrap_or(u32::MAX),
        total_s,
        longest_s: all.iter().map(|s| s.played_s).max().unwrap_or(0),
        sessions: all
            .into_iter()
            .take(usize::try_from(limit).unwrap_or(usize::MAX))
            .collect(),
    }
}

/// `game.about`: made-up store text for a Steam game, and for the Epic game as a daemon
/// gives it from the Epic store page.
fn about(game: &GameSummary, mode: Mode, lang: Option<&str>) -> Result<GameAboutResult, RpcError> {
    let none = Ok(GameAboutResult::default());
    if game.id.0 == EPIC_GAME {
        // A hostile store page gives a daemon nothing to show.
        if mode == Mode::Hostile {
            return none;
        }
        let (screenshots, movies) = media_list(&game.id.0, mode);
        return Ok(GameAboutResult {
            about: Some(epic_text(&game.title, lang)),
            pending: false,
            screenshots,
            movies,
        });
    }
    if game.provider != "steam" && game.id.0 != HOSTILE_MARKUP_ID {
        return none;
    }
    if game.id.0 == NO_ABOUT {
        return none;
    }
    if game.id.0 == ABOUT_FAILS {
        return Err(RpcError::new(codes::NET_UNAVAILABLE));
    }
    let text = if mode == Mode::Hostile && game.id.0 == HOSTILE_MARKUP_ID {
        hostile_text()
    } else if lang.is_some_and(|l| l.to_ascii_lowercase().starts_with("ru")) {
        russian_text(&game.title)
    } else {
        english_text(&game.title)
    };
    let (screenshots, movies) = media_list(&game.id.0, mode);
    Ok(GameAboutResult {
        about: Some(text),
        pending: false,
        screenshots,
        movies,
    })
}

/// The game with three screenshots, one of which fails and one is rate limited.
const MEDIA_ERRORS: &str = "steam-900002";
/// The picture that answers late (to see the window wait).
const SLOW_PICTURE: (&str, u64) = ("steam-900001", 2);

/// The first number of the Epic game's screenshots: 20 digits, near the top of a u64.
pub const EPIC_SHOT_BASE: u64 = 18_000_000_000_000_000_000;

/// How the made-up screenshot `n` of a game is shaped: (w, h) of the full picture.
fn shot_shape(n: u64) -> (u32, u32) {
    match n % 6 {
        5 => (2560, 1080),
        2 => (1280, 720),
        _ => (1920, 1080),
    }
}

/// The made-up screenshots and trailers a game lists: (screenshots, movies).
fn media_list(id: &str, mode: Mode) -> (Vec<ScreenshotRef>, Vec<MovieRef>) {
    let shots = |count: u32| -> Vec<ScreenshotRef> {
        (0..count)
            .map(|n| {
                let (w, h) = shot_shape(u64::from(n));
                ScreenshotRef {
                    id: format!("s{n}"),
                    w: Some(w),
                    h: Some(h),
                }
            })
            .collect()
    };
    let movie = |n: u32, name: String| MovieRef {
        id: format!("m{n}"),
        name,
        thumb_id: Some(format!("t{n}")),
    };
    if mode == Mode::Hostile && id == HOSTILE_MARKUP_ID {
        // The most a daemon lists (30 and 10), with names no daemon would send.
        let movies = (1..=10)
            .map(|n| movie(n, format!("<b>Trailer {n}</b> \u{202e}{}", "w".repeat(90))))
            .collect();
        return (shots(30), movies);
    }
    match id {
        "steam-900001" => (
            shots(6),
            vec![
                movie(1, "Launch trailer".into()),
                movie(2, "Gameplay: the lantern festival".into()),
            ],
        ),
        MEDIA_ERRORS => (shots(3), Vec::new()),
        // The Epic store page's gallery and its videos' stills: screenshots only.
        // Numbered as a daemon numbers Epic's (a hash of the address, a u64): ids as long as
        // they get, which a window must not drop.
        EPIC_GAME if mode != Mode::Hostile => (
            (0..4u64)
                .map(|n| {
                    let (w, h) = shot_shape(n);
                    ScreenshotRef {
                        id: format!("s{}", EPIC_SHOT_BASE + n),
                        w: Some(w),
                        h: Some(h),
                    }
                })
                .collect(),
            Vec::new(),
        ),
        _ => (Vec::new(), Vec::new()),
    }
}

/// `game.trailer` of one of a game's trailers by id (protocol 1.9): Lantern Tide's first
/// plays `stream` (a growing download of its own, else the dusk clip), its second fails as a
/// download does; the hostile game's answer a location the window must refuse.
pub fn movie(
    game: &GameSummary,
    mode: Mode,
    movie: &str,
    params: &GameTrailerParams,
    streams: &crate::fake_daemon::MovieStreams,
) -> Result<GameTrailerResult, RpcError> {
    let (_, movies) = media_list(&game.id.0, mode);
    if !movies.iter().any(|m| m.id == movie) {
        return Err(RpcError::new(codes::INVALID_PARAMS));
    }
    if mode == Mode::Hostile && game.id.0 == HOSTILE_MARKUP_ID {
        return Ok(GameTrailerResult {
            trailer: Some("https://video.akamai.steamstatic.com/t/movie.m3u8".into()),
            ..GameTrailerResult::default()
        });
    }
    if movie != "m1" {
        return Err(RpcError::new(codes::NET_UNAVAILABLE));
    }
    // The quality asked for, else the setting's (1.10): each a growing download of the same
    // trailer (`fake_daemon::MovieStreams`), so a switch in the viewer plays on from where it
    // was (1.12); without the stream's pieces, clips of their own.
    let wanted = params
        .quality
        .map(|q| q.tag().to_owned())
        .unwrap_or_else(crate::fake_daemon::trailer_quality_setting);
    let answer = match streams.of(&wanted) {
        Some(stream) if params.release => {
            stream.release();
            return Ok(GameTrailerResult::default());
        }
        Some(stream) => stream.answer_from(params.from_ms),
        None if params.release => return Ok(GameTrailerResult::default()),
        None => GameTrailerResult {
            trailer: crate::fake_daemon::trailer_clip(match wanted.as_str() {
                "480" => "ember.mp4",
                "1080" => "pattern.mp4",
                _ => "dusk.mp4",
            }),
            ..GameTrailerResult::default()
        },
    };
    let quality = answer.trailer.is_some().then_some(wanted);
    Ok(GameTrailerResult { quality, ..answer })
}

/// `game.media`: a picture the fake daemon draws.
fn media(id: &str, mode: Mode, params: &GameMediaParams) -> Result<GameMediaResult, RpcError> {
    let invalid = || RpcError::new(codes::INVALID_PARAMS);
    let (kind, digits) = params.id.split_at_checked(1).ok_or_else(invalid)?;
    let n: u64 = digits.parse().map_err(|_| invalid())?;
    let (shots, movies) = media_list(id, mode);
    let shape = match kind {
        "s" if shots.iter().any(|s| s.id == params.id) => shot_shape(n),
        "t" if movies
            .iter()
            .any(|m| m.thumb_id.as_deref() == Some(params.id.as_str())) =>
        {
            (1920, 1080)
        }
        _ => return Err(invalid()),
    };
    if id == MEDIA_ERRORS && kind == "s" {
        match n {
            1 => return Err(RpcError::new(codes::NET_UNAVAILABLE)),
            2 => return Err(RpcError::new(codes::NET_RATE_LIMITED)),
            _ => {}
        }
    }
    if (id, n) == SLOW_PICTURE && kind == "s" {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    let shape = crate::fake_media::Shape {
        w: shape.0,
        h: shape.1,
    };
    // A thumbnail and a full picture of a movie's still are the same shot.
    let size = if kind == "t" {
        MediaSize::Thumb
    } else {
        params.size
    };
    crate::fake_media::file(
        &params.id,
        u32::try_from(n % 1000).unwrap_or(0),
        shape,
        size,
    )
    .map(|path| GameMediaResult { path })
    .ok_or_else(|| RpcError::new(codes::NET_UNAVAILABLE))
}

/// The Epic game's text, in the shape a daemon gives from the Epic store page: an ISO date,
/// Windows' requirements as "Label: value" lines, genres in English only.
fn epic_text(title: &str, lang: Option<&str>) -> AboutText {
    let ru = lang.is_some_and(|l| l.to_ascii_lowercase().starts_with("ru"));
    AboutText {
        description: Some(if ru {
            format!(
                "{title}: выдуманная игра из Epic для проверки окна. Здесь нет текста магазина."
            )
        } else {
            format!(
                "{title} is a made-up Epic game the window shows while it is tested. Nothing \
                 here is from a store."
            )
        }),
        developers: vec!["Willow Made-Up Works".into()],
        publishers: vec!["Willow Made-Up Works".into()],
        release: Some("2025-03-19".into()),
        genres: if ru {
            Vec::new()
        } else {
            vec!["Open World".into(), "Puzzle".into()]
        },
        requirements_min: Some("OS: Windows 10 64-bit\nMemory: 8 GB".into()),
        requirements_rec: Some("OS: Windows 11\nMemory: 16 GB".into()),
    }
}

fn english_text(title: &str) -> AboutText {
    AboutText {
        description: Some(format!(
            "{title} is a made-up game the window shows while it is tested. Nothing here is \
             from a store.\nA second line of the text, to see how lines break. A store's \
             description often runs on for a while: who you are, where the story takes you, \
             what you build, trade and find along the way, and how the seasons change the \
             harbour, its people and the sea around it. Then a few words about the modes, the \
             music and the people who made it. And a last part, as long store texts have: \
             the awards, the reviews quoted from magazines, what the next update brings, \
             and a list of every edition with what each one adds, long enough to run past \
             the lines shown before \"Show more\" on any window."
        )),
        developers: vec!["Paper Lantern Works".into()],
        publishers: vec!["Paper Lantern Works".into(), "Quiet Orbit Games".into()],
        release: Some("12 Nov, 2024".into()),
        genres: vec!["Adventure".into(), "Indie".into(), "Cozy".into()],
        requirements_min: Some(
            "OS: Windows 10 64-bit\nProcessor: Made-up Quad Core 2.4 GHz\nMemory: 4 GB RAM\n\
             Graphics: Made-up GPU with 2 GB\nStorage: 3 GB available space"
                .into(),
        ),
        requirements_rec: Some(
            "OS: Windows 11 64-bit\nProcessor: Made-up Octa Core 3.2 GHz\nMemory: 8 GB RAM\n\
             Graphics: Made-up GPU with 6 GB\nStorage: 3 GB available space (SSD)"
                .into(),
        ),
    }
}

fn russian_text(title: &str) -> AboutText {
    AboutText {
        description: Some(format!(
            "{title} - выдуманная игра, которую окно показывает при проверке. Здесь нет ничего \
             из магазина.\nВторая строка текста, чтобы увидеть переносы. Описание в магазине \
             часто тянется долго: кто ты, куда тебя ведёт история, что ты строишь, чем \
             торгуешь и что находишь по пути, и как времена года меняют гавань, её людей и \
             море вокруг. Потом пара слов о режимах, музыке и тех, кто сделал игру. И ещё \
             кусок, как у длинных текстов магазинов: награды, цитаты из обзоров журналов, \
             что принесёт следующее обновление, и список всех изданий с тем, что каждое \
             добавляет, чтобы текст был длиннее строк до \"Показать полностью\" на любом окне."
        )),
        developers: vec!["Бумажный Фонарь".into()],
        publishers: vec!["Бумажный Фонарь".into(), "Тихая Орбита".into()],
        release: Some("12 нояб. 2024 г.".into()),
        genres: vec!["Приключения".into(), "Инди".into(), "Уютная".into()],
        requirements_min: Some(
            "ОС: Windows 10 64-bit\nПроцессор: Выдуманный четырёхъядерный 2,4 ГГц\n\
             Оперативная память: 4 ГБ\nВидеокарта: Выдуманная, 2 ГБ\nМесто на диске: 3 ГБ"
                .into(),
        ),
        requirements_rec: Some(
            "ОС: Windows 11 64-bit\nПроцессор: Выдуманный восьмиядерный 3,2 ГГц\n\
             Оперативная память: 8 ГБ\nВидеокарта: Выдуманная, 6 ГБ\nМесто на диске: 3 ГБ (SSD)"
                .into(),
        ),
    }
}

/// Text no real daemon sends (it cleans it): the window must still show it as plain text.
fn hostile_text() -> AboutText {
    let long_word = "W".repeat(1900);
    AboutText {
        description: Some(format!(
            "<b>Bold?</b> <script>alert(1)</script> <img src='http://127.0.0.1:9/beacon.png'> \
             [url=http://127.0.0.1:9/]link[/url] http://127.0.0.1:9/plain-link\n\
             &lt;i&gt;escaped&lt;/i&gt; {{{{template}}}} ${{expression}}\n\
             bidi: \u{202e}drowkcab\u{202c} and \u{2066}isolate\u{2069}; bell\u{7}; nul\u{0}; \
             tab\there\n{long_word}"
        )),
        developers: (1..=10)
            .map(|i| format!("<u>Developer {i}</u> {}", "x".repeat(90)))
            .collect(),
        publishers: vec!["\u{202e}Reversed Publisher".into(), "Pub\nlisher".into()],
        release: Some("<i>Soon</i>".into()),
        genres: (1..=10).map(|i| format!("Genre <{i}>")).collect(),
        requirements_min: Some(format!(
            "OS: <b>Windows</b>\nMemory: {long_word}\n- [ ] not a checkbox"
        )),
        requirements_rec: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> Timestamp {
        "2026-12-01T12:00:00Z".parse().unwrap()
    }

    #[test]
    fn the_busy_game_has_many_sessions_newest_first_and_totals_cover_them_all() {
        let all = sessions("steam-900001", Mode::Normal, now(), 1000);
        assert_eq!(all.count, 40);
        assert_eq!(all.sessions.len(), 40);
        assert!(
            all.sessions
                .windows(2)
                .all(|w| w[0].started_at > w[1].started_at)
        );
        assert_eq!(
            all.total_s,
            all.sessions.iter().map(|s| s.played_s).sum::<u64>()
        );
        let page = sessions("steam-900001", Mode::Normal, now(), 5);
        assert_eq!(page.sessions.len(), 5);
        assert_eq!(
            (page.count, page.total_s, page.longest_s),
            (40, all.total_s, all.longest_s)
        );
    }

    #[test]
    fn one_long_none_and_one_that_runs() {
        assert_eq!(sessions(ONE_LONG, Mode::Normal, now(), 200).count, 1);
        let none = sessions(NO_SESSIONS, Mode::Normal, now(), 200);
        assert!(none.sessions.is_empty() && none.count == 0 && none.longest_s == 0);
        let running = sessions(RUNNING, Mode::Normal, now(), 200);
        assert!(running.sessions[0].ended_at.is_none());
        assert!(running.sessions[1..].iter().all(|s| s.ended_at.is_some()));
    }

    #[test]
    fn hostile_sessions_are_odd_but_valid() {
        let s = sessions(HOSTILE_MARKUP_ID, Mode::Hostile, now(), 200);
        assert_eq!(s.count, 6);
        assert!(s.sessions.iter().any(|x| x.played_s == 31 * 24 * 3600));
        // The same game in the ordinary mode is an ordinary game.
        assert_eq!(
            sessions(HOSTILE_MARKUP_ID, Mode::Normal, now(), 200).count,
            3
        );
    }

    #[test]
    fn the_text_follows_the_language_and_only_steam_games_have_one() {
        let game = |id: &str, provider: &str| -> GameSummary {
            serde_json::from_value(serde_json::json!({
                "id": id, "title": "Test", "sort_title": "test", "provider": provider,
                "installed": false, "protection": "protected"
            }))
            .unwrap()
        };
        let ru = about(&game("steam-900001", "steam"), Mode::Normal, Some("ru_RU")).unwrap();
        assert!(
            ru.about
                .unwrap()
                .description
                .unwrap()
                .contains("выдуманная")
        );
        let en = about(&game("steam-900001", "steam"), Mode::Normal, Some("de")).unwrap();
        assert!(en.about.unwrap().description.unwrap().contains("made-up"));
        assert!(
            about(&game("local-1", "manual"), Mode::Normal, None)
                .unwrap()
                .about
                .is_none()
        );
        assert!(
            about(&game(NO_ABOUT, "steam"), Mode::Normal, None)
                .unwrap()
                .about
                .is_none()
        );
        assert_eq!(
            about(&game(ABOUT_FAILS, "steam"), Mode::Normal, None)
                .unwrap_err()
                .kind,
            "net.unavailable"
        );
        // The Epic game: text and screenshots, no trailer; nothing from a hostile page.
        let epic = about(&game(EPIC_GAME, "epic"), Mode::Normal, None).unwrap();
        assert!(epic.about.unwrap().description.unwrap().contains("made-up"));
        assert_eq!((epic.screenshots.len(), epic.movies.len()), (4, 0));
        // Its ids are as long as a daemon's Epic ones get, and each gives a picture.
        let first = &epic.screenshots[0].id;
        assert_eq!(first.len(), 21);
        let params = GameMediaParams {
            game: asobia_rpc::methods::GameId(EPIC_GAME.into()),
            id: first.clone(),
            size: MediaSize::Thumb,
            lang: None,
            retry: false,
        };
        assert!(media(EPIC_GAME, Mode::Normal, &params).is_ok());
        let hostile = about(&game(EPIC_GAME, "epic"), Mode::Hostile, None).unwrap();
        assert!(hostile.about.is_none() && hostile.screenshots.is_empty());
    }
}
