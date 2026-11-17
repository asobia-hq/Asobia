//! `asobia vault ...`: the vault as a whole: what is in it, shrinking it,
//! and settling interrupted restores.

use std::collections::BTreeSet;

use asobia_saves::{RetentionPlan, RetentionPolicy, TrashEmptying};
use uuid::Uuid;

use crate::args::Args;
use crate::games;
use crate::outcome::{Done, Fail, Outcome};
use crate::restore_cmd;
use crate::setup::Setup;
use crate::snapshots;

/// `vault info`: where the vault is and what it holds.
pub fn info(setup: &Setup) -> Outcome {
    println!("data folder: {}", setup.shown(setup.data_dir()));
    println!("vault: {}", setup.shown(setup.vault_dir()));
    match setup.existing_device_id()? {
        Some(id) => println!("this device: {id}"),
        None => println!("this device: no id yet (made with the first snapshot)"),
    }
    if !setup.has_vault() {
        println!(
            "no vault yet; {} makes one",
            setup.hint("asobia saves snapshot <game>", false)
        );
        return Ok(Done::Ok);
    }
    let vault = setup.open_vault()?;
    let manifests = vault.list_manifests()?;
    let games: BTreeSet<_> = manifests.iter().map(|m| &m.game).collect();
    println!("vault id: {}", vault.id());
    println!("{} game(s), {} snapshot(s)", games.len(), manifests.len());
    let pending = vault.pending_restores()?;
    for p in &pending {
        println!("unfinished restore {} of {}", p.op, p.game);
    }
    if !pending.is_empty() {
        println!(
            "run {} to settle them",
            setup.hint("asobia vault recover", false)
        );
    }
    Ok(Done::Ok)
}

/// `vault gc`: retention and garbage collection. Without `--apply` it
/// only shows what retention would drop.
pub fn gc(setup: &Setup, args: &Args) -> Outcome {
    if args.switch("--apply") && args.switch("--dry-run") {
        return Err(Fail::Usage("give --apply or --dry-run, not both".into()));
    }
    let policy = RetentionPolicy::default();
    let now = jiff::Timestamp::now();
    let mut vault = setup.open_vault()?;
    if !args.switch("--apply") {
        let plan = vault.plan_retention(&policy, now)?;
        print_retention(&plan, "would drop");
        println!(
            "nothing was changed; with --apply, dropped snapshots and unused objects go to the quarantine for {} days",
            asobia_saves::QUARANTINE_DAYS
        );
        return Ok(retention_outcome(&plan));
    }
    let device = setup.device_id()?;
    let plan = vault.apply_retention(&policy, now)?;
    print_retention(&plan, "dropped");
    let report = vault.collect_garbage(now, device)?;
    println!(
        "objects: {} in use, {} moved to the quarantine, {} brought back",
        report.objects_in_use, report.moved_to_trash, report.rescued
    );
    if report.manifests_rescued > 0 {
        println!(
            "{} pinned snapshot(s) brought back from the quarantine",
            report.manifests_rescued
        );
    }
    if report.objects_healed > 0 {
        println!(
            "{} damaged object(s) replaced by a good copy",
            report.objects_healed
        );
    }
    match report.emptying {
        TrashEmptying::Done => println!(
            "{} file(s) deleted from the quarantine",
            report.deleted_from_trash
        ),
        TrashEmptying::HeldForSeveralDevices { devices } => {
            println!("the quarantine was not emptied: the vault shows {devices} devices")
        }
    }
    Ok(retention_outcome(&plan))
}

/// The same for a preview and a real run: a game retention had to leave
/// alone (an unreadable manifest) makes the run incomplete.
fn retention_outcome(plan: &RetentionPlan) -> Done {
    if plan.skipped_games.is_empty() {
        Done::Ok
    } else {
        Done::Incomplete
    }
}

fn print_retention(plan: &RetentionPlan, verb: &str) {
    for dropped in &plan.drop {
        let time = dropped.file_name.get(..16).unwrap_or("");
        println!(
            "{verb}: {} {} (taken {time})",
            dropped.game,
            snapshots::id_of(&dropped.file_name).unwrap_or_default()
        );
    }
    for skipped in &plan.skipped_games {
        println!("left alone: {} ({})", skipped.game, skipped.reason);
    }
    println!(
        "retention keeps {} snapshot(s), {verb} {}",
        plan.keep.len(),
        plan.drop.len()
    );
}

/// `vault recover`: settles every restore that was interrupted.
pub fn recover(setup: &Setup) -> Outcome {
    let vault = setup.open_vault()?;
    if vault.pending_restores()?.is_empty() {
        println!("no unfinished restores");
        return Ok(Done::Ok);
    }
    let mut failed = false;
    let mut kept_any = false;
    for recovered in vault.recover_restores(setup.places())? {
        match &recovered.outcome {
            Ok(settled) => println!(
                "restore {} of {}: {settled:?}",
                recovered.op, recovered.game
            ),
            Err(e) => {
                failed = true;
                println!(
                    "restore {} of {}: could not be settled: {}",
                    recovered.op,
                    recovered.game,
                    crate::outcome::describe(e)
                );
                println!(
                    "  if it cannot be fixed: {}",
                    setup.hint(
                        &format!("asobia vault abandon {} {}", recovered.game, recovered.op),
                        false
                    )
                );
            }
        }
        if !recovered.kept.is_empty() {
            kept_any = true;
            restore_cmd::print_kept(&recovered.kept);
        }
    }
    match (failed, kept_any) {
        (true, _) => Err(Fail::error("some restores could not be settled")),
        (false, true) => Ok(Done::Incomplete),
        (false, false) => Ok(Done::Ok),
    }
}

/// `vault abandon <game> <restore id>`: gives up a restore that cannot be
/// settled. Changes and deletes nothing; the game is no longer blocked.
pub fn abandon(setup: &Setup, key: &str, wanted: &str) -> Outcome {
    let key = games::game_key(key)?;
    let vault = setup.open_vault()?;
    let ops: Vec<Uuid> = vault
        .pending_restores()?
        .into_iter()
        .filter(|p| p.game == key && p.op.to_string().starts_with(&wanted.to_ascii_lowercase()))
        .map(|p| p.op)
        .collect();
    let op = match ops.as_slice() {
        [op] if !wanted.is_empty() => *op,
        [] | [_] => {
            return Err(Fail::error(format!(
                "{key} has no unfinished restore {wanted}"
            )));
        }
        _ => return Err(Fail::Usage(format!("{wanted} names several restores"))),
    };
    let abandoned = vault.abandon_restore(&key, op)?;
    println!("restore {op} of {key} is abandoned; no file was changed or deleted");
    match abandoned.pre_restore {
        Some(id) => {
            println!(
                "the snapshot from before it: {id}; to put it back: {}",
                setup.hint(&format!("asobia saves restore {key} {id}"), true)
            )
        }
        None => {
            println!("its journal could not be read, so the snapshot from before it is unknown")
        }
    }
    for place in &abandoned.leftovers {
        println!("  leftovers may be in {place}");
    }
    Ok(Done::Ok)
}
