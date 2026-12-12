# Asobia's own downloads

Asobia downloads, updates, repairs and removes the games of every store but
Steam itself, through an **install engine**, never through the store's own
launcher (the author, 11.12.2026: "installing through Asobia is the path for
Epic"). Steam stays special: its DRM needs its client, so `game.install` of a
Steam game still opens Steam's own dialog.

The queue, the contract of an engine, the protocol and the window are here,
with a **fake engine** for tests and the window's fake daemon. The first real
engine is **legendary**, run as a program of its own (`legendary.md`, protocol
1.17): on Windows x64 Epic games say `install_block: sign_in` until an Epic
account is signed in in the settings, then they get Download.

Code: `crates/asobia-install` (the queue, the engine contract, the scheduler,
the fake engine; no OS, no protocol, no store), `crates/asobia-daemon/src/install/`
(the methods, the copy of the saves, the queue's file, the watch of launches),
`crates/asobia-rpc/src/methods/installs.rs` (the wire types). The window:
`client/src/install_link.rs`, `client/qml/parts/Downloads.qml`,
`client/qml/parts/InstallDialog.qml`, kit `ProgressLine` and `PlayPill`. Protocol: `ipc.md`, 1.16, feature
`installs`.

```text
game.install {game} -> a Steam copy? Steam's own dialog, {}
                    -> a game an engine of Asobia installed and still has: library.not_installable
                    -> a copy that is not installed, of a store an engine serves: a job, {job}
game.update / game.repair / game.uninstall -> only the engine that installed the game
scheduler: one job per disk at a time; nothing while a game runs
job thread: the game's launch lock (update, repair, uninstall) and no program running from
            its folder, first the copy of the saves before an uninstall -> the engine, the
            lock held until it returned
game.launch of a game with an update, a repair or an uninstall on its way: install.game_busy;
            of one such a job left unfinished: install.files_unfinished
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
  paused. A launch holds them at once (the launch asks the queue before it
  takes its slot), not when the watch looks next. The one job not asked to
  stop is an uninstall whose files already go (Q8). A job that goes on by
  itself (queued, running or held) keeps the daemon running with no window,
  so a job held for a game is never left in the file when the game ends. The
  launch holds jobs only while the watch runs (the watch lets them go on): a
  daemon whose watch could not start never holds them.
- **Q4** An update, a repair or an uninstall goes only to the engine that
  installed the game (its **owner**). A game its store's own launcher
  installed, or that another engine installed, is `install.not_ours`: Asobia
  does not touch it. An install of a game another engine owns is refused too.
- **Q5** A finished install records its engine as the owner; a finished
  uninstall forgets it. A failed or cancelled job changes no owner, but an
  uninstall whose engine let the game go all the same (`install.files_left`:
  the engine forgot it, files stayed) forgets it too (`Failure::gone`).
- **Q6** After a restart a job that ran or waited goes on from the bytes it had
  (`Work::resume_from`), a paused one stays paused, a finished one is gone.
- **Q7** Jobs of one disk start in the order they came.
- **Q8** Once an uninstall's files began to go (its engine started:
  `files_going`, kept in the file before the engine starts), it is neither
  paused nor cancelled (`install.files_going`) nor held for a game: "it stays on
  the disk" would be false, and half a game must not wait for anything. After a
  restart it goes on deleting, without a new copy of the saves (a copy of a
  half-deleted folder would pass for the newest one), also while a game runs,
  and first on its disk. A daemon that stops does not ask it to stop: it waits
  for it as long as it may.
- **Q9** A game whose files an update, a repair or an uninstall began to
  change (its engine started) is **unfinished** until an update, a repair, an
  install or an uninstall of it finishes (or its engine let it go, below): a
  cancelled update leaves half of it on the disk. Its launch is
  `install.files_unfinished`; the window's end of such a job says to check the
  files first, only when the job says the game is marked
  (`InstallJob.files_unfinished`: a cancel that crosses a failure which
  touched nothing ends `cancelled` with no mark, and the window does not guess
  from the state and the verb). Kept in the file (`unfinished`). A run whose
  engine failed before it touched any file (`Failure::untouched`: the network
  switch off, no sign-in, its program missing, nothing to work on, an account
  held, any failure before the engine showed a sign of work) takes back the
  mark it set, so an update that fails at once leaves the game playable; a
  mark an earlier job set stays, and so does one after any other failure or a
  stop (the engine cannot tell what it changed). After a restart mid-run the
  mark stays.

Beside the queue, two rules keep a game off files that change:

- **A launch** of a game with an update, a repair or an uninstall on its way,
  in any state (queued, running, paused, held: its files may be half done), is
  `install.game_busy` with the job (`params.job`). A download of a game is no
  reason: the game has no installed copy of that store.
- **A job that changes an installed game's files** (an update, a repair, an
  uninstall) holds the game's launch lock while its engine runs, so no other
  program (the CLI) starts it either. A lock that is taken ends the job
  `saves.game_busy` (retryable) or `saves.game_running`.

An engine that returns "stopped" when nobody asked it to stop ends its job
`install.failed` (retryable): queued again it would start again at once, and
again.

Jobs of the last run whose engine is not there this run (turned off, or no
engine at all) fail at the start (`install.failed`): they would wait "in the
queue" for ever and keep the daemon from stopping.

## Owners (`installed_by`)

Who installed a game is kept per installation, in `installs.json` of the
daemon's data folder, next to the active jobs (`asobia_install::Saved`,
version 1). It is not in the store's base on purpose: the base is an index
that may be deleted and built again (`store.md`), and who owns an installation
must survive that. The file is written whole after every change (a draft,
synced, renamed over). A file that cannot be read is put aside as
`installs.json.bad` (then `.bad.2` and on: one put aside earlier is never
written over), never deleted. One that can be neither read nor put aside, and
one a newer Asobia wrote (after going back to an older version), is not written
over during that run, so its owners stay for the next start; the daemon then
takes no new job (`install.queue_unavailable`), since the owner of what it
installed could not be kept. A file read back is checked again by the queue's
rules: a job the owner rule (Q4) would refuse is left out.

`GameSummary.installed_by` names the engine (`ipc.md`); the window offers
"Check files" and "Delete from disk" only for such a game.

**Accounts.** One legendary configuration folder per Epic account
(`LEGENDARY_CONFIG_PATH` under the data folder, an opaque account id, never
the store's own id), all accounts signed in at once (`legendary.md`). Which
account installed a game is legendary's own list in that account's folder
(`installed.json`): the game is updated, repaired and removed through that
account. Copies are still `account: None`.

## Engines

An engine (`asobia_install::InstallEngine`) has a stable id (the owner's
name), the providers it serves, a disk per game, the folder of a game it
installed (`folder`: legendary's `install_path`; see "The folder of a game an
engine installed"), and `run(work, control)`,
which does the work on the scheduler's thread until it finished, was asked to
stop or failed. It reports bytes through `Control::progress` and asks
`Control::stop` between steps, at least about once a second. What it
downloaded stays when it stops: cancelling keeps the files for the next try.

A failure is a machine key and whether a retry may help: `install.no_space`,
`install.cannot_write`, `install.unreachable` (retryable), `install.failed`
(retryable), (1.17) `install.signed_out`, `install.not_owned`,
`install.network_off` (retryable), `install.files_left` (the engine forgot the
game: `gone`, with the folder files stayed in, which the window names),
`install.not_installed` (an update or a repair of a game the engine no longer
has), each with an error code of its own (`ipc.md`, 16xx). A key the protocol
does not know becomes `install.failed`. A failure may say the engine touched
no file of the game (`untouched`, Q9). An uninstall of a game the engine no
longer has (every list of it read: a run whose end the daemon never heard,
before a restart) finished: nothing is left to delete.

An engine may also name the stores it would serve once an account of theirs
is signed in (`InstallEngine::stores_after_sign_in`): their games that are not
installed say `install_block: sign_in`. When accounts change, the daemon
works out which stores get Download again and sends `library.changed`.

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

## The folder of a game an engine installed

The store's own files do not know a game an engine of Asobia installed (Epic's
launcher does not list what legendary installed), so the engine says where it
is (`InstallEngine::folder`; legendary: `install_path` in the owner account's
`installed.json`). The daemon takes it when it is a local absolute folder that
is not a root (`trust.rs`), and then:

- it is the game's `<base>` for every copy of its saves (before an uninstall,
  on request, a restore);
- it is the folder no program may run from when an uninstall is asked for, when
  the uninstall's job starts, and when an update's or a repair's job starts
  (`saves.game_running`);
- its drive is the job's disk (Q2).

An engine that does not say (or names a folder that fails the checks): the
store's own folder if it has one, else nothing that needs the folder goes on
(`saves.game_busy`): never "no saves" or "nothing runs" by default. The
engine's folder is `<base>` even when the store's files have no copy of the
game; with no folder, a `<base>` or `<root>` rule of the game is a gap ("cannot
be found right now": the copy is incomplete and asks "without a copy?"), never
"not on this computer", which would let a copy without them pass for complete.
With the engine's folder known, a `<root>` the store's files do not give stays
"not on this computer", as for the same game installed by the store's own
launcher (Epic has no `<root>`: a `<root>` rule of an Epic game would else
make every copy incomplete for ever, and a required copy before an uninstall
fail every time).

**The last folder** the engine named is kept with the game's owner
(`Installation::folder` in `installs.json`: personal, never in a log): the
scheduler asks the engine before every job and after a finished install,
update or repair, and keeps the old one while the engine names none.

**An engine that forgot the game** (`InstallEngine::forgot`: it can tell for
sure that it keeps nothing of it any more, every list it keeps read; a run
whose end the daemon never heard, before a restart) changes no file when it
runs. A job of such a game (an uninstall whose files already went, an update,
a repair, also an uninstall still queued) takes the game's launch lock, but
asks neither for the engine's folder (gone with the game) nor for a copy of
the saves (nothing is deleted): the engine runs and says how it ends (an
uninstall finished, the owner goes; an update or a repair
`install.not_installed`). Before, such a job ended `saves.game_busy` and the
owner stayed for ever. An uninstall of such a game whose last folder is still
there (a local absolute folder, not a root, anything at its path) does not
say "removed": the engine had nothing to delete, so its files and any saves
in it stayed. The job ends `install.files_left` naming that folder (as when
the engine itself leaves files), the owner goes, and Asobia deletes nothing
itself. "Cannot tell" (a list that cannot be read) is "keeps
it": the folder rule above stays. Not done yet: a game whose stale owner has
no job on its way still answers `saves.game_busy` to every saves request
until it is downloaded again (forgetting an owner outside a job is the
author's call).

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
   anywhere is no error (nothing to keep). Paused or cancelled here, the engine
   never starts.
2. `stage: work`: the engine removes the files. From here on the job runs to
   its end (Q8).

The window asks before it calls (`Delete “X” from the disk?`) and says what
happens to the saves, sending the copy that matches what it said: a copy first
(`required`); the ones that can be copied when some can't (`partial`,
`needs_confirm`: `allow_incomplete`); none when nobody knows where they are or
the game keeps none (`unknown_paths`, `off`, `online`: `skip`, because the user
said yes to exactly that). After a deletion stopped at the copy of the saves,
the snackbar says so, and the next "Delete from disk" of that game asks to go
without a copy ("Delete without a copy", `skip`).

## The window

- **Download** of a game a store's engine serves queues a job; the snackbar
  says "“X” is in the downloads". Pressed again while the job is on its way,
  it opens the downloads pane instead.
- **A game Asobia cannot start yet** (legendary installed it; the launch
  through legendary is not built): the listing says `installed` with
  `install_block: start_later`. Play is off on the page with the line "I
  downloaded this game, but I can't start it myself yet. That's coming soon.",
  Play pressed anywhere says so, and the end of its download says "“X” is
  downloaded. I can't start it myself yet: that's coming soon." (the job's
  `start_later`), never "Have fun".
- **The card** says what happens under its title ("Downloading · 34%", "Waiting
  my turn", "Paused", "Paused while you play", "Copying the saves first") and
  shows a thin line along its cover's bottom edge over a soft shade. Lit, its
  quick button stands above the line as the job's pause (or resume), with a
  ring of the same progress around it. A download or a check of the files that
  did not work keeps "Didn't work", the line in the error colour where it
  stopped and Try again on the button, while it is the game's newest job in
  `installs.list` and not dismissed. A job that ends done runs its line to the
  end and fades. A game that is not on the disk says "Not on disk"; the library
  has an "On disk" chip.
- **The game page**'s Play becomes the job itself (kit `PlayPill`): what
  happens and how far, filled inside; pressed it opens the downloads pane.
  Beside it a pause (or resume) and a stop; under it "1.2 GB of 3.4 GB · 18 MB/s
  · about 12 min" (no time for the first seconds, with no size yet the bytes so
  far), after a failure why. Pressed, pause and stop wait (off) until the job's
  state moves; an uninstall whose files go has none. The top bar repeats the
  pill and the pause. A `more_vert` button opens the card's menu.
- **Play** of a game with an update, a check or a deletion on its way says why
  it waits and opens the downloads pane, wherever it is pressed (page, its top
  bar, Enter, the card, Ctrl+Enter, the rail's Continue).
- **Downloads in the rail** stands above the theme and the settings while a job
  is on its way or an end is not seen yet: a ring of the progress of all jobs by
  bytes, a count from two jobs on, "!" for a failure not seen, "done" when all
  is done and not seen ("2 games · 34%" beside it on the expanded rail).
- **The downloads pane** (the rail's Downloads, Ctrl+J) pushes the page aside on
  a wide window and comes over it with a scrim on a narrow one. One row per job
  (cover, what happens, the bar, sizes and speed, pause or resume, a menu with
  Stop and the game's page), Pause all, and "Done": the jobs that ended (the
  last 8 of `installs.list`), done with Play, a failure with why and the one
  action that helps and Dismiss, a stopped one quietly; "Clear finished". Esc
  closes it and gives the focus back. A row belongs to its job: when an
  earlier job ends, the focus stays on its job.
- **The end** of a job is told once in the snackbar with one action: done
  ("“X” is ready", Play) hides by itself; a failure (why, in the window's words,
  `Format.installError`, and the action that helps) stays until it is answered
  or closed; several at once are one summary. What ended while the window was
  away is told once when it is back ("While you were away: 2 done, 1 didn't
  work"). The ends it tells: ready, up to date, files in order, off the
  disk, stopped (what's downloaded stays; a stopped update or check of files
  says to check the files before playing only when the daemon says they are
  half done, the job's `files_unfinished`), files left (naming the folder they
  stayed in).
- **The card menu** of a game Asobia installed has "Check files" and "Delete
  from disk"; while a job of the game is on both stay, off, with the reason
  under them. The deletion's question says the files go for good, on a red
  button.

- **A failure's one fix** (`Format.jobFix`: Turn on the games' switch, Pick
  another drive, Pick a folder, Sign in again, Try now, Try again) is the same
  on the card's quick button, the game page's pill, the pane's row and the
  snackbar (`Main.retryJob`); a failure that only waits for the player (the
  switch off, the disk full midway) keeps the waiting colour and words. The
  game page's "Connect Epic" and Download of an Epic game before an account
  ask the consent, sign in, then ask "Download “X”?".

Every string is in the nine translations (drafts but English and Russian).
The smoke test walks it against the fake daemon (`client/qml/SmokeInstalls.qml`):
queue, card, the rail's Downloads, Ctrl+J and Esc on the pane, pause and go on
from the page, done, a failed check of files (it stays, Dismiss in the pane),
the question before a deletion and the copy of the saves first, Play refused
while the deletion is on its way, no pause and Stop off once its files go, a
download stopped from a row's menu. Not walked: two jobs at once, a job held for a game, a
failed listing, a restart of the daemon mid-job.

## Not yet

- The real legendary was never run (`legendary.md`, "Not verified").
- The library learning of a finished install or uninstall by itself: the real
  engine's own files join the library's change stamp then. Meanwhile the
  listings mark a game its engine still lists as installed
  (`Installs::mark`), and the store's copy stays as the store's own files say.
  With the fake engine the window's fake daemon marks the game itself.
- Starting a game legendary installed: `launch.not_launchable` until the
  launch through legendary comes; the window says `start_later` meanwhile.
  When it lands, Q9 (unfinished files) already keeps a half-updated game from
  starting.
- A failure while no window was open is told to nobody: the window tells only
  jobs it saw on their way, and the daemon keeps ended jobs in memory only (a
  restart forgets them). Showing them needs a word from the author (how, and
  "told" kept per job).
- A cancelled download's files stay for the next try; there is no "delete
  what was downloaded" yet. The folder files stayed in after
  `install.files_left` is named, not opened (no "open folder" for it yet).
- Whether legendary's own leftovers after an uninstall are only the player's
  files (saves the game wrote are not in its manifest, so they stay): if the
  real legendary prints "please remove manually" on every such uninstall, the
  window says "files stayed" every time. Kept as a failure on purpose (the
  player hears where the files are); not verified with the real program.
- The real daemon's side of the Download dialog ("needs 45 GB, D has 120 GB
  free", forbidden folders, Windows components a game needs), and
  `update_available`.
  Epic games go to `Games` in the user's home folder (the daemon's
  `--epic-games-dir` only); legendary checks the free space first
  (`install.no_space`). A games folder inside or around the data
  folder or the vault is refused (Epic downloads are then off); a store's own
  library as a forbidden folder is for the dialog.
- The games' own network switch (D11, the setting `installs.download`,
  "Download games") reaches the engines that go online (legendary:
  `install.network_off`, retryable). The queue itself does not wait for it:
  the job fails, the window shows it as waiting with "Turn on", and starts it
  again (a new job of the same kind: a download, an update or a check of the
  files; what was downloaded stays) once the switch is kept on. A waiting job
  the player dismissed is not started again.
- The Download dialog ("Download “X”?", `client/qml/parts/InstallDialog.qml`)
  asks the draft `installs.plan` and starts with `installs.start` (`ipc.md`):
  only the window's fake daemon answers them. With a daemon without them,
  Download queues the job at once, as before. A download started again
  (`game.install` after it waited, `installs.plan` without a disk) goes on on
  the disk and in the folder of the game's last download, where what was
  downloaded stays. Without the plan the window offers no choice it cannot
  keep: a full disk or a folder it cannot write to says "Try again" instead of
  "Pick another drive" or "Pick a folder".
- More than one job per disk as a setting.
- Owners lost with a file that cannot be read: a game Asobia installed then
  reads as `install.not_ours`. The real engine keeps its own list of what it
  installed (legendary's); with it the owners are found again.
- A failed job's card and page keep it while it is among the last 8 ended
  jobs of `installs.list` and the player did not dismiss it (the pane's
  Dismiss, or its fix); the dismissal is the window's, like "seen" below.
- The game's size ("Not on disk · 45.2 GB", "This frees 45.2 GB") is not in
  the protocol yet: the window says it without the size.
- Which ends were seen, dismissed or already known is the window's
  (`Main.jobsUnseen`, `jobsCleared`, `jobsKnown`), kept in
  `window-jobs.json` in the data folder (`client/src/jobs_cache.rs`): a window
  started again within the same run of the daemon (closed to the tray,
  unloaded for a game) tells no end twice and keeps a dismissed failure away.
  A restart of the daemon drops the ended jobs from `installs.list`, so there
  is nothing left to remember. The daemon keeping it (`seen` on `InstallJob`,
  a call to mark it) is not built.
- Moving a job in the queue ("Download first", "Move up", "Move down"): the
  queue has no call for it yet.
- The queue's file is written (and synced) under the queue's lock.
