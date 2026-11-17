//! Steam library folders, from `steamapps/libraryfolders.vdf`.
//!
//! ```text
//! "libraryfolders"
//! {
//!     "0" { "path" "C:\\Program Files (x86)\\Steam" ... "apps" { "228980" "..." } }
//!     "1" { "path" "D:\\SteamLibrary" ... }
//! }
//! ```
//!
//! Older clients wrote `"LibraryFolders" { "1" "D:\\SteamLibrary" }`; that
//! form is read too. The Steam folder itself is always library 0, even if
//! the file is missing or broken.

use std::collections::BTreeSet;

use asobia_api::{EntryKind, HostApi, HostError, HostPath, IssueKind};

use crate::issues::{Issues, read_vdf_or_report};
use crate::kv::Kv;
use crate::limits::{MAX_LIBRARIES, SMALL_VDF_MAX_BYTES};

pub(crate) const LIBRARY_FOLDERS_FILE: &str = "steamapps/libraryfolders.vdf";

/// One library folder.
#[derive(Debug, Clone)]
pub(crate) struct Library {
    /// 0 is the Steam folder. Used in issues instead of the path.
    pub(crate) index: usize,
    pub(crate) path: HostPath,
    /// App ids the file lists for this library. Used only when the
    /// library cannot be reached, to say which games are unavailable.
    pub(crate) listed_apps: Vec<u32>,
    /// Whether `<path>/steamapps` exists right now.
    pub(crate) reachable: bool,
}

impl Library {
    /// How issues name a file of this library without its path.
    pub(crate) fn subject(&self, rel: &str) -> String {
        format!("library {}: {rel}", self.index)
    }
}

/// The libraries, the Steam folder first.
///
/// Entry `"0"` of the file is the Steam folder as Steam itself spells it.
/// When it names the folder we found in another way (the registry gives
/// it in lower case; on Linux `~/.steam/steam` is a link to
/// `~/.local/share/Steam`), the file's spelling replaces ours, so the
/// same folder is never scanned twice under two names.
pub(crate) fn read_libraries(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> Vec<Library> {
    let os = host.os();
    let listed = read_listed(host, steam, issues);

    let mut steam_library = Library {
        index: 0,
        path: steam.clone(),
        listed_apps: Vec::new(),
        reachable: true,
    };
    let mut others = Vec::new();
    for entry in listed {
        let same = entry.path.comparison_key(os) == steam.comparison_key(os);
        if same || (entry.is_first && is_library(host, &entry.path)) {
            steam_library.path = entry.path;
            steam_library.listed_apps = entry.apps;
        } else {
            others.push(entry);
        }
    }

    let mut seen = BTreeSet::from([
        steam.comparison_key(os),
        steam_library.path.comparison_key(os),
    ]);
    let mut libraries = vec![steam_library];
    for entry in others {
        if !seen.insert(entry.path.comparison_key(os)) {
            continue;
        }
        if libraries.len() >= MAX_LIBRARIES {
            issues.add(IssueKind::TooLarge, LIBRARY_FOLDERS_FILE);
            break;
        }
        let mut library = Library {
            index: libraries.len(),
            path: entry.path,
            listed_apps: entry.apps,
            reachable: false,
        };
        library.reachable = check_reachable(host, &library, issues);
        libraries.push(library);
    }
    libraries
}

fn is_library(host: &dyn HostApi, path: &HostPath) -> bool {
    host.stat(&path.join("steamapps"))
        .is_ok_and(|stat| stat.kind == EntryKind::Dir)
}

fn check_reachable(host: &dyn HostApi, library: &Library, issues: &mut Issues) -> bool {
    match host.stat(&library.path.join("steamapps")) {
        Ok(stat) if stat.kind == EntryKind::Dir => true,
        Ok(_) | Err(HostError::NotFound) => {
            issues.add(
                IssueKind::LibraryMissing,
                format!("library {}", library.index),
            );
            false
        }
        Err(error) => {
            issues.host(error, format!("library {}", library.index));
            false
        }
    }
}

/// One library entry of the file.
struct Listed {
    /// The entry is `"0"`: Steam's own folder.
    is_first: bool,
    path: HostPath,
    apps: Vec<u32>,
}

/// Every library entry in the file, in file order.
fn read_listed(host: &dyn HostApi, steam: &HostPath, issues: &mut Issues) -> Vec<Listed> {
    let path = steam.join(LIBRARY_FOLDERS_FILE);
    let Some(tree) = read_vdf_or_report(
        host,
        &path,
        SMALL_VDF_MAX_BYTES,
        issues,
        LIBRARY_FOLDERS_FILE,
    ) else {
        return Vec::new();
    };
    let Some(folders) = tree.get("libraryfolders") else {
        issues.add(IssueKind::Malformed, LIBRARY_FOLDERS_FILE);
        return Vec::new();
    };
    folders
        .entries()
        .iter()
        .filter_map(|(key, value)| library_entry(key, value))
        .collect()
}

/// One entry: the current form (an object with `path`), or the old one (a
/// numbered key with the path as its value). Other keys
/// (`contentstatsid`) are not libraries.
fn library_entry(key: &str, value: &Kv) -> Option<Listed> {
    let numbered = key.parse::<u32>().is_ok();
    let (path, apps) = match value {
        Kv::Obj(_) => (value.str_of("path")?, app_ids(value.get("apps"))),
        Kv::Str(path) if numbered => (path.as_str(), Vec::new()),
        _ => return None,
    };
    let path = path.trim();
    (!path.is_empty()).then(|| Listed {
        is_first: key == "0",
        path: HostPath::new(path),
        apps,
    })
}

fn app_ids(apps: Option<&Kv>) -> Vec<u32> {
    apps.map(Kv::entries)
        .unwrap_or_default()
        .iter()
        .filter_map(|(id, _)| id.parse().ok())
        .collect()
}
