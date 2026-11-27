//! `asobia saves restore` and `asobia saves undo`: putting a snapshot
//! back, in the order `docs/spec/restore.md` asks for: scan, show the
//! plan, ask, take a `pre_restore` snapshot, restore.
//!
//! Two guards come first: the game's launch lock (no `asobia launch`
//! follows the game, and none starts meanwhile) and a look at the running
//! processes (nothing runs from the game's folders, also when the launch
//! that started the game is gone). The vault is not held while the user
//! reads the plan: it is closed for the question, reopened after it, and
//! everything is checked again.

use std::io::{self, BufRead, IsTerminal, Write};

use asobia_saves::{
    GameKey, KeptFile, LeftAlone, ManifestRef, PlannedFile, ReadOptions, RestorePlan,
    RestoreSummary, SavesError, ScanReport, ScanWarning, SnapshotKind, Vault,
};

use crate::args::Args;
use crate::games::{self, Game};
use crate::history;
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
    let target = snapshots::find(&setup.open_vault()?, &game.info.key, wanted)?;
    put_back(setup, args, &game, &target)
}

/// `saves undo <game>`: puts back the undo snapshot of the last restore
/// this computer's command line ran on this game. Only a restore that
/// really ran counts (see `history.rs`); the newest `pre_restore`
/// snapshot may belong to one that was refused.
pub fn undo(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let game = games::resolve(setup.data_dir(), args, key)?;
    let key = &game.info.key;
    let vault = setup.open_vault()?;
    let by_name = setup.hint(&format!("asobia saves restore {key} <snapshot>"), true);
    let Some(last) = history::last_restore(setup.data_dir(), vault.id(), key)? else {
        return Err(Fail::error(format!(
            "no restore of {key} by this computer's command line is known in this vault; \
             to go back anyway, restore a snapshot by name: {by_name}"
        )));
    };
    if last.state == history::State::Started {
        return Err(Fail::error(format!(
            "the last restore of {key} never said how it ended (was the command stopped?); \
             run {}, check the files, then restore by name: {by_name}. \
             Its undo snapshot is {}",
            setup.hint("asobia vault recover", false),
            last.pre_restore
        )));
    }
    let Some(target) = snapshots::by_id(&vault, key, last.pre_restore)? else {
        return Err(Fail::error(format!(
            "the undo snapshot {} of the last restore is no longer in the vault",
            last.pre_restore
        )));
    };
    // A manifest that cannot be read could be anything, even a later
    // undo point this computer did not record. Do not guess past it.
    let (newer, older) = snapshots::unreadable_around(&vault, key, &target)?;
    if !newer.is_empty() {
        for name in &newer {
            println!("unreadable: {name}");
        }
        return Err(Fail::error(format!(
            "{} snapshot(s) newer than the undo point cannot be read; nothing was changed. \
             Check them, then restore by name: {by_name}",
            newer.len()
        )));
    }
    drop(vault);
    let done = put_back(setup, args, &game, &target)?;
    if older.is_empty() {
        Ok(done)
    } else {
        println!(
            "warning: {} older snapshot(s) of {key} cannot be read; `saves verify` says more",
            older.len()
        );
        Ok(Done::Incomplete)
    }
}

/// The restore itself, shared by `restore` and `undo`.
fn put_back(setup: &Setup, args: &Args, game: &Game, target: &ManifestRef) -> Outcome {
    let key = &game.info.key;
    // Not while `asobia launch` follows the game, and no launch meanwhile.
    let _held = crate::launch_cmd::hold_game(setup.data_dir(), key)?;
    // Not while the game runs, even if the launch that started it is gone.
    crate::launch_cmd::refuse_if_game_runs(setup.data_dir(), key)?;
    let vault = setup.open_vault()?;
    refuse_if_pending(setup, &vault, key)?;
    let manifest = vault.read_manifest(target)?;
    println!("restore {} of {key}", snapshots::describe(&manifest));

    let (report, plan) = scan_and_plan(setup, &vault, game, target, true)?;
    print_plan(&plan);
    if plan.replace.is_empty() && plan.add.is_empty() && plan.remove.is_empty() {
        println!("nothing to change: the files already match the snapshot");
        return Ok(if plan.not_restored.is_empty() {
            Done::Ok
        } else {
            Done::Incomplete
        });
    }
    let (vault, report) = if args.switch("--yes") {
        (vault, report)
    } else {
        // The vault is not held while the user reads: other commands, and
        // a launch's snapshots, may need it meanwhile.
        drop(vault);
        if !confirm("restore these files?")? {
            return Err(Fail::error("cancelled; nothing was changed"));
        }
        // Time passed while the user read the plan. The game may have been
        // started, the vault changed, the files too. The undo snapshot must
        // hold the files as they are now, and the user must have seen what
        // will really happen.
        crate::launch_cmd::refuse_if_game_runs(setup.data_dir(), key)?;
        let vault = setup.open_vault()?;
        refuse_if_pending(setup, &vault, key)?;
        if vault.read_manifest(target)?.id != manifest.id {
            return Err(Fail::error(
                "the snapshot changed while the plan was shown; nothing was changed, run the command again",
            ));
        }
        let (again, plan_again) = scan_and_plan(setup, &vault, game, target, false)?;
        if plan_again != plan {
            return Err(Fail::error(
                "the save files changed while the plan was shown; nothing was changed, run the command again",
            ));
        }
        (vault, again)
    };

    let label = format!("before restoring {}", manifest.id);
    let info = new_snapshot(setup, game, SnapshotKind::PreRestore, Some(&label))?;
    let pre_restore = vault.capture_scan(info, &report, &ReadOptions::default())?;
    if !pre_restore.complete {
        return Err(Fail::error(
            "the undo snapshot could not hold every current file (is the game running?); nothing was restored",
        ));
    }
    println!("undo snapshot {} taken", pre_restore.id);
    let mut record = history::Record {
        vault: vault.id(),
        game: key.clone(),
        target: manifest.id,
        pre_restore: pre_restore.id,
        state: history::State::Started,
        at: jiff::Timestamp::now(),
    };
    // Written first: if this command is stopped during the restore, undo
    // must know that it cannot tell what happened.
    history::save(setup.data_dir(), &record)
        .map_err(|e| Fail::error(format!("{}; nothing was restored", e.message())))?;
    let result = vault.restore(target, &manifest_ref(&pre_restore), &report, setup.places());
    record.state = if result.is_ok() {
        history::State::Done
    } else {
        history::State::Failed
    };
    let recorded = history::save(setup.data_dir(), &record);
    let summary = match result {
        Ok(summary) => summary,
        Err(err) => {
            if let SavesError::RestoreRolledBack { kept, .. } = &err {
                print_kept(kept);
            }
            if let Err(e) = recorded {
                println!("warning: {}", e.message());
            }
            return Err(err.into());
        }
    };
    let mut done = print_summary(setup, &summary, key);
    if let Err(e) = recorded {
        println!(
            "warning: the restore ran but could not be recorded ({}); `saves undo` will not find it. \
             To take it back: {}",
            e.message(),
            setup.hint(
                &format!("asobia saves restore {key} {}", pre_restore.id),
                true
            )
        );
        done = Done::Incomplete;
    }
    Ok(done)
}

/// A fresh scan of the current files, and the plan of restoring `target`
/// over them. Refuses a scan that missed files (they could be overwritten
/// without being in the undo snapshot) and a rule that takes a whole known
/// folder (the restore could remove other programs' files there).
fn scan_and_plan(
    setup: &Setup,
    vault: &Vault,
    game: &Game,
    target: &ManifestRef,
    show_warnings: bool,
) -> Result<(ScanReport, RestorePlan), Fail> {
    let report = scan_game(setup, game);
    if show_warnings {
        for warning in &report.warnings {
            println!("warning: {warning}");
        }
        for unresolved in &report.unresolved {
            println!("unresolved {}: {}", unresolved.rule, unresolved.reason);
        }
    }
    if let Some(ScanWarning::WholeKnownFolder(root)) = report
        .warnings
        .iter()
        .find(|w| matches!(w, ScanWarning::WholeKnownFolder(_)))
    {
        return Err(Fail::error(format!(
            "a rule takes the whole <{root}> folder, so a restore could remove other programs' files there; \
             nothing was changed. Use rules that name the game's own folder"
        )));
    }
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
    print_files(
        "not restored (the store's own folder; its cloud keeps it)",
        &plan.client_owned,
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
        LeftAlone::StoreClientRoot => "the store's own folder, kept by its cloud",
    }
}

fn print_summary(setup: &Setup, summary: &RestoreSummary, key: &GameKey) -> Done {
    println!(
        "restored: {} replaced, {} added, {} removed, {} unchanged",
        summary.replaced, summary.added, summary.removed, summary.unchanged
    );
    println!(
        "to take it back: {}",
        setup.hint(&format!("asobia saves undo {key}"), true)
    );
    let mut done = Done::Ok;
    if summary.not_restored > 0 {
        println!(
            "{} file(s) of the snapshot were not put back: no current rule covers them",
            summary.not_restored
        );
        done = Done::Incomplete;
    }
    if !summary.kept.is_empty() {
        print_kept(&summary.kept);
        done = Done::Incomplete;
    }
    if summary.unguarded_moves > 0 {
        println!(
            "note: {} move(s) could not be guarded against a program writing at the same moment",
            summary.unguarded_moves
        );
    }
    if !summary.cleaned_up {
        println!(
            "work files were not all cleaned up; {} finishes that",
            setup.hint("asobia vault recover", false)
        );
        done = Done::Incomplete;
    }
    done
}

/// Files a restore moved aside and could not give back or prove to be in
/// the vault. Nothing deletes them; a human should look.
pub fn print_kept(kept: &[KeptFile]) {
    for line in kept_lines(kept) {
        println!("{line}");
    }
}

fn kept_lines(kept: &[KeptFile]) -> Vec<String> {
    kept.iter()
        .map(|k| {
            format!(
                "kept aside for a human: <{}>/{} is now at <{}>/{}",
                k.root, k.path, k.root, k.work_file
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use asobia_saves::{RelPath, RootToken};

    #[test]
    fn kept_files_are_named_in_placeholder_form() {
        let kept = [KeptFile {
            root: RootToken::new("winAppData").unwrap(),
            path: RelPath::new("Game/a.sav").unwrap(),
            work_file: "~asobia-restore-1/old/0".into(),
        }];
        assert_eq!(
            kept_lines(&kept),
            [
                "kept aside for a human: <winAppData>/Game/a.sav is now at <winAppData>/~asobia-restore-1/old/0"
            ]
        );
    }
}
