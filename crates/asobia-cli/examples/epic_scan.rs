//! Runs the Epic provider (layer A) against this computer's Epic launcher
//! folders, or against a folder you name. Read-only: it lists files, reads
//! the launcher's manifests and prints counts. It starts nothing and prints
//! no game names or paths.
//!
//! ```text
//! cargo run -p asobia-cli --example epic_scan
//! cargo run -p asobia-cli --example epic_scan -- <folder that holds EpicGamesLauncher\Data\Manifests>
//! ```
//!
//! Also builds (and checks, without starting anything) a launch plan for
//! each playable copy, and prints only whether it could be made.

use std::collections::BTreeMap;
use std::process::ExitCode;

use asobia_api::{HostPath, LibraryProvider, ScanRequest};
use asobia_platform::LocalHost;
use asobia_provider_epic::{EpicConfig, EpicProvider};

fn main() -> ExitCode {
    let data_dir = std::env::args().nth(1).map(HostPath::new);
    let provider = EpicProvider::new(EpicConfig {
        data_dir,
        launcher_dir: None,
    });
    let host = LocalHost::new();

    println!("health: {:?}", provider.health(&host).state);
    let report = match provider.scan(&host, &ScanRequest::default()) {
        Ok(report) => report,
        Err(error) => {
            println!("scan failed: {error} (key {})", error.key());
            return ExitCode::FAILURE;
        }
    };
    println!("scan health: {:?}", report.health.state);
    println!("copies: {}", report.copies.len());
    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
    let mut by_install: BTreeMap<&str, usize> = BTreeMap::new();
    for copy in &report.copies {
        *by_kind.entry(format!("{:?}", copy.kind)).or_default() += 1;
        let state = match copy.install {
            asobia_api::InstallState::Installed(_) => "installed",
            asobia_api::InstallState::Incomplete(_) => "incomplete",
            asobia_api::InstallState::NotInstalled => "not installed",
            asobia_api::InstallState::Unavailable => "unavailable",
        };
        *by_install.entry(state).or_default() += 1;
    }
    println!("by kind: {by_kind:?}");
    println!("by install state: {by_install:?}");
    for issue in &report.health.issues {
        println!("issue: {:?} {:?}", issue.kind, issue.cause);
    }

    let mut plans_ok = 0;
    let mut plans_failed = Vec::new();
    for copy in report.copies.iter().filter(|c| c.kind.is_playable()) {
        match provider.launch_plan(&host, copy) {
            Ok(_) => plans_ok += 1,
            Err(error) => plans_failed.push(error.key()),
        }
    }
    println!("launch plans: {plans_ok} made, failed: {plans_failed:?}");
    ExitCode::SUCCESS
}
