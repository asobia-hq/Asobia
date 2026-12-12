//! Dependency rules between workspace crates.
//!
//! The rules keep the layers apart: the core sees providers, storage and
//! the OS only through traits; providers see only `asobia-api`; OS-specific
//! code lives only in `asobia-platform`; SQLite only in `asobia-store`.
//! A new workspace crate without a rule here is itself a violation, so the
//! table cannot silently fall behind.
//!
//! One more rule lives here because it is about layers too: the save engine
//! touches the disk only through its `Fs` trait, so `std::fs` may appear in
//! `asobia-saves` only in `fs.rs` and in test code. Test code means the
//! test-only files listed in `SAVES_FS_FILES` and everything after the
//! first `#[cfg(test)]` line of a file (tests sit at the bottom by
//! convention).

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
        // The store indexes the vault: a snapshot row is a projection of a
        // snapshot manifest, and a rebuild reads manifests. Depending on
        // the save engine keeps that projection next to the schema. The
        // save engine itself never sees SQLite (see docs/spec/store.md).
        "asobia-store" => Allowed::Only(&[API, "asobia-core", SAVES]),
        "asobia-platform" => Allowed::Only(&[API]),
        "asobia-saves" => Allowed::Only(&[API]),
        // The wire protocol is shared by the daemon, the window and later
        // plugins in other languages, so it must stay a thin leaf: no
        // engine, no storage, no OS code. `asobia-api` is allowed for the
        // day shared contract types move there; today it uses none.
        "asobia-rpc" => Allowed::Only(&[API]),
        // The real world behind the launch pipeline's ports, shared by the
        // command line and the daemon: processes (the platform), snapshots
        // (the save engine) and sessions (the store). No provider, no
        // protocol: the callers bring those.
        "asobia-launch-host" => Allowed::Only(&[API, "asobia-core", PLATFORM, SAVES, STORE]),
        // The queue of Asobia's own downloads and the install engine contract: plain
        // rules on threads, no OS, no protocol, no store. The daemon wires it; the
        // window's fake daemon runs it with the fake engine.
        "asobia-install" => Allowed::Only(&[]),
        // legendary behind the install engine: the queue's contract, no OS (the daemon
        // hands it a way to start programs), no protocol, no store. The platform is for
        // its tests only (a dev-dependency: they run the fake legendary as a process).
        // It also takes the checked sign-in code from the sign-in window's library
        // (`asobia-signin`, built without its window): `auth --code` takes nothing else.
        "asobia-legendary" => Allowed::Only(&["asobia-install", SIGNIN, PLATFORM]),
        // The sign-in window: a pure library (recipes, the code, its catches) and the
        // window program on WebView2. No protocol, no store, no Asobia OS code: the window
        // is its own program. The platform is for its tests only (a dev-dependency: they
        // start the fake window as a process the way the daemon does).
        "asobia-signin" => Allowed::Only(&[PLATFORM]),
        "asobia-cli" => Allowed::Any,
        // The daemon wires the pieces together: the store, the providers
        // (through the OS host), the protocol and the channel. It names
        // each crate it may use, so a new dependency is a decision here.
        "asobia-daemon" => Allowed::Only(&[
            API,
            "asobia-rpc",
            STORE,
            SAVES,
            PLATFORM,
            NET,
            "asobia-core",
            "asobia-launch-host",
            // Asobia's own downloads: the queue, the engine contract, the fake engine.
            "asobia-install",
            // legendary behind the install engine, and Epic's accounts.
            "asobia-legendary",
            // The sign-in window's library: its recipes, the code read from the window
            // program's line or a paste. The window program is started, never linked.
            SIGNIN,
            "asobia-provider-steam",
            // Epic, layer A: the daemon reads Epic's files itself (with its
            // own host) to check what the Epic plugin's plans run and where
            // its games are, as it does for Steam.
            "asobia-provider-epic",
            // The games added by hand: the provider and the games file's
            // format, shared with the command line.
            "asobia-provider-manual",
            // Providers in their own process: the daemon's side of the
            // plugin protocol (the Steam plugin). The in-process Steam
            // provider above stays as the switch back until parity is
            // proven in daily use; then this dependency goes.
            PLUGIN,
        ]),
        // The plugin protocol: both sides of it, on top of the provider
        // contract and the line codec. No OS code (the daemon hands it a
        // way to start programs), no storage, no provider.
        "asobia-plugin" => Allowed::Only(&[API, "asobia-rpc"]),
        // The Steam provider in its own process: the provider and the
        // protocol. The daemon, the core, the platform, the store and the codec are
        // for its parity tests only (dev-dependencies: the program uses
        // none of them; it reaches the computer only through host calls).
        "asobia-plugin-steam" => Allowed::Only(&[
            API,
            PLUGIN,
            "asobia-provider-steam",
            "asobia-daemon",
            "asobia-core",
            PLATFORM,
            STORE,
            "asobia-rpc",
        ]),
        // The Epic provider in its own process, as the Steam one. The
        // daemon, the core, the platform and the store are for its tests
        // only (dev-dependencies).
        "asobia-plugin-epic" => Allowed::Only(&[
            API,
            PLUGIN,
            "asobia-provider-epic",
            "asobia-daemon",
            "asobia-core",
            PLATFORM,
            STORE,
        ]),
        // The network module is a leaf: HTTPS and nothing of Asobia's own,
        // so what it may do is all in one small crate.
        "asobia-net" => Allowed::Only(&[]),
        "xtask" => Allowed::Only(&[]),
        _ => return None,
    };
    Some(allowed)
}

const NET: &str = "asobia-net";
const SIGNIN: &str = "asobia-signin";
const PLUGIN: &str = "asobia-plugin";

/// External crates that only one workspace crate may use.
const RESTRICTED_EXTERNAL: &[(&str, &str)] = &[
    ("windows", PLATFORM),
    ("windows-sys", PLATFORM),
    ("windows-registry", PLATFORM),
    ("winreg", PLATFORM),
    ("winapi", PLATFORM),
    ("libc", PLATFORM),
    ("rusqlite", STORE),
    // HTTP and TLS live in the network module only: no other crate can
    // open a connection to the internet on its own.
    ("ureq", NET),
    ("ureq-proto", NET),
    ("rustls", NET),
    ("native-tls", NET),
    ("reqwest", NET),
    ("hyper", NET),
    ("hyper-util", NET),
    ("http-body-util", NET),
    ("h2", NET),
    ("isahc", NET),
    ("curl", NET),
    ("attohttpc", NET),
    ("minreq", NET),
    ("surf", NET),
    ("tungstenite", NET),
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

/// Test-only files outside `asobia-platform` that may still use OS `cfg`.
/// Test fixtures sometimes need an OS call (`asobia-saves` makes folder
/// links: a symlink on Linux, a junction on Windows); product code never.
/// The command line's tests make a file unreadable (a lock without
/// sharing on Windows, no permission on Linux); the daemon's trailer cache
/// tests a rename over a playlist FFmpeg holds open (Windows only) and a cache
/// folder swapped for a link mid-download (Unix only: Windows refuses the rename).
const OS_CFG_TEST_FILES: &[(&str, &str)] = &[
    ("asobia-saves", "src/test_support.rs"),
    ("asobia-cli", "tests/support/unreadable.rs"),
    ("asobia-daemon", "src/trailers/media/windows_tests.rs"),
    ("asobia-daemon", "src/trailers/media/unix_tests.rs"),
    ("asobia-daemon", "src/trailers/pictures/unix_tests.rs"),
];

/// Product files outside `asobia-platform` that may use OS `cfg`: the sign-in window
/// program is a Windows program by nature (WebView2), so its entry picks the window on
/// Windows and "unavailable" elsewhere. Its library stays free of OS code.
const OS_CFG_PROGRAM_FILES: &[(&str, &str)] = &[(SIGNIN, "src/bin/asobia-signin/main.rs")];

const SAVES: &str = "asobia-saves";

/// Files of `asobia-saves` that may use `std::fs` directly.
/// Besides `fs.rs`, all of them are test-only modules.
const SAVES_FS_FILES: &[&str] = &[
    "src/fs.rs",
    "src/test_support.rs",
    "src/crash_tests.rs",
    "src/restore/tests.rs",
    "src/restore/cloud_tests.rs",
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
        if krate.name == SAVES {
            violations.extend(check_saves_fs(krate)?);
        }
    }
    Ok(violations)
}

fn check_saves_fs(krate: &Crate) -> Result<Vec<Violation>, String> {
    let mut out = Vec::new();
    for file in rust_files(&krate.dir)? {
        let rel = file.strip_prefix(&krate.dir).unwrap_or(&file);
        let rel = rel.display().to_string().replace('\\', "/");
        if SAVES_FS_FILES.contains(&rel.as_str()) {
            continue;
        }
        let text =
            std::fs::read_to_string(&file).map_err(|e| format!("read {}: {e}", file.display()))?;
        out.extend(find_direct_fs(&krate.name, &rel, &text));
    }
    Ok(out)
}

/// Finds `std::fs` before the first `#[cfg(test)]`. Pure, unit-tested.
pub fn find_direct_fs(krate: &str, file: &str, text: &str) -> Vec<Violation> {
    let needle = ["std", "::", "fs"].concat();
    text.lines()
        .take_while(|line| line.trim() != "#[cfg(test)]")
        .enumerate()
        .filter(|(_, line)| line.split("//").next().unwrap_or("").contains(&needle))
        .map(|(i, _)| {
            Violation::new(
                format!("{krate}/{file}:{}", i + 1),
                "the save engine uses the disk only through its Fs trait (fs.rs)",
            )
        })
        .collect()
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
    if OS_CFG_TEST_FILES.contains(&(krate, file)) || OS_CFG_PROGRAM_FILES.contains(&(krate, file))
    {
        return out;
    }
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
            krate("asobia-rpc", &["serde", "serde_json"]),
        ]
    }

    #[test]
    fn the_planned_graph_passes() {
        assert_eq!(check_graph(&full_workspace()), vec![]);
    }

    #[test]
    fn rpc_stays_a_leaf() {
        let mut ws = full_workspace();
        let rpc = ws.len() - 1;
        ws[rpc].deps.push("asobia-saves".into());
        let v = check_graph(&ws);
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("asobia-saves"));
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
            "asobia-provider-gog",
            &["asobia-api", "asobia-platform"],
        ));
        assert_eq!(check_graph(&ws).len(), 1);
    }

    /// The Epic provider reads JSON: `serde_json` is fine, the OS crate is
    /// not (it reaches the disk only through `HostApi`).
    #[test]
    fn the_epic_provider_may_parse_json_but_not_touch_the_os() {
        let mut ws = full_workspace();
        ws.push(krate("asobia-provider-epic", &["asobia-api", "serde_json"]));
        assert_eq!(check_graph(&ws), vec![]);
        let last = ws.len() - 1;
        ws[last].deps.push("asobia-platform".into());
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
    fn http_only_in_the_network_module() {
        let mut ws = full_workspace();
        ws.push(krate("asobia-net", &["ureq", "rustls"]));
        ws.push(krate("asobia-daemon", &["asobia-net", "asobia-rpc"]));
        assert_eq!(check_graph(&ws), vec![]);
        ws[5].deps.push("reqwest".into());
        let v = check_graph(&ws);
        assert_eq!(v.len(), 1);
        assert!(v[0].message.contains("asobia-net"));
        // The network module itself sees nothing of Asobia's own.
        let mut ws = full_workspace();
        ws.push(krate("asobia-net", &["ureq", "asobia-api"]));
        assert_eq!(check_graph(&ws).len(), 1);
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
    fn direct_fs_is_found_outside_tests_only() {
        let text = "use std::fs::File;
// std::fs in a comment
fn a() {}
#[cfg(test)]
mod tests { use std::fs; }
";
        let v = find_direct_fs("asobia-saves", "src/vault/mod.rs", text);
        let places: Vec<_> = v.iter().map(|v| v.place.as_str()).collect();
        assert_eq!(places, ["asobia-saves/src/vault/mod.rs:1"]);
    }

    #[test]
    fn os_cfg_is_allowed_only_in_listed_test_files() {
        let text = "#[cfg(unix)]\nfn link() {}\n";
        assert!(find_os_cfg("asobia-saves", "src/test_support.rs", text).is_empty());
        assert_eq!(find_os_cfg("asobia-saves", "src/scan.rs", text).len(), 1);
        assert_eq!(
            find_os_cfg("asobia-core", "src/test_support.rs", text).len(),
            1
        );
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
