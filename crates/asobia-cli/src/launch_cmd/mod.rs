//! `asobia launch ...`: start a game through the core's launch pipeline.
//!
//! The pipeline itself is `asobia_core::launch`; its ports are wired to the
//! real world by `asobia-launch-host`, which the daemon uses too. What is
//! the command line's own:
//!
//! | Port | Adapter | Where |
//! |---|---|---|
//! | clock, processes, sessions | `asobia-launch-host` | shared with the daemon |
//! | saves | `asobia-launch-host`, with the rules of the games file and `restores.json` | [`CliHome`] here |
//! | events | lines on standard output | here |
//! | provider | `asobia-provider-manual`, from the games file | here |
//! | host | `os` and `stat` only | `host.rs` |
//!
//! What the commands do is in `docs/cli.md`; the pipeline's rules are in
//! `docs/spec/launch.md`.

mod host;

use std::fs::File;
use std::path::{Path, PathBuf};

use asobia_api::{ExternalId, HostPath, LibraryProvider, ScanRequest};
use asobia_core::launch::{
    CancelFlag, EventKind, Events, GameId, LaunchEvent, LaunchOptions, LaunchReport, LaunchRequest,
    NEVER_THE_GAME, Note, Ports, PreSnapshot, Processes, SessionState, Watch, launch, usable_dir,
};
use asobia_launch_host::{
    LastRestore, LockRefused, OsPlanGate, OsProcesses, SaveHome, SpawnRule, StoreSessions,
    SystemClock, VaultSaves, take_game_lock,
};
use asobia_provider_manual::{ManualGame, ManualProvider};
use asobia_saves::{GameKey, Placeholders};
use uuid::Uuid;

use crate::args::Args;
use crate::games::{self, GameEntry, GamesFile, LaunchEntry};
use crate::history::{self, State};
use crate::outcome::{Done, Fail, Outcome, describe};
use crate::setup::Setup;

/// `launch add <game> --exe <file> [--arg <text>]... [--cwd <dir>]
/// [--install-dir <dir>] [--title <text>]`: remembers how the game starts.
/// Keeps the game's save rules; a game not in the games file yet is added
/// without rules.
pub fn add(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let key = games::game_key(key)?;
    let exe = args
        .value("--exe")
        .ok_or_else(|| Fail::Usage("give the program with --exe".into()))?;
    let launch = LaunchEntry {
        exe: absolute(exe, "--exe")?,
        args: args
            .values("--arg")
            .into_iter()
            .map(str::to_owned)
            .collect(),
        cwd: args
            .value("--cwd")
            .map(|d| absolute(d, "--cwd"))
            .transpose()?,
        install_dir: args
            .value("--install-dir")
            .map(|d| absolute(d, "--install-dir"))
            .transpose()?,
    };
    if !Path::new(&launch.exe).is_file() {
        return Err(Fail::Usage("--exe: there is no program file there".into()));
    }
    let mut file = GamesFile::load(setup.data_dir())?;
    let title = args.value("--title");
    if title.is_some_and(|t| t.trim().is_empty()) {
        return Err(Fail::Usage("--title must not be empty".into()));
    }
    let added = !file.games.contains_key(&key);
    let entry = file
        .games
        .entry(key.clone())
        .or_insert_with(|| GameEntry::titled(key.as_str()));
    if let Some(title) = title {
        entry.title = title.to_owned();
    }
    entry.launch = Some(launch);
    let has_rules = !entry.rules.is_empty();
    file.save(setup.data_dir())?;
    println!(
        "{} how {key} starts",
        if added { "added" } else { "updated" }
    );
    if !has_rules {
        println!(
            "note: {key} has no save rules; add them with `asobia saves add`, \
             or it can only be launched with --without-snapshot"
        );
    }
    Ok(Done::Ok)
}

/// `launch <game> [--allow-incomplete] [--without-snapshot]`: runs the
/// launch pipeline and waits until the game has exited.
pub fn run(setup: &Setup, args: &Args, key: &str) -> Outcome {
    let (entry, game) = games::resolve_for_launch(setup.data_dir(), key)?;
    let key = games::game_key(key)?;
    let Some(start) = entry.launch.clone() else {
        return Err(Fail::Usage(format!(
            "{key} has no program to start; set it with `asobia launch add`"
        )));
    };
    let pre_snapshot = match (
        args.switch("--without-snapshot"),
        args.switch("--allow-incomplete"),
    ) {
        (true, true) => {
            return Err(Fail::Usage(
                "--without-snapshot and --allow-incomplete do not go together".into(),
            ));
        }
        (true, false) => PreSnapshot::Skip,
        (false, true) => PreSnapshot::AllowIncomplete,
        (false, false) => PreSnapshot::Required,
    };
    let external = ExternalId(key.as_str().to_owned());
    let provider = ManualProvider::new(vec![ManualGame {
        id: external.clone(),
        title: entry.title.clone(),
        exe: HostPath::new(start.exe),
        args: start.args,
        cwd: start.cwd.map(HostPath::new),
        install_dir: start.install_dir.map(HostPath::new),
        icon: None,
    }]);
    let host = host::StatOnlyHost::new();
    let copy = provider
        .scan(&host, &ScanRequest::default())
        .map_err(|e| Fail::error(format!("cannot look at the game: {e}")))?
        .copies
        .into_iter()
        .find(|c| c.external_id == external)
        .ok_or_else(|| Fail::error("the manual provider lost the game"))?;

    let clock = SystemClock::new();
    let mut processes = OsProcesses;
    let home = CliHome { setup };
    let mut saves = VaultSaves::new(&home, game);
    let mut sessions = StoreSessions::new(setup.data_dir(), key.clone(), entry.title);
    let mut events = PrintedEvents;
    let ports = Ports {
        clock: &clock,
        processes: &mut processes,
        saves: &mut saves,
        sessions: &mut sessions,
        events: &mut events,
        provider: &provider,
        host: &host,
        // The command line launches games added by hand only: the user's own
        // program, wherever it is.
        plans: &OsPlanGate {
            spawn: SpawnRule::Anywhere,
            clients: Vec::new(),
        },
    };
    let request = LaunchRequest {
        game: GameId(key.as_str().to_owned()),
        session: Uuid::now_v7(),
        copy,
        options: LaunchOptions {
            pre_snapshot,
            ..LaunchOptions::default()
        },
        // Ctrl+C ends this process; the next launch closes the session at
        // its last heartbeat. A cancel request needs the daemon.
        cancel: CancelFlag::new(),
    };
    let report = launch(ports, request);
    print_summary(&report);
    outcome(&report)
}

/// Holds the game's launch lock for a restore or an undo, so neither runs
/// while `asobia launch` follows the game, and no launch starts in the
/// middle of one. Held until the returned file is dropped.
pub fn hold_game(data_dir: &Path, key: &GameKey) -> Result<File, Fail> {
    match take_game_lock(data_dir, key) {
        Ok(file) => Ok(file),
        Err(LockRefused::Busy) => Err(Fail::error(format!(
            "{key} is held by another asobia command (a launch that follows the game, \
             or another restore); try again once it has ended"
        ))),
        Err(LockRefused::Failed(message)) => Err(Fail::error(message)),
    }
}

/// Refuses while a program runs from the game's folders: a restore under
/// a running game would be overwritten by it on exit. The same check the
/// launch makes before it starts. The folders come from `launch add` (the
/// game's folder, or its program's); a game without them is not checked.
/// Error key `saves.game_running` (`docs/spec/restore.md`).
pub fn refuse_if_game_runs(data_dir: &Path, key: &GameKey) -> Result<(), Fail> {
    let file = GamesFile::load(data_dir)?;
    let Some(start) = file.games.get(key).and_then(|e| e.launch.clone()) else {
        return Ok(());
    };
    let game = ManualGame {
        id: ExternalId(key.as_str().to_owned()),
        title: String::new(),
        exe: HostPath::new(start.exe),
        args: Vec::new(),
        cwd: None,
        install_dir: start.install_dir.map(HostPath::new),
        icon: None,
    };
    let os = asobia_platform::host_os();
    let dirs: Vec<HostPath> = game
        .folder()
        .into_iter()
        .filter(|dir| usable_dir(dir, os))
        .collect();
    let watch = Watch {
        dirs,
        exclude: NEVER_THE_GAME.iter().map(|n| (*n).to_owned()).collect(),
    };
    match OsProcesses.running_in(&watch) {
        Ok(false) => Ok(()),
        Ok(true) => Err(Fail::error(format!(
            "{key} is running (a program from its folder runs); close it first, nothing was \
             changed (saves.game_running)"
        ))),
        Err(e) => Err(Fail::error(format!(
            "cannot tell whether {key} is running ({}); nothing was changed",
            e.message
        ))),
    }
}

/// How the command ends, by the pipeline's final state.
fn outcome(report: &LaunchReport) -> Outcome {
    match (report.state, &report.error) {
        (SessionState::Finished, _) => {
            let incomplete = report.after.is_some_and(|a| !a.complete);
            Ok(if incomplete {
                Done::Incomplete
            } else {
                Done::Ok
            })
        }
        (SessionState::Cancelled, _) => Err(Fail::error("the launch was cancelled")),
        (_, Some(error)) => {
            let mut message = format!("{} ({})", describe(error), error.key());
            if error.key() == "launch.pre_snapshot_incomplete" {
                message.push_str(
                    "; see `asobia saves status`, or give --allow-incomplete to launch anyway",
                );
            }
            if error.key() == "launch.unknown_save_paths" {
                message.push_str("; add rules with `asobia saves add`, or give --without-snapshot");
            }
            Err(Fail::error(message))
        }
        (state, None) => Err(Fail::error(format!("the launch ended as {state}"))),
    }
}

fn print_summary(report: &LaunchReport) {
    match report.before {
        Some(before) => println!(
            "before: snapshot {} ({}{})",
            before.id,
            before.kind.as_str(),
            if before.complete { "" } else { ", incomplete" }
        ),
        None => println!("before: no snapshot"),
    }
    match report.after {
        Some(after) => println!(
            "after: snapshot {} ({}{})",
            after.id,
            after.kind.as_str(),
            if after.complete { "" } else { ", incomplete" }
        ),
        None => println!("after: no snapshot"),
    }
    println!("played this session: {} s", report.played.as_secs());
    if let Some(playtime) = report.playtime {
        println!(
            "play time: {} s (Asobia {} s, store {} s; the larger counts)",
            playtime.shown_seconds(),
            playtime.own_seconds,
            playtime.imported_seconds
        );
    }
    if report.game_may_still_run {
        println!("the game may still be running; no snapshot was taken after it");
    }
}

/// Relative folders and files are taken from the current folder. Kept as
/// text: the games file is JSON, and the launch hands paths over as text.
fn absolute(text: &str, flag: &str) -> Result<String, Fail> {
    if text.is_empty() {
        return Err(Fail::Usage(format!("{flag} needs a path")));
    }
    let path =
        std::path::absolute(text).map_err(|e| Fail::Usage(format!("{flag}: {}", describe(&e))))?;
    path.into_os_string()
        .into_string()
        .map_err(|_| Fail::Usage(format!("{flag}: the path must be valid Unicode")))
}

/// Events as lines: each state, each snapshot, each notice. Never a path.
struct PrintedEvents;

impl Events for PrintedEvents {
    fn emit(&mut self, event: &LaunchEvent) {
        match &event.kind {
            EventKind::State(state) => println!("state: {state}"),
            EventKind::Snapshot(taken) => println!(
                "snapshot {} ({}{})",
                taken.id,
                taken.kind.as_str(),
                if taken.complete { "" } else { ", incomplete" }
            ),
            EventKind::Notice(note) => println!("note: {}", notice_text(note)),
        }
    }
}

fn notice_text(note: &Note) -> String {
    match note {
        Note::SwitchedToInstallDir => {
            "the launcher exited; following the game by its folder".to_owned()
        }
        Note::SnapshotIncomplete(taken) => {
            format!(
                "snapshot {} is incomplete (`saves list` shows it)",
                taken.id
            )
        }
        Note::HeartbeatFailed { message } => format!("play time not saved for now: {message}"),
        Note::VaultBusy { message } => format!("{message}; waiting for it"),
        Note::SessionEndFailed { message } => {
            format!("the session could not be closed ({message}); the next launch closes it")
        }
        other => format!("{other:?}"),
    }
}

/// Where the command line's saves are: the data folder and the vault of this run's
/// options, the known folders (with `--folder` overrides), the device id of the data
/// folder, and the restores of `restores.json`.
struct CliHome<'s> {
    setup: &'s Setup,
}

impl SaveHome for CliHome<'_> {
    fn vault_dir(&self) -> &Path {
        self.setup.vault_dir()
    }

    fn places(&self) -> &Placeholders {
        self.setup.places()
    }

    fn never_enter(&self) -> Vec<PathBuf> {
        self.setup.never_enter()
    }

    fn device_id(&self) -> Result<Uuid, String> {
        self.setup
            .device_id()
            .map_err(|fail| fail.message().to_owned())
    }

    fn last_restore(&self, vault: Uuid, game: &GameKey) -> Result<Option<LastRestore>, String> {
        let record = history::last_restore(self.setup.data_dir(), vault, game)
            .map_err(|fail| fail.message().to_owned())?;
        Ok(record.map(|r| LastRestore {
            pre_restore: r.pre_restore,
            target: r.target,
            ran: r.state == State::Done,
        }))
    }

    fn source(&self) -> &'static str {
        "cli launch"
    }
}
