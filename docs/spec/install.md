# Asobia's own downloads

Asobia downloads, updates, repairs and removes the games of every store but
Steam itself, through an **install engine**, never through the store's own
launcher (the author, 11.12.2026: "installing through Asobia is the path for
Epic"). Steam stays special: its DRM needs its client, so `game.install` of a
Steam game still opens Steam's own dialog.

This step has the queue, the contract of an engine, the protocol and the
window, and a **fake engine** for tests and the window's fake daemon. No
real engine is wired: a normal daemon has none, so Epic games keep
`install_block: later` (`ipc.md`, "Installing") until the first real one
(legendary, run as a program of its own) comes.

Code: `crates/asobia-install` (the queue, the engine contract, the scheduler,
the fake engine; no OS, no protocol, no store), `crates/asobia-daemon/src/install/`
(the methods, the copy of the saves, the queue's file, the watch of launches),
`crates/asobia-rpc/src/methods/installs.rs` (the wire types). The window:
`client/src/install_link.rs`, `client/qml/parts/Downloads.qml`,
`client/qml/parts/DownloadBar.qml`. Protocol: `ipc.md`, 1.15, feature
`installs`.

```text
game.install {game} -> a Steam copy? Steam's own dialog, {}
                    -> a copy that is not installed, of a store an engine serves: a job, {job}
game.update / game.repair / game.uninstall -> only the engine that installed the game
scheduler: one job per disk at a time; nothing while a game runs
job thread: (uninstall) the copy of the saves, the game's launch lock held -> the engine
news: install.changed (the whole job), library.changed when a job ended done
installs.json in the data folder: the active jobs and who installed which game
```

## Jobs

A job is one verb on one game: `install`, `update`, `repair` (check the files
and fetch what is broken) or `uninstall`. Its states:

| State | Meaning |
|---|---|
| `queued` | waits for its turn (another job runs on its disk) |
| `running` | runs; `stage` is `saves` (the copy before an uninstall), then `work` |
| `paused` | the user paused it; it waits for the user |
| `held` | a game runs; it goes on by itself once no game runs |
| `done`, `failed`, `cancelled` | over; nothing changes it again |

`installs.list` gives the active jobs and the last 8 that ended, in the order
they came. `install.changed` carries the whole job at every change, the
progress at most 4 times a second (and once more before a long wait, so the
last bytes are never held back). `rate_bps` is measured over the last second,
`eta_s` from it; both only while the job runs.

## Invariants

The queue is plain data with every rule in one place (`queue.rs`); each rule
has its own test and a property test checks them together under random calls
(`queue/tests.rs`). The scheduler's tests run them on threads with the fake
engine (`scheduler/tests.rs`), the daemon's over the protocol
(`crates/asobia-daemon/tests/installs.rs`).

- **Q1** At most one job per game is active. Pressing Download twice is one
  download (the second call answers the same job); a job of another verb is
  `install.game_busy` (`params.job`).
- **Q2** At most one job runs per disk (`JOBS_PER_DISK`). A job asked to stop
  still counts until its engine returns.
- **Q3** Nothing starts while a game runs, and every running job is asked to
  stop: all are `held`, and go on by themselves once no game runs (goal 5: the
  launcher never matters more than the game). A job the user paused stays
  paused.
- **Q4** An update, a repair or an uninstall goes only to the engine that
  installed the game (its **owner**). A game its store's own launcher
  installed, or that another engine installed, is `install.not_ours`: Asobia
  does not touch it. An install of a game another engine owns is refused too.
- **Q5** A finished install records its engine as the owner; a finished
  uninstall forgets it. A failed or cancelled job changes no owner.
- **Q6** After a restart a job that ran or waited goes on from the bytes it had
  (`Work::resume_from`), a paused one stays paused, a finished one is gone.
- **Q7** Jobs of one disk start in the order they came.

## Owners (`installed_by`)

Who installed a game is kept per installation, in `installs.json` of the
daemon's data folder, next to the active jobs (`asobia_install::Saved`,
version 1). It is not in the store's base on purpose: the base is an index
that may be deleted and built again (`store.md`), and who owns an installation
must survive that. The file is written whole after every change (a draft,
synced, renamed over). A file that cannot be read is put aside as
`installs.json.bad`, never deleted; one that can be neither read nor put aside
is not written over during that run, so its owners stay for the next start.

`GameSummary.installed_by` names the engine (`ipc.md`); the window offers
"Check files" and "Delete from disk" only for such a game.

**Accounts (planned with the first real engine).** One legendary
configuration folder per Epic account (`LEGENDARY_CONFIG_PATH` under the data
folder, an opaque account id, never the store's own id), all accounts signed
in at once. An installation then also records the account that installed it,
and the game is updated and started through that account. Not in this step:
copies are still `account: None`.

## Engines

An engine (`asobia_install::InstallEngine`) has a stable id (the owner's
name), the providers it serves, a disk per game, and `run(work, control)`,
which does the work on the scheduler's thread until it finished, was asked to
stop or failed. It reports bytes through `Control::progress` and asks
`Control::stop` between steps, at least about once a second. What it
downloaded stays when it stops: cancelling keeps the files for the next try.

A failure is a machine key and whether a retry may help: `install.no_space`,
`install.cannot_write`, `install.unreachable` (retryable), `install.failed`
(retryable), each with an error code of its own (`ipc.md`, 16xx). A key the
protocol does not know becomes `install.failed`.

The daemon asks its engines in order; the first that can do the verb for the
game takes it. A provider an engine serves gets Download for its games that
are not installed (`not_installed`), also while its launcher is not on the
computer. Files that may be there (a drive not plugged in: `folder_missing`;
a download that did not finish: `unfinished`) keep their block: never a fresh
download over them.

**The fake engine** (`asobia_install::FakeEngine`) downloads nothing: it counts
bytes in steps with a tick between them, can be held before a step, told to
fail at one, or told what to do when a run finished. The daemon's tests and
the window's fake daemon (`client/src/fake_install.rs`) use it.

## Uninstalling

`game.uninstall {game, pre_snapshot?}` first checks what answers at once: the
game is in the library, an engine of Asobia owns it, it does not run
(`saves.game_running`), and its saves can be copied (`saves.unknown_paths`
unless `pre_snapshot` is `skip` or the user said the game keeps no saves).
Then a job:

1. `stage: saves`: a copy of the saves by the rules of a launch's copy before
   (`launch.md`, L1), labelled "before uninstall" in the vault. The game's
   launch lock is held from here until the files are gone, so nobody starts the
   game meanwhile. A copy that fails, or misses files while `required`, ends
   the job `failed` with the copy's error, and **the files stay**. No save file
   anywhere is no error (nothing to keep).
2. `stage: work`: the engine removes the files.

The window asks before it calls (`Delete “X” from the disk?`) and says what
happens to the saves: a copy first; none when nobody knows where they are (it
then sends `pre_snapshot: skip`, because the user said yes to exactly that);
none needed for a game that keeps no saves.

## The window

- **Download** of a game a store's engine serves queues a job; the snackbar
  says "“X” is in the downloads". Pressed again while the job is on its way,
  it opens the downloads list instead.
- **The card** says what happens under its title ("Downloading · 34%", "In the
  queue", "Paused", "Paused while you play", "Copying the saves first") and
  shows a thin bar on its cover.
- **The game page** shows the job where Play is: what happens, the bar, "1.2 GB
  of 3.4 GB · 18 MB/s · 12 min left", a pause (or go on) and a cancel button.
- **The downloads button** sits at the bottom trailing corner while any job is
  on its way ("Downloading · 34%" for one, "Downloads · 3" for more). It opens
  a compact list with one row per job and the same two buttons; Esc closes it
  and gives the focus back to the button. It goes when the queue is empty.
- **The end** of a job is told once in the snackbar: downloaded, up to date,
  files in order, off the disk, stopped (what's downloaded stays), or why it
  did not work, in the window's words (`Format.installError`).
- **The card menu** of a game Asobia installed has "Check files" and "Delete
  from disk".

Every string is in the nine translations (drafts but English and Russian).
The smoke test walks it against the fake daemon (`client/qml/SmokeInstalls.qml`):
queue, card, list, Esc, pause and go on from the page, done, a failed check of
files, the question before a deletion and the copy of the saves first, a
cancelled download.

## Not yet

- A real engine (legendary as a program of its own, step 10 of the plan), the
  sign-in, the accounts.
- The library learning of a finished install or uninstall by itself: the real
  engine's own files join the library's change stamp then. With the fake
  engine the window's fake daemon marks the game itself.
- The folder dialog before a download ("needs 45 GB, D has 120 GB free"),
  forbidden folders, Windows components a game needs, `update_available`.
- The network switch (D11): no job while it is off, with its own words.
- More than one job per disk as a setting.
