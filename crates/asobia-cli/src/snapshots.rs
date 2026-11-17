//! Naming snapshots on the command line: by any unique start of the
//! snapshot id or of the manifest file name, and back again as ids just
//! long enough to be unique.

use asobia_saves::{GameKey, ManifestRef, SnapshotKind, SnapshotManifest, Vault};
use uuid::Uuid;

use crate::outcome::Fail;

/// The shortest id `saves list` shows.
const MIN_SHOWN_ID: usize = 8;

/// The snapshot id in a manifest file name
/// (`<time>-<device id>-<snapshot id>.json`), if the name has that shape.
pub fn id_of(file_name: &str) -> Option<String> {
    let stem = file_name.strip_suffix(".json")?;
    let id = stem.get(stem.len().checked_sub(36)?..)?;
    Uuid::try_parse(id).ok().map(|id| id.to_string())
}

/// Finds the one snapshot of `game` that `wanted` names.
pub fn find(vault: &Vault, game: &GameKey, wanted: &str) -> Result<ManifestRef, Fail> {
    if wanted.is_empty() {
        return Err(Fail::Usage("the snapshot id is empty".into()));
    }
    let matches: Vec<ManifestRef> = vault
        .list_game_manifests(game)?
        .into_iter()
        .filter(|r| names(&r.file_name, wanted))
        .collect();
    match matches.as_slice() {
        [one] => Ok(one.clone()),
        [] => Err(Fail::error(format!(
            "{game} has no snapshot {wanted} in this vault (`saves list` shows them)"
        ))),
        many => Err(Fail::Usage(format!(
            "{wanted} names {} snapshots of {game}; give more of the id",
            many.len()
        ))),
    }
}

/// Whether `wanted` is the start of the snapshot id or of the manifest
/// file name. Letter case does not count: ids are lowercase, file names
/// have an upper case `T` and `Z` in their time.
fn names(file_name: &str, wanted: &str) -> bool {
    let wanted = wanted.to_ascii_lowercase();
    file_name.to_ascii_lowercase().starts_with(&wanted)
        || id_of(file_name).is_some_and(|id| id.starts_with(&wanted))
}

/// The snapshot of `game` with exactly this id, if the vault has it.
pub fn by_id(vault: &Vault, game: &GameKey, id: Uuid) -> Result<Option<ManifestRef>, Fail> {
    let id = id.to_string();
    Ok(vault
        .list_game_manifests(game)?
        .into_iter()
        .find(|r| id_of(&r.file_name).as_deref() == Some(id.as_str())))
}

/// The manifests of `game` that cannot be read, split into those newer
/// than `chosen` and the rest.
pub fn unreadable_around(
    vault: &Vault,
    game: &GameKey,
    chosen: &ManifestRef,
) -> Result<(Vec<String>, Vec<String>), Fail> {
    let (mut newer, mut older) = (Vec::new(), Vec::new());
    for manifest_ref in vault.list_game_manifests(game)? {
        if vault.read_manifest(&manifest_ref).is_err() {
            if manifest_ref.file_name > chosen.file_name {
                newer.push(manifest_ref.file_name);
            } else {
                older.push(manifest_ref.file_name);
            }
        }
    }
    Ok((newer, older))
}

/// For each id, its shortest start (at least [`MIN_SHOWN_ID`] characters)
/// that no other id shares.
pub fn short_ids(ids: &[String]) -> Vec<String> {
    ids.iter()
        .enumerate()
        .map(|(i, id)| {
            let shared = ids
                .iter()
                .enumerate()
                .filter(|(j, _)| *j != i)
                .map(|(_, other)| common_start(id, other))
                .max()
                .unwrap_or(0);
            let len = (shared + 1).max(MIN_SHOWN_ID).min(id.len());
            id.get(..len).unwrap_or(id).to_owned()
        })
        .collect()
}

fn common_start(a: &str, b: &str) -> usize {
    a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count()
}

/// A time as the command line shows it: `2026-11-17 18:02:55 UTC`.
pub fn shown_time(time: jiff::Timestamp) -> String {
    time.strftime("%Y-%m-%d %H:%M:%S UTC").to_string()
}

/// The kind as written in the manifest (`pre_restore`).
pub fn kind_name(kind: SnapshotKind) -> &'static str {
    match kind {
        SnapshotKind::PreLaunch => "pre_launch",
        SnapshotKind::PostExit => "post_exit",
        SnapshotKind::PreRestore => "pre_restore",
        SnapshotKind::Manual => "manual",
        SnapshotKind::ExternalChange => "external_change",
        SnapshotKind::Baseline => "baseline",
        SnapshotKind::Unknown => "unknown",
    }
}

/// How a snapshot is named in a sentence: its id and time.
pub fn describe(manifest: &SnapshotManifest) -> String {
    format!(
        "{} ({}, {})",
        manifest.id,
        kind_name(manifest.kind),
        shown_time(manifest.created_at)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_id_comes_from_the_end_of_the_file_name() {
        let name = "20261117T120000Z-0193a5e2-7c1d-7000-8000-000000000001-0193a5e2-7c1d-7000-8000-000000000002.json";
        assert_eq!(
            id_of(name).as_deref(),
            Some("0193a5e2-7c1d-7000-8000-000000000002")
        );
        assert_eq!(id_of("notes.json"), None);
        assert_eq!(id_of("x"), None);
    }

    #[test]
    fn a_snapshot_is_named_by_its_id_or_its_file_name_in_any_case() {
        let name = "20261117T120000Z-0193a5e2-7c1d-7000-8000-000000000001-0193a5e2-7c1d-7000-8000-00000000000a.json";
        for wanted in [
            "20261117T12",
            "20261117t12",
            "0193a5e2-7c1d-7000-8000-00000000000a",
            "0193A5E2",
        ] {
            assert!(names(name, wanted), "{wanted}");
        }
        assert!(!names(name, "20261118"));
        assert!(!names(name, "0193a5e2-7c1d-7000-8000-000000000001"));
    }

    #[test]
    fn short_ids_are_unique_and_at_least_eight_long() {
        let ids = [
            "0193a5e2-7c1d-7000-8000-000000000001".to_owned(),
            "0193a5e2-7c1d-7000-8000-000000000002".to_owned(),
            "0200aaaa-0000-7000-8000-000000000000".to_owned(),
        ];
        assert_eq!(
            short_ids(&ids),
            [
                "0193a5e2-7c1d-7000-8000-000000000001",
                "0193a5e2-7c1d-7000-8000-000000000002",
                "0200aaaa",
            ]
        );
        assert_eq!(short_ids(&ids[2..]), ["0200aaaa"]);
    }
}
