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
//! form is read too.
//!
//! The Steam folder we found (or the user chose) is always library 0, even
//! if the file is missing or broken. Entry `"0"` of the file is Steam's
//! own record of its folder. It never adds a library and never moves the
//! Steam folder somewhere else: a copy of Steam on another drive still
//! names the original folder there, and the user's choice wins. Only when
//! it names our folder (in any spelling) does its app list count; naming
//! another folder, it is left out whole.

use std::collections::BTreeSet;

use asobia_api::{EntryKind, HostApi, HostError, HostPath, IssueKind};

use crate::issues::{Issues, with_vdf_or_report};
use crate::kv::Kv;
use crate::limits::{MAX_LIBRARIES, SMALL_VDF_MAX_BYTES};
use crate::numbers::parse_id;
use crate::paths::is_safe_folder_path;

pub(crate) const LIBRARY_FOLDERS_FILE: &str = "steamapps/libraryfolders.vdf";

/// One library folder.
#[derive(Debug, Clone)]
pub(crate) struct Library {
    /// 0 is the Steam folder. Used in issues instead of the path.
    pub(crate) index: usize,
    pub(crate) path: HostPath,
    /// App ids the file lists for this library: which library an app
    /// belongs to, and which games a library that cannot be reached holds.
    pub(crate) listed_apps: BTreeSet<u32>,
    /// Whether `<path>/steamapps` can be read right now. A refused path
    /// (network share, device, relative) is never reachable.
    pub(crate) reachable: bool,
}

impl Library {
    /// How issues name a file of this library without its path.
    pub(crate) fn subject(&self, rel: &str) -> String {
        format!("library {}: {rel}", self.index)
    }

    fn name(&self) -> String {
        format!("library {}", self.index)
    }
}

/// The libraries, the Steam folder first.
pub(crate) fn read_libraries(
    host: &dyn HostApi,
    steam: &HostPath,
    issues: &mut Issues,
) -> Vec<Library> {
    let os = host.os();
    let steam_key = steam.comparison_key(os);
    let mut steam_library = Library {
        index: 0,
        path: steam.clone(),
        listed_apps: BTreeSet::new(),
        reachable: true,
    };
    let mut others = Vec::new();
    for entry in read_listed(host, steam, issues) {
        let same = entry.path.comparison_key(os) == steam_key;
        if same {
            if entry.is_first {
                // Steam's own spelling of the same folder (the registry
                // gives it in lower case): nicer to show, same place.
                steam_library.path = entry.path;
            }
            steam_library.listed_apps.extend(entry.apps);
        } else if !entry.is_first {
            others.push(entry);
        }
        // Entry "0" naming another folder (the original of a copied Steam
        // folder, or the target of a link) describes that folder, not
        // ours: it is left out, its app list too.
    }

    let mut seen = BTreeSet::from([steam_key]);
    let mut libraries = vec![steam_library];
    for entry in others {
        let key = entry.path.comparison_key(os);
        if seen.contains(&key) {
            continue;
        }
        // Only an accepted spelling hides later ones: a refused `D:\Lib.`
        // must not hide a good `D:\Lib` after it.
        if is_safe_folder_path(&entry.path, os) {
            seen.insert(key);
        }
        if libraries.len() >= MAX_LIBRARIES {
            issues.add(IssueKind::TooLarge, LIBRARY_FOLDERS_FILE);
            break;
        }
        let mut library = Library {
            index: libraries.len(),
            path: entry.path,
            listed_apps: entry.apps.into_iter().collect(),
            reachable: false,
        };
        library.reachable = check_reachable(host, &library, issues);
        libraries.push(library);
    }
    libraries
}

/// Whether the library can be read. A path that is not a plain local
/// absolute path is refused before the host sees it.
fn check_reachable(host: &dyn HostApi, library: &Library, issues: &mut Issues) -> bool {
    if !is_safe_folder_path(&library.path, host.os()) {
        issues.add(IssueKind::RefusedPath, library.name());
        return false;
    }
    match host.stat(&library.path.join("steamapps")) {
        Ok(stat) if stat.kind == EntryKind::Dir => true,
        Ok(_) | Err(HostError::NotFound) => {
            issues.add(IssueKind::LibraryMissing, library.name());
            false
        }
        Err(error) => {
            issues.host(error, library.name());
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
    let listed = with_vdf_or_report(
        host,
        &path,
        SMALL_VDF_MAX_BYTES,
        issues,
        LIBRARY_FOLDERS_FILE,
        |tree| {
            let folders = tree.get("libraryfolders")?;
            Some(
                folders
                    .entries()
                    .iter()
                    .filter_map(|(key, value)| library_entry(key, value))
                    .collect(),
            )
        },
    );
    match listed {
        Some(Some(listed)) => listed,
        Some(None) => {
            issues.add(IssueKind::Malformed, LIBRARY_FOLDERS_FILE);
            Vec::new()
        }
        None => Vec::new(),
    }
}

/// One entry: the current form (an object with `path`), or the old one (a
/// numbered key with the path as its value). Other keys
/// (`contentstatsid`) are not libraries.
fn library_entry(key: &str, value: &Kv<'_>) -> Option<Listed> {
    let numbered = key == "0" || parse_id(key).is_some();
    if !numbered {
        return None;
    }
    let (path, apps) = match value {
        Kv::Obj(_) => (value.str_of("path")?, app_ids(value.get("apps"))),
        Kv::Str(path) => (path.as_ref(), Vec::new()),
    };
    let path = path.trim();
    (!path.is_empty()).then(|| Listed {
        is_first: key == "0",
        path: HostPath::new(path),
        apps,
    })
}

fn app_ids(apps: Option<&Kv<'_>>) -> Vec<u32> {
    apps.map(Kv::entries)
        .unwrap_or_default()
        .iter()
        .filter_map(|(id, _)| parse_id(id))
        .collect()
}
