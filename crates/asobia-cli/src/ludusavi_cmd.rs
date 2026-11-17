//! `asobia saves ludusavi-stats <file>`: reads a downloaded ludusavi
//! manifest and prints what it holds and which paths our rule syntax
//! refuses. For checking a new manifest by hand; read-only.

use std::process::ExitCode;
use std::time::Instant;

use asobia_saves::LudusaviManifest;
use asobia_saves::ludusavi::Stats;

pub fn stats(file: &str) -> ExitCode {
    // The path is not printed back: it may hold the user's name.
    let bytes = match std::fs::read(file) {
        Ok(bytes) => bytes,
        Err(e) => {
            eprintln!("reading the manifest failed: {e}");
            return ExitCode::FAILURE;
        }
    };
    let started = Instant::now();
    let manifest = match LudusaviManifest::parse(&bytes) {
        Ok(manifest) => manifest,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
    };
    let parsed_in = started.elapsed();
    let stats = manifest.stats();
    println!(
        "{} bytes parsed in {} ms",
        bytes.len(),
        parsed_in.as_millis()
    );
    print_stats(&stats);
    ExitCode::SUCCESS
}

fn print_stats(s: &Stats) {
    println!(
        "entries: {} ({} aliases, {} games)",
        s.entries, s.aliases, s.games
    );
    println!("games with file paths: {}", s.with_files);
    println!("  with at least one usable rule: {}", s.with_usable_files);
    println!("  with only refused paths: {}", s.only_refused_files);
    println!("games with registry keys: {}", s.with_registry);
    println!("  registry only: {}", s.registry_only);
    println!("games with nothing to back up: {}", s.nothing_to_back_up);
    println!(
        "steam: {} games, {} ids, {} ids shared by several games",
        s.with_steam_id, s.steam_ids, s.shared_steam_ids
    );
    println!("gog: {} games", s.with_gog_id);
    println!(
        "file paths: {} ({} usable, {} refused); registry keys: {}",
        s.file_paths, s.usable_rules, s.refused_rules, s.registry_keys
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
    println!("refused, by reason:");
    for group in &s.refusals {
        println!("  {} x {}", group.count, group.reason);
        for example in &group.examples {
            println!("      {example}");
        }
    }
}
