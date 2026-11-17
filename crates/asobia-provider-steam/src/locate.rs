//! Finding the Steam folder.
//!
//! Order: the folder the user set (only that one, if set); on Windows the
//! registry value `HKCU\Software\Valve\Steam\SteamPath`, then
//! `Program Files (x86)\Steam` and `Program Files\Steam`; on Linux the
//! usual places under home, then Flatpak and Snap; on macOS the one under
//! Application Support. A folder counts only if it is a local absolute
//! path and has `steamapps`.

use asobia_api::{
    EntryKind, HostApi, HostError, HostOs, HostPath, IssueKind, KnownDir, RegistryHive,
    RegistryKey, RegistryValue,
};

use crate::issues::Issues;
use crate::paths::is_safe_folder_path;

/// The registry value Steam writes with its own folder.
pub(crate) fn steam_path_key() -> RegistryKey {
    RegistryKey {
        hive: RegistryHive::CurrentUser,
        path: r"Software\Valve\Steam".to_owned(),
        value: "SteamPath".to_owned(),
    }
}

/// Folders under home where Steam lives on Linux. Real folders come
/// before `.steam/steam`, which is usually a link to one of them: the
/// spelling we pick is the one `libraryfolders.vdf` then confirms.
const LINUX_HOME_DIRS: &[&str] = &[
    ".local/share/Steam",
    ".steam/debian-installation",
    ".steam/steam",
    ".var/app/com.valvesoftware.Steam/.local/share/Steam",
    "snap/steam/common/.local/share/Steam",
];

const MACOS_HOME_DIR: &str = "Library/Application Support/Steam";

/// Finds the Steam folder. If it is not found, the error holds what went
/// wrong on the way (a registry that refuses, a folder without access);
/// if it is found, those problems do not matter and are dropped.
pub(crate) fn find_steam(
    host: &dyn HostApi,
    configured: Option<&HostPath>,
) -> Result<HostPath, Issues> {
    let mut issues = Issues::default();
    if let Some(dir) = configured {
        return if is_steam_dir(host, dir, &mut issues) {
            Ok(dir.clone())
        } else {
            Err(issues)
        };
    }
    for dir in candidates(host, &mut issues) {
        if is_steam_dir(host, &dir, &mut issues) {
            return Ok(dir);
        }
    }
    Err(issues)
}

fn candidates(host: &dyn HostApi, issues: &mut Issues) -> Vec<HostPath> {
    let mut out = Vec::new();
    match host.os() {
        HostOs::Windows => {
            out.extend(registry_dir(host, issues));
            for which in [KnownDir::ProgramFilesX86, KnownDir::ProgramFiles] {
                if let Ok(dir) = host.known_dir(which) {
                    out.push(dir.join("Steam"));
                }
            }
        }
        HostOs::Linux => {
            if let Ok(home) = host.known_dir(KnownDir::Home) {
                out.extend(LINUX_HOME_DIRS.iter().map(|rel| home.join(rel)));
            }
        }
        HostOs::MacOs => {
            if let Ok(home) = host.known_dir(KnownDir::Home) {
                out.push(home.join(MACOS_HOME_DIR));
            }
        }
    }
    out
}

/// `SteamPath` from the registry. Steam writes it with `/` and in lower
/// case (`c:/program files (x86)/steam`); Windows takes either
/// separator, and we switch to `\` so joined paths look the same as the
/// ones from `libraryfolders.vdf`.
fn registry_dir(host: &dyn HostApi, issues: &mut Issues) -> Option<HostPath> {
    match host.read_registry(&steam_path_key()) {
        Ok(Some(RegistryValue::String(text))) if !text.trim().is_empty() => {
            Some(HostPath::new(text.trim()).with_separator('\\'))
        }
        Ok(_) | Err(HostError::NotFound) => None,
        Err(error) => {
            issues.host(error, "registry: SteamPath");
            None
        }
    }
}

/// Whether `dir` is a Steam folder. A path that is not a plain local
/// absolute path (a network share, a device path, a relative path; the
/// registry value is user-writable) is refused before the host sees it.
fn is_steam_dir(host: &dyn HostApi, dir: &HostPath, issues: &mut Issues) -> bool {
    if !is_safe_folder_path(dir, host.os()) {
        issues.add(IssueKind::RefusedPath, "Steam folder");
        return false;
    }
    match host.stat(&dir.join("steamapps")) {
        Ok(stat) => stat.kind == EntryKind::Dir,
        Err(HostError::NotFound) => false,
        Err(error) => {
            issues.host(error, "Steam folder");
            false
        }
    }
}
