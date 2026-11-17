//! A stand-in for the daemon, running inside the window process until the real daemon and
//! the pipe transport exist. It speaks the real protocol (`asobia-rpc`) over the in-memory
//! loopback and answers with made-up games. Nothing here reads the disk or the network.
//!
//! `ASOBIA_FAKE` picks how it behaves, so the smoke test can try the window against a
//! daemon that is not friendly (see `scripts/smoke.ps1`):
//!
//! | Value | Behaviour |
//! |---|---|
//! | (unset) | eight ordinary games |
//! | `slow` | the first page of `library.list` takes 3 s |
//! | `fail` | the first `library.list` fails with `rpc.internal`; later ones work |
//! | `hostile` | adds games with markup, control characters and a 5000-character title, a duplicate id, an unknown provider, a broken colour and the largest playtime |
//! | `big` | `ASOBIA_FAKE_GAMES` generated games (default 30000), over many pages |

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use asobia_rpc::error::codes;
use asobia_rpc::methods::library::{
    GameDetails, GameGet, GameSummary, LIBRARY_PAGE_MAX, LibraryList, LibraryListParams,
    LibraryListResult, PlayState, Protection,
};
use asobia_rpc::methods::saves::{SavesList, SavesListResult, SnapshotKind, SnapshotSummary};
use asobia_rpc::methods::{GameId, GameRef, SnapshotId};
use asobia_rpc::transport::MemoryTransport;
use asobia_rpc::{CallContext, Limits, Router, RpcError, Server, ServerInfo, loopback};
use jiff::{SignedDuration, Timestamp};

/// How the fake daemon behaves (`ASOBIA_FAKE`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Normal,
    Slow,
    Fail,
    Hostile,
    Big(usize),
}

impl Mode {
    pub fn from_env() -> Self {
        match std::env::var("ASOBIA_FAKE").unwrap_or_default().as_str() {
            "slow" => Self::Slow,
            "fail" => Self::Fail,
            "hostile" => Self::Hostile,
            "big" => Self::Big(
                std::env::var("ASOBIA_FAKE_GAMES")
                    .ok()
                    .and_then(|n| n.parse().ok())
                    .unwrap_or(30_000),
            ),
            _ => Self::Normal,
        }
    }
}

/// Starts the fake daemon (in the mode of `ASOBIA_FAKE`) on one end of a loopback and
/// returns the other end.
pub fn start() -> std::io::Result<MemoryTransport> {
    start_in(Mode::from_env())
}

pub fn start_in(mode: Mode) -> std::io::Result<MemoryTransport> {
    let (daemon_side, window_side) = loopback(Limits::default());
    let info = ServerInfo {
        name: "asobia-fake-daemon".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        features: vec!["saves".into()],
    };
    let connection = Server::new(router(mode), info).connection(daemon_side);
    std::thread::Builder::new()
        .name("fake daemon".into())
        .spawn(move || connection.run())?;
    Ok(window_side)
}

fn router(mode: Mode) -> Router {
    let library = Arc::new(games(mode, Timestamp::now()));
    let failed_once = Arc::new(AtomicBool::new(false));
    let list = Arc::clone(&library);
    let get = Arc::clone(&library);
    let saves = library;
    Router::new()
        .method::<LibraryList, _>(move |params: LibraryListParams, ctx| {
            if mode == Mode::Fail && !failed_once.swap(true, Ordering::AcqRel) {
                return Err(RpcError::internal());
            }
            if mode == Mode::Slow && params.cursor.is_none() {
                wait(Duration::from_secs(3), ctx)?;
            }
            page(&list, &params, ctx.events().state_seq())
        })
        .method::<GameGet, _>(move |params: GameRef, ctx| {
            let state_seq = ctx.events().state_seq();
            let game = find(&get, &params.game)?;
            let snapshots = snapshots(&game);
            Ok(GameDetails {
                state: PlayState::Idle,
                snapshot_count: u32::try_from(snapshots.len()).unwrap_or(u32::MAX),
                last_snapshot: snapshots.into_iter().next(),
                game,
                state_seq,
            })
        })
        .method::<SavesList, _>(move |params: GameRef, ctx| {
            let state_seq = ctx.events().state_seq();
            let game = find(&saves, &params.game)?;
            Ok(SavesListResult {
                snapshots: snapshots(&game),
                state_seq,
            })
        })
}

/// Sleeps, but stops early (with `rpc.cancelled`) when the caller cancels or hangs up.
fn wait(time: Duration, ctx: &CallContext) -> Result<(), RpcError> {
    let start = Instant::now();
    while start.elapsed() < time {
        if ctx.is_cancelled() {
            return Err(RpcError::cancelled());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

/// One page of the library. The cursor is `<state_seq>:<offset>`; a cursor from another
/// `state_seq` is expired (the library changed), anything unreadable is invalid params.
fn page(
    games: &[GameSummary],
    params: &LibraryListParams,
    state_seq: u64,
) -> Result<LibraryListResult, RpcError> {
    let offset = match &params.cursor {
        None => 0,
        Some(cursor) => {
            let (seq, offset) = cursor
                .split_once(':')
                .and_then(|(s, o)| Some((s.parse::<u64>().ok()?, o.parse::<usize>().ok()?)))
                .ok_or_else(|| RpcError::new(codes::INVALID_PARAMS))?;
            if seq != state_seq {
                return Err(RpcError::new(codes::CURSOR_EXPIRED));
            }
            offset
        }
    };
    let limit = params
        .limit
        .unwrap_or(LIBRARY_PAGE_MAX)
        .clamp(1, LIBRARY_PAGE_MAX) as usize;
    let end = offset.saturating_add(limit).min(games.len());
    let slice = games.get(offset..end).unwrap_or(&[]);
    Ok(LibraryListResult {
        games: slice.to_vec(),
        state_seq,
        next_cursor: (end < games.len()).then(|| format!("{state_seq}:{end}")),
    })
}

fn find(games: &[GameSummary], id: &GameId) -> Result<GameSummary, RpcError> {
    games
        .iter()
        .find(|g| &g.id == id)
        .cloned()
        .ok_or_else(|| RpcError::new(codes::UNKNOWN_GAME))
}

/// One made-up game: (id, title, provider, installed, hours played, hours since last played,
/// source colour, protection).
type Row = (
    &'static str,
    &'static str,
    &'static str,
    bool,
    u64,
    Option<i64>,
    Option<&'static str>,
    Protection,
);

const GAMES: &[Row] = &[
    (
        "steam-900001",
        "Lantern Tide",
        "steam",
        true,
        61,
        Some(3),
        Some("#2f7f8f"),
        Protection::Protected,
    ),
    (
        "steam-900002",
        "Paper Comet",
        "steam",
        true,
        12,
        Some(30),
        Some("#c2563a"),
        Protection::Stale,
    ),
    (
        "steam-900003",
        "Moss and Iron",
        "steam",
        false,
        140,
        Some(24 * 40),
        Some("#5d7a3a"),
        Protection::Protected,
    ),
    (
        "local-0193a5e2-0001",
        "Quiet Orbit",
        "manual",
        true,
        3,
        Some(24 * 2),
        None,
        Protection::UnknownPaths,
    ),
    (
        "steam-900004",
        "Hollow Bell Station",
        "steam",
        true,
        0,
        None,
        Some("#6b4fa0"),
        Protection::NoSaves,
    ),
    (
        "steam-900005",
        "Saltwind Harbor",
        "steam",
        true,
        27,
        Some(24 * 9),
        Some("#d19a2e"),
        Protection::Partial,
    ),
    (
        "local-0193a5e2-0002",
        "Clockwork Garden",
        "manual",
        true,
        8,
        Some(24 * 400),
        None,
        Protection::Protected,
    ),
    (
        "steam-900006",
        "The Ninth Lighthouse",
        "steam",
        false,
        0,
        None,
        Some("#3a5fc2"),
        Protection::Off,
    ),
];

/// Ids of the hostile mode's extra games (the smoke test looks for them).
pub const HOSTILE_MARKUP_ID: &str = "local-hostile-markup";

fn games(mode: Mode, now: Timestamp) -> Vec<GameSummary> {
    let mut games: Vec<GameSummary> = GAMES
        .iter()
        .map(
            |&(id, title, provider, installed, hours, since, seed, protection)| GameSummary {
                id: GameId(id.into()),
                title: title.into(),
                sort_title: sort_title(title),
                provider: provider.into(),
                provider_name: (provider == "steam").then(|| "Steam".into()),
                installed,
                playtime_s: hours * 3600,
                last_played: since
                    .and_then(|h| now.checked_sub(SignedDuration::from_hours(h)).ok()),
                cover: None,
                seed_color: seed.map(str::to_string),
                protection,
            },
        )
        .collect();
    match mode {
        Mode::Hostile => games.extend(hostile(&games)),
        Mode::Big(n) => games = big(&games, n),
        Mode::Normal | Mode::Slow | Mode::Fail => {}
    }
    games
}

/// Games no real daemon should send, and the window must survive anyway.
fn hostile(base: &[GameSummary]) -> Vec<GameSummary> {
    let template = base.first().cloned();
    let Some(template) = template else {
        return Vec::new();
    };
    let make = |id: &str, title: String| GameSummary {
        id: GameId(id.into()),
        sort_title: title.to_lowercase(),
        title,
        ..template.clone()
    };
    let mut markup = make(
        HOSTILE_MARKUP_ID,
        // A title that would fetch a URL and turn bold if it were read as rich text.
        "<img src='http://127.0.0.1:9/beacon.png'>Evil <b>Bold</b>".into(),
    );
    markup.sort_title = "aaa markup".into();
    markup.seed_color = Some("#+12345".into());
    let mut long = make("local-hostile-long", "W".repeat(5000));
    long.sort_title = "aab long".into();
    let mut control = make(
        "local-hostile-control",
        "Line\nbreak\u{0}and\u{7}bell".into(),
    );
    control.sort_title = "aac control".into();
    let mut duplicate = base[1 % base.len()].clone();
    duplicate.title = "Duplicate id".into();
    let mut future = make("plugin-x-1", "Ёлка Café".into());
    future.provider = "plugin.example".into();
    future.provider_name = Some("<i>Example</i> store".into());
    future.playtime_s = u64::MAX;
    vec![markup, long, control, duplicate, future]
}

/// `n` games made from the ordinary ones, with distinct ids and titles.
fn big(base: &[GameSummary], n: usize) -> Vec<GameSummary> {
    (0..n)
        .map(|i| {
            let mut game = base[i % base.len()].clone();
            game.id = GameId(format!("local-big-{i}"));
            game.title = format!("{} {i}", game.title);
            game.sort_title = sort_title(&game.title);
            game
        })
        .collect()
}

/// Lower case without a leading "the", as the daemon will do it.
fn sort_title(title: &str) -> String {
    let lower = title.to_lowercase();
    lower
        .strip_prefix("the ")
        .map(str::to_string)
        .unwrap_or(lower)
}

/// Two snapshots for every played game, none for the others.
fn snapshots(game: &GameSummary) -> Vec<SnapshotSummary> {
    let Some(last) = game.last_played else {
        return Vec::new();
    };
    [(SnapshotKind::PostExit, 0), (SnapshotKind::PreLaunch, 2)]
        .into_iter()
        .enumerate()
        .map(|(i, (kind, hours_before))| SnapshotSummary {
            id: SnapshotId(format!("{}-snap-{i}", game.id.0)),
            kind,
            created_at: last
                .checked_sub(SignedDuration::from_hours(hours_before))
                .unwrap_or(last),
            label: None,
            pinned: false,
            complete: true,
            files: 3,
            bytes: 184_320,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_rpc::methods::library::GameGet;
    use asobia_rpc::{CallError, Client};

    fn client(mode: Mode) -> Client {
        let (client, _events) = Client::new(start_in(mode).unwrap()).unwrap();
        client.hello("test", "0").unwrap();
        client
    }

    #[test]
    fn lists_made_up_games_over_the_real_protocol() {
        let list = client(Mode::Normal)
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        assert_eq!(list.games.len(), GAMES.len());
        assert_eq!(list.next_cursor, None);
        assert!(list.games.iter().any(|g| g.provider == "manual"));
        assert_eq!(sort_title("The Ninth Lighthouse"), "ninth lighthouse");
    }

    #[test]
    fn pages_follow_the_cursor_and_respect_the_cap() {
        let client = client(Mode::Big(4500));
        let first = client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
        assert_eq!(first.games.len(), LIBRARY_PAGE_MAX as usize);
        let huge = client
            .call::<LibraryList>(&LibraryListParams {
                cursor: first.next_cursor.clone(),
                limit: Some(u32::MAX),
            })
            .unwrap();
        assert_eq!(huge.games.len(), LIBRARY_PAGE_MAX as usize);
        let last = client
            .call::<LibraryList>(&LibraryListParams {
                cursor: huge.next_cursor,
                limit: None,
            })
            .unwrap();
        assert_eq!(last.games.len(), 500);
        assert_eq!(last.next_cursor, None);
    }

    #[test]
    fn a_cursor_from_another_state_is_expired_and_garbage_is_invalid() {
        let games = games(Mode::Big(10), Timestamp::now());
        let params = |cursor: &str| LibraryListParams {
            cursor: Some(cursor.into()),
            limit: None,
        };
        let kind = |cursor: &str| page(&games, &params(cursor), 1).unwrap_err().kind;
        assert_eq!(kind("0:5"), "library.cursor_expired");
        assert_eq!(kind("x"), "rpc.invalid_params");
        assert_eq!(page(&games, &params("1:5"), 1).unwrap().games.len(), 5);
        assert!(page(&games, &params("1:99"), 1).unwrap().games.is_empty());
    }

    #[test]
    fn fail_mode_fails_once() {
        let client = client(Mode::Fail);
        let err = client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "rpc.internal"));
        client
            .call::<LibraryList>(&LibraryListParams::default())
            .unwrap();
    }

    #[test]
    fn game_get_and_unknown_games() {
        let client = client(Mode::Normal);
        let details = client
            .call::<GameGet>(&GameRef {
                game: GameId("steam-900001".into()),
            })
            .unwrap();
        assert_eq!(details.snapshot_count, 2);
        let err = client
            .call::<GameGet>(&GameRef {
                game: GameId("steam-1".into()),
            })
            .unwrap_err();
        assert!(matches!(err, CallError::Rpc(e) if e.kind == "library.unknown_game"));
    }
}
