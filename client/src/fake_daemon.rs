//! A stand-in for the daemon, running inside the window process until the real daemon and
//! the pipe transport exist. It speaks the real protocol (`asobia-rpc`) over the in-memory
//! loopback and answers with a few made-up games. Nothing here reads the disk or the network.

use asobia_rpc::error::codes;
use asobia_rpc::methods::library::{
    GameDetails, GameGet, GameSummary, LibraryList, LibraryListResult, PlayState, Protection,
};
use asobia_rpc::methods::saves::{SavesList, SavesListResult, SnapshotKind, SnapshotSummary};
use asobia_rpc::methods::{GameId, GameRef, SnapshotId};
use asobia_rpc::transport::MemoryTransport;
use asobia_rpc::{Limits, Router, RpcError, Server, ServerInfo, loopback};
use jiff::{SignedDuration, Timestamp};

/// The event number every answer of the fake daemon is "taken at". Nothing ever changes.
const STATE_SEQ: u64 = 1;

/// Starts the fake daemon on one end of a loopback and returns the other end.
pub fn start() -> std::io::Result<MemoryTransport> {
    let (daemon_side, window_side) = loopback(Limits::default());
    let info = ServerInfo {
        name: "asobia-fake-daemon".into(),
        version: env!("CARGO_PKG_VERSION").into(),
        features: vec!["saves".into()],
    };
    let connection = Server::new(router(), info).connection(daemon_side);
    std::thread::Builder::new()
        .name("fake daemon".into())
        .spawn(move || connection.run())?;
    Ok(window_side)
}

fn router() -> Router {
    Router::new()
        .method::<LibraryList, _>(|_, _| {
            Ok(LibraryListResult {
                games: games(Timestamp::now()),
                state_seq: STATE_SEQ,
            })
        })
        .method::<GameGet, _>(|params: GameRef, _| {
            let game = find(&params.game)?;
            let snapshots = snapshots(&game);
            Ok(GameDetails {
                state: PlayState::Idle,
                snapshot_count: u32::try_from(snapshots.len()).unwrap_or(u32::MAX),
                last_snapshot: snapshots.into_iter().next(),
                game,
                state_seq: STATE_SEQ,
            })
        })
        .method::<SavesList, _>(|params: GameRef, _| {
            let game = find(&params.game)?;
            Ok(SavesListResult {
                snapshots: snapshots(&game),
                state_seq: STATE_SEQ,
            })
        })
}

fn find(id: &GameId) -> Result<GameSummary, RpcError> {
    games(Timestamp::now())
        .into_iter()
        .find(|g| &g.id == id)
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

fn games(now: Timestamp) -> Vec<GameSummary> {
    GAMES
        .iter()
        .map(
            |&(id, title, provider, installed, hours, since, seed, protection)| GameSummary {
                id: GameId(id.into()),
                title: title.into(),
                sort_title: sort_title(title),
                provider: provider.into(),
                installed,
                playtime_s: hours * 3600,
                last_played: since
                    .and_then(|h| now.checked_sub(SignedDuration::from_hours(h)).ok()),
                cover: None,
                seed_color: seed.map(str::to_string),
                protection,
            },
        )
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
    use asobia_rpc::{CallError, Client, NoParams};

    fn client() -> Client {
        let (client, _events) = Client::new(start().unwrap()).unwrap();
        client.hello("test", "0").unwrap();
        client
    }

    #[test]
    fn lists_made_up_games_over_the_real_protocol() {
        let list = client().call::<LibraryList>(&NoParams {}).unwrap();
        assert_eq!(list.games.len(), GAMES.len());
        assert!(list.games.iter().any(|g| g.provider == "manual"));
        assert_eq!(sort_title("The Ninth Lighthouse"), "ninth lighthouse");
    }

    #[test]
    fn game_get_and_unknown_games() {
        let client = client();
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
