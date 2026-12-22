# Launch: starting a game, following it, keeping its saves

How Asobia starts a game, tells that it runs and that it has exited, takes
the save snapshots before and after, and counts play time. A launch is the
moment saves are most at risk: the game is about to write them. So the
pipeline has one aim besides starting the game: whatever goes wrong, the
saves the user had before the launch are in the vault, and nothing in the
vault is half written.

Code: `crates/asobia-core/src/launch/` (start at `mod.rs`). The plan a
provider gives is in `crates/asobia-api/src/launch.rs` and
`docs/spec/providers.md`. Processes: `docs/spec/processes.md`. Snapshots:
`docs/spec/vault-format.md` and `docs/spec/saves-invariants.md`. Sessions
and play time in the database: `docs/spec/store.md`.

## The pieces

The pipeline depends on no store, platform or provider crate. It works
through ports (traits), and the caller wires them to the real world:

| Port | What it answers | Adapter (`crates/asobia-launch-host`, shared by the command line and the daemon) |
|---|---|---|
| `Clock` | monotonic time, wall time, sleeping | `Instant`, the system clock, `thread::sleep` |
| `Processes`, `Tracker` | is the game running already; run the step; one look at the game's processes | `asobia-platform::processes` (`TrackedTree`, `ProcessPoller`, `InstallDirMatcher`) |
| `Saves` | compare with the last state; take a snapshot; a fingerprint of the files | `asobia-saves` (`scan`, `capture_scan`, `compare_with_snapshot`, `fingerprint`); where the saves are and which restores ran come from the caller (`SaveHome`) |
| `Sessions` | the game's launch lock; session rows; play time totals | a lock file in the data folder and `asobia-store` |

What each caller brings itself:

| Caller | Save rules and restores | Events | Provider and host |
|---|---|---|---|
| `asobia launch` (`asobia-cli/src/launch_cmd/`) | the games file, `restores.json` | lines on standard output | `asobia-provider-manual`, a host with `os` and `stat` only |
| the daemon's `game.launch` (`asobia-daemon/src/launch/`) | the database (`save_config`), else the games file; the database's restores and `restores.json` | `game.state` and `job.progress` to the window (`docs/spec/ipc.md`, "Launching") | the provider of the copy (a registry by provider id; Steam today), `LocalHost` |

The tests drive the pipeline with fakes and a fake clock that moves only
when the pipeline sleeps; the daemon's tests (`asobia-daemon/tests/launch.rs`)
run it with the real store and vault, fake processes and a clock that runs
as fast as the pipeline sleeps.

The daemon brings one more rule to its own calls (protocol 1.6): a game
the user said has no saves (`game.set_no_saves`, kept in the daemon's
database) launches as if nobody knew where its saves were - no "before"
snapshot, no question, `copy: false` in the state events - whatever its
rules say, like a game played only with others (the store's categories).
Taking the choice back returns the game to the rules.

## The stages

A launch is these stages, in order, with one journal they all write to
(the report carries it; each entry has the stage, the time since the
launch began and a typed note):

| Stage | What happens | State |
|---|---|---|
| `preflight` | take the game's launch lock; ask the provider for its plan; check the plan; is the game already running; close sessions a dead launch left open | `preparing` |
| `saves_pre` | compare the save files with the last state Asobia knows; take the "before" snapshot | `preparing` |
| `spawn` | open the session row; run the plan's step | `starting` |
| `track` | wait for the game, follow it, count play time, heartbeat | `waiting_process`, `running`, `exiting` |
| `saves_post` | wait until the save files stop changing; take the "after" snapshot (neither without save rules) | `finalizing` |
| `notify` | read the play time totals; the final state | `finished`, `failed`, `cancelled` |

The architecture's other stages (`LayersDeploy`, `EnvCompose`,
`LayersTeardown`) are not there yet; mod layers and a clean environment
come with their milestones.

## States and events

```text
preparing -> starting -> waiting_process -> running -> exiting -> finalizing -> finished
```

Other moves, and only these:

| From | To | When |
|---|---|---|
| `exiting` | `running` | the game came back within the grace period (it restarted itself) |
| `running` | `waiting_process` | a launcher stub handed over (see "Following the game"); once per launch |
| `waiting_process` | `finalizing` | a program we started left nothing to follow within the wait for a hand-over (an exit the pipeline is not sure of) |
| `preparing`, `starting`, `waiting_process`, `running`, `exiting` | `failed`, `cancelled` | an error, or the user's request |
| `finalizing` | `failed` | the "after" snapshot failed |

`SessionState::may_become` is this table; every test checks every event
sequence against it.

Every state change is an event `session.state` and a journal entry. The
first event of a launch is `preparing`, the last is the final state, and
there is exactly one final state. Besides states there are
`session.snapshot` (a snapshot was taken) and `session.notice` (something
the user should hear that does not stop the launch: a stub handed over,
an incomplete snapshot, play time that could not be written).

## The plan

The provider describes, the core runs (`LibraryProvider::launch_plan`):

| Provider | Step | Tracking |
|---|---|---|
| Steam | `ClientCommand`: `<Steam folder>/steam.exe -silent steam://rungameid/<id>` (`steam.sh` on Linux) | `InstallDir`: the copy's install folder; what Steam says about the launch from its console log (see "Following the game") |
| manual | `Spawn`: the user's program, arguments and working folder | `ProcessTree`, with the game's folder as the fallback |

v0.1 runs exactly one step. A plan with no step, more than one, a step or
tracking kind this build does not know (`Unknown`, from a newer plugin), or
a `ClientCommand` with `ProcessTree` (a store client's own tree is never
the game) is refused before anything happens (`launch.unsupported_plan`).
Later steps (`OpenUri`, `ActivateApp`, `BrokeredTool`) have room in the
enum but are not built.

### Checking the paths of a plan

A plan is plugin data: whatever it names, the core would start or watch.
So before anything happens (`plan_check.rs`), every path is checked, with
the host's rules (`HostPath::is_local_absolute`) and the process
matcher's:

| Part | Must be | Refused examples |
|---|---|---|
| `exe` of `Spawn`, `client` of `ClientCommand` | a local absolute path, not a root | `\\server\share\game.exe`, `game.exe` (would be looked up in `PATH`), `bin\game.exe`, `C:game.exe`, `\\?\C:\...`, `\\.\pipe\x`, a `..` part, `C:\`, `cmd.exe` as the client |
| `cwd` of `Spawn` | a local absolute path | `\\server\share` |
| every `InstallDir` folder | a local absolute path, not a drive or file system root; at least one | `Games`, `C:Games`, `C:\`, `/`, `\\server\share`, `\\?\C:\Games`, an empty list |

Anything else is `launch.plan_invalid` (the error names the part). The
fallback folder of `ProcessTree` (the copy's folder) is used only if it
passes the same folder rule: a game whose program sits in a drive root is
followed by its tree alone, and its "already running" check looks at
nothing rather than at half the system.

Then the caller's plan gate (`PlanGate::admit`, a port) hands back the
step that runs, or refuses it: a `ClientCommand` only when it names the
very file of a store client the caller found itself, and then **as the
caller builds it** (its own program path, arguments from its rules and the
copy's checked id); a `Spawn` only for a provider the caller trusts with
one (the daemon: games added by hand). Anything else is
`launch.plan_invalid` (`exe` or `client`); see `docs/spec/plugins.md`,
"What the daemon takes from a plugin's answers".

To every plan's exclude list the core adds its own list of programs that
never count as the game: store clients (a game may start `steam.exe`),
crash reporters and redistributable installers (`NEVER_THE_GAME`).

## Invariants

These are the rules where a mistake loses saves or play time. Each is a
test; the tests in `crates/asobia-core/src/launch/tests/saves_rules.rs`
carry the invariant's number in their name.

| # | Invariant | Tests |
|---|---|---|
| L1 | **No snapshot before, no launch.** The game starts only after a complete "before" snapshot was written. A snapshot the scan already calls incomplete is not written and stops the launch; one written incomplete (a busy file) is kept and stops the launch. Only an explicit `AllowIncomplete` (an incomplete snapshot is enough) or `Skip` (no snapshot at all, written in the journal) from the user changes that. A game whose save folders are unknown needs `Skip`. | `l1_a_failed_before_snapshot_means_no_launch`, `l1_an_incomplete_before_snapshot_stops_the_launch_unless_allowed`, `l1_launching_without_a_snapshot_needs_the_flag_and_is_journaled`; end to end `unknown_save_folders_need_an_explicit_launch_without_a_snapshot` |
| L2 | **Changes made outside Asobia are caught.** Before the "before" snapshot the files are compared, by content, with the last state Asobia knows. If they differ, the "before" snapshot has the kind `external_change`; otherwise `pre_launch`. One "before" snapshot per launch either way. A comparison that cannot be made still gets a `pre_launch` snapshot. | `l2_files_changed_outside_get_an_external_change_snapshot`, `l2_when_the_comparison_fails_a_before_snapshot_is_still_taken`; end to end `launch_snapshots_counts_and_the_saves_can_be_restored_and_undone` (after an undo, then after a hand edit) |
| L3 | **The "after" snapshot waits for the game to be done writing.** No game process for the grace period (3 to 5 s, default 4), then the save files unchanged for 2 s, at most 30 s. Files that never settle are snapshotted at the limit, and the snapshot itself says which files changed while it read them. | `l3_the_after_snapshot_waits_for_the_grace_and_for_quiet_files`, `l3_files_that_never_settle_are_snapshotted_after_the_limit` |
| L3b | **A busy vault is a moment, not a failure.** Another `asobia` command may hold the vault (a list, a GC, another game's snapshot, a restore); the comparison and both snapshots then wait and try again, with growing pauses (0.5 s up to 10 s), for up to 2 minutes (`Timings::VAULT_BUSY_WAIT`), with a notice. Only a vault still busy then fails the snapshot, saying so. The vault's lock does not say who holds it, so the message cannot name the command. | `h1_a_vault_busy_at_the_exit_delays_the_after_snapshot_but_does_not_lose_it`, `h1_a_vault_busy_before_the_launch_is_waited_for`, `h1_a_vault_that_stays_busy_fails_after_the_bounded_wait`; end to end `h1_a_vault_held_while_the_game_exits_delays_the_after_snapshot` |
| L4 | **A failure never loses saves and never leaves half a snapshot.** A failed snapshot writes nothing (the vault writes the manifest last); a failure in any stage leaves the "before" snapshot in place and the game's files as the game left them, closes the session row it opened, gives the launch lock back, and says what failed. | `l4_a_failed_after_snapshot_keeps_the_session_and_the_before_snapshot`, `l4_a_failed_start_leaves_the_before_snapshot_and_a_closed_session`, `l4_a_session_that_cannot_be_recorded_starts_nothing`; every test checks the lock, the rows and the snapshots (`Outcome::check_always`) |
| L5 | **A failed look is not an exit.** When looking at the processes fails, that look is skipped: it neither runs the grace period nor counts as play. After 5 minutes of failed looks the pipeline gives up (`launch.tracking_lost`) and takes no "after" snapshot, because the game may still be writing. | `a_poll_that_fails_is_not_an_exit`, `tracking_that_never_comes_back_gives_up_without_an_after_snapshot`; `presence::tests::failed_looks_do_not_run_the_grace` |
| L6 | **Cancelling is honest.** It never ends the game. Before the step runs, nothing starts. While the game may run, the pipeline stops following it, closes the session with the play time so far, takes no "after" snapshot and says the game may still run. After the exit it only cuts the wait for the files short; the "after" snapshot is taken. | `tests/cancel.rs` |
| L7 | **Sleep is not play.** See "Play time". | `sleep_and_hibernation_are_not_play_time`, `playtime::tests::*` |
| L8 | **One launch of a game at a time, and no restore under a running game.** The launch lock is held from the first check to the end. A game already running (a process in its folders) or locked by another launch is refused before any snapshot. Only with the lock held are open session rows of the game closed as stale. The command line's `saves restore` and `saves undo` hold the same lock, and also refuse while any process runs from the game's folders (`saves.game_running`): the lock dies with the `asobia` process, the game does not. | `a_running_game_is_not_launched_again`, `a_game_another_launch_holds_is_not_launched`, `sessions_a_dead_launch_left_open_are_closed_first`; end to end `a_game_whose_launch_is_held_is_not_launched_again`, `h2_a_restore_is_refused_while_the_game_runs_even_without_its_launch` |
| L9 | **Only usable paths run.** Every path of a plan is checked first (see "Checking the paths of a plan"). | `m5_plans_that_name_unusable_paths_are_refused_before_any_snapshot`, `l6_a_game_in_a_drive_root_is_followed_by_its_tree_only`, `plan_check::tests::*` |

### The last state Asobia knows

L2 compares with the newest snapshot of the game, with one exception: if
the newest is a `pre_restore` and the restore it belongs to ran
(`restores.json` says `done`), the files are expected to equal the snapshot
that restore put back. Without this, every launch after a restore or an
undo would be called an outside change. The comparison hashes the current
files (`Vault::compare_with_snapshot`), like a restore plan does; paths are
compared by the computer's letter case rule, and a path one side skipped
counts on neither side.

### Why one "before" snapshot and not two

The architecture plan says to take an `external_change` snapshot when the
files changed outside Asobia, before the `pre_launch` one. Both would hold
the same files, taken a moment apart. So the pipeline takes one, of kind
`external_change`, and it is the launch's "before" snapshot: the label
keeps the information, the vault keeps one manifest.

## Following the game

The pipeline looks at the game every 2 s.

- **Present** means: a process of the tree we started that is not
  excluded, or a process from the watched folders. Both always count, so
  a `Spawn` step with `InstallDir` tracking still counts its own tree (a
  game that runs from elsewhere in our tree is not "gone").
- **Process tree** (`ProcessTree`, a program we started): the watched
  folder is the copy's folder, the fallback for a stub that hands over.
- **Install folder** (`InstallDir`, a store client started it): the game
  runs while a process runs from one of the folders. The client's own
  process never counts.
- **Waiting.** After the step, the game is "not seen yet" until it shows
  up. A store client may update the game or show a dialog first, so the
  plan says how long to wait (`start_timeout_secs`: 300 for Steam, 60 for
  manual games). A store game that never shows up fails with
  `launch.game_not_seen`; no "after" snapshot is taken (nothing was seen
  running; the next launch's comparison catches any change), and the
  report says the game may still run: the client may bring it up later.
- **What the store client says** (`LibraryProvider::launch_news`, a
  `ClientCommand` plan only). Before the step the pipeline asks the
  provider where the client's words end (a cursor); at every look while
  the game is not seen yet (and no stub handed over) it asks what the
  client said since. The words are hints; the processes stay the proof
  that the game runs. A provider that cannot tell (or fails once) is not
  asked again, and the start timeout alone decides.
  - **Refused** (the signed-in account does not own the game, not
    installed, any other refusal): the launch ends at once with
    `launch.store_refused` (`reason`). Nothing ran: no "after" snapshot,
    and the game is not said to maybe still run. Before this, the case
    the author met first (an installed game of another account: Steam
    refused within the second) waited the whole 300 s and then said the
    game never showed up.
  - **Working** (an update, the cloud, a licence check, a cold client
    logging in): every new word starts the start timeout again, so the
    timeout counts from the client's last word, not from the step. A cold
    Steam (about 10 s to logged in on the author's computer) is covered by
    the 300 s either way; the words cover a client that keeps working
    longer.
  - **Asking** (a launch option, an agreement, a cloud conflict: the
    client waits for the user in its own window): the start timeout does
    not run while it waits, for at most 30 minutes in all
    (`Timings::client_question_hold`); a notice says so. The next word (an
    answer, or a cancel, which the client reports as a failure) ends the
    hold.
  - **Ceiling:** whatever the client says, the first wait for the game
    ends one hour after the step (`Timings::start_ceiling`, decision of
    the author 27.11.2026 after the red team): a client that keeps
    writing lines cannot hold the launch and the game's lock forever.
  - **Started** (the client created the game's process): the game then
    has 60 s (`Timings::after_client_started`) to show up in its folders.
    One that does not runs from somewhere else or closed at once:
    `launch.game_not_seen` with `client_started`, after a minute instead
    of five.
  - Steam's words come from `<Steam folder>/logs/console_log.txt`, its
    `GameAction [AppID <id>, ...] : LaunchApp ...` lines
    (`crates/asobia-provider-steam/src/client_log.rs`): `failed with
    AppError_5` is "not owned", `AppError_18` "not installed", `changed
    task to Completed` "started", `waiting for user response to ...`
    "asking". A log Steam started anew (a cold start) is read from its
    start. Words of another Steam version that do not match are not
    heard.
- **Launcher stubs.** If the program we started exits within 10 s and
  leaves no counted process in its tree, it handed over to something else
  (a service, a store client, a child that broke away from the job).
  Tracking switches to the game's folder for good (`SwitchedToInstallDir`,
  a notice), and the session goes back to `waiting_process`.
  - While anything at all lives in our tree, even an excluded program
    (`steam.exe` booting for the stub, which may take minutes), the
    hand-over is still going on and its clock does not run. Nothing bounds
    this wait while that program lives; the game's lock stays held, so no
    restore can run meanwhile.
  - Once the tree is really empty, the folders are watched for 60 s
    (`Timings::HANDOFF_WAIT`: an update check or a UAC prompt before an
    elevated game takes a while). If nothing shows up, the program simply
    exited (or crashed at once); it ran, so it gets its "after" snapshot,
    but the pipeline is not sure the game is gone: the report says
    `game_may_still_run` (`HandOverNotSeen` in the journal). The price: a
    program that exits within 10 s leaves its "after" snapshot a minute
    late.
  - A stub whose children stay in the tree is no hand-over: the tree
    already follows them.
- **Exit.** No game process for the whole grace period (3 to 5 s; a value
  outside is clamped). A game that comes back within it is the same
  session (`exiting -> running`). Exited is final.
- **Telling the exit sooner.** While the game runs, the tracker may wait on
  the game's processes instead of sleeping (`Tracker::wait`; on Windows a
  wait on the handles of the processes the last look counted, opened only
  when the pid still has the start time the look saw). A process that ends
  wakes it, and the next look comes at once, at most every 0.5 s
  (`MIN_LOOK_GAP`, so a game whose helpers come and go does not make it
  list processes all the time). During the grace period the looks come
  every 0.5 s (`Timings::exit_poll`). So the grace starts when the game
  ends, not up to 2 s later, and ends on time; the grace itself and the
  rules for stubs and restarts stay as they are (a wake is only a reason to
  look). Without save rules the end does not wait for files either (see
  "The stages"). Linux only sleeps for now (no `pidfd` wait yet). The
  measure: an exit is told about 4 s after it happened (the grace), plus
  the wait for the files (2 s quiet at least) when there is a copy to make.
- **Exits that are not sure.** A game that restarts itself with a gap
  longer than the grace period, or a hand-over slower than the waits
  above, looks exited: the "after" snapshot is taken, the session ends,
  and the launch lock is given back while the game may still run (or
  start). Every case the pipeline knows it cannot be sure of (the
  hand-over wait running out, `game_not_seen`, `tracking_lost`, a cancel
  while the game ran) says `game_may_still_run`; the restart gap does not,
  because it looks like a real exit. This is why a restore does not rely
  on the lock alone: it also refuses while any process runs from the
  game's folders (L8).

## Play time

- The session row is opened right before the step runs, so a launch whose
  session cannot be recorded does not start (`launch.session_store_failed`).
  It is closed when the game exits, when the launch fails after the step,
  or when the user cancels; the count is what was played.
- **Heartbeat.** Every 60 s the row gets `last_seen_at` and the count so
  far. A heartbeat that fails is a notice; the next one tries again. If
  Asobia dies, the next launch of the game (holding its lock) closes the
  row at its last heartbeat.
- **Only running time counts.** Each interval between two looks counts
  when the game ran at its start. Waiting for the game, the grace period
  and failed looks do not count.
- **Sleep and hibernation** (Playnite's rule, "an iteration longer than
  period + 30 s is dropped"): an interval counts only if both the
  monotonic and the wall clock moved by at most the poll period plus 30 s.
  Whether the monotonic clock runs during sleep differs between systems
  (Linux's stops); with both clocks checked, either kind of system drops
  the interval. The amount counted is the monotonic step, which a wall
  clock set by hand cannot stretch; a wall clock set back does not stop
  the count. The price: a wall clock moved forward by more than 30 s while
  the game runs costs that one interval. After a dropped interval the
  heartbeat is written at once.
- **What is shown** is `max(own, imported)`: Asobia's own count and the
  store's (Steam's `localconfig.vdf`), never the sum, because the store
  counted the same launches (`Playtime::shown_seconds`, in the core and in
  the store alike). The report carries both numbers.

## Keeping Steam quiet

The launcher never gets in the way of the game. While a game started by Asobia is in
the `running` play state, the daemon (`crates/asobia-daemon/src/quiet.rs`, system calls
in `asobia-platform`, `processes/quiet*.rs`) puts Steam's helper processes
(`steamwebhelper.exe` on Windows, `steamwebhelper` on Linux) into a quiet state. On
Windows that is the efficiency mode; Linux is described at the end of this section.

- **What changes, per helper (Windows):** EcoQoS (`ProcessPowerThrottling`, execution speed), the
  priority class to below normal and the memory priority to low. Each is read first and
  put back to exactly the old value; a priority that is already lower is left alone.
- **When:** at the first `running` game of a stretch; again every 60 s for helpers that
  appeared since (Steam restarts them); when no game is `running` any more, after 15 s
  (a quick relaunch keeps it quiet), everything is put back. Also put back at once when
  the setting is turned off and when the daemon stops. A launch thread that ends
  abnormally frees its slot like any launch, so the count drops and the same delay applies.
  If the daemon itself is killed it cannot put anything back; Steam starts new helpers
  with normal values anyway.
- **Whom:** processes with that exe name (case does not matter) of the same login
  session and user as the daemon, not elevated. A helper that cannot be opened is
  skipped for now, but one that is still alive stays held (and is put back later); an entry is
  dropped only when the pid is gone or has another start time. A helper is named by pid and
  start time, so a reused pid is never touched. On Windows, both the change
  and the restore recheck the process owner, login session and elevation
  before writing. If a check fails or the required information is unavailable,
  the daemon leaves the process alone.
- **Put back only what is still ours:** each value goes back only if it still holds what we
  set. A process that chose a new priority class, memory priority or efficiency mode during
  the game (Chromium does) keeps its own choice. A helper that fails to be put back and is
  still the same process is tried again about every 60 s and at shutdown.
- **Tests** use `NoQuiet` in place of the real Steam integration. Windows
  platform tests use their own child process. An ordinary child exercises
  the change and restore. An elevated child must be excluded from discovery
  and refuse both operations without changing its settings.
- **What it never does:** trim working sets, suspend, end or change any other process,
  start Steam, or touch Steam's files. On systems other than Windows and Linux it does
  nothing.
- **Failures** are logged once and ignored; a launch is never delayed or failed by this
  (it runs on its own thread and reads only a counter of running games).
- **The setting** `play.quiet_steam` (bool, default `true`; `docs/spec/ipc.md`).

### Linux

Measured in WSL2 (Debian 13, kernel 6.6, an unprivileged user, `RLIMIT_NICE` = 0), not on
a desktop or a Steam Deck. The aim is the same as on Windows: put back exactly what was
there, without root.

| Mechanism | Applied | Undone without root | Effect measured (two busy threads on one CPU) |
|---|---|---|---|
| `nice` +10 on a thread | yes | **no** (`EACCES`, even back to 3) | share 50% -> 8% |
| `SCHED_IDLE` on a thread | yes | **no** (`EPERM`; the kernel asks `can_nice(nice)` against the thread's own `RLIMIT_NICE`) | 50% -> 0.2% |
| `SCHED_BATCH` and back | yes | yes | none (about 46%, as without it) |
| `ioprio_set` idle class and back to best-effort or none | yes | **yes**, to the exact old value, per thread (other threads stay as they were) | not measurable here: it matters only with an I/O scheduler that reads classes (BFQ, mq-deadline) |
| cgroup v2 `cpu.weight` / `cpu.idle` | a user-owned subtree exists (`user@<uid>.service`, `cpu` delegated), and it takes the writes | needs a process to be moved into it: **denied** here (the writer needs write access to the common ancestor of both cgroups, and our shell lives outside) | not tried |
| `/proc/<pid>/autogroup` nice | the file does not exist in this kernel | n/a | n/a (and it would change a whole session, not one process) |

What is done (`processes/quiet_linux.rs`): both settings belong to a thread, so every
thread in `/proc/<pid>/task` is read and changed on its own, and the old values are kept
per thread.

- **I/O:** a thread in the "none" or best-effort class goes to the idle class and back to
  its exact old value. Real-time and already-idle threads are left alone.
- **CPU:** only where the way back is open. A thread whose nice value and own
  `RLIMIT_NICE` satisfy `20 - nice <= limit` (read from `/proc/<pid>/limits`) goes to
  `SCHED_IDLE` and back to `SCHED_OTHER`. With the usual limit of 0 no thread qualifies, so
  only the I/O class changes. `nice` is never used: it cannot be undone.
- **Put back:** a thread is touched only if `/proc/<pid>/task/<tid>` still exists (thread ids
  are reused by other processes) and its value is still the one we set (idle class, `SCHED_IDLE`).
- **New threads:** a thread born from a quiet one is born quiet. When putting back, a
  thread that was not seen before and is idle gets the main thread's old values.
- **Whom:** `comm` equals `steamwebhelper` (the kernel cuts names to 15 bytes) and the
  same user. A helper is named by pid and start time like on Windows.

Not verified: a real Steam or Steam Deck (their `RLIMIT_NICE`, I/O scheduler and the
cgroup Steam lives in), the CPU branch with a limit of 20 (the test machine has 0, so only
the rule itself is tested), and any effect of the idle I/O class under load. Not done:
cgroups (moving Steam's processes between cgroups also changes how systemd counts them,
and the move is allowed only inside a delegated subtree).

## Cancelling

A `CancelFlag` the caller sets from anywhere. What it does depends on
where the launch is:

| Where | What happens | Final state |
|---|---|---|
| before the step ran | nothing starts; a "before" snapshot already taken stays | `cancelled` |
| `waiting_process`, `running`, `exiting` | the game is not touched; the session is closed with the play time so far; no "after" snapshot; the report says the game may still run | `cancelled` |
| `finalizing` | the game has exited: the wait for the files is cut short and the "after" snapshot is taken (`CancelAfterExit` in the journal) | `finished` |

The command line has no cancel request yet: Ctrl+C ends the `asobia`
process, and the next launch closes the session at its last heartbeat. The
daemon's `jobs.cancel` sets the flag of a `game.launch` job.

## Error codes

A launch that ends in `failed` carries one of these. The codes are in the
3xxx range of the protocol (`docs/spec/ipc.md`; 3015 to 3017 are the
daemon's own refusals, so the pipeline's newest is 3019). A test checks
this table against the code.

| Code | Key | When | Started? |
|---|---|---|---|
| 3001 | `launch.already_running` | the game runs already, or another launch of it holds its lock | no |
| 3002 | `launch.no_plan` | the provider gave no plan (its error is the cause: `provider.not_launchable`, `provider.store_not_found`) | no |
| 3003 | `launch.unsupported_plan` | the plan is not one this version runs | no |
| 3004 | `launch.preflight_failed` | the lock or the process list could not be checked | no |
| 3005 | `launch.unknown_save_paths` | no save rules, and no request to launch without a snapshot | no |
| 3006 | `launch.pre_snapshot_incomplete` | the "before" snapshot would be, or is, incomplete (a written one is kept and named) | no |
| 3007 | `launch.pre_snapshot_failed` | the "before" snapshot failed (a full disk, an unfinished restore of the game, a vault busy for 2 minutes) | no |
| 3008 | `launch.session_store_failed` | the session row could not be opened, or stale ones closed | no |
| 3009 | `launch.spawn_failed` | the step could not start | no |
| 3010 | `launch.needs_elevation` | the program asks for administrator rights | no |
| 3011 | `launch.game_not_seen` | the store client never brought the game up (`client_started`: it said it started it) | maybe |
| 3012 | `launch.tracking_lost` | looking at processes kept failing; the game may still run | yes |
| 3013 | `launch.post_snapshot_failed` | the "after" snapshot failed (also: the vault stayed busy for 2 minutes); the "before" one and the game's files are intact | yes |
| 3014 | `launch.plan_invalid` | the plan names a path that cannot be used (see "Checking the paths of a plan") | no |
| 3018 | `launch.store_refused` | the store client said it will not start the game (`reason`: not owned by the signed-in account, not installed, other) | no |
| 3019 | `launch.plan_changed` | what the plan gate admitted no longer holds right before the start (`PlanGate::still_holds`: Epic's manifest read again names another command or folder); `what` | no |

Messages from ports never hold a path; adapters keep them out (the save
engine, the store and the process layer already do).

## The command line

`asobia launch add <game> --exe <file> ...` remembers how a game added by
hand starts; `asobia launch <game>` runs the pipeline and waits for the
game to exit (`docs/cli.md`). The end-to-end test
(`crates/asobia-cli/tests/launch_cli.rs`) runs the real binary on the
real file system with a stub game (a copy of the test binary in its own
folder): add the game, launch, check the `pre_launch` and `post_exit`
snapshots and the session row, break the save, restore, undo, launch
again (a plain `pre_launch`, since the files are what the undo put back),
edit the save by hand and launch (an `external_change`).

## Not done yet

- **Steam from the command line.** The Steam provider gives its plan, and
  the pipeline and the process adapter run `ClientCommand` plans, but the
  command line has no real host to scan Steam with (only `os` and `stat`),
  so `asobia launch` takes games added by hand only. The daemon launches
  Steam games (`game.launch`). Never tested against a real Steam (on
  purpose: tests start no store client).
- **Save rules of Steam games.** Neither Steam's cloud data nor the
  ludusavi manifest feeds rules yet, so a Steam game launches only without
  a copy (the window asks first).
- **Elevated games** are not matched by exe name when their image path is
  hidden (`or_by_name_when_hidden` is not fed yet).
- **A game started again during `finalizing`** (after the grace) is not
  noticed; the "after" snapshot may then catch files mid-write and say so.
  The guard will treat it as a new session. A restore is safe either way:
  it refuses while the game's processes run.
- **A busy vault does not say who holds it**, so the notice cannot name
  the command.
- **Environment changes** (`EnvCompose`) and mod layers.
- **Cancel from the command line** (a signal handler; the daemon has `jobs.cancel`).
- **The guard** (launches outside Asobia) and the daemon's start-up
  closing of open sessions of all games.
- **Snapshot rows in the database:** the command line writes snapshots to
  the vault only; the store's sync adds their rows (`docs/spec/store.md`).
