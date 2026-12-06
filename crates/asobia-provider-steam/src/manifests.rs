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

use std::collections::BTreeSet;

use asobia_api::{DirEntry, EntryKind, ExternalId, HostApi, HostPath, Issue, IssueKind};

use crate::issues::{Issues, with_vdf};
use crate::kv::Kv;
use crate::libraries::Library;
use crate::limits::{MAX_DIR_ENTRIES, SMALL_VDF_MAX_BYTES};
use crate::numbers::parse_id;
use crate::paths::is_plain_name;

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

/// The manifests of one library.
#[derive(Debug, Default)]
pub(crate) struct LibraryManifests {
    /// The manifests that could be read and trusted.
    pub(crate) manifests: Vec<AppManifest>,
    /// Every app id with a manifest file, good or not. An app the library
    /// lists but that is not here has lost its manifest.
    pub(crate) files: BTreeSet<u32>,
    /// False when the library's `steamapps` could not be listed, or a
    /// manifest there could not be read (the host failed): a game missing
    /// from `manifests` may still be installed.
    pub(crate) complete: bool,
}

/// Every readable manifest of one reachable library. A manifest that
/// cannot be read or trusted is an issue that names its app.
pub(crate) fn read_manifests(
    host: &dyn HostApi,
    library: &Library,
    issues: &mut Issues,
) -> LibraryManifests {
    let mut out = LibraryManifests {
        complete: true,
        ..LibraryManifests::default()
    };
    let steamapps = library.path.join("steamapps");
    let entries = match host.list_dir(&steamapps, MAX_DIR_ENTRIES) {
        Ok(entries) => entries,
        Err(error) => {
            issues.host(error, library.subject("steamapps"));
            out.complete = false;
            return out;
        }
    };
    for (appid, file) in manifest_files(&entries) {
        out.files.insert(appid);
        let subject = library.subject(&format!("steamapps/{file}"));
        let game = ExternalId(appid.to_string());
        match with_vdf(host, &steamapps.join(file), SMALL_VDF_MAX_BYTES, |tree| {
            manifest_from(appid, tree.get("AppState"))
        }) {
            Ok(Some(manifest)) => out.manifests.push(manifest),
            Ok(None) => issues.push(Issue::new(IssueKind::EntrySkipped, subject).for_game(game)),
            Err(problem) => {
                // Read failed (not "gone since the listing"): the game may be there.
                if matches!(problem, crate::issues::FileProblem::Host(error) if error != asobia_api::HostError::NotFound)
                {
                    out.complete = false;
                }
                issues.push(problem.issue(subject).for_game(game));
            }
        }
    }
    out
}

/// What one library holds of one app's manifest.
pub(crate) enum OneManifest {
    Absent,
    /// There, but not one to trust (the scan's issue for it).
    Broken,
    Good(AppManifest),
}

/// The manifest of `appid` in `library`, read alone.
pub(crate) fn one_manifest(host: &dyn HostApi, library: &Library, appid: u32) -> OneManifest {
    let file = library
        .path
        .join("steamapps")
        .join(&format!("appmanifest_{appid}.acf"));
    match with_vdf(host, &file, SMALL_VDF_MAX_BYTES, |tree| {
        manifest_from(appid, tree.get("AppState"))
    }) {
        Ok(Some(manifest)) => OneManifest::Good(manifest),
        Ok(None) => OneManifest::Broken,
        Err(problem) if problem.is_not_found() => OneManifest::Absent,
        Err(_) => OneManifest::Broken,
    }
}

/// The folder `manifest` of `library` names, if it is there.
pub(crate) fn folder_of(
    host: &dyn HostApi,
    library: &Library,
    manifest: &AppManifest,
) -> Option<HostPath> {
    let folder = library
        .path
        .join("steamapps")
        .join("common")
        .join(&manifest.install_dir);
    match host.stat(&folder) {
        Ok(stat) if stat.kind == EntryKind::Dir => Some(folder),
        _ => None,
    }
}

/// `(appid, file name)` of the manifest files in a listing, by app id.
/// The id must be written exactly one way (`appmanifest_+7.acf` and
/// `appmanifest_07.acf` are not app 7).
pub(crate) fn manifest_files(entries: &[DirEntry]) -> Vec<(u32, &str)> {
    let mut files: Vec<(u32, &str)> = entries
        .iter()
        .filter(|e| e.kind == EntryKind::File)
        .filter_map(|e| {
            let id = e.name.strip_prefix("appmanifest_")?.strip_suffix(".acf")?;
            Some((parse_id(id)?, e.name.as_str()))
        })
        .collect();
    files.sort_unstable();
    files
}

/// The manifest's facts, or `None` if it cannot be trusted: no `appid`
/// inside, or one that differs from the file name, or `installdir`
/// missing or not a plain name (a hostile `..\..\Windows` or `Game.` must
/// never become a game folder).
fn manifest_from(file_appid: u32, state: Option<&Kv<'_>>) -> Option<AppManifest> {
    let state = state?;
    if state.str_of("appid").and_then(parse_id) != Some(file_appid) {
        return None;
    }
    let install_dir = state.str_of("installdir")?;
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
            r#""AppState" { "appid" "10x" "installdir" "Game" }"#,
            r#""AppState" { "appid" "+10" "installdir" "Game" }"#,
            r#""AppState" { "installdir" "Game" }"#,
            r#""AppState" { "appid" "10" "installdir" "..\\..\\Windows" }"#,
            r#""AppState" { "appid" "10" "installdir" ".." }"#,
            r#""AppState" { "appid" "10" "installdir" "..." }"#,
            r#""AppState" { "appid" "10" "installdir" "Game." }"#,
            r#""AppState" { "appid" "10" "installdir" "Game " }"#,
            r#""AppState" { "appid" "10" "installdir" "NUL" }"#,
            r#""AppState" { "appid" "10" "installdir" "com1.txt" }"#,
            r#""AppState" { "appid" "10" "installdir" "Ga*me" }"#,
            r#""AppState" { "appid" "10" "installdir" "C:Game" }"#,
            r#""AppState" { "appid" "10" "installdir" "" }"#,
            r#""AppState" { "appid" "10" }"#,
            r#""Other" { "appid" "10" "installdir" "Game" }"#,
        ] {
            assert_eq!(manifest(bad), None, "{bad}");
        }
    }

    #[test]
    fn odd_file_names_are_not_manifests() {
        let entry = |name: &str| DirEntry {
            name: name.into(),
            kind: EntryKind::File,
        };
        let entries = [
            entry("appmanifest_+7.acf"),
            entry("appmanifest_07.acf"),
            entry("appmanifest_0.acf"),
            entry("appmanifest_.acf"),
            entry("appmanifest_7.acf"),
        ];
        assert_eq!(manifest_files(&entries), [(7, "appmanifest_7.acf")]);
    }

    #[test]
    fn missing_state_flags_mean_not_ready() {
        let m = manifest(r#""AppState" { "appid" "10" "installdir" "Game" "StateFlags" "x" }"#)
            .unwrap();
        assert!(!m.fully_installed);
    }
}
