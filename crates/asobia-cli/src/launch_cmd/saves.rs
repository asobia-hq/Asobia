//! The core's saves port on top of `asobia-saves`: the same scans and
//! snapshots as `asobia saves snapshot`, with the launch's kinds and its
//! session id.
//!
//! The vault is opened for each call, only after the scan, and closed
//! right after, so other `asobia` commands can use it while the game runs.
//! A vault another command holds answers [`PortErrorKind::Busy`]; the core
//! waits and tries again.

use std::hash::{DefaultHasher, Hash, Hasher};

use asobia_core::launch::{
    GameId, LastState, PortError, PortErrorKind, Saves, SnapshotKind, SnapshotRef, SnapshotRequest,
    Taken,
};
use asobia_saves::{
    ManifestRef, ReadOptions, SavesError, ScanReport, SnapshotKind as VaultKind, StdFs, Vault,
};

use crate::games::Game;
use crate::history::{self, State};
use crate::outcome::Fail;
use crate::saves_cmd::{new_snapshot, scan_game};
use crate::setup::Setup;
use crate::snapshots;

/// One game's saves. `game` is `None` when Asobia does not know where its
/// saves are.
pub struct VaultSaves<'s> {
    setup: &'s Setup,
    game: Option<Game>,
}

impl<'s> VaultSaves<'s> {
    pub fn new(setup: &'s Setup, game: Option<Game>) -> Self {
        Self { setup, game }
    }

    /// The snapshot the files should equal if nothing touched them since
    /// Asobia last did: the newest one, except that after a restore (the
    /// newest is its `pre_restore`) it is the snapshot the restore put
    /// back.
    fn last_known(&self, vault: &Vault, game: &Game) -> Result<Option<ManifestRef>, Fail> {
        let key = &game.info.key;
        let Some(newest) = vault.list_game_manifests(key)?.pop() else {
            return Ok(None);
        };
        if vault.read_manifest(&newest)?.kind != VaultKind::PreRestore {
            return Ok(Some(newest));
        }
        let restored = history::last_restore(self.setup.data_dir(), vault.id(), key)?
            .filter(|r| r.state == State::Done)
            .filter(|r| snapshots::id_of(&newest.file_name) == Some(r.pre_restore.to_string()));
        match restored {
            Some(record) => Ok(snapshots::by_id(vault, key, record.target)?.or(Some(newest))),
            None => Ok(Some(newest)),
        }
    }

    /// The comparison, with the vault open only for it (the scan comes
    /// first).
    fn compare(&self, game: &Game, vault: &Vault, report: &ScanReport) -> Result<LastState, Fail> {
        let Some(target) = self.last_known(vault, game)? else {
            return Ok(LastState::NoSnapshot);
        };
        let snapshot = snapshots::id_of(&target.file_name)
            .and_then(|id| uuid::Uuid::try_parse(&id).ok())
            .unwrap_or_default();
        let found = vault.compare_with_snapshot(&target, report, self.setup.places().case())?;
        Ok(if found.no_difference() {
            LastState::Same { snapshot }
        } else {
            LastState::Changed {
                snapshot,
                changed: found.changed,
                added: found.added,
                gone: found.gone,
            }
        })
    }
}

impl Saves for VaultSaves<'_> {
    fn compare_with_last(&mut self, _game: &GameId) -> Result<LastState, PortError> {
        let Some(game) = &self.game else {
            return Ok(LastState::NoRules);
        };
        if !self.setup.has_vault() {
            return Ok(LastState::NoSnapshot);
        }
        let report = scan_game(self.setup, game);
        let vault = match Vault::open(self.setup.vault_dir()) {
            Ok(vault) => vault,
            Err(SavesError::VaultBusy) => return Err(saves_error(SavesError::VaultBusy)),
            Err(e) => {
                return Ok(LastState::Unknown {
                    why: Fail::from(e).message().to_owned(),
                });
            }
        };
        Ok(self
            .compare(game, &vault, &report)
            .unwrap_or_else(|fail| LastState::Unknown {
                why: fail.message().to_owned(),
            }))
    }

    fn snapshot(&mut self, request: &SnapshotRequest) -> Result<Taken, PortError> {
        let Some(game) = &self.game else {
            return Ok(Taken::NoRules);
        };
        let report = scan_game(self.setup, game);
        if !report.looks_complete() && !request.allow_incomplete {
            return Ok(Taken::RefusedIncomplete);
        }
        let mut info =
            new_snapshot(self.setup, game, vault_kind(request.kind), None).map_err(fail_error)?;
        // Opened last, and held only while the files are read in.
        let vault = Vault::open_or_create(self.setup.vault_dir()).map_err(saves_error)?;
        info.session = Some(request.session);
        info.context
            .insert("source".to_owned(), "cli launch".to_owned());
        let manifest = vault
            .capture_scan(info, &report, &ReadOptions::default())
            .map_err(saves_error)?;
        Ok(Taken::Snapshot(SnapshotRef {
            id: manifest.id,
            kind: request.kind,
            complete: manifest.complete,
        }))
    }

    fn fingerprint(&mut self, _game: &GameId) -> Result<u64, PortError> {
        let Some(game) = &self.game else {
            return Ok(0);
        };
        let report = scan_game(self.setup, game);
        let print = asobia_saves::fingerprint(&StdFs, &report);
        let mut hasher = DefaultHasher::new();
        print.hash(&mut hasher);
        Ok(hasher.finish())
    }
}

fn vault_kind(kind: SnapshotKind) -> VaultKind {
    match kind {
        SnapshotKind::PreLaunch => VaultKind::PreLaunch,
        SnapshotKind::PostExit => VaultKind::PostExit,
        SnapshotKind::ExternalChange => VaultKind::ExternalChange,
    }
}

fn saves_error(err: SavesError) -> PortError {
    if matches!(err, SavesError::VaultBusy) {
        // The vault's lock does not say who holds it.
        return PortError::new(
            PortErrorKind::Busy,
            "the vault is busy: another asobia command holds it (a list, a gc, a restore              waiting for its answer, or another game's launch; which one cannot be told)",
        );
    }
    let kind = PortErrorKind::Failed;
    // The save engine keeps paths out of its errors.
    PortError::new(kind, Fail::from(err).message())
}

fn fail_error(fail: Fail) -> PortError {
    PortError::failed(fail.message())
}
