//! Dependency rules between workspace crates.
//!
//! The rules come from the architecture plan: the core sees only traits,
//! providers see only the API, OS code lives only in `asobia-platform`.
//! A new workspace crate without a rule here is itself a violation, so the
//! table cannot silently fall behind.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::Violation;

/// Which workspace crates a crate may depend on (any dependency kind).
#[derive(Debug, Clone, Copy)]
enum Allowed {
    Only(&'static [&'static str]),
    Any,
}

const API: &str = "asobia-api";
const PROVIDER_PREFIX: &str = "asobia-provider-";
const PLATFORM: &str = "asobia-platform";
const STORE: &str = "asobia-store";
const XTASK: &str = "xtask";

fn rule_for(krate: &str) -> Option<Allowed> {
    if krate.starts_with(PROVIDER_PREFIX) {
        return Some(Allowed::Only(&[API]));
    }
    let allowed = match krate {
        "asobia-api" => Allowed::Only(&[]),
        "asobia-core" => Allowed::Only(&[API]),
        "asobia-store" => Allowed::Only(&[API, "asobia-core"]),
        "asobia-platform" => Allowed::Only(&[API]),
        "asobia-saves" => Allowed::Only(&[API]),
        "asobia-cli" => Allowed::Any,
        "xtask" => Allowed::Only(&[]),
        _ => return None,
    };
    Some(allowed)
}

/// External crates that only one workspace crate may use.
const RESTRICTED_EXTERNAL: &[(&str, &str)] = &[
    ("windows", PLATFORM),
    ("windows-sys", PLATFORM),
    ("windows-registry", PLATFORM),
    ("winreg", PLATFORM),
    ("winapi", PLATFORM),
    ("rusqlite", STORE),
];

/// OS-specific conditional compilation is allowed only in `asobia-platform`.
const OS_CFG_NEEDLES: &[&str] = &[
    "cfg(windows",
    "cfg!(windows",
    "cfg(unix",
    "cfg!(unix",
    "target_os",
    "target_family",
];

/// A workspace crate as the checks see it.
#[derive(Debug, Clone)]
pub struct Crate {
    pub name: String,
    pub dir: PathBuf,
    /// Names of all direct dependencies (normal, build and dev).
    pub deps: Vec<String>,
}

pub fn run() -> Result<Vec<Violation>, String> {
    let crates = load_workspace()?;
    let mut violations = check_graph(&crates);
    for krate in &crates {
        if krate.name == PLATFORM || krate.name == XTASK {
            continue;
        }
        violations.extend(check_os_cfg(krate)?);
    }
    Ok(violations)
}

fn load_workspace() -> Result<Vec<Crate>, String> {
    let metadata = cargo_metadata::MetadataCommand::new()
        .no_deps()
        .exec()
        .map_err(|e| format!("cargo metadata: {e}"))?;
    let members = metadata.workspace_packages();
    Ok(members
        .into_iter()
        .map(|p| Crate {
            name: p.name.to_string(),
            dir: p
                .manifest_path
                .parent()
                .map(|d| d.as_std_path().to_path_buf())
                .unwrap_or_default(),
            deps: p.dependencies.iter().map(|d| d.name.clone()).collect(),
        })
        .collect())
}

/// Checks the dependency graph. Pure, so it is unit-tested below.
pub fn check_graph(crates: &[Crate]) -> Vec<Violation> {
    let workspace: BTreeMap<&str, &Crate> = crates.iter().map(|c| (c.name.as_str(), c)).collect();
    let mut out = Vec::new();

    for krate in crates {
        let place = format!("{}/Cargo.toml", krate.name);
        let Some(rule) = rule_for(&krate.name) else {
            out.push(Violation::new(
                place,
                "no dependency rule for this crate; add one to xtask/src/deps.rs",
            ));
            continue;
        };

        for dep in &krate.deps {
            if workspace.contains_key(dep.as_str())
                && let Allowed::Only(allowed) = rule
                && !allowed.contains(&dep.as_str())
            {
                out.push(Violation::new(
                    place.clone(),
                    format!("must not depend on `{dep}` (allowed: {allowed:?})"),
                ));
            }
            if let Some((_, owner)) = RESTRICTED_EXTERNAL.iter().find(|(name, _)| name == dep)
                && krate.name != *owner
            {
                out.push(Violation::new(
                    place.clone(),
                    format!("`{dep}` may be used only in `{owner}`"),
                ));
            }
        }
    }
    out
}

fn check_os_cfg(krate: &Crate) -> Result<Vec<Violation>, String> {
    let mut out = Vec::new();
    for file in rust_files(&krate.dir)? {
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
        let rel = file.strip_prefix(&krate.dir).unwrap_or(&file);
        let rel = rel.display().to_string().replace('\\', "/");
        out.extend(find_os_cfg(&krate.name, &rel, &text));
    }
    Ok(out)
}

/// Finds OS-specific `cfg` uses in one file. Pure, unit-tested below.
pub fn find_os_cfg(krate: &str, file: &str, text: &str) -> Vec<Violation> {
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let code = line.split("//").next().unwrap_or("");
        if OS_CFG_NEEDLES.iter().any(|n| code.contains(n)) {
            out.push(Violation::new(
                format!("{krate}/{file}:{}", i + 1),
                "OS-specific cfg belongs in asobia-platform",
            ));
        }
    }
    out
}

fn rust_files(dir: &Path) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = std::fs::read_dir(&d).map_err(|e| format!("read {}: {e}", d.display()))?;
        for entry in entries {
            let path = entry
                .map_err(|e| format!("read {}: {e}", d.display()))?
                .path();
            if path.is_dir() {
                if path.file_name().is_some_and(|n| n != "target") {
                    stack.push(path);
                }
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn krate(name: &str, deps: &[&str]) -> Crate {
        Crate {
            name: name.into(),
            dir: PathBuf::new(),
            deps: deps.iter().map(|d| d.to_string()).collect(),
        }
    }

    fn full_workspace() -> Vec<Crate> {
        vec![
            krate("asobia-api", &["serde"]),
            krate("asobia-core", &["asobia-api"]),
            krate("asobia-store", &["asobia-api", "asobia-core", "rusqlite"]),
            krate("asobia-platform", &["asobia-api", "windows-sys"]),
            krate("asobia-saves", &["asobia-api"]),
            krate("asobia-provider-steam", &["asobia-api"]),
            krate(
                "asobia-cli",
                &["asobia-core", "asobia-store", "asobia-provider-steam"],
            ),
            krate("xtask", &["cargo_metadata"]),
        ]
    }

    #[test]
    fn the_planned_graph_passes() {
        assert_eq!(check_graph(&full_workspace()), vec![]);
    }

    #[test]
    fn core_must_not_see_store() {
        let mut ws = full_workspace();
        ws[1].deps.push("asobia-store".into());
        let v = check_graph(&ws);
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("asobia-store"));
    }

    #[test]
    fn provider_sees_only_api() {
        let mut ws = full_workspace();
        ws.push(krate(
            "asobia-provider-epic",
            &["asobia-api", "asobia-platform"],
        ));
        assert_eq!(check_graph(&ws).len(), 1);
    }

    #[test]
    fn windows_crates_only_in_platform() {
        let mut ws = full_workspace();
        ws[4].deps.push("windows".into());
        let v = check_graph(&ws);
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("asobia-platform"));
    }

    #[test]
    fn sqlite_only_in_store() {
        let mut ws = full_workspace();
        ws[1].deps.push("rusqlite".into());
        assert_eq!(check_graph(&ws).len(), 1);
    }

    #[test]
    fn unknown_crate_needs_a_rule() {
        let mut ws = full_workspace();
        ws.push(krate("asobia-mystery", &[]));
        let v = check_graph(&ws);
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("no dependency rule"));
    }

    #[test]
    fn os_cfg_is_found_but_comments_are_ignored() {
        let text = "fn a() {}\n#[cfg(windows)]\nfn b() {}\n// cfg(windows) in a comment\nlet x = cfg!(unix);\n";
        let v = find_os_cfg("asobia-core", "src/lib.rs", text);
        let places: Vec<_> = v.iter().map(|v| v.place.as_str()).collect();
        assert_eq!(
            places,
            ["asobia-core/src/lib.rs:2", "asobia-core/src/lib.rs:5"]
        );
    }
}
