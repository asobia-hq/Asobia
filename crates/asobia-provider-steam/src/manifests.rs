//! Installed apps, from `steamapps/appmanifest_<appid>.acf` in each
//! library.
//!
//! ```text
//! "AppState" { "appid" "10" "name" "..." "StateFlags" "4"
//!              "installdir" "Some Game" "SizeOnDisk" "..." "buildid" "..." }
//! ```
//!
//! `StateFlags & 4` means "fully installed" (Playnite reads it the same
//! way). Without it the app is downloading, updating or broken.

use asobia_api::{DirEntry, EntryKind, HostApi, IssueKind};

use crate::issues::{Issues, read_vdf};
use crate::libraries::Library;
use crate::limits::{MAX_DIR_ENTRIES, SMALL_VDF_MAX_BYTES};

/// The "fully installed" bit of `StateFlags`.
const FULLY_INSTALLED: u64 = 4;

/// What one manifest says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AppManifest {
    pub(crate) appid: u32,
    pub(crate) name: Option<String>,
    /// The folder name under `steamapps/common`, checked to be one plain
    /// name.
    pub(crate) install_dir: String,
    pub(crate) fully_installed: bool,
    pub(crate) size_bytes: Option<u64>,
    pub(crate) build: Option<String>,
}

/// Every readable manifest of one reachable library.
pub(crate) fn read_manifests(
    host: &dyn HostApi,
    library: &Library,
    issues: &mut Issues,
) -> Vec<AppManifest> {
    let steamapps = library.path.join("steamapps");
    let entries = match host.list_dir(&steamapps, MAX_DIR_ENTRIES) {
        Ok(entries) => entries,
        Err(error) => {
            issues.host(error, library.subject("steamapps"));
            return Vec::new();
        }
    };
    let mut out = Vec::new();
    for (appid, file) in manifest_files(&entries) {
        let subject = library.subject(&format!("steamapps/{file}"));
        match read_vdf(host, &steamapps.join(file), SMALL_VDF_MAX_BYTES) {
            Ok(tree) => match manifest_from(appid, tree.get("AppState")) {
                Some(manifest) => out.push(manifest),
                None => issues.add(IssueKind::EntrySkipped, subject),
            },
            Err(problem) => problem.report(issues, subject),
        }
    }
    out
}

/// `(appid, file name)` of the manifest files in a listing.
fn manifest_files(entries: &[DirEntry]) -> Vec<(u32, &str)> {
    let mut files: Vec<(u32, &str)> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .filter_map(|e| {
            let id = e.name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?;
            Some((id.parse().ok()?, e.name.as_str()))
        })
        .collect();
    files.sort_unstable();
    files
}

/// The manifest's facts, or `None` if it cannot be trusted: the id inside
/// differs from the file name, or `installdir` is missing or not a plain
/// name (a hostile `..\..\Windows` must never become a game folder).
fn manifest_from(file_appid: u32, state: Option<&crate::kv::Kv>) -> Option<AppManifest> {
    let state = state?;
    if let Some(inner) = state.u64_of("appid")
        && inner != u64::from(file_appid)
    {
        return None;
    }
    let install_dir = state.str_of("installdir").map(str::trim)?;
    if !is_plain_name(install_dir) {
        return None;
    }
    Some(AppManifest {
        appid: file_appid,
        name: state
            .str_of("name")
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .map(str::to_owned),
        install_dir: install_dir.to_owned(),
        fully_installed: state.u64_of("StateFlags").unwrap_or(0) & FULLY_INSTALLED != 0,
        size_bytes: state.u64_of("SizeOnDisk"),
        build: state
            .str_of("buildid")
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .map(str::to_owned),
    })
}

/// One folder name that cannot climb out of `steamapps/common` or mean
/// something else on Windows: no separators, no drive colon, not `.` or
/// `..`, no control characters, not too long.
pub(crate) fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name != "."
        && name != ".."
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vdf_text::parse;

    fn manifest(text: &str) -> Option<AppManifest> {
        let tree = parse(text.as_bytes()).ok()?;
        manifest_from(10, tree.get("AppState"))
    }

    #[test]
    fn reads_the_fields_we_need() {
        let m = manifest(
            r#""AppState" { "appid" "10" "name" " Game " "StateFlags" "1030"
               "installdir" "Game Dir" "SizeOnDisk" "123" "buildid" "77" }"#,
        )
        .unwrap();
        assert_eq!(m.name.as_deref(), Some("Game"));
        assert!(m.fully_installed, "1030 has bit 4");
        assert_eq!(m.size_bytes, Some(123));
        assert_eq!(m.build.as_deref(), Some("77"));
        assert_eq!(m.install_dir, "Game Dir");
    }

    #[test]
    fn untrusted_manifests_are_refused() {
        for bad in [
            r#""AppState" { "appid" "11" "installdir" "Game" }"#,
            r#""AppState" { "appid" "10" "installdir" "..\\..\\Windows" }"#,
            r#""AppState" { "appid" "10" "installdir" ".." }"#,
            r#""AppState" { "appid" "10" "installdir" "C:Game" }"#,
            r#""AppState" { "appid" "10" "installdir" "" }"#,
            r#""AppState" { "appid" "10" }"#,
            r#""Other" { "appid" "10" "installdir" "Game" }"#,
        ] {
            assert_eq!(manifest(bad), None, "{bad}");
        }
    }

    #[test]
    fn missing_state_flags_mean_not_ready() {
        let m = manifest(r#""AppState" { "installdir" "Game" "StateFlags" "x" }"#).unwrap();
        assert!(!m.fully_installed);
    }
}
