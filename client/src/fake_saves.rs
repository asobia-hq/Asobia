//! The fake daemon's answers for the Saves page (protocol 1.6): made-up copies, places and
//! restores. Nothing is read or written on disk; a restore only waits a moment and says it
//! is done.
//!
//! | Method | Fake answer |
//! |---|---|
//! | `saves.overview` | every listed game that was played, with its two copies (`saves.list`) |
//! | `saves.locations` | Steam games: the storage API folder (Steam Cloud) and `<winDocuments>/My Games/<title>` (both layers); others: unknown |
//! | `saves.pin` | kept for the process |
//! | `saves.restore.plan` | two files to replace, one left to Steam Cloud; token [`PLAN`] |
//! | `saves.restore`, `saves.undo` | a job that ends `done` after [`RESTORE_TIME`]; a token other than [`PLAN`] ends `saves.plan_changed`; undo needs a restore first |

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use asobia_rpc::error::codes;
use asobia_rpc::method::{Method, NoParams, NoResult};
use asobia_rpc::methods::events::{JobProgress, JobProgressEvent, JobState};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::library::GameSummary;
use asobia_rpc::methods::saves::{
    ChangeAction, GameCopies, LocationSource, LocationsFrom, ManifestState, Notice, PinParams,
    PlanToken, PlanTotals, PlannedChange, RestoreParams, RestorePlan, RestoreTarget, SaveLocation,
    SaveLocations, SavesLocations, SavesOverview, SavesOverviewResult, SavesPin, SavesRestore,
    SavesRestorePlan, SavesUndo, SnapshotSummary,
};
use asobia_rpc::methods::{GameId, GameRef};
use asobia_rpc::{EventBus, Router, RpcError};

/// The token of every fake plan.
pub const PLAN: &str = "fake-plan";

/// How long a fake restore takes.
const RESTORE_TIME: Duration = Duration::from_millis(300);

/// The snapshot ids pinned in this process, and the games restored (undo needs one).
#[derive(Default)]
struct State {
    pinned: BTreeSet<String>,
    restored: BTreeSet<String>,
}

fn state() -> std::sync::MutexGuard<'static, State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    let lock = STATE.get_or_init(Mutex::default).lock();
    match lock {
        Ok(state) => state,
        Err(poisoned) => poisoned.into_inner(),
    }
}

/// A game's copies with this process's pins.
pub fn copies_of(game: &GameSummary) -> Vec<SnapshotSummary> {
    let pinned = state().pinned.clone();
    crate::fake_daemon::snapshots(game)
        .into_iter()
        .map(|mut s| {
            s.pinned = pinned.contains(&s.id.0);
            s
        })
        .collect()
}

/// The 1.6 `saves.*` methods (but `saves.list`, the fake daemon's own) on `router`.
pub fn methods(router: Router, library: Arc<Vec<GameSummary>>) -> Router {
    let (overview, places, pins, planner, restorer, undoer) = (
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        Arc::clone(&library),
        library,
    );
    router
        .method::<SavesOverview, _>(move |_: NoParams, _| {
            let mut games: Vec<GameCopies> = overview
                .iter()
                .filter_map(|g| {
                    let copies = copies_of(g);
                    let newest = copies.first()?;
                    Some(GameCopies {
                        game: g.id.clone(),
                        title: g.title.clone(),
                        copies: copies.len() as u32,
                        pinned: copies.iter().filter(|c| c.pinned).count() as u32,
                        last_at: newest.created_at,
                        bytes: newest.bytes,
                    })
                })
                .collect();
            games.sort_by_key(|g| std::cmp::Reverse(g.last_at));
            let bytes = games.iter().map(|g| g.bytes).sum();
            Ok(SavesOverviewResult { games, bytes })
        })
        .method::<SavesLocations, _>(move |params: GameRef, _| {
            let game = find(&places, &params.game)?;
            Ok(locations(&game))
        })
        .method::<SavesPin, _>(move |params: PinParams, _| {
            let game = find(&pins, &params.game)?;
            if !copies_of(&game).iter().any(|c| c.id == params.snapshot) {
                return Err(RpcError::new(codes::UNKNOWN_SNAPSHOT));
            }
            let mut state = state();
            if params.pinned {
                state.pinned.insert(params.snapshot.0);
            } else {
                state.pinned.remove(&params.snapshot.0);
            }
            Ok(NoResult {})
        })
        .method::<SavesRestorePlan, _>(move |params: RestoreTarget, _| {
            let game = find(&planner, &params.game)?;
            if !copies_of(&game).iter().any(|c| c.id == params.snapshot) {
                return Err(RpcError::new(codes::UNKNOWN_SNAPSHOT));
            }
            Ok(plan(&game, &params))
        })
        .method::<SavesRestore, _>(move |params: RestoreParams, ctx| {
            let game = find(&restorer, &params.game)?;
            if !copies_of(&game).iter().any(|c| c.id == params.snapshot) {
                return Err(RpcError::new(codes::UNKNOWN_SNAPSHOT));
            }
            let error = (params.plan.0 != PLAN).then(|| RpcError::new(codes::PLAN_CHANGED));
            Ok(run(ctx.events(), SavesRestore::NAME, game.id, error))
        })
        .method::<SavesUndo, _>(move |params: GameRef, ctx| {
            let game = find(&undoer, &params.game)?;
            if !state().restored.contains(&game.id.0) {
                return Err(RpcError::new(codes::NOTHING_TO_UNDO));
            }
            Ok(run(ctx.events(), SavesUndo::NAME, game.id, None))
        })
}

fn find(games: &[GameSummary], id: &GameId) -> Result<GameSummary, RpcError> {
    games
        .iter()
        .find(|g| &g.id == id)
        .cloned()
        .ok_or_else(|| RpcError::new(codes::UNKNOWN_GAME))
}

fn locations(game: &GameSummary) -> SaveLocations {
    let (from, rules) = if game.provider == "steam" {
        (
            LocationsFrom::Guessed,
            vec![
                SaveLocation {
                    rule: "<root>/userdata/<storeUserId>/<storeGameId>/remote".into(),
                    sources: vec![LocationSource::SteamCloud],
                },
                SaveLocation {
                    rule: format!("<winDocuments>/My Games/{}", game.title.replace('/', " ")),
                    sources: vec![LocationSource::SteamCloud, LocationSource::Ludusavi],
                },
            ],
        )
    } else {
        (LocationsFrom::None, Vec::new())
    };
    SaveLocations {
        game: game.id.clone(),
        from,
        rules,
        steam_partial: false,
        manifest: ManifestState::Ready,
    }
}

fn plan(game: &GameSummary, params: &RestoreTarget) -> RestorePlan {
    let change = |path: &str| PlannedChange {
        root: "winDocuments".into(),
        path: format!("My Games/{}/{path}", game.title.replace('/', " ")),
        action: ChangeAction::Replace,
    };
    let mut files = serde_json::Map::new();
    files.insert("files".into(), serde_json::json!(1));
    RestorePlan {
        game: game.id.clone(),
        snapshot: params.snapshot.clone(),
        plan: PlanToken(PLAN.into()),
        totals: PlanTotals {
            replace: 2,
            add: 0,
            remove: 0,
            unchanged: 1,
        },
        changes: vec![change("slot1.sav"), change("settings.ini")],
        warnings: if game.provider == "steam" {
            vec![Notice {
                kind: "saves.client_owned".into(),
                params: files,
            }]
        } else {
            Vec::new()
        },
    }
}

/// A job that waits a moment and ends `done`, or `failed` with `error`.
fn run(
    bus: &EventBus,
    operation: &'static str,
    game: GameId,
    error: Option<RpcError>,
) -> JobTicket {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let job = JobId(format!("fake-restore-{n}"));
    let (bus, ticket, game_id) = (bus.clone(), job.clone(), game.0.clone());
    let emit = move |state: JobState, error: Option<RpcError>| {
        let result = (state == JobState::Done)
            .then(|| serde_json::json!({ "undo": format!("{}-undo-{n}", game.0) }));
        let _ = bus.emit::<JobProgressEvent>(JobProgress {
            job: job.clone(),
            operation: operation.to_owned(),
            game: Some(game.clone()),
            state,
            done: 0,
            total: None,
            result,
            error,
        });
    };
    emit(JobState::Running, None);
    let restored = game_id;
    let spawned = std::thread::Builder::new()
        .name("fake restore".into())
        .spawn(move || {
            std::thread::sleep(RESTORE_TIME);
            match error {
                Some(error) => emit(JobState::Failed, Some(error)),
                None => {
                    // Undo is there once a restore of the game ran.
                    if operation == SavesRestore::NAME {
                        state().restored.insert(restored);
                    }
                    emit(JobState::Done, None)
                }
            }
        });
    if spawned.is_err() {
        crate::log("fake daemon: the restore thread could not start");
    }
    JobTicket { job: ticket }
}
