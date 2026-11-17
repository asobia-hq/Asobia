//! `asobia saves ...`: save commands. Read-only for now.

use std::process::ExitCode;

use asobia_platform::KnownFolders;
use asobia_saves::{Anchor, NameCase, Placeholders, SaveRule, ScanOptions, ScanReport, StdFs};

/// How many file names `scan` prints before it only counts.
const SHOWN_FILES: usize = 20;

/// `asobia saves scan <rule>...`: shows what the rules would back up on
/// this computer, without reading or copying anything.
pub fn scan(rules: &[&str]) -> ExitCode {
    let mut parsed = Vec::new();
    for text in rules {
        match SaveRule::parse(text) {
            Ok(rule) => parsed.push(rule),
            Err(e) => {
                eprintln!("{text}: {e}");
                return ExitCode::from(2);
            }
        }
    }
    let places = placeholders(&asobia_platform::known_folders());
    let report = asobia_saves::scan(&StdFs, &places, &parsed, &ScanOptions::default());
    print_report(&report);
    ExitCode::SUCCESS
}

/// The computer's known folders as placeholders. Game-specific ones
/// (`<base>`, `<root>`, `<storeUserId>`...) need a game, so they stay
/// unknown here and rules using them are reported as unresolved.
fn placeholders(known: &KnownFolders) -> Placeholders {
    let case = if known.names_ignore_case {
        NameCase::Insensitive
    } else {
        NameCase::Sensitive
    };
    let mut places = Placeholders::new(case);
    for name in known.missing() {
        if let Some(anchor) = Anchor::from_name(name) {
            places.set_unavailable(anchor);
        }
    }
    for (name, dir) in known.by_placeholder_name() {
        if let (Some(anchor), Some(dir)) = (Anchor::from_name(name), dir) {
            // The platform hands out only absolute paths, so this cannot
            // fail; if it ever did, rules using the folder would show up
            // as unresolved, which is the right outcome.
            let _ = places.set_folder(anchor, dir.clone());
        }
    }
    places
}

/// Prints the report with paths in placeholder form, never absolute.
fn print_report(report: &ScanReport) {
    println!(
        "{} files, {} bytes{}",
        report.files.len(),
        report.total_bytes,
        if report.stopped_early {
            " (stopped early)"
        } else {
            ""
        }
    );
    for file in report.files.iter().take(SHOWN_FILES) {
        println!("  <{}>/{}  {} bytes", file.root, file.path, file.size);
    }
    if report.files.len() > SHOWN_FILES {
        println!("  ... and {} more", report.files.len() - SHOWN_FILES);
    }
    for skipped in &report.skipped {
        println!(
            "skipped <{}>/{}: {}",
            skipped.root,
            skipped.path,
            skipped.reason.as_str()
        );
    }
    for lost in &report.lost {
        println!("lost: {lost}");
    }
    for unresolved in &report.unresolved {
        println!("unresolved {}: {}", unresolved.rule, unresolved.reason);
    }
    for warning in &report.warnings {
        println!("warning: {warning}");
    }
    if !report.looks_complete() {
        println!("a snapshot of this would be incomplete");
    }
}
