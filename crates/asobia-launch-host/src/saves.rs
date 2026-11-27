//! The core's saves port on top of `asobia-saves`: the same scans and
//! snapshots as `asobia saves snapshot`, with the launch's kinds and its
//! session id.
//!
//! The vault is opened for each call, only after the scan, and closed
//! right after, so other `asobia` commands can use it while the game runs.
//! A vault another command holds answers [`PortErrorKind::Busy`]; the core
//! waits and tries again.
//!
//! Where a game's saves are is the caller's knowledge, handed in as a
//! [`GameSaves`] (`None`: nobody knows, and the pipeline refuses a launch
//! with a snapshot). The rest the adapter asks the caller's [`SaveHome`]:
//!
//! | Caller | Rules from | Restores from |
//! |---|---|---|
//! | command line | its games file (`games.json`) | `restores.json` |
//! | daemon | its database, then the command line's games file | the database and `restores.json` |

use std::collections::BTreeMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};

use asobia_core::launch::{
    GameId, LastState, PortError, PortErrorKind, Saves, SnapshotKind, SnapshotRef, SnapshotRequest,
    Taken,
};
use asobia_saves::{
    Exclusion, GameInfo, GameKey, ManifestRef, NewSnapshot, Placeholders, ReadOptions, SaveRule,
    SavesError, ScanOptions, ScanReport, SnapshotKind as VaultKind, StdFs, Vault,
};
use uuid::Uuid;

use crate::describe;

/// The marker every vault has (`docs/spec/vault-format.md`).
const VAULT_MARKER: &str = "VAULT";

/// A game ready to scan: who it is and where its saves are.
#[derive(Debug, Clone)]
pub struct GameSaves {
    pub info: GameInfo,
    pub rules: Vec<SaveRule>,
    pub exclusions: Vec<Exclusion>,
}

/// A restore the caller's records know of: the snapshot it put back and the undo
/// snapshot taken right before.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LastRestore {
    pub pre_restore: Uuid,
    pub target: Uuid,
    /// The restore ran (`done`); a started or failed one did not change the files to
    /// the target.
    pub ran: bool,
}

/// What the adapter asks its caller: where the vault is, what the folder placeholders
/// mean, which device it is, and which restore ran last.
pub trait SaveHome {
    fn vault_dir(&self) -> &Path;
    /// The known folders (and, for a store's game, `<root>` and `<base>`).
    fn places(&self) -> &Placeholders;
    /// Folders a scan must never enter, even if a rule points there (the vault, the
    /// data folder).
    fn never_enter(&self) -> Vec<PathBuf>;
    /// This device's id, the one its snapshots carry. Never holds a path.
    fn device_id(&self) -> Result<Uuid, String>;
    /// The newest restore of `game` in vault `vault` that was not refused, if any.
    fn last_restore(&self, vault: Uuid, game: &GameKey) -> Result<Option<LastRestore>, String>;
    /// What made the snapshots, for their context (`cli launch`, `daemon launch`).
    fn source(&self) -> &'static str;
}

/// What a "before" snapshot would miss, from the scan that refused it (see
/// [`VaultSaves::last_gap`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Gap {
    /// Files and folders that were found but could not be read, and folders of the
    /// rules that are not there now.
    pub missing: u64,
    /// The scan found more files than one snapshot takes.
    pub too_many: bool,
}

impl Gap {
    fn of(report: &ScanReport) -> Gap {
        let skipped = report.skipped.iter().filter(|s| s.reason.is_failure());
        let unresolved = report.unresolved.iter().filter(|u| u.reason.is_failure());
        let missing = report.lost.len() + skipped.count() + unresolved.count();
        Gap {
            missing: u64::try_from(missing).unwrap_or(u64::MAX),
            too_many: report.stopped_early,
        }
    }
}

/// One game's saves. `game` is `None` when nobody knows where its saves
/// are.
pub struct VaultSaves<'h> {
    home: &'h dyn SaveHome,
    game: Option<GameSaves>,
    gap: Option<Gap>,
}

impl<'h> VaultSaves<'h> {
    pub fn new(home: &'h dyn SaveHome, game: Option<GameSaves>) -> Self {
        Self {
            home,
            game,
            gap: None,
        }
    }

    /// What the last refused "before" snapshot would have missed: set when a scan
    /// that looked incomplete was not taken ([`Taken::RefusedIncomplete`]), so the
    /// caller can tell the user what is missing.
    pub fn last_gap(&self) -> Option<Gap> {
        self.gap
    }

    fn has_vault(&self) -> bool {
        self.home.vault_dir().join(VAULT_MARKER).is_file()
    }

    /// The snapshot the files should equal if nothing touched them since
    /// Asobia last did: the newest one, except that after a restore (the
    /// newest is its `pre_restore`) it is the snapshot the restore put
    /// back.
    fn last_known(&self, vault: &Vault, game: &GameSaves) -> Result<Option<ManifestRef>, String> {
        let key = &game.info.key;
        let Some(newest) = vault.list_game_manifests(key).map_err(message)?.pop() else {
            return Ok(None);
        };
        if vault.read_manifest(&newest).map_err(message)?.kind != VaultKind::PreRestore {
            return Ok(Some(newest));
        }
        let restored = self
            .home
            .last_restore(vault.id(), key)?
            .filter(|r| r.ran)
            .filter(|r| snapshot_id_of(&newest.file_name) == Some(r.pre_restore));
        match restored {
            Some(record) => Ok(by_id(vault, key, record.target)?.or(Some(newest))),
            None => Ok(Some(newest)),
        }
    }

    /// The comparison, with the vault open only for it (the scan comes
    /// first).
    fn compare(
        &self,
        game: &GameSaves,
        vault: &Vault,
        report: &ScanReport,
    ) -> Result<LastState, String> {
        let Some(target) = self.last_known(vault, game)? else {
            return Ok(LastState::NoSnapshot);
        };
        let snapshot = snapshot_id_of(&target.file_name).unwrap_or_default();
        let found = vault
            .compare_with_snapshot(&target, report, self.home.places().case())
            .map_err(message)?;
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

    fn new_snapshot(&self, game: &GameSaves, kind: SnapshotKind) -> Result<NewSnapshot, String> {
        Ok(NewSnapshot {
            game: game.info.clone(),
            device: self.home.device_id()?,
            created_at: jiff::Timestamp::now(),
            kind: vault_kind(kind),
            session: None,
            parent: None,
            label: None,
            context: BTreeMap::from([
                ("asobia".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
                ("source".to_owned(), self.home.source().to_owned()),
            ]),
            roots: BTreeMap::new(),
        })
    }
}

/// Finds the files the game's rules point at, never entering the vault or
/// the data folder. The same scan `asobia saves snapshot` makes.
pub fn scan(home: &dyn SaveHome, game: &GameSaves) -> ScanReport {
    let options = ScanOptions {
        exclusions: game.exclusions.clone(),
        never_enter: home.never_enter(),
        ..ScanOptions::default()
    };
    asobia_saves::scan(&StdFs, home.places(), &game.rules, &options)
}

impl Saves for VaultSaves<'_> {
    fn compare_with_last(&mut self, _game: &GameId) -> Result<LastState, PortError> {
        let Some(game) = &self.game else {
            return Ok(LastState::NoRules);
        };
        if !self.has_vault() {
            return Ok(LastState::NoSnapshot);
        }
        let report = scan(self.home, game);
        let vault = match Vault::open(self.home.vault_dir()) {
            Ok(vault) => vault,
            Err(SavesError::VaultBusy) => return Err(saves_error(SavesError::VaultBusy)),
            Err(e) => return Ok(LastState::Unknown { why: message(e) }),
        };
        Ok(self
            .compare(game, &vault, &report)
            .unwrap_or_else(|why| LastState::Unknown { why }))
    }

    fn snapshot(&mut self, request: &SnapshotRequest) -> Result<Taken, PortError> {
        let Some(game) = &self.game else {
            return Ok(Taken::NoRules);
        };
        let report = scan(self.home, game);
        if !report.looks_complete() && !request.allow_incomplete {
            self.gap = Some(Gap::of(&report));
            return Ok(Taken::RefusedIncomplete);
        }
        let mut info = self
            .new_snapshot(game, request.kind)
            .map_err(PortError::failed)?;
        // Opened last, and held only while the files are read in.
        let vault = Vault::open_or_create(self.home.vault_dir()).map_err(saves_error)?;
        info.session = Some(request.session);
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
        let report = scan(self.home, game);
        let print = asobia_saves::fingerprint(&StdFs, &report);
        let mut hasher = DefaultHasher::new();
        print.hash(&mut hasher);
        Ok(hasher.finish())
    }

    fn knows_paths(&mut self, _game: &GameId) -> bool {
        self.game.is_some()
    }
}

/// The snapshot id in a manifest file name
/// (`<time>-<device id>-<snapshot id>.json`), if the name has that shape.
pub fn snapshot_id_of(file_name: &str) -> Option<Uuid> {
    let stem = file_name.strip_suffix(".json")?;
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    Uuid::try_parse(id).ok()
}

/// The snapshot of `game` with exactly this id, if the vault has it.
fn by_id(vault: &Vault, game: &GameKey, id: Uuid) -> Result<Option<ManifestRef>, String> {
    Ok(vault
        .list_game_manifests(game)
        .map_err(message)?
        .into_iter()
        .find(|r| snapshot_id_of(&r.file_name) == Some(id)))
}

fn vault_kind(kind: SnapshotKind) -> VaultKind {
    match kind {
        SnapshotKind::PreLaunch => VaultKind::PreLaunch,
        SnapshotKind::PostExit => VaultKind::PostExit,
        SnapshotKind::ExternalChange => VaultKind::ExternalChange,
    }
}

/// The save engine keeps paths out of its errors.
fn message(err: SavesError) -> String {
    describe(&err)
}

fn saves_error(err: SavesError) -> PortError {
    match err {
        // The vault's lock does not say who holds it.
        SavesError::VaultBusy => PortError::new(
            PortErrorKind::Busy,
            "the vault is busy: another asobia command holds it (a list, a gc, a restore \
             waiting for its answer, or another game's launch; which one cannot be told)",
        ),
        SavesError::RestorePending => PortError::failed(format!(
            "{}; run `asobia vault recover` first",
            describe(&err)
        )),
        other => PortError::failed(message(other)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_id_comes_from_the_end_of_the_file_name() {
        let id = "0193a5e2-7c4b-7000-8000-00000000abcd";
        let name = format!("20261117T120000Z-0193a5e2-7c4b-7000-8000-000000000001-{id}.json");
        assert_eq!(snapshot_id_of(&name), Uuid::try_parse(id).ok());
        assert_eq!(snapshot_id_of("short.json"), None);
        assert_eq!(snapshot_id_of(&name.replace(".json", ".txt")), None);
    }
}
