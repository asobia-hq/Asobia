//! The copies of the saves, for the window's Saves page: `saves.overview`,
//! `saves.list`, `saves.locations` and `saves.pin` (1.6) answer at once;
//! `saves.restore.plan` answers at once, `saves.restore`, `saves.undo` and
//! `saves.snapshot` (a copy on request) run as a job on a thread of their own.
//!
//! The page shows the games of the library and the games no longer in it whose copies
//! are still in the vault: those can be put back too, when their rules are known (the
//! user's, or the guessed layers by the external ids the database still has); otherwise
//! the answer is `saves.unknown_paths`.
//!
//! A restore follows `docs/spec/restore.md`, "The flow":
//!
//! ```text
//! the game is in the library or has copies, Asobia does not follow it now, its launch
//!   lock is free (held for the whole restore), no program runs from its folder
//! an unfinished restore of the game (a crash) is settled first: Vault::recover_restores_of
//! scan with the game's rules (the user's, else the guessed layers) -> complete?
//! a Steam game: does Steam run? (read-only; D27: its cloud folder waits while it does)
//! plan (saves.restore.plan) -> token: a digest of the plan and the files' times
//! saves.restore: plan again, the token must be the same (else saves.plan_changed)
//!   -> an undo copy of the same scan (pre_restore, must be complete)
//!   -> the database's record "started" -> Steam asked again -> Vault::restore_with
//!   -> "done" (with how many cloud files wait for Steam to close) | "failed"
//! saves.undo: the undo copy of the last restore that ran, put back the same way
//! saves.snapshot: the same checks and lock, a scan, a copy of kind "manual" (none when
//!   nothing changed since the newest copy)
//! at start, after the first scan: every game with an unfinished restore is settled
//! ```
//!
//! Nothing here holds the vault open longer than one call or one restore, and no
//! message or log line carries a path.

use std::fs::File;
use std::thread;

use asobia_api::HostPath;
use asobia_core::launch::{NEVER_THE_GAME, Watch, usable_dir};
use asobia_launch_host::{GameSaves, LockRefused, SaveHome, take_game_lock};
use asobia_provider_steam::STEAM_PROVIDER_ID;
use asobia_rpc::EventBus;
use asobia_rpc::RpcError;
use asobia_rpc::error::codes;
use asobia_rpc::methods::events::{JobProgress, JobProgressEvent, JobState};
use asobia_rpc::methods::jobs::{JobId, JobTicket};
use asobia_rpc::methods::saves::{
    ChangeAction, GameCopies, LocationSource, LocationsFrom, ManifestState as WireManifest, Notice,
    PinParams, PlanToken, PlanTotals, PlannedChange, RestoreParams, RestorePlan as WirePlan,
    RestoreTarget, SaveLocation, SaveLocations, SavesListResult, SavesOverviewResult, SnapshotKind,
    SnapshotParams, SnapshotSummary,
};
use asobia_rpc::methods::{GameId, SnapshotId};
use asobia_saves::{
    Anchor, GameKey, ManifestRef, NewSnapshot, ReadOptions, RestoreOptions, RestorePlan,
    SavesError, ScanReport, ScanWarning, SnapshotKind as VaultKind, SnapshotManifest, StdFs,
    StoreClient, Vault,
};
use asobia_store::{RestoreRecord, RestoreState, StoredCopy};
use jiff::Timestamp;
use uuid::Uuid;

use super::home::{self, DaemonHome, PlaceholderValues};
use super::{EngineFiles, EngineKeeps, Launcher};
use crate::save_sources::{Located, ManifestState, Source};

/// The operation names the jobs carry in `job.progress`.
const RESTORE: &str = "saves.restore";
const UNDO: &str = "saves.undo";
const SNAPSHOT: &str = "saves.snapshot";

/// How long a call waits for the vault while another call of the daemon holds it.
const VAULT_BUSY_WAIT: std::time::Duration = std::time::Duration::from_secs(3);

/// The longest label a copy on request takes, in characters.
const MAX_LABEL_CHARS: usize = 200;

/// The marker every vault has (`docs/spec/vault-format.md`).
const VAULT_MARKER: &str = "VAULT";

/// The manifest's `source` of a copy on request.
const MANUAL_SOURCE: &str = "daemon copy";

/// The manifest's `source` of the copy before an uninstall (`docs/spec/install.md`).
const UNINSTALL_SOURCE: &str = "before uninstall";

/// The copy of the saves an uninstall demands (`install.md`, "Uninstalling").
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UninstallCopy {
    /// A complete copy, or no uninstall.
    Required,
    /// A copy, even one that misses files.
    AllowIncomplete,
    /// No copy: the user said so.
    Skip,
}

impl Launcher {
    /// A game the Saves page may show, as a vault key: one the library shows, or one
    /// whose copies are still in the vault (no longer in the library; its saves stay).
    fn shown_game(&self, id: &GameId) -> Result<GameKey, RpcError> {
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        if self.setup.library.view().games.iter().any(|g| &g.id == id) {
            return Ok(key);
        }
        let has_copies = self
            .vault()?
            .is_some_and(|v| v.list_game_manifests(&key).is_ok_and(|m| !m.is_empty()));
        if has_copies {
            Ok(key)
        } else {
            Err(RpcError::new(codes::UNKNOWN_GAME))
        }
    }

    /// Settles an unfinished restore of the game (a restore cut off by a crash or a
    /// stop): rolled back, or its clean-up finished (`docs/spec/restore.md`, "Crash
    /// recovery"). Until then the vault refuses restores and copies of the game. One that
    /// cannot be settled stays; the log says why (never a path), and the game stays
    /// refused with `saves.game_busy` until `asobia vault recover` or `abandon` settles it.
    fn settle_unfinished(&self, key: &GameKey, work: &Work, vault: &Vault) {
        let pending = vault
            .pending_restores()
            .is_ok_and(|p| p.iter().any(|r| &r.game == key));
        if !pending {
            return;
        }
        match vault.recover_restores_of(key, work.home.places()) {
            Ok(recovered) => {
                for r in recovered {
                    let outcome = match &r.outcome {
                        Ok(settled) => format!("{settled:?}"),
                        Err(e) => format!("not settled: {e}"),
                    };
                    self.setup.log.line(&format!(
                        "saves: an unfinished restore was looked at: {outcome}, {} files kept",
                        r.kept.len()
                    ));
                }
            }
            Err(e) => self
                .setup
                .log
                .line(&format!("saves: unfinished restores not read: {e}")),
        }
    }

    /// At start, once the first scan is in (it brings the Steam account ids): settles
    /// every game's unfinished restore, each with its own placeholders and under its own
    /// launch lock. A game that runs, or whose lock another program holds, is left for the
    /// next call that touches its saves (they settle it first too).
    pub fn recover_unfinished_restores(&self) {
        // Not even opened (and so never in the way of the first calls) without a journal.
        let restores = self.setup.vault_dir.join("restores");
        let any_journal = std::fs::read_dir(&restores).is_ok_and(|games| {
            games.flatten().any(|game| {
                std::fs::read_dir(game.path()).is_ok_and(|mut files| files.next().is_some())
            })
        });
        if !any_journal {
            return;
        }
        let Ok(Some(vault)) = self.vault() else {
            return;
        };
        let mut games: Vec<GameKey> = vault
            .pending_restores()
            .unwrap_or_default()
            .into_iter()
            .map(|p| p.game)
            .collect();
        drop(vault);
        games.dedup();
        for key in games {
            let settled = self.hold_for_saves(&key).and_then(|_lock| {
                let work = self.prepare_with(&key, false)?;
                let vault = self
                    .vault()?
                    .ok_or(RpcError::new(codes::VAULT_UNAVAILABLE))?;
                self.settle_unfinished(&key, &work, &vault);
                Ok(())
            });
            if let Err(e) = settled {
                self.setup
                    .log
                    .line(&format!("saves: an unfinished restore waits: {}", e.kind));
            }
        }
    }

    /// The vault, `None` when there is none yet (no copy was ever made).
    fn vault(&self) -> Result<Option<Vault>, RpcError> {
        if !self.setup.vault_dir.join(VAULT_MARKER).is_file() {
            return Ok(None);
        }
        // Another call of the daemon (a copy, the start-up recovery) may hold it a moment.
        let deadline = std::time::Instant::now() + VAULT_BUSY_WAIT;
        loop {
            match Vault::open(&self.setup.vault_dir) {
                Ok(vault) => return Ok(Some(vault)),
                Err(SavesError::VaultBusy) if std::time::Instant::now() < deadline => {
                    thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    self.setup
                        .log
                        .line(&format!("saves: the vault could not be opened: {e}"));
                    return Err(RpcError::new(codes::VAULT_UNAVAILABLE));
                }
            }
        }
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
        self.settle_unfinished(&key, &work, &vault);
        let options = self.restore_options(&work);
        let (report, plan) = work.scan_and_plan(&vault, &target, options, &self.setup.log)?;
        Ok(wire_plan(
            &params.game,
            &params.snapshot,
            &report,
            &plan,
            &roots_binding(&work),
        ))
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

    /// `saves.snapshot`: a copy of the saves now, on request. Refused while the game runs
    /// (Asobia follows it, or a program runs from its folder) and while another save
    /// operation holds it; the job holds the game's launch lock.
    pub fn snapshot(
        self: &std::sync::Arc<Self>,
        params: &SnapshotParams,
        bus: &EventBus,
    ) -> Result<JobTicket, RpcError> {
        let label = params
            .label
            .as_deref()
            .map(str::trim)
            .filter(|l| !l.is_empty());
        if label
            .is_some_and(|l| l.chars().count() > MAX_LABEL_CHARS || l.chars().any(char::is_control))
        {
            return Err(RpcError::new(codes::INVALID_PARAMS));
        }
        let key = self.shown_game(&params.game)?;
        let lock = self.hold_for_saves(&key)?;
        // The answers that come at once: running, unknown paths.
        let work = self.prepare(&key)?;
        let job = JobId(Uuid::now_v7().to_string());
        let launcher = std::sync::Arc::clone(self);
        let (thread_bus, thread_job, game) = (bus.clone(), job.clone(), params.game.clone());
        let label = label.map(str::to_owned);
        emit(bus, SNAPSHOT, &job, &game, JobState::Running, None, None);
        let spawned = thread::Builder::new()
            .name("snapshot".into())
            .spawn(move || {
                let outcome = launcher.run_snapshot(&key, &work, label.as_deref(), MANUAL_SOURCE);
                drop(lock);
                match outcome {
                    Ok(summary) => emit(
                        &thread_bus,
                        SNAPSHOT,
                        &thread_job,
                        &game,
                        JobState::Done,
                        Some(serde_json::json!({ "snapshot": summary })),
                        None,
                    ),
                    Err(error) => emit(
                        &thread_bus,
                        SNAPSHOT,
                        &thread_job,
                        &game,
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

    /// The copy itself: a scan, and a snapshot of kind "manual" unless the files equal the
    /// newest copy (then `None`) or there is no file at all (refused, `saves.no_saves_found`). A scan that missed files still makes a copy, marked as
    /// missing files, as a launch that allows it does.
    fn run_snapshot(
        &self,
        key: &GameKey,
        work: &Work,
        label: Option<&str>,
        source: &str,
    ) -> Result<Option<SnapshotSummary>, RpcError> {
        let log = &self.setup.log;
        let report = asobia_launch_host::saves::scan(&work.home, &work.saves);
        // No file anywhere: no empty copy (it would hold nothing and still read as "copied").
        // Saves can outlive the game's install (documents, Steam Cloud), so a game that is
        // not installed is copied as any other; only a scan that found nothing is refused.
        if report.files.is_empty() {
            return Err(RpcError::new(if report.looks_complete() {
                codes::NO_SAVES_FOUND
            } else {
                codes::SCAN_INCOMPLETE
            }));
        }
        let vault = Vault::open_or_create(&self.setup.vault_dir).map_err(|e| {
            log.line(&format!("saves: the vault could not be opened: {e}"));
            RpcError::new(codes::VAULT_UNAVAILABLE)
        })?;
        self.settle_unfinished(key, work, &vault);
        let newest = vault
            .list_game_manifests(key)
            .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?
            .pop();
        if let Some(newest) = newest
            && report.looks_complete()
            && vault.read_manifest(&newest).is_ok_and(|m| m.complete)
            && vault
                .compare_with_snapshot(&newest, &report, work.home.places().case())
                .is_ok_and(|found| found.no_difference())
        {
            return Ok(None);
        }
        let mut info = work.new_snapshot(VaultKind::Manual, source).map_err(|m| {
            log.line(&format!("saves: {m}"));
            RpcError::new(codes::VAULT_UNAVAILABLE)
        })?;
        info.label = label.map(str::to_owned);
        let manifest = vault
            .capture_scan(info, &report, &ReadOptions::default())
            .map_err(|e| match e {
                SavesError::RestorePending => RpcError::new(codes::GAME_BUSY),
                other => {
                    log.line(&format!("saves: the copy failed: {other}"));
                    RpcError::new(codes::VAULT_UNAVAILABLE)
                }
            })?;
        log.line(&format!(
            "saves: a copy on request ({} files, complete: {})",
            manifest.entries.len(),
            manifest.complete
        ));
        Ok(Some(summary_of(&manifest, false)))
    }

    /// The checks of `game.uninstall` that answer at once (`install.md`, "Uninstalling"):
    /// Asobia does not follow the game, its launch lock is free, no program runs from its
    /// folder, and its save rules are known, unless no copy is wanted (`Skip`, or the
    /// user's word that the game keeps no saves).
    pub fn check_uninstall(&self, id: &GameId, copy: UninstallCopy) -> Result<(), RpcError> {
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        let lock = self.hold_for_saves(&key)?;
        let wanted = copy != UninstallCopy::Skip && !self.keeps_no_saves(&key);
        let checked = self.prepare_with(&key, wanted).map(|_| ());
        drop(lock);
        checked
    }

    /// The copy of the saves before an uninstall, on the job's thread. Holds the game's
    /// launch lock and gives it back to be held until the files are gone (nobody starts
    /// the game meanwhile). A copy that cannot be made, or (when `Required`) misses files,
    /// is an error: the files stay. No save file anywhere is no error (nothing to keep).
    pub fn copy_before_uninstall(
        &self,
        id: &GameId,
        copy: UninstallCopy,
    ) -> Result<File, RpcError> {
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        let lock = self.hold_for_saves(&key)?;
        if copy == UninstallCopy::Skip || self.keeps_no_saves(&key) {
            // Still not under a running game.
            self.prepare_with(&key, false)?;
            self.setup
                .log
                .line("install: an uninstall without a copy of the saves");
            return Ok(lock);
        }
        let work = self.prepare(&key)?;
        match self.run_snapshot(&key, &work, None, UNINSTALL_SOURCE) {
            Ok(Some(summary)) if !summary.complete && copy == UninstallCopy::Required => {
                Err(RpcError::new(codes::LAUNCH_PRE_SNAPSHOT_INCOMPLETE))
            }
            Ok(_) => Ok(lock),
            Err(e) if e.kind == codes::NO_SAVES_FOUND.kind => Ok(lock),
            Err(e)
                if e.kind == codes::SCAN_INCOMPLETE.kind
                    && copy == UninstallCopy::AllowIncomplete =>
            {
                Ok(lock)
            }
            Err(e) => Err(e),
        }
    }

    /// The game's launch lock for a job that changes its files without a copy first (an
    /// update, a repair, an uninstall whose files already go): held until the engine
    /// returned, so neither Asobia nor another program starts the game meanwhile. Refused
    /// while a program runs from the game's folder (the player started it by hand), or
    /// nobody can tell (an engine keeps files of it and their folder is not known). An
    /// engine that keeps nothing of the game any more ([`EngineKeeps::Nothing`]) changes no
    /// file: a folder nobody knows is then no reason to refuse (`install.md`, "The folder
    /// of a game an engine installed").
    pub fn lock_for_files(&self, id: &GameId, keeps: EngineKeeps) -> Result<File, RpcError> {
        let key = GameKey::new(id.0.clone()).map_err(|_| RpcError::new(codes::UNKNOWN_GAME))?;
        let lock = self.hold_for_saves(&key)?;
        self.prepare_checked(&key, false, keeps)?;
        Ok(lock)
    }

    /// The user's word that the game keeps no saves (`game.set_no_saves`). A read that
    /// fails counts as "has saves".
    fn keeps_no_saves(&self, key: &GameKey) -> bool {
        self.setup
            .store
            .read(|r| r.game(key))
            .ok()
            .flatten()
            .is_some_and(|game| game.no_save)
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
        self.prepare_with(key, true)
    }

    /// [`Launcher::prepare`]; `need_rules` false for the recovery of a restore, which needs
    /// only the placeholders (the journal names every file).
    fn prepare_with(&self, key: &GameKey, need_rules: bool) -> Result<Work, RpcError> {
        self.prepare_checked(key, need_rules, EngineKeeps::Files)
    }

    /// [`Launcher::prepare_with`], for an engine that keeps `keeps` of the game.
    fn prepare_checked(
        &self,
        key: &GameKey,
        need_rules: bool,
        keeps: EngineKeeps,
    ) -> Result<Work, RpcError> {
        let owned = key.clone();
        let copies = self
            .setup
            .store
            .read(move |r| r.copies_of_game(&owned))
            .map_err(|_| RpcError::new(codes::VAULT_UNAVAILABLE))?;
        // Where an install engine of Asobia installed the game, if one did: that folder is
        // its `<base>` (the store's own files do not know it), and the one to look at below.
        let engine = self.engine_files(&GameId(key.as_str().to_owned()));
        // The roots the daemon checked, not the ones the provider said.
        let copy = best_copy(copies).map(|mut c| {
            c.record.save_roots = (self.setup.save_roots)(&c.provider, &c.record);
            if let EngineFiles::At(dir) = &engine {
                c.record.save_roots.base = Some(dir.clone());
            }
            c
        });
        let os = asobia_platform::host_os();
        // Steam's folder, when the copy is Steam's (D27 asks whether Steam runs).
        let steam = copy
            .as_ref()
            .filter(|c| c.provider.0 == STEAM_PROVIDER_ID)
            .and_then(|c| c.record.save_roots.root.clone())
            .filter(|dir| dir.is_local_absolute(os));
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
        // An engine's folder is `<base>` even with no copy in the store's files; one it
        // does not say makes `<base>` and `<root>` rules a gap, never "no saves".
        let home = match &engine {
            EngineFiles::NotOurs => home,
            EngineFiles::At(dir) => home.engine_installed(Some(dir)),
            EngineFiles::Unknown => home.engine_installed(None),
        };
        if need_rules && located.is_empty() {
            return Err(RpcError::new(codes::UNKNOWN_PATHS));
        }
        // Not under a running game, even one Asobia did not start. The game's folder as
        // the daemon resolved it just now (`<base>`: Steam's and Epic's own files read
        // again), not the one the last scan stored: a game moved since would otherwise be
        // looked for in its old folder. Without a checked base, the stored folder.
        let dirs: Vec<_> = match &engine {
            // The engine's folder, whatever copy was found.
            EngineFiles::At(dir) => vec![dir.clone()],
            EngineFiles::NotOurs | EngineFiles::Unknown => copy
                .as_ref()
                .and_then(|c| {
                    c.record
                        .save_roots
                        .base
                        .clone()
                        .or_else(|| c.record.install.installation().map(|i| i.dir.clone()))
                })
                .into_iter()
                .filter(|d| usable_dir(d, os))
                .collect(),
        };
        // An engine keeps files of it somewhere nobody knows: whether a program runs from
        // there cannot be told, so nothing that needs it goes on (never "nothing runs").
        if dirs.is_empty() && engine == EngineFiles::Unknown && keeps == EngineKeeps::Files {
            return Err(RpcError::new(codes::GAME_BUSY));
        }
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
            steam,
            saves: GameSaves {
                info,
                rules: located.save_rules(),
                exclusions: located.exclusions,
            },
        })
    }

    /// What a restore of this game may do in Steam's folder: for a Steam game, its cloud
    /// folder is restored only while Steam is closed (D27). Steam is asked now, read-only;
    /// an answer that cannot be had counts as "runs".
    fn restore_options(&self, work: &Work) -> RestoreOptions {
        let store_client = match &work.steam {
            None => StoreClient::NotChecked,
            Some(steam) => match (self.setup.world.steam_running)(steam) {
                Ok(false) => StoreClient::SteamClosed,
                Ok(true) => StoreClient::SteamRunning,
                Err(message) => {
                    self.setup
                        .log
                        .line(&format!("saves: cannot tell whether Steam runs: {message}"));
                    StoreClient::SteamRunning
                }
            },
        };
        RestoreOptions { store_client }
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
                    Ok(result) => emit(
                        &thread_bus,
                        operation,
                        &thread_job,
                        &thread_game,
                        JobState::Done,
                        Some(result),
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
    /// Report limitations from this run even for undo, which has no client-side plan.
    fn run_restore(
        &self,
        key: &GameKey,
        target: &ManifestRef,
        token: Option<&PlanToken>,
    ) -> Result<serde_json::Value, RpcError> {
        let log = &self.setup.log;
        let work = self.prepare(key)?;
        let vault = self
            .vault()?
            .ok_or(RpcError::new(codes::UNKNOWN_SNAPSHOT))?;
        let options = self.restore_options(&work);
        self.settle_unfinished(key, &work, &vault);
        let (report, plan) = work.scan_and_plan(&vault, target, options, log)?;
        if let Some(token) = token
            && plan_token(&report, &plan, &roots_binding(&work)) != *token
        {
            return Err(RpcError::new(codes::PLAN_CHANGED));
        }
        let target_id = vault
            .read_manifest(target)
            .map_err(|_| RpcError::new(codes::UNKNOWN_SNAPSHOT))?
            .id;
        let info = work
            .new_snapshot(VaultKind::PreRestore, "daemon restore")
            .map(|mut info| {
                info.label = Some(format!("before restoring {target_id}"));
                info
            })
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
        // Asked once more right before: a Steam started since the plan keeps its folder.
        let options = if self.restore_options(&work).store_client == StoreClient::SteamRunning {
            RestoreOptions {
                store_client: StoreClient::SteamRunning,
            }
        } else {
            options
        };
        let result = vault.restore_with(
            target,
            &manifest_ref(&pre),
            &report,
            work.home.places(),
            options,
        );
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
                    "saves: restored ({} replaced, {} added, {} removed, {} wait for Steam)",
                    summary.replaced, summary.added, summary.removed, summary.waiting_for_client
                ));
                Ok(serde_json::json!({
                    "undo": pre.id.to_string(),
                    "waiting_for_steam": summary.waiting_for_client,
                    "partial": summary.not_restored > 0
                        || !plan.snapshot_complete
                        || !plan.client_owned.is_empty(),
                }))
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
    /// Steam's folder, for a Steam game.
    steam: Option<HostPath>,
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
        options: RestoreOptions,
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
            .plan_restore_with(target, &report, self.home.places(), options)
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

    /// A new snapshot of the game, of `kind`, from `source` (the manifest's context).
    fn new_snapshot(&self, kind: VaultKind, source: &str) -> Result<NewSnapshot, String> {
        Ok(NewSnapshot {
            game: self.saves.info.clone(),
            device: self.home.device_id()?,
            created_at: Timestamp::now(),
            kind,
            session: None,
            parent: None,
            label: None,
            context: std::collections::BTreeMap::from([
                ("asobia".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
                ("source".to_owned(), source.to_owned()),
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
        let summary = summary_of(&manifest, pinned.contains(&r.file_name));
        out.push((r, summary));
    }
    Ok(out)
}

/// A copy as the protocol shows it.
fn summary_of(manifest: &SnapshotManifest, pinned: bool) -> SnapshotSummary {
    SnapshotSummary {
        id: SnapshotId(manifest.id.to_string()),
        kind: wire_kind(manifest.kind),
        created_at: manifest.created_at,
        label: manifest.label.clone(),
        pinned,
        complete: manifest.complete,
        files: u64::try_from(manifest.entries.len()).unwrap_or(u64::MAX),
        bytes: manifest.entries.iter().map(|e| e.size).sum(),
    }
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

/// A digest of what the plan was made from: the plan itself, the times and sizes of the
/// files the scan found now, and where the placeholders point (`roots`, from
/// [`roots_binding`]). Equal tokens: nothing changed in between. The roots matter on
/// their own: a game whose folder moved from A to B (Epic rewrites its manifest) can
/// give the very same plan ("add these files") in both, and the user said yes to A.
fn plan_token(report: &ScanReport, plan: &RestorePlan, roots: &[String]) -> PlanToken {
    let mut hasher = blake3::Hasher::new();
    hasher.update(format!("{plan:?}").as_bytes());
    hasher.update(format!("{:?}", asobia_saves::fingerprint(&StdFs, report)).as_bytes());
    for line in roots {
        hasher.update(line.as_bytes());
        hasher.update(b"\n");
    }
    PlanToken(hasher.finalize().to_hex()[..32].to_owned())
}

/// What the restore's placeholders stand for now (every folder and value), and the file
/// system's identity of the store's two folders (`<root>`, `<base>`) where it can be
/// had: a folder replaced by another of the same name is another folder. Only for the
/// token's digest: it holds paths.
fn roots_binding(work: &Work) -> Vec<String> {
    let places = work.home.places();
    let mut out = places.binding();
    for anchor in [Anchor::Root, Anchor::Base] {
        if let Some(dir) = places.folder(anchor) {
            let identity = asobia_platform::same_place::identity(dir).unwrap_or_default();
            out.push(format!("identity {} {identity}", anchor.name()));
        }
    }
    out
}

fn wire_plan(
    game: &GameId,
    snapshot: &SnapshotId,
    report: &ScanReport,
    plan: &RestorePlan,
    roots: &[String],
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
        plan: plan_token(report, plan, roots),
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

/// What the user should read before saying yes: files left to the store's cloud, files of
/// Steam Cloud's folder that wait for Steam to close (D27), files no rule reaches now, a copy
/// that missed files.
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
    add("saves.waiting_for_steam", plan.waiting_for_client.len());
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
