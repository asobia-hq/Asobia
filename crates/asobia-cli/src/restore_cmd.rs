//! `asobia saves restore` and `asobia saves undo`: putting a snapshot
//! back, in the order `docs/spec/restore.md` asks for: scan, show the
//! plan, ask, take a `pre_restore` snapshot, restore.

use std::io::{self, BufRead, IsTerminal, Write};

use asobia_saves::{
    LeftAlone, ManifestRef, PlannedFile, ReadOptions, RestorePlan, RestoreSummary, SnapshotKind,
    Vault,
};

use crate::args::Args;
use crate::games::{self, Game};
use crate::outcome::{Done, Fail, Outcome, describe};
use crate::saves_cmd::{manifest_ref, new_snapshot, print_report, refuse_if_pending, scan_game};
use crate::setup::Setup;
use crate::snapshots;

/// How many files of each list of a plan are printed before it only
/// counts.
const SHOWN_FILES: usize = 30;

/// `saves restore <game> <snapshot>`.
pub fn restore(setup: &Setup, args: &Args, key: &str, wanted: &str) -> Outcome {
    let game = games::resolve(setup.data_dir(), args, key)?;
    let vault = setup.open_vault()?;
    let target = snapshots::find(&vault, &game.info.key, wanted)?;
    put_back(setup, args, &vault, &game, &target)
}

/// `saves undo <game>`: restores the newest `pre_restore` snapshot, the
/// state right before the last restore.
pub fn undo(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let game = games::resolve(setup.data_dir(), args, key)?;
    let vault = setup.open_vault()?;
    let (newest, unreadable) = snapshots::newest_pre_restore(&vault, &game.info.key)?;
    if unreadable > 0 {
        println!("warning: {unreadable} snapshot(s) of this game could not be read");
    }
    let Some(target) = newest else {
        return Err(Fail::error(format!(
            "{} has no restore to undo",
            game.info.key
        )));
    };
    put_back(setup, args, &vault, &game, &target)
}

/// The restore itself, shared by `restore` and `undo`.
fn put_back(
    setup: &Setup,
    args: &Args,
    vault: &Vault,
    game: &Game,
    target: &ManifestRef,
) -> Outcome {
    refuse_if_pending(vault, &game.info.key)?;
    let manifest = vault.read_manifest(target)?;
    println!(
        "restore {} of {}",
        snapshots::describe(&manifest),
        game.info.key
    );

    let (mut report, plan) = scan_and_plan(setup, vault, game, target)?;
    print_plan(&plan);
    if plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty() {
        println!("nothing to change: the files already match the snapshot");
        return Ok(if plan.not_restored.is_empty() {
            Done::Ok
        } else {
            Done::Incomplete
        });
    }
    if !args.switch("--yes") {
        if !confirm("restore these files?")? {
            return Err(Fail::error("cancelled; nothing was changed"));
        }
        // Time passed while the user read the plan. The undo snapshot must
        // hold the files as they are now, and the user must have seen what
        // will really happen.
        let (again, plan_again) = scan_and_plan(setup, vault, game, target)?;
        if plan_again != plan {
            return Err(Fail::error(
                "the save files changed while the plan was shown; nothing was changed, run the command again",
            ));
        }
        report = again;
    }

    let info = new_snapshot(setup, game, SnapshotKind::PreRestore, None)?;
    let pre_restore = vault.capture_scan(info, &report, &ReadOptions::default())?;
    if !pre_restore.complete {
        return Err(Fail::error(
            "the undo snapshot could not hold every current file (is the game running?); nothing was restored",
        ));
    }
    println!("undo snapshot {} taken", pre_restore.id);
    let summary = vault.restore(target, &manifest_ref(&pre_restore), &report, setup.places())?;
    Ok(print_summary(&summary, &game.info.key))
}

/// A fresh scan of the current files, and the plan of restoring `target`
/// over them. Refuses a scan that missed files: they could be overwritten
/// without being in the undo snapshot.
fn scan_and_plan(
    setup: &Setup,
    vault: &Vault,
    game: &Game,
    target: &ManifestRef,
) -> Result<(asobia_saves::ScanReport, RestorePlan), Fail> {
    let report = scan_game(setup, game);
    if !report.looks_complete() {
        print_report(&report);
        return Err(Fail::error(
            "the scan of the current files is not complete; nothing was changed",
        ));
    }
    let plan = vault.plan_restore(target, &report, setup.places())?;
    Ok((report, plan))
}

/// Asks on the terminal. Without one, there is no one to ask: the command
/// needs `--yes`.
fn confirm(question: &str) -> Result<bool, Fail> {
    let stdin = io::stdin();
    if !stdin.is_terminal() {
        return Err(Fail::Usage(
            "not asking without a terminal; give --yes to restore anyway".into(),
        ));
    }
    print!("{question} [y/N] ");
    io::stdout()
        .flush()
        .map_err(|e| Fail::error(describe(&e)))?;
    let mut answer = String::new();
    stdin
        .lock()
        .read_line(&mut answer)
        .map_err(|e| Fail::error(describe(&e)))?;
    let answer = answer.trim();
    Ok(answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

fn print_plan(plan: &RestorePlan) {
    if !plan.snapshot_complete {
        println!("note: this snapshot is incomplete; files it missed are not removed");
    }
    print_files("replace", &plan.replace);
    print_files("add", &plan.add);
    print_files("remove", &plan.remove);
    print_files(
        "not restored (no current rule covers it)",
        &plan.not_restored,
    );
    for (file, why) in plan.left_alone.iter().take(SHOWN_FILES) {
        println!(
            "  left alone ({}): <{}>/{}",
            left_alone_reason(*why),
            file.root,
            file.path
        );
    }
    if plan.left_alone.len() > SHOWN_FILES {
        println!(
            "  ... and {} more left alone",
            plan.left_alone.len() - SHOWN_FILES
        );
    }
    println!(
        "{} to replace, {} to add, {} to remove, {} unchanged, {} left alone, {} not restored",
        plan.replace.len(),
        plan.add.len(),
        plan.remove.len(),
        plan.unchanged.len(),
        plan.left_alone.len(),
        plan.not_restored.len()
    );
}

fn print_files(what: &str, files: &[PlannedFile]) {
    for file in files.iter().take(SHOWN_FILES) {
        println!(
            "  {what}: <{}>/{}  {} bytes",
            file.root, file.path, file.size
        );
    }
    if files.len() > SHOWN_FILES {
        println!("  ... and {} more to {what}", files.len() - SHOWN_FILES);
    }
}

fn left_alone_reason(why: LeftAlone) -> &'static str {
    match why {
        LeftAlone::SnapshotIncomplete => "the snapshot is incomplete",
        LeftAlone::NotCovered => "the snapshot did not look there",
        LeftAlone::RootNotInSnapshot => "the snapshot did not look in this folder",
        LeftAlone::SkippedInSnapshot => "the snapshot skipped it",
        LeftAlone::InsideVault => "a file of the vault",
    }
}

fn print_summary(summary: &RestoreSummary, key: &asobia_saves::GameKey) -> Done {
    println!(
        "restored: {} replaced, {} added, {} removed, {} unchanged",
        summary.replaced, summary.added, summary.removed, summary.unchanged
    );
    println!("to take it back: asobia saves undo {key}");
    let mut done = Done::Ok;
    if summary.not_restored > 0 {
        println!(
            "{} file(s) of the snapshot were not put back: no current rule covers them",
            summary.not_restored
        );
        done = Done::Incomplete;
    }
    for kept in &summary.kept {
        println!(
            "kept aside for a human: <{}>/{} (now at <{}>/{})",
            kept.root, kept.path, kept.root, kept.work_file
        );
        done = Done::Incomplete;
    }
    if summary.unguarded_moves > 0 {
        println!(
            "note: {} move(s) could not be guarded against a program writing at the same moment",
            summary.unguarded_moves
        );
    }
    if !summary.cleaned_up {
        println!("work files were not all cleaned up; `asobia vault recover` finishes that");
        done = Done::Incomplete;
    }
    done
}
