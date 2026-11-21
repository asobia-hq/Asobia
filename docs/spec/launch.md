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
and play time in the database: `docs/spec/store.md`. The architecture plan
is section 8 of `.private/plans/01-architecture.md` (not public).

## The pieces

The pipeline depends on no store, platform or provider crate. It works
through ports (traits), and the caller wires them to the real world:

| Port | What it answers | Adapter today (`asobia-cli/src/launch_cmd/`) |
|---|---|---|
| `Clock` | monotonic time, wall time, sleeping | `Instant`, the system clock, `thread::sleep` |
| `Processes`, `Tracker` | is the game running already; run the step; one look at the game's processes | `asobia-platform::processes` (`TrackedTree`, `ProcessPoller`, `InstallDirMatcher`) |
| `Saves` | compare with the last state; take a snapshot; a fingerprint of the files | `asobia-saves` (`scan`, `capture_scan`, `compare_with_snapshot`, `fingerprint`) |
| `Sessions` | the game's launch lock; session rows; play time totals | a lock file in the data folder and `asobia-store` |
| `Events` | where events go | lines on standard output |
| provider and host | the `LaunchPlan` | `asobia-provider-manual`, a host with `os` and `stat` only |

The daemon will bring its own adapters (events to the window, the full
host); the pipeline stays the same. The tests drive it with fakes and a
fake clock that moves only when the pipeline sleeps.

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
| `saves_post` | wait until the save files stop changing; take the "after" snapshot | `finalizing` |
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
| `waiting_process` | `finalizing` | a program we started left nothing to follow within the wait for a hand-over |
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
| Steam | `ClientCommand`: `<Steam folder>/steam.exe -silent steam://rungameid/<id>` (`steam.sh` on Linux) | `InstallDir`: the copy's install folder |
| manual | `Spawn`: the user's program, arguments and working folder | `ProcessTree`, with the game's folder as the fallback |

v0.1 runs exactly one step. A plan with no step, more than one, a step or
tracking kind this build does not know (`Unknown`, from a newer plugin), a
`ClientCommand` with `ProcessTree` (a store client's own tree is never the
game) or `InstallDir` with no folder is refused before anything happens
(`launch.unsupported_plan`). Later steps (`OpenUri`, `ActivateApp`,
`BrokeredTool`) have room in the enum but are not built.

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
| L4 | **A failure never loses saves and never leaves half a snapshot.** A failed snapshot writes nothing (the vault writes the manifest last); a failure in any stage leaves the "before" snapshot in place and the game's files as the game left them, closes the session row it opened, gives the launch lock back, and says what failed. | `l4_a_failed_after_snapshot_keeps_the_session_and_the_before_snapshot`, `l4_a_failed_start_leaves_the_before_snapshot_and_a_closed_session`, `l4_a_session_that_cannot_be_recorded_starts_nothing`; every test checks the lock, the rows and the snapshots (`Outcome::check_always`) |
| L5 | **A failed look is not an exit.** When looking at the processes fails, that look is skipped: it neither runs the grace period nor counts as play. After 5 minutes of failed looks the pipeline gives up (`launch.tracking_lost`) and takes no "after" snapshot, because the game may still be writing. | `a_poll_that_fails_is_not_an_exit`, `tracking_that_never_comes_back_gives_up_without_an_after_snapshot`; `presence::tests::failed_looks_do_not_run_the_grace` |
| L6 | **Cancelling is honest.** It never ends the game. Before the step runs, nothing starts. While the game may run, the pipeline stops following it, closes the session with the play time so far, takes no "after" snapshot and says the game may still run. After the exit it only cuts the wait for the files short; the "after" snapshot is taken. | `tests/cancel.rs` |
| L7 | **Sleep is not play.** See "Play time". | `sleep_and_hibernation_are_not_play_time`, `playtime::tests::*` |
| L8 | **One launch of a game at a time, and no restore during it.** The launch lock is held from the first check to the end. A game already running (a process in its folders) or locked by another launch is refused before any snapshot. Only with the lock held are open session rows of the game closed as stale. The command line's `saves restore` and `saves undo` hold the same lock, so a restore never runs while a launch follows the game, and no launch starts in the middle of a restore. | `a_running_game_is_not_launched_again`, `a_game_another_launch_holds_is_not_launched`, `sessions_a_dead_launch_left_open_are_closed_first`; end to end `a_game_whose_launch_is_held_is_not_launched_again` (also the refused restore) |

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

- **Process tree** (`ProcessTree`, a program we started): the game runs
  while its tree holds a process that is not excluded, or a process runs
  from its folder outside the tree.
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
- **Launcher stubs.** If the program we started exits within 10 s and
  leaves nothing in its tree, it handed over to a program outside the
  tree (a service, a store client, a child that broke away from the job).
  Tracking switches to the game's folder for good (`SwitchedToInstallDir`,
  a notice), and the session goes back to `waiting_process`. A hand-over
  shows up within seconds, so the wait is 10 s, not the plan's start
  timeout. If nothing shows up, the program simply exited (or crashed at
  once); it ran, so it gets its "after" snapshot. A stub whose children
  stay in the tree is no hand-over: the tree already follows them.
- **Exit.** No game process for the whole grace period (3 to 5 s; a value
  outside is clamped). A game that comes back within it is the same
  session (`exiting -> running`). Exited is final.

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

## Cancelling

A `CancelFlag` the caller sets from anywhere. What it does depends on
where the launch is:

| Where | What happens | Final state |
|---|---|---|
| before the step ran | nothing starts; a "before" snapshot already taken stays | `cancelled` |
| `waiting_process`, `running`, `exiting` | the game is not touched; the session is closed with the play time so far; no "after" snapshot; the report says the game may still run | `cancelled` |
| `finalizing` | the game has exited: the wait for the files is cut short and the "after" snapshot is taken (`CancelAfterExit` in the journal) | `finished` |

The command line has no cancel request yet: Ctrl+C ends the `asobia`
process, and the next launch closes the session at its last heartbeat.

## Error codes

A launch that ends in `failed` carries one of these. The codes are in the
3xxx range of the protocol (`docs/spec/ipc.md`). A test checks this table
against the code.

| Code | Key | When | Started? |
|---|---|---|---|
| 3001 | `launch.already_running` | the game runs already, or another launch of it holds its lock | no |
| 3002 | `launch.no_plan` | the provider gave no plan (its error is the cause: `provider.not_launchable`, `provider.store_not_found`) | no |
| 3003 | `launch.unsupported_plan` | the plan is not one this version runs | no |
| 3004 | `launch.preflight_failed` | the lock or the process list could not be checked | no |
| 3005 | `launch.unknown_save_paths` | no save rules, and no request to launch without a snapshot | no |
| 3006 | `launch.pre_snapshot_incomplete` | the "before" snapshot would be, or is, incomplete (a written one is kept and named) | no |
| 3007 | `launch.pre_snapshot_failed` | the "before" snapshot failed (a full disk, an unfinished restore of the game) | no |
| 3008 | `launch.session_store_failed` | the session row could not be opened, or stale ones closed | no |
| 3009 | `launch.spawn_failed` | the step could not start | no |
| 3010 | `launch.needs_elevation` | the program asks for administrator rights | no |
| 3011 | `launch.game_not_seen` | the store client never brought the game up | maybe |
| 3012 | `launch.tracking_lost` | looking at processes kept failing; the game may still run | yes |
| 3013 | `launch.post_snapshot_failed` | the "after" snapshot failed; the "before" one and the game's files are intact | yes |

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
  so `asobia launch` takes games added by hand only. Never tested against
  a real Steam (on purpose: tests start no store client).
- **Elevated games** are not matched by exe name when their image path is
  hidden (`or_by_name_when_hidden` is not fed yet).
- **A game started again during `finalizing`** (after the grace) is not
  noticed; the "after" snapshot may then catch files mid-write and say so.
  The guard will treat it as a new session.
- **Environment changes** (`EnvCompose`) and mod layers.
- **Cancel from the command line** (needs the daemon or a signal handler).
- **The guard** (launches outside Asobia) and the daemon's start-up
  closing of open sessions of all games.
- **Snapshot rows in the database:** the command line writes snapshots to
  the vault only; the store's sync adds their rows (`docs/spec/store.md`).
