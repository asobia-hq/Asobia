//! `asobia saves ...`: everything about one game's saves, except restore
//! and undo (`restore_cmd.rs`). What each command does is in
//! `docs/cli.md`.

use std::collections::BTreeMap;
use std::path::Path;

use crate::args::Args;
use crate::games::{self, Game, GameEntry, GamesFile};
use crate::outcome::{Done, Fail, Outcome};
use crate::setup::Setup;
use crate::snapshots;
use asobia_saves::{
    GameKey, ManifestRef, NewSnapshot, ReadOptions, ScanOptions, ScanReport, SnapshotKind,
    SnapshotManifest, StdFs, verify::Problem,
};

/// How many file names a scan report prints before it only counts.
const SHOWN_FILES: usize = 20;

/// `saves scan <rule>...`: what the rules would back up on this computer,
/// without reading or copying anything.
pub fn scan(setup: &Setup, rules: &[String]) -> Outcome {
    let rules = rules
        .iter()
        .map(|text| games::parse_rule(text))
        .collect::<Result<Vec<_>, _>>()?;
    let options = ScanOptions {
        never_enter: setup.never_enter(),
        ..ScanOptions::default()
    };
    let report = asobia_saves::scan(&StdFs, setup.places(), &rules, &options);
    print_report(&report);
    Ok(Done::Ok)
}

/// `saves add <game> --rule ...`: stores the game's rules in the games
/// file. Adding a game again replaces its entry.
pub fn add(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let key = games::game_key(key)?;
    let rules = args.values("--rule");
    if rules.is_empty() {
        return Err(Fail::Usage("give at least one --rule".into()));
    }
    for rule in &rules {
        games::refuse_whole_folder(&games::parse_rule(rule)?)?;
    }
    for exclusion in args.values("--exclude") {
        games::parse_exclusion(exclusion)?;
    }
    let title = args.value("--title").unwrap_or(key.as_str());
    if title.trim().is_empty() {
        // An empty title would also be refused by the game library later.
        return Err(Fail::Usage("--title must not be empty".into()));
    }
    let mut file = GamesFile::load(setup.data_dir())?;
    // How the game starts (`launch add`, the window) and its icon are not
    // about saves: keep them.
    let kept = file.games.get(&key).cloned();
    let entry = GameEntry {
        title: title.to_owned(),
        rules: rules.into_iter().map(str::to_owned).collect(),
        exclusions: args
            .values("--exclude")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        launch: kept.as_ref().and_then(|e| e.launch.clone()),
        icon: kept.as_ref().and_then(|e| e.icon.clone()),
        color: kept.as_ref().and_then(|e| e.color.clone()),
        // What the user said the game is (the window's "Is it X?") is not about rules either.
        steam_app: kept.as_ref().and_then(|e| e.steam_app.clone()),
        known_as: kept.and_then(|e| e.known_as),
    };
    let replaced = file.games.insert(key.clone(), entry).is_some();
    file.save(setup.data_dir())?;
    println!("{} {key}", if replaced { "updated" } else { "added" });
    Ok(Done::Ok)
}

/// `saves games`: the games in the games file, and games that only the
/// vault knows (snapshots taken with `--rule`).
pub fn list_games(setup: &Setup) -> Outcome {
    let file = GamesFile::load(setup.data_dir())?;
    let mut counts: BTreeMap<GameKey, usize> = BTreeMap::new();
    if setup.has_vault() {
        for manifest_ref in setup.open_vault()?.list_manifests()? {
            *counts.entry(manifest_ref.game).or_default() += 1;
        }
    }
    if file.games.is_empty() && counts.is_empty() {
        println!("no games yet; add one with `asobia saves add`");
    }
    for (key, entry) in &file.games {
        println!(
            "{key}  {}  {} rule(s), {} snapshot(s)",
            entry.title,
            entry.rules.len(),
            counts.get(key).copied().unwrap_or(0)
        );
        for rule in &entry.rules {
            println!("    rule {rule}");
        }
        for exclusion in &entry.exclusions {
            println!("    exclude {exclusion}");
        }
    }
    for (key, count) in counts.iter().filter(|(k, _)| !file.games.contains_key(*k)) {
        println!("{key}  (not in the games file)  {count} snapshot(s)");
    }
    Ok(Done::Ok)
}

/// `saves status <game>`: what a snapshot would hold now, and whether the
/// files still match the newest snapshot.
pub fn status(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let game = games::resolve(setup.data_dir(), args, key)?;
    let report = scan_game(setup, &game);
    print_report(&report);
    let vault = match setup.has_vault() {
        true => setup.open_vault()?,
        false => {
            println!("no snapshots yet");
            return Ok(Done::Ok);
        }
    };
    let key = &game.info.key;
    if vault.pending_restores()?.iter().any(|p| &p.game == key) {
        println!(
            "an unfinished restore blocks this game; run {}",
            setup.hint("asobia vault recover", false)
        );
    }
    let Some(newest) = vault.list_game_manifests(key)?.pop() else {
        println!("no snapshots yet");
        return Ok(Done::Ok);
    };
    let manifest = vault.read_manifest(&newest)?;
    println!("newest snapshot: {}", snapshots::describe(&manifest));
    match vault.plan_restore(&newest, &report, setup.places()) {
        Ok(plan) if plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty() => {
            println!("the files match it");
        }
        Ok(plan) => println!(
            "since then: {} changed, {} gone, {} new",
            plan.replace.len(),
            plan.add.len(),
            plan.remove.len()
        ),
        Err(e) => println!("cannot compare with it: {}", Fail::from(e).message()),
    }
    Ok(Done::Ok)
}

/// `saves snapshot <game>`: scans, shows the report, and keeps the files
/// as a manual snapshot.
pub fn snapshot(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let game = games::resolve(setup.data_dir(), args, key)?;
    let report = scan_game(setup, &game);
    print_report(&report);
    if !report.looks_complete() && !args.switch("--allow-incomplete") {
        return Err(Fail::error(
            "nothing was saved: the scan says the snapshot would be incomplete; \
             close the game or fix the warnings, or give --allow-incomplete to keep what was found",
        ));
    }
    let vault = setup.open_or_create_vault()?;
    let info = new_snapshot(setup, &game, SnapshotKind::Manual, args.value("--label"))?;
    let manifest = vault.capture_scan(info, &report, &ReadOptions::default())?;
    println!(
        "snapshot {} of {}: {} file(s), {} bytes",
        manifest.id,
        game.info.key,
        manifest.entries.len(),
        stored_bytes(&manifest)
    );
    if manifest.complete {
        return Ok(Done::Ok);
    }
    // The scan was fine, but reading failed for some files (the game holds
    // one open). Half a backup beats none, so the snapshot stays; it says
    // itself that it is incomplete, and so does the exit code.
    println!("the snapshot was kept, but it is incomplete; these files are not in it:");
    print_skipped(&manifest);
    Ok(Done::Incomplete)
}

/// `saves list <game>`: the game's snapshots, oldest first.
pub fn list(setup: &Setup, key: &str) -> Outcome {
    let key = games::game_key(key)?;
    let vault = setup.open_vault()?;
    let refs = vault.list_game_manifests(&key)?;
    if refs.is_empty() {
        println!("{key} has no snapshots");
        return Ok(Done::Ok);
    }
    let pinned = vault.pinned_snapshots(&key)?;
    let ids: Vec<String> = refs
        .iter()
        .map(|r| snapshots::id_of(&r.file_name).unwrap_or_else(|| r.file_name.clone()))
        .collect();
    let mut outcome = Done::Ok;
    for ((manifest_ref, short), id) in refs.iter().zip(snapshots::short_ids(&ids)).zip(&ids) {
        let manifest = match vault.read_manifest(manifest_ref) {
            Ok(manifest) => manifest,
            Err(e) => {
                println!("{id}  unreadable: {}", Fail::from(e).message());
                outcome = Done::Incomplete;
                continue;
            }
        };
        let mut notes = Vec::new();
        if !manifest.complete {
            notes.push("incomplete".to_owned());
        }
        if pinned.contains(&manifest_ref.file_name) {
            notes.push("pinned".to_owned());
        }
        if let Some(label) = &manifest.label {
            notes.push(format!("\"{label}\""));
        }
        let line = format!(
            "{short}  {}  {:<15}  {} file(s), {} bytes  {}",
            snapshots::shown_time(manifest.created_at),
            snapshots::kind_name(manifest.kind),
            manifest.entries.len(),
            stored_bytes(&manifest),
            notes.join(", ")
        );
        println!("{}", line.trim_end());
    }
    Ok(outcome)
}

/// `saves verify`: checks every manifest and object of the vault.
pub fn verify(setup: &Setup) -> Outcome {
    let vault = setup.open_vault()?;
    let report = vault.verify()?;
    println!(
        "{} snapshot(s) read, {} object(s) checked",
        report.manifests_ok, report.objects_checked
    );
    if report.is_clean() {
        println!("no problems found");
        return Ok(Done::Ok);
    }
    for problem in &report.problems {
        println!("problem: {}", shown_problem(problem));
    }
    Err(Fail::error(format!(
        "{} problem(s) found",
        report.problems.len()
    )))
}

/// `saves export <game> <snapshot> <folder>`: the snapshot as plain files.
pub fn export(setup: &Setup, key: &str, wanted: &str, folder: &str) -> Outcome {
    let key = games::game_key(key)?;
    let vault = setup.open_vault()?;
    let manifest_ref = snapshots::find(&vault, &key, wanted)?;
    let summary = vault.export_snapshot(&manifest_ref, Path::new(folder))?;
    println!(
        "exported {} file(s), {} bytes, with the manifest as snapshot.json",
        summary.files, summary.bytes
    );
    if !summary.snapshot_complete {
        println!("note: the snapshot itself is incomplete; see `skipped` in snapshot.json");
    }
    Ok(Done::Ok)
}

/// `saves pin` and `saves unpin`.
pub fn pin(setup: &Setup, key: &str, wanted: &str, pin: bool) -> Outcome {
    let key = games::game_key(key)?;
    let vault = setup.open_vault()?;
    let manifest_ref = snapshots::find(&vault, &key, wanted)?;
    let id = shown_id(&manifest_ref);
    if pin {
        vault.pin(&manifest_ref, jiff::Timestamp::now())?;
        println!("pinned {id}");
    } else {
        vault.unpin(&manifest_ref)?;
        println!("unpinned {id}");
    }
    Ok(Done::Ok)
}

// ----- shared with restore_cmd ---------------------------------------------

/// Scans the game's save folders with its rules. The vault and the data
/// folder are never entered.
pub fn scan_game(setup: &Setup, game: &Game) -> ScanReport {
    let options = ScanOptions {
        exclusions: game.exclusions.clone(),
        never_enter: setup.never_enter(),
        ..ScanOptions::default()
    };
    asobia_saves::scan(&StdFs, setup.places(), &game.rules, &options)
}

/// Everything about a new snapshot except its files.
pub fn new_snapshot(
    setup: &Setup,
    game: &Game,
    kind: SnapshotKind,
    label: Option<&str>,
) -> Result<NewSnapshot, Fail> {
    Ok(NewSnapshot {
        game: game.info.clone(),
        device: setup.device_id()?,
        created_at: jiff::Timestamp::now(),
        kind,
        session: None,
        parent: None,
        label: label.map(str::to_owned),
        context: BTreeMap::from([
            ("asobia".to_owned(), env!("CARGO_PKG_VERSION").to_owned()),
            ("source".to_owned(), "cli".to_owned()),
        ]),
        roots: BTreeMap::new(),
    })
}

/// Where a manifest is, from the manifest itself.
pub fn manifest_ref(manifest: &SnapshotManifest) -> ManifestRef {
    ManifestRef {
        game: manifest.game.key.clone(),
        file_name: manifest.file_name(),
    }
}

/// The game's pending restore, if any, as a refusal to go on.
pub fn refuse_if_pending(
    setup: &Setup,
    vault: &asobia_saves::Vault,
    key: &GameKey,
) -> Result<(), Fail> {
    match vault.pending_restores()?.iter().find(|p| &p.game == key) {
        Some(pending) => Err(Fail::error(format!(
            "restore {} of {key} is unfinished; run {}",
            pending.op,
            setup.hint("asobia vault recover", false)
        ))),
        None => Ok(()),
    }
}

fn shown_problem(problem: &Problem) -> String {
    match problem {
        Problem::BadManifest { path, reason } => format!("manifest {path} is invalid: {reason}"),
        Problem::ObjectMissing(id) => format!("object {id} is missing"),
        Problem::ObjectCorrupt(id) => format!("object {id} is corrupt"),
        Problem::SizeMismatch {
            object,
            manifest,
            actual,
        } => format!("object {object} has {actual} bytes, a manifest says {manifest}"),
        Problem::Unreadable { what, reason } => {
            format!("{what} cannot be read right now: {reason}")
        }
    }
}

fn stored_bytes(manifest: &SnapshotManifest) -> u64 {
    manifest.entries.iter().map(|e| e.size).sum()
}

fn print_skipped(manifest: &SnapshotManifest) {
    for skipped in manifest.skipped.iter().filter(|s| s.reason.is_failure()) {
        println!(
            "  not saved: <{}>/{}: {}",
            skipped.root,
            skipped.path,
            skipped.reason.as_str()
        );
    }
}

/// Prints a scan report with paths in placeholder form, never absolute.
pub fn print_report(report: &ScanReport) {
    println!(
        "{} file(s), {} bytes{}",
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

/// A snapshot id for messages, from its manifest reference.
pub fn shown_id(manifest_ref: &ManifestRef) -> String {
    snapshots::id_of(&manifest_ref.file_name).unwrap_or_else(|| manifest_ref.file_name.clone())
}
