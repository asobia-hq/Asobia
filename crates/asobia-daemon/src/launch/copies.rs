//! The copies of the saves, for the window's Saves page: `saves.overview`,
//! `saves.list`, `saves.locations` and `saves.pin` (1.6) answer at once;
//! `saves.restore.plan` answers at once, `saves.restore` and `saves.undo` run as a
//! job on a thread of their own.
//!
//! A restore follows `docs/spec/restore.md`, "The flow":
//!
//! ```text
//! the game is in the library, Asobia does not follow it now, its launch lock is free
//!   (held for the whole restore), no program runs from its folder
//! scan with the game's rules (the user's, else the guessed layers) -> complete?
//! plan (saves.restore.plan) -> token: a digest of the plan and the files' times
//! saves.restore: plan again, the token must be the same (else saves.plan_changed)
//!   -> an undo copy of the same scan (pre_restore, must be complete)
//!   -> the database's record "started" -> Vault::restore -> "done" | "failed"
//! saves.undo: the undo copy of the last restore that ran, put back the same way
//! ```
//!
//! Nothing here holds the vault open longer than one call or one restore, and no
//! message or log line carries a path.

use std::fs::File;
use std::thread;

use asobia_core::launch::{NEVER_THE_GAME, Watch, usable_dir};
use asobia_launch_host::{GameSaves, LockRefused, SaveHome, take_game_lock};
use asobia_rpc::EventBus;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::events::{JobProgress, JobProgressEvent, JobState};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::saves::{
    ChangeAction, GameCopies, LocationSource, LocationsFrom, ManifestState as WireManifest, Notice,
    PinParams, PlanToken, PlanTotals, PlannedChange, RestoreParams, RestorePlan as WirePlan,
    RestoreTarget, SaveLocation, SaveLocations, SavesListResult, SavesOverviewResult, SnapshotKind,
    SnapshotSummary,
};
use asobia_rpc::methods::{GameId, SnapshotId};
use asobia_saves::{
    GameKey, ManifestRef, NewSnapshot, ReadOptions, RestorePlan, SavesError, ScanReport,
    ScanWarning, SnapshotKind as VaultKind, SnapshotManifest, StdFs, Vault,
};
use asobia_store::{RestoreRecord, RestoreState, StoredCopy};
use jiff::Timestamp;
use uuid::Uuid;

use super::Launcher;
use super::home::{self, DaemonHome, PlaceholderValues};
use crate::save_sources::{Located, ManifestState, Source};

/// The operation names restore jobs carry in `job.progress`.
const RESTORE: &str = "saves.restore";
const UNDO: &str = "saves.undo";

/// The marker every vault has (`docs/spec/vault-format.md`).
const VAULT_MARKER: &str = "VAULT";

impl Launcher {
    /// A game the library shows, as a vault key.
    fn shown_game(&self, id: &GameId) -> Result<GameKey, RpcError> {
        if !self.setup.library.view().games.iter().any(|g| &g.id == id) {
            return Err(RpcError::new(codes::UNKNOWN_GAME));
        }
        GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))
    }

    /// The vault, `None` when there is none yet (no copy was ever made).
    fn vault(&self) -> Result<Option<Vault>, RpcError> {
        if !self.setup.vault_dir.join(VAULT_MARKER).is_file() {
            return Ok(None);
        }
        Vault::open(&self.setup.vault_dir).map(Some).map_err(|e| {
            self.setup
                .log
                .line(&format!("saves: the vault could not be opened: {e}"));
            RpcError::new(codes::VAULT_UNAVAILABLE)
        })
    }

    /// Where the game's saves are, as `saves.locations` and a restore see it.
    fn located(&self, key: &GameKey) -> Result<(asobia_saves::GameInfo, Located), RpcError> {
        home::locate(
            &self.setup.store,
            &self.setup.data_dir,
            key,
            &self.setup.sources,
        )
        .map_err(|m| {
            self.setup.log.line(&format!("saves: {m}"));
            RpcError::new(codes::VAULT_UNAVAILABLE)
        })
    }

    /// `saves.locations`.
    pub fn saves_locations(&self, id: &GameId) -> Result<SaveLocations, RpcError> {
        let key = self.shown_game(id)?;
        let (_, located) = self.located(&key)?;
        let from = match located.rules.first().map(|r| r.sources.as_slice()) {
            None => LocationsFrom::None,
            Some([Source::User, ..]) => LocationsFrom::User,
            Some(_) => LocationsFrom::Guessed,
        };
        let rules = located
            .rules
            .iter()
            .map(|r| SaveLocation {
                rule: r.rule.as_str().to_owned(),
                sources: r
                    .sources
                    .iter()
                    .map(|s| match s {
                        Source::User => LocationSource::User,
                        Source::SteamCloud => LocationSource::SteamCloud,
                        Source::Ludusavi => LocationSource::Ludusavi,
                    })
                    .collect(),
            })
            .collect();
        let manifest = match self.setup.sources.manifest_state() {
            ManifestState::Loading => WireManifest::Loading,
            ManifestState::Ready => WireManifest::Ready,
            ManifestState::Unavailable => WireManifest::Unavailable,
        };
        Ok(SaveLocations {
            game: id.clone(),
            from,
            rules,
            steam_partial: located.steam_partial,
            manifest,
        })
    }

    /// `saves.list`: the copies of one game, newest first. A copy whose manifest
    /// cannot be read is left out (`asobia saves verify` tells more).
    pub fn saves_list(&self, id: &GameId) -> Result<SavesListResult, RpcError> {
        let key = self.shown_game(id)?;
        let Some(vault) = self.vault()? else {
            return Ok(SavesListResult {
                snapshots: Vec::new(),
                state_seq: 0,
            });
        };
        let mut snapshots = copies_of(&vault, &key)?;
        snapshots.reverse();
        Ok(SavesListResult {
            snapshots: snapshots.into_iter().map(|(_, s)| s).collect(),
            state_seq: 0,
        })
    }

    /// `saves.overview`: every game with copies, the newest copy first. A game the
    /// library no longer shows is listed with its key as title (its saves are still
    /// there).
    pub fn saves_overview(&self) -> Result<SavesOverviewResult, RpcError> {
        let Some(vault) = self.vault()? else {
            return Ok(SavesOverviewResult {
                games: Vec::new(),
                bytes: 0,
            });
        };
        let view = self.setup.library.view();
        let mut keys: Vec<GameKey> = vault
            .list_manifests()
            .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?
            .into_iter()
            .map(|m| m.game)
            .collect();
        keys.dedup();
        let mut games = Vec::new();
        for key in keys {
            let copies = copies_of(&vault, &key)?;
            let Some((_, newest)) = copies.last() else {
                continue;
            };
            let title = view
                .games
                .iter()
                .find(|g| g.id.0 == key.as_str())
                .map_or_else(|| key.as_str().to_owned(), |g| g.title.clone());
            games.push(GameCopies {
                game: GameId(key.as_str().to_owned()),
                title,
                copies: u32::try_from(copies.len()).unwrap_or(u32::MAX),
                pinned: u32::try_from(copies.iter().filter(|(_, s)| s.pinned).count())
                    .unwrap_or(u32::MAX),
                last_at: newest.created_at,
                bytes: newest.bytes,
            });
        }
        games.sort_by_key(|g| std::cmp::Reverse(g.last_at));
        let bytes = games.iter().map(|g| g.bytes).sum();
        Ok(SavesOverviewResult { games, bytes })
    }

    /// `saves.pin`.
    pub fn saves_pin(&self, params: &PinParams) -> Result<(), RpcError> {
        let key = self.shown_game(&params.game)?;
        let vault = self
            .vault()?
            .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
        let target = find_copy(&vault, &key, &params.snapshot)?;
        let done = if params.pinned {
            vault.pin(&target, Timestamp::now())
        } else {
            vault.unpin(&target)
        };
        done.map_err(|e| {
            self.setup.log.line(&format!("saves: pin not saved: {e}"));
            RpcError::new(codes::VAULT_UNAVAILABLE)
        })
    }

    /// `saves.restore.plan`: what putting the copy back would change. Changes nothing.
    pub fn restore_plan(&self, params: &RestoreTarget) -> Result<WirePlan, RpcError> {
        let key = self.shown_game(&params.game)?;
        let _lock = self.hold_for_saves(&key)?;
        let work = self.prepare(&key)?;
        let vault = self
            .vault()?
            .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
        let target = find_copy(&vault, &key, &params.snapshot)?;
        let (report, plan) = work.scan_and_plan(&vault, &target, &self.setup.log)?;
        Ok(wire_plan(&params.game, &params.snapshot, &report, &plan))
    }

    /// `saves.restore`: the job; the checks that answer at once come first.
    pub fn restore(
        self: &std::sync::Arc<Self>,
        params: &RestoreParams,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let key = self.shown_game(&params.game)?;
        let lock = self.hold_for_saves(&key)?;
        let vault = self
            .vault()?
            .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
        let target = find_copy(&vault, &key, &params.snapshot)?;
        drop(vault);
        let token = params.plan.clone();
        self.spawn_restore(
            RESTORE,
            params.game.clone(),
            key,
            lock,
            target,
            Some(token),
            bus,
        )
    }

    /// `saves.undo`: puts back the undo copy of the last restore that ran.
    pub fn undo(
        self: &std::sync::Arc<Self>,
        id: &GameId,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let key = self.shown_game(id)?;
        let lock = self.hold_for_saves(&key)?;
        let vault = self.vault()?.ok_or(RpcError::new(codes::NOTHING_TO_UNDO))?;
        let work = self.prepare(&key)?;
        let last = work
            .home
            .last_restore(vault.id(), &key)
            .map_err(|m| {
                self.setup.log.line(&format!("saves: {m}"));
                RpcError::new(codes::VAULT_UNAVAILABLE)
            })?
            .filter(|r| r.ran)
            .ok_or(RpcError::new(codes::NOTHING_TO_UNDO))?;
        let target = find_copy(&vault, &key, &SnapshotId(last.pre_restore.to_string()))
            .map_err(|_| RpcError::new(codes::NOTHING_TO_UNDO))?;
        drop(vault);
        self.spawn_restore(UNDO, id.clone(), key, lock, target, None, bus)
    }

    /// The game's launch lock, refused while Asobia follows the game or another
    /// program holds it.
    fn hold_for_saves(&self, key: &GameKey) -> Result<File, RpcError> {
        let id = GameId(key.as_str().to_owned());
        if self.slots().contains_key(&id) {
            return Err(RpcError::new(codes::GAME_RUNNING));
        }
        match take_game_lock(&self.setup.data_dir, key) {
            Ok(lock) => Ok(lock),
            Err(LockRefused::Busy) => Err(RpcError::new(codes::GAME_BUSY)),
            Err(LockRefused::Failed(message)) => {
                self.setup.log.line(&format!("saves: {message}"));
                Err(RpcError::new(codes::GAME_BUSY))
            }
        }
    }

    /// The game's copy (installed first), its rules and its placeholders.
    fn prepare(&self, key: &GameKey) -> Result<Work, RpcError> {
        let owned = key.clone();
        let copies = self
            .setup
            .store
            .read(move |r| r.copies_of_game(&owned))
            .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?;
        let copy = best_copy(copies);
        let (info, located) = self.located(key)?;
        let values = PlaceholderValues {
            store_user_ids: copy
                .as_ref()
                .map(|c| self.setup.sources.store_user_ids(&c.provider.0))
                .unwrap_or_default(),
            game: located.game_values.clone(),
        };
        let home = DaemonHome::new(
            self.setup.store.clone(),
            &self.setup.data_dir,
            &self.setup.vault_dir,
            copy.as_ref().map(|c| &c.record),
            &values,
        );
        if located.is_empty() {
            return Err(RpcError::new(codes::UNKNOWN_PATHS));
        }
        // Not under a running game, even one Asobia did not start.
        let os = asobia_platform::host_os();
        let dirs: Vec<_> = copy
            .as_ref()
            .and_then(|c| c.record.install.installation())
            .map(|i| i.dir.clone())
            .into_iter()
            .filter(|d| usable_dir(d, os))
            .collect();
        if !dirs.is_empty() {
            let watch = Watch {
                dirs,
                exclude: NEVER_THE_GAME.iter().map(|n| (*n).to_owned()).collect(),
            };
            let mut processes = (self.setup.world.processes)();
            match processes.running_in(&watch) {
                Ok(false) => {}
                Ok(true) => return Err(RpcError::new(codes::GAME_RUNNING)),
                Err(_) => return Err(RpcError::new(codes::GAME_BUSY)),
            }
        }
        Ok(Work {
            home,
            saves: GameSaves {
                info,
                rules: located.save_rules(),
                exclusions: located.exclusions,
            },
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one call site per method; a struct would only move the list"
    )]
    fn spawn_restore(
        self: &std::sync::Arc<Self>,
        operation: &'static str,
        game: GameId,
        key: GameKey,
        lock: File,
        target: ManifestRef,
        token: Option<PlanToken>,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let job = JobId(Uuid::now_v7().to_string());
        let launcher = std::sync::Arc::clone(self);
        let thread_bus = bus.clone();
        let (thread_job, thread_game) = (job.clone(), game.clone());
        emit(bus, operation, &job, &game, JobState::Running, None, None);
        let spawned = thread::Builder::new()
            .name("restore".into())
            .spawn(move || {
                let outcome = launcher.run_restore(&key, &target, token.as_ref());
                drop(lock);
                match outcome {
                    Ok(undo) => emit(
                        &thread_bus,
                        operation,
                        &thread_job,
                        &thread_game,
                        JobState::Done,
                        Some(serde_json::json!({ "undo": undo.to_string() })),
                        None,
                    ),
                    Err(error) => emit(
                        &thread_bus,
                        operation,
                        &thread_job,
                        &thread_game,
                        JobState::Failed,
                        None,
                        Some(error),
                    ),
                }
            });
        if spawned.is_err() {
            return Err(RpcError::internal());
        }
        Ok(JobTicket { job })
    }

    /// The restore itself: plan again, an undo copy, the record, the restore.
    /// Returns the undo copy's id.
    fn run_restore(
        &self,
        key: &GameKey,
        target: &ManifestRef,
        token: Option<&PlanToken>,
    ) -> Result<Uuid, RpcError> {
        let log = &self.setup.log;
        let work = self.prepare(key)?;
        let vault = self
            .vault()?
            .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
        let (report, plan) = work.scan_and_plan(&vault, target, log)?;
        if let Some(token) = token
            && plan_token(&report, &plan) != *token
        {
            return Err(RpcError::new(codes::PLAN_CHANGED));
        }
        let target_id = vault
            .read_manifest(target)
            .map_err(|_| RpcError::new(codes::UNKNOWN_SNAPSHOT))?
            .id;
        let info = work
            .new_snapshot(&format!("before restoring {target_id}"))
            .map_err(|m| {
                log.line(&format!("saves: {m}"));
                RpcError::new(codes::RESTORE_FAILED)
            })?;
        let pre = vault
            .capture_scan(info, &report, &ReadOptions::default())
            .map_err(|e| {
                log.line(&format!("saves: the undo copy failed: {e}"));
                RpcError::new(codes::RESTORE_FAILED)
            })?;
        if !pre.complete {
            return Err(RpcError::new(codes::SCAN_INCOMPLETE));
        }
        let mut record = RestoreRecord {
            game: key.clone(),
            target: target_id,
            pre_restore: pre.id,
            state: RestoreState::Started,
            at: Timestamp::now(),
        };
        // Written first: if the daemon stops during the restore, undo must know that
        // nobody can tell what happened.
        self.put_record(&record)
            .map_err(|()| RpcError::new(codes::RESTORE_FAILED))?;
        let result = vault.restore(target, &manifest_ref(&pre), &report, work.home.places());
        record.state = if result.is_ok() {
            RestoreState::Done
        } else {
            RestoreState::Failed
        };
        if self.put_record(&record).is_err() {
            log.line("saves: the end of a restore could not be recorded");
        }
        match result {
            Ok(summary) => {
                log.line(&format!(
                    "saves: restored ({} replaced, {} added, {} removed)",
                    summary.replaced, summary.added, summary.removed
                ));
                Ok(pre.id)
            }
            Err(e) => {
                log.line(&format!("saves: restore failed: {e}"));
                Err(RpcError::new(codes::RESTORE_FAILED))
            }
        }
    }

    fn put_record(&self, record: &RestoreRecord) -> Result<(), ()> {
        let record = record.clone();
        self.setup
            .store
            .write(move |w| w.put_restore(&record))
            .map_err(|e| {
                self.setup
                    .log
                    .line(&format!("saves: restore record not saved: {}", e.key()));
            })
    }
}

/// One restore's view of a game.
struct Work {
    home: DaemonHome,
    saves: GameSaves,
}

impl Work {
    /// A fresh scan and the plan of putting `target` back over it. Refuses a scan
    /// that missed files (they could change without being in the undo copy) and a
    /// rule that takes a whole known folder (other programs' files there could go).
    fn scan_and_plan(
        &self,
        vault: &Vault,
        target: &ManifestRef,
        log: &crate::log::Log,
    ) -> Result<(ScanReport, RestorePlan), RpcError> {
        let report = asobia_launch_host::saves::scan(&self.home, &self.saves);
        let whole = report
            .warnings
            .iter()
            .any(|w| matches!(w, ScanWarning::WholeKnownFolder(_)));
        if whole || !report.looks_complete() {
            return Err(RpcError::new(codes::SCAN_INCOMPLETE));
        }
        let plan = vault
            .plan_restore(target, &report, self.home.places())
            .map_err(|e| match e {
                // An unfinished restore of this game waits for its recovery.
                SavesError::RestorePending => RpcError::new(codes::GAME_BUSY),
                other => {
                    log.line(&format!("saves: no plan: {other}"));
                    RpcError::new(codes::RESTORE_FAILED)
                }
            })?;
        Ok((report, plan))
    }

    fn new_snapshot(&self, label: &str) -> Result<NewSnapshot, String> {
        Ok(NewSnapshot {
            game: self.saves.info.clone(),
            device: self.home.device_id()?,
            created_at: Timestamp::now(),
            kind: VaultKind::PreRestore,
            session: None,
            parent: None,
            label: Some(label.to_owned()),
            context: std::collections::BTreeMap::from([
                ("asobia".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
                ("source".to_owned(), "daemon restore".to_owned()),
            ]),
            roots: std::collections::BTreeMap::new(),
        })
    }
}

/// The copy of a game a restore takes its folders from: an installed one, else one
/// the last scan saw, else any.
fn best_copy(copies: Vec<StoredCopy>) -> Option<StoredCopy> {
    let rank = |c: &StoredCopy| {
        (
            c.removed_at.is_none() && c.record.install.installation().is_some(),
            c.removed_at.is_none(),
        )
    };
    copies.into_iter().max_by_key(rank)
}

fn manifest_ref(manifest: &SnapshotManifest) -> ManifestRef {
    ManifestRef {
        game: manifest.game.key.clone(),
        file_name: manifest.file_name(),
    }
}

/// The game's copies with their summaries, oldest first.
fn copies_of(
    vault: &Vault,
    key: &GameKey,
) -> Result<Vec<(ManifestRef, SnapshotSummary)>, RpcError> {
    let refs = vault
        .list_game_manifests(key)
        .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?;
    let pinned = vault.pinned_snapshots(key).unwrap_or_default();
    let mut out = Vec::new();
    for r in refs {
        let Ok(manifest) = vault.read_manifest(&r) else {
            continue;
        };
        let summary = SnapshotSummary {
            id: SnapshotId(manifest.id.to_string()),
            kind: wire_kind(manifest.kind),
            created_at: manifest.created_at,
            label: manifest.label.clone(),
            pinned: pinned.contains(&r.file_name),
            complete: manifest.complete,
            files: u64::try_from(manifest.entries.len()).unwrap_or(u64::MAX),
            bytes: manifest.entries.iter().map(|e| e.size).sum(),
        };
        out.push((r, summary));
    }
    Ok(out)
}

/// The manifest of the game's copy with this id.
fn find_copy(vault: &Vault, key: &GameKey, id: &SnapshotId) -> Result<ManifestRef, RpcError> {
    let wanted = Uuid::parse_str(&id.0).map_err(|_| RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
    vault
        .list_game_manifests(key)
        .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?
        .into_iter()
        .find(|r| asobia_launch_host::saves::snapshot_id_of(&r.file_name) == Some(wanted))
        .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))
}

fn wire_kind(kind: VaultKind) -> SnapshotKind {
    match kind {
        VaultKind::PreLaunch => SnapshotKind::PreLaunch,
        VaultKind::PostExit => SnapshotKind::PostExit,
        VaultKind::PreRestore => SnapshotKind::PreRestore,
        VaultKind::Manual => SnapshotKind::Manual,
        VaultKind::ExternalChange => SnapshotKind::ExternalChange,
        VaultKind::Baseline => SnapshotKind::Baseline,
        VaultKind::Unknown => SnapshotKind::Unknown,
    }
}

/// A digest of what the plan was made from: the plan itself and the times and sizes
/// of the files the scan found now. Equal tokens: nothing changed in between.
fn plan_token(report: &ScanReport, plan: &RestorePlan) -> PlanToken {
    let mut hasher = blake3::Hasher::new();
    hasher.update(format!("{plan:?}").as_bytes());
    hasher.update(format!("{:?}", asobia_saves::fingerprint(&StdFs, report)).as_bytes());
    PlanToken(hasher.finalize().to_hex()[..32].to_owned())
}

fn wire_plan(
    game: &GameId,
    snapshot: &SnapshotId,
    report: &ScanReport,
    plan: &RestorePlan,
) -> WirePlan {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    let mut changes = Vec::new();
    for (files, action) in [
        (&plan.replace, ChangeAction::Replace),
        (&plan.add, ChangeAction::Add),
        (&plan.remove, ChangeAction::Remove),
    ] {
        changes.extend(files.iter().map(|f| PlannedChange {
            root: f.root.as_str().to_owned(),
            path: f.path.as_str().to_owned(),
            action,
        }));
    }
    WirePlan {
        game: game.clone(),
        snapshot: snapshot.clone(),
        plan: plan_token(report, plan),
        totals: PlanTotals {
            replace: count(plan.replace.len()),
            add: count(plan.add.len()),
            remove: count(plan.remove.len()),
            unchanged: count(plan.unchanged.len()),
        },
        changes,
        warnings: plan_notices(plan),
    }
}

/// What the user should read before saying yes: files left to the store's cloud,
/// files no rule reaches now, a copy that missed files.
fn plan_notices(plan: &RestorePlan) -> Vec<Notice> {
    let mut notices = Vec::new();
    let mut add = |kind: &str, files: usize| {
        if files > 0 {
            let mut params = serde_json::Map::new();
            params.insert("files".into(), serde_json::json!(files));
            notices.push(Notice {
                kind: kind.to_owned(),
                params,
            });
        }
    };
    add("saves.client_owned", plan.client_owned.len());
    add("saves.not_restored", plan.not_restored.len());
    if !plan.snapshot_complete {
        add("saves.copy_incomplete", 1);
    }
    notices
}

fn emit(
    bus: &EventBus,
    operation: &str,
    job: &JobId,
    game: &GameId,
    state: JobState,
    result: Option<serde_json::Value>,
    error: Option<RpcError>,
) {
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
}
