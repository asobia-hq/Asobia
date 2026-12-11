//! Which launcher's data this computer has: the old one (v1, manifests under
//! `ProgramData\Epic`) or the new one (v2, `com.epicgames.eglv2` under the
//! user's local application data). The update to the new launcher moves the
//! installs over and keeps their ids, so a game is the same game from either.
//!
//! - **v2** when anything stands at the name of its install list, or of the
//!   list before its last rewrite: a file, a folder, a link. Only a regular
//!   list is ever read (`v2.rs`); anything else fails the scan, so that old
//!   manifests left beside it never make a complete scan that removes the
//!   new launcher's games.
//! - **v1** when the old manifest folder is a folder (`ProgramData\Epic`
//!   itself outlives the update: other Epic programs keep files there).
//! - Both: **v2 wins**, and the old manifests are only noted in the health,
//!   never read: the new launcher took them over when it moved the installs.
//!
//! The folders come from the host's known folders, or from [`EpicConfig`]
//! (tests, a copied folder). When the config names either data folder, no
//! known folder is looked at for data. The launcher's own word on where its
//! data is (a registry value) is never read: any program could change it,
//! and the plugin's grants name fixed places.

use asobia_api::{EntryKind, HostApi, HostError, HostPath, KnownDir, ProviderError};

use crate::EpicConfig;
use crate::names::is_safe_folder_path;
use crate::scan::manifests_dir;
use crate::v2::{LIST_FILE, PREV_FILE, V2_FOLDER};

/// Where the data of the launcher found is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layout {
    /// The old launcher: `ProgramData\Epic`.
    V1 { root: HostPath },
    /// The new launcher: `com.epicgames.eglv2`. `old_data_left` when the old
    /// manifest folder is there too (it is not read).
    V2 { root: HostPath, old_data_left: bool },
}

/// The launcher's data on this computer, or `store_not_found`. A refusal of
/// the host on the way is a host failure (Epic may well be there).
pub(crate) fn find_layout(
    host: &dyn HostApi,
    config: &EpicConfig,
) -> Result<Layout, ProviderError> {
    let chosen = config.data_dir.is_some() || config.v2_dir.is_some();
    let v2_root = folder(
        host,
        config.v2_dir.as_ref(),
        chosen,
        KnownDir::LocalAppData,
        V2_FOLDER,
    )?;
    let v1_root = folder(
        host,
        config.data_dir.as_ref(),
        chosen,
        KnownDir::ProgramData,
        "Epic",
    )?;

    let v2 = match v2_root {
        Some(root) if has_list(host, &root)? => Some(root),
        _ => None,
    };
    let v1 = match v1_root {
        Some(root) if is_dir(host, &manifests_dir(&root))? => Some(root),
        _ => None,
    };
    match (v2, v1) {
        (Some(root), old) => Ok(Layout::V2 {
            root,
            old_data_left: old.is_some(),
        }),
        (None, Some(root)) => Ok(Layout::V1 { root }),
        (None, None) => Err(ProviderError::StoreNotFound),
    }
}

/// One data folder: the chosen one, or `name` under a known folder when
/// nothing was chosen. `None` when there is none to look at.
fn folder(
    host: &dyn HostApi,
    chosen: Option<&HostPath>,
    any_chosen: bool,
    known: KnownDir,
    name: &str,
) -> Result<Option<HostPath>, ProviderError> {
    match chosen {
        Some(dir) if is_safe_folder_path(dir, host.os()) => Ok(Some(dir.clone())),
        Some(_) => Ok(None),
        None if any_chosen => Ok(None),
        None => match host.known_dir(known) {
            Ok(dir) => Ok(Some(dir.join(name))),
            // No such folder on this system (Linux), or none known.
            Err(HostError::NotSupported | HostError::NotFound) => Ok(None),
            Err(cause) => Err(ProviderError::Host { cause }),
        },
    }
}

/// Whether anything stands at the name of the new launcher's install list,
/// or of the list before its last rewrite, under `root`. A link answers
/// `invalid_path` (the host does not follow it): something is there.
fn has_list(host: &dyn HostApi, root: &HostPath) -> Result<bool, ProviderError> {
    for file in [LIST_FILE, PREV_FILE] {
        match host.stat(&root.join(file)) {
            Ok(_) | Err(HostError::InvalidPath) => return Ok(true),
            Err(HostError::NotFound) => {}
            Err(cause) => return Err(ProviderError::Host { cause }),
        }
    }
    Ok(false)
}

fn is_dir(host: &dyn HostApi, path: &HostPath) -> Result<bool, ProviderError> {
    match host.stat(path) {
        Ok(stat) => Ok(stat.kind == EntryKind::Dir),
        Err(HostError::NotFound) => Ok(false),
        Err(cause) => Err(ProviderError::Host { cause }),
    }
}
