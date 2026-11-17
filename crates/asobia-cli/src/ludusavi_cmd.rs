//! `asobia saves ludusavi-stats <file>`: reads a downloaded ludusavi
//! manifest and prints what it holds and which paths and games were
//! refused. For checking a new manifest by hand; read-only.

use std::fs::File;
use std::process::ExitCode;
use std::time::Instant;

use asobia_saves::LudusaviManifest;
use asobia_saves::ludusavi::{MAX_MANIFEST_BYTES, Stats};

pub fn stats(file: &str) -> ExitCode {
    let started = Instant::now();
    let manifest = match read(file) {
        Ok(manifest) => manifest,
        Err(message) => {
            eprintln!("{message}");
            return ExitCode::FAILURE;
        }
    };
    println!("read and parsed in {} ms", started.elapsed().as_millis());
    print_stats(&manifest.stats());
    ExitCode::SUCCESS
}

/// Opens and reads the manifest the way the daemon should: the size is
/// checked before reading, and the reader stops past the limit anyway (the
/// file may grow while it is read). Errors never repeat the path: it may
/// hold the user's name.
fn read(file: &str) -> Result<LudusaviManifest, String> {
    let opened = File::open(file).map_err(|e| format!("opening the manifest failed: {e}"))?;
    let size = opened
        .metadata()
        .map_err(|e| format!("reading the manifest's size failed: {e}"))?
        .len();
    if size > u64::try_from(MAX_MANIFEST_BYTES).unwrap_or(u64::MAX) {
        return Err(format!(
            "the manifest is larger than {MAX_MANIFEST_BYTES} bytes"
        ));
    }
    LudusaviManifest::from_reader(opened).map_err(|e| e.to_string())
}

fn print_stats(s: &Stats) {
    println!(
        "entries: {} ({} aliases, {} games); refused games: {}",
        s.entries, s.aliases, s.games, s.refused_games
    );
    println!("games with file paths: {}", s.with_files);
    println!("  with at least one usable rule: {}", s.with_usable_rules);
    println!("  with only refused paths: {}", s.only_refused_files);
    println!("games without a usable rule: {}", s.without_usable_rules);
    println!("games with registry keys: {}", s.with_registry);
    println!("  registry only: {}", s.registry_only);
    println!("games with nothing listed: {}", s.nothing_listed);
    println!(
        "steam: {} games, {} ids, {} ids shared by several games",
        s.with_steam_id, s.steam_ids, s.shared_steam_ids
    );
    println!("gog: {} games", s.with_gog_id);
    println!(
        "file paths: {} ({} usable, {} refused)",
        s.file_paths, s.usable_rules, s.refused_paths
    );
    println!(
        "registry keys: {} ({} listed under files)",
        s.registry_keys, s.registry_keys_under_files
    );
    println!("usable rules by placeholder:");
    for (name, count) in &s.rules_by_placeholder {
        println!("  <{name}>: {count}");
    }
    println!(
        "usable rules with <storeUserId>: {}",
        s.rules_with_store_user_id
    );
    println!("usable rules with [ ] {{ }}: {}", s.rules_with_brackets);
    println!(
        "usable rules never scanned on Windows: {}",
        s.rules_not_for_windows
    );
    println!("refused paths, by reason:");
    for group in &s.refusals {
        println!("  {} x {}", group.count, group.reason);
        for example in &group.examples {
            println!("      {example}");
        }
    }
    println!("refused games, by problem:");
    for group in &s.game_problems {
        println!("  {} x {}", group.count, group.problem);
        for example in &group.examples {
            println!("      {example}");
        }
    }
}
