//! `asobia` command line. Wires the core, storage, platform and built-in
//! providers together in one process. The commands are described in
//! `docs/cli.md`.
//!
//! | File | What it does |
//! |---|---|
//! | `args.rs` | reads words and `--flags` |
//! | `outcome.rs` | how a command ends, and its exit code |
//! | `setup.rs` | where the data folder, the vault and the known folders are |
//! | `files.rs` | writing the small JSON files of the data folder safely |
//! | `games.rs` | the games file: each game's save rules |
//! | `history.rs` | the restores that ran, so `saves undo` finds the right one |
//! | `snapshots.rs` | naming snapshots by a short id |
//! | `saves_cmd.rs` | `saves add, games, scan, status, snapshot, list, verify, export, pin` |
//! | `restore_cmd.rs` | `saves restore` and `saves undo` |
//! | `vault_cmd.rs` | `vault info, gc, recover, abandon` |
//! | `ludusavi_cmd.rs` | `saves ludusavi-stats` |
//! | `launch_cmd/` | `launch add` and `launch`: the core's launch pipeline with the shared adapters (`asobia-launch-host`) |

#![forbid(unsafe_code)]

mod args;
mod files;
mod games;
mod history;
mod launch_cmd;
mod ludusavi_cmd;
mod outcome;
mod restore_cmd;
mod saves_cmd;
mod setup;
mod snapshots;
mod vault_cmd;

use std::process::ExitCode;

use args::Args;
use outcome::{Done, Fail, Outcome};
use setup::Setup;

const USAGE: &str = "usage: asobia [options] <command>

launch (a game added by hand; waits until it has exited):
  launch add <game> --exe <file> [--arg <text>]... [--cwd <dir>]
                    [--install-dir <dir>] [--title <text>]
                          remember how a game starts
  launch <game> [--allow-incomplete] [--without-snapshot]
                          snapshot, start, follow, snapshot again, count play time

saves (one game; <game> is a key such as local-mygame or steam-1245620):
  saves add <game> --rule <rule>... [--exclude <pattern>...] [--title <text>]
                          remember where a game keeps its saves
  saves games             the games and their rules
  saves scan <rule>...    what rules find here, read-only
                          (example: asobia saves scan \"<winAppData>/Game\")
  saves status <game>     the files now, compared with the newest snapshot
  saves snapshot <game> [--label <text>] [--allow-incomplete]
  saves list <game>       the game's snapshots, oldest first
  saves restore <game> <snapshot> [--yes]
  saves undo <game> [--yes]
                          put back the files from before the last restore
  saves export <game> <snapshot> <folder>
  saves pin <game> <snapshot>
  saves unpin <game> <snapshot>
  saves verify            check every snapshot and stored file
  saves ludusavi-stats <manifest.yaml>
                          count what a downloaded ludusavi manifest holds

vault:
  vault info              where the vault is and what it holds
  vault gc [--apply]      show what retention drops; --apply does it
  vault recover           settle restores that were interrupted
  vault abandon <game> <restore id>
                          give up a restore that cannot be settled

options:
  --vault <dir>           the vault (or ASOBIA_VAULT)
  --data <dir>            the Asobia data folder (or ASOBIA_DATA_DIR)
  --folder <name>=<dir>   set a known folder by hand, such as winAppData=<dir>
  --rule, --exclude       with status, snapshot, restore, undo: use these
                          instead of the game's rules from `saves add`
  <snapshot> is any unique start of a snapshot id, as `saves list` shows it

exit codes: 0 done, 1 failed, 2 wrong command line, 3 done but incomplete";

/// Flags of commands that scan a game.
const GAME_RULES: [&str; 2] = ["--rule", "--exclude"];

fn main() -> ExitCode {
    // `args_os`: `args` panics on an argument that is not valid Unicode.
    let raw: Vec<_> = std::env::args_os().skip(1).collect();
    let Some(raw) = raw
        .iter()
        .map(|a| a.to_str())
        .collect::<Option<Vec<&str>>>()
    else {
        return outcome::finish(Err(Fail::Usage("arguments must be valid Unicode".into())));
    };
    outcome::finish(Args::parse(raw).and_then(|args| run(&args)))
}

fn run(args: &Args) -> Outcome {
    let words: Vec<&str> = args.words.iter().map(String::as_str).collect();
    if args.switch("--help") {
        println!("{USAGE}");
        return Ok(Done::Ok);
    }
    if words.is_empty() {
        args.allow_only(&["--version"])?;
        println!("asobia {}", env!("CARGO_PKG_VERSION"));
        return Ok(Done::Ok);
    }
    // Read-only and needs no folders.
    if let ["saves", "ludusavi-stats", file] = words.as_slice() {
        args.allow_only(&[])?;
        return ludusavi_cmd::stats(file);
    }
    let setup = Setup::from_args(args)?;
    let with = |extra: &[&str]| args.allow_only(extra);
    match words.as_slice() {
        ["saves", "add", game] => {
            with(&["--rule", "--exclude", "--title"])?;
            saves_cmd::add(&setup, args, game)
        }
        ["saves", "games"] => {
            with(&[])?;
            saves_cmd::list_games(&setup)
        }
        ["saves", "scan", _, ..] => {
            with(&[])?;
            saves_cmd::scan(&setup, &args.words[2..])
        }
        ["saves", "status", game] => {
            with(&GAME_RULES)?;
            saves_cmd::status(&setup, args, game)
        }
        ["saves", "snapshot", game] => {
            with(&["--rule", "--exclude", "--label", "--allow-incomplete"])?;
            saves_cmd::snapshot(&setup, args, game)
        }
        ["saves", "list", game] => {
            with(&[])?;
            saves_cmd::list(&setup, game)
        }
        ["saves", "restore", game, snapshot] => {
            with(&["--rule", "--exclude", "--yes"])?;
            restore_cmd::restore(&setup, args, game, snapshot)
        }
        ["saves", "undo", game] => {
            with(&["--rule", "--exclude", "--yes"])?;
            restore_cmd::undo(&setup, args, game)
        }
        ["saves", "verify"] => {
            with(&[])?;
            saves_cmd::verify(&setup)
        }
        ["saves", "export", game, snapshot, folder] => {
            with(&[])?;
            saves_cmd::export(&setup, game, snapshot, folder)
        }
        ["saves", "pin", game, snapshot] => {
            with(&[])?;
            saves_cmd::pin(&setup, game, snapshot, true)
        }
        ["saves", "unpin", game, snapshot] => {
            with(&[])?;
            saves_cmd::pin(&setup, game, snapshot, false)
        }
        ["launch", "add", game] => {
            with(&["--exe", "--arg", "--cwd", "--install-dir", "--title"])?;
            launch_cmd::add(&setup, args, game)
        }
        ["launch", game] => {
            with(&["--allow-incomplete", "--without-snapshot"])?;
            launch_cmd::run(&setup, args, game)
        }
        ["vault", "info"] => {
            with(&[])?;
            vault_cmd::info(&setup)
        }
        ["vault", "gc"] => {
            with(&["--apply", "--dry-run"])?;
            vault_cmd::gc(&setup, args)
        }
        ["vault", "recover"] => {
            with(&[])?;
            vault_cmd::recover(&setup)
        }
        ["vault", "abandon", game, op] => {
            with(&[])?;
            vault_cmd::abandon(&setup, game, op)
        }
        // Only the command words are repeated: the rest may be a folder.
        _ => Err(Fail::Usage(format!(
            "unknown command: {}",
            words.iter().take(2).copied().collect::<Vec<_>>().join(" ")
        ))),
    }
}
