//! A manual check on a real computer: the Steam provider inside the daemon
//! and in its own process, side by side, read-only. Prints counts, whether
//! the answers are equal and how long they took; never a path, a name or an
//! id.
//!
//! ```text
//! cargo build --release -p asobia-plugin-steam --bins --examples
//! <target>/release/examples/compare [steam folder]
//! ```
//!
//! Without a folder, Steam is searched for as the daemon does. Steam is
//! never started and nothing is written into its folders (the host has no
//! write call); the daemon's log of this run goes to a temp folder.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use asobia_api::ScanRequest;
use asobia_daemon::SteamRuns;
use asobia_daemon::log::Log;
use asobia_daemon::plugins::steam_provider;
use asobia_platform::LocalHost;

fn timed<T>(f: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = f();
    (value, start.elapsed())
}

fn main() {
    let steam_dir = std::env::args_os().nth(1).map(PathBuf::from);
    // examples/compare(.exe) -> the folder with asobia-plugin-steam(.exe).
    let Some(programs) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent()?.parent().map(PathBuf::from))
    else {
        eprintln!("cannot tell where this program is");
        std::process::exit(2);
    };
    let Ok(logs) = tempfile::tempdir() else {
        eprintln!("cannot make a temp folder for the log");
        std::process::exit(2);
    };
    let log = Arc::new(Log::open(logs.path(), false));
    let host = LocalHost::new();
    let inside = steam_provider(&SteamRuns::InProcess, steam_dir.as_deref(), &log);
    let plugin = steam_provider(
        &SteamRuns::Plugin {
            dir: Some(programs),
        },
        steam_dir.as_deref(),
        &log,
    );
    let request = ScanRequest {
        include_not_installed: true,
    };
    // The plugin's first call starts it: time that apart.
    let (_, start) = timed(|| plugin.health(&host));
    println!("plugin start and health: {} ms", start.as_millis());

    let mut scans = Vec::new();
    for (name, provider) in [("inside", &inside), ("plugin", &plugin)] {
        let (scan, took) = timed(|| provider.scan(&host, &request));
        match &scan {
            Ok(report) => println!(
                "{name}: scan {} ms, {} copies ({} playable), {} accounts, {} issues, health {:?}",
                took.as_millis(),
                report.copies.len(),
                report
                    .copies
                    .iter()
                    .filter(|c| c.kind.is_playable())
                    .count(),
                report.accounts.len(),
                report.health.issues.len(),
                report.health.state
            ),
            Err(e) => println!("{name}: scan failed: {}", e.key()),
        }
        scans.push(scan);
    }
    println!("scans equal: {}", scans[0] == scans[1]);
    println!(
        "accounts equal: {}",
        inside.accounts(&host) == plugin.accounts(&host)
    );
    let (playtime_inside, playtime_plugin) = (inside.playtime(&host), plugin.playtime(&host));
    println!(
        "play time equal: {} ({} records)",
        playtime_inside == playtime_plugin,
        playtime_inside.as_ref().map_or(0, |p| p.records.len())
    );
    if let Ok(report) = &scans[0] {
        let mut plans_equal = true;
        let mut plans = 0;
        for copy in &report.copies {
            plans += 1;
            plans_equal &= inside.launch_plan(&host, copy) == plugin.launch_plan(&host, copy);
        }
        println!("launch plans equal: {plans_equal} ({plans} copies asked)");
        // The daemon's plan gate on the plugin's plans: every plan of an
        // installed copy must pass, or "Play" would refuse it.
        let gates = asobia_daemon::plugins::plan_gates(
            steam_dir.as_deref(),
            asobia_daemon::plugins::EpicConfig::default(),
            host,
        );
        let (mut asked, mut passed) = (0, 0);
        for copy in &report.copies {
            let gate = gates(&asobia_api::ProviderId("steam".into()), copy);
            if let Ok(plan) = plugin.launch_plan(&host, copy)
                && let Some(asobia_api::LaunchStep::ClientCommand { client, args }) =
                    plan.single_step()
            {
                asked += 1;
                let step = asobia_api::LaunchStep::ClientCommand {
                    client: client.clone(),
                    args: args.clone(),
                };
                if asobia_core::launch::PlanGate::admit(&gate, &step, copy).is_ok() {
                    passed += 1;
                }
            }
        }
        println!("plans the daemon's gate lets through: {passed} of {asked}");
        // The save roots the daemon puts itself: for every installed copy,
        // the install folder Steam's own files give must be the scan's.
        let roots = asobia_daemon::trust::trusted_roots(
            steam_dir.as_deref(),
            asobia_daemon::plugins::EpicConfig::default(),
            host,
        );
        let (mut installed, mut same) = (0, 0);
        for copy in &report.copies {
            if let Some(installation) = copy.install.installation()
                && matches!(copy.install, asobia_api::InstallState::Installed(_))
            {
                installed += 1;
                let checked = roots(&asobia_api::ProviderId("steam".into()), copy);
                if checked.base.as_ref() == Some(&installation.dir) && checked.root.is_some() {
                    same += 1;
                }
            }
        }
        println!("installed copies whose <base> the daemon finds the same: {same} of {installed}");
    }
    for (name, provider) in [("inside", &inside), ("plugin", &plugin)] {
        let rounds = 20;
        let (stamps, took) = timed(|| {
            (0..rounds)
                .map(|_| provider.change_stamp(&host))
                .collect::<Vec<_>>()
        });
        println!(
            "{name}: change stamp {:.1} ms each ({} rounds), steady: {}",
            took.as_secs_f64() * 1000.0 / f64::from(rounds),
            rounds,
            stamps.windows(2).all(|w| w[0] == w[1])
        );
    }
    println!(
        "stamps equal: {}",
        inside.change_stamp(&host) == plugin.change_stamp(&host)
    );
    let text =
        std::fs::read_to_string(logs.path().join("logs").join("daemon.log")).unwrap_or_default();
    println!(
        "ran in its own process: {}, host calls refused: {}",
        text.contains("plugin steam: started"),
        text.contains("refused")
    );
}
