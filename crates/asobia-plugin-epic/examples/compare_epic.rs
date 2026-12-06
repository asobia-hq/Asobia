//! Compares the Epic provider inside the daemon with the plugin on this
//! computer's own Epic, read-only, and checks the daemon's gate and save
//! roots on the plugin's answers. Prints counts and yes/no only: no title,
//! id or path.
//!
//! ```text
//! cargo build --release -p asobia-plugin-epic
//! cargo run --release -p asobia-plugin-epic --example compare_epic
//! ```
//!
//! Nothing is started but the plugin itself: a launch plan is plain data,
//! and the gate only compares it with the command the daemon builds.

#![expect(
    clippy::print_stdout,
    reason = "a tool run by hand: its output is the report"
)]

use std::path::PathBuf;
use std::sync::Arc;

use asobia_api::{InstallState, LaunchStep, LibraryProvider, ProviderId, ScanRequest};
use asobia_daemon::log::Log;
use asobia_daemon::plugins::{EpicConfig, epic_plugin, plan_gates};
use asobia_platform::LocalHost;
use asobia_provider_epic::EpicProvider;

/// The error, in words without paths (`main` prints it).
fn main() -> Result<(), String> {
    let host = LocalHost::new();
    let inside = EpicProvider::new(EpicConfig::default());
    if !inside.is_present(&host) {
        println!("no Epic data folder on this computer");
        return Ok(());
    }
    // The program next to this example's own (the release folder), as the daemon finds it.
    let program: PathBuf = std::env::current_exe()
        .map_err(|_| "the example does not know its own folder".to_owned())?
        .parent()
        .and_then(|examples| examples.parent())
        .ok_or("the example does not know its own folder")?
        .join(format!(
            "asobia-plugin-epic{}",
            std::env::consts::EXE_SUFFIX
        ));
    let logs = std::env::temp_dir().join("asobia-epic-compare");
    let log = Arc::new(Log::open(&logs, false));
    let plugin = epic_plugin(program, &log).provider;

    let request = ScanRequest {
        include_not_installed: true,
    };
    let report = plugin
        .scan(&host, &request)
        .map_err(|e| format!("the plugin's scan failed: {}", e.key()))?;
    println!(
        "scan equal: {}",
        inside.scan(&host, &request) == Ok(report.clone())
    );
    let playable = report.copies.iter().filter(|c| c.kind.is_playable());
    let installed = playable
        .clone()
        .filter(|c| matches!(c.install, InstallState::Installed(_)))
        .count();
    println!(
        "copies: {} ({} playable, {installed} installed), issues: {}",
        report.copies.len(),
        playable.count(),
        report.health.issues.len()
    );
    println!(
        "change stamp equal: {}",
        plugin.change_stamp(&host) == inside.change_stamp(&host)
    );

    let gates = plan_gates(None, Some(EpicConfig::default()), host);
    let roots = asobia_daemon::trust::trusted_roots(None, Some(EpicConfig::default()), host);
    let epic = ProviderId("epic".into());
    let (mut asked, mut passed, mut bases) = (0, 0, 0);
    for copy in &report.copies {
        if roots(&epic, copy).base.is_some() {
            bases += 1;
        }
        let Ok(plan) = plugin.launch_plan(&host, copy) else {
            continue;
        };
        asked += 1;
        if let Some(step @ LaunchStep::ClientCommand { .. }) = plan.single_step()
            && asobia_core::launch::PlanGate::admit(&gates(&epic, copy), step, copy).is_ok()
        {
            passed += 1;
        }
    }
    println!("plans the daemon's gate lets through: {passed} of {asked}");
    println!("copies with a base folder the daemon read itself: {bases}");
    let _ = std::fs::remove_dir_all(&logs);
    Ok(())
}
