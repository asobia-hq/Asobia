# legendary behind the install engine

Asobia downloads, updates, repairs and removes Epic games through
[legendary](https://github.com/legendary-gl/legendary), run as a program of
its own behind Asobia's install engine (`install.md`, "Engines"). Epic's own
launcher is never used for that (the author, 11.12.2026). Later Asobia's own
engine may take legendary's place without a change to the window's protocol.

Code: `crates/asobia-legendary` (no OS, no protocol), the daemon's
`crates/asobia-daemon/src/epic/`, the platform's tool process
(`crates/asobia-platform/src/processes/tool.rs`). Protocol: `ipc.md`, 1.16,
feature `epic_accounts`.

```text
the window: Settings, "Epic accounts" -> Add
  epic.sign_in -> legendary there and the pinned one? else the question first (get_tool)
    downloading: github.com, one redirect to release-assets.githubusercontent.com,
                 behind the network switch, size and SHA-256 checked, then renamed in
    waiting:     `legendary auth`: legendary's own sign-in window (Epic's page in it)
    reading:     `status --offline --json` (the name), `list --json` (the games)
    done:        "Epic connected" in the window; Epic games get Download
  Download -> a job of the queue -> LegendaryEngine -> `-y install <app> ...`
```

## The program, its licence and where it comes from

| What | Value |
|---|---|
| Version | 0.21.1 (tag `0.21.1`, published 08.09.2026) |
| Licence | `GPL-3.0-or-later` (its `pyproject.toml` at the tag) |
| Source of exactly this version | https://github.com/legendary-gl/legendary/tree/0.21.1 |
| File | `legendary_windows_x64.exe`, 17 654 404 bytes |
| SHA-256 | `6be77857dc0a6dd33ea7442ce8b5291944ec6da53757f81ca95b57ce794baf5b` |
| Systems | Windows x64 only; on any other system Epic accounts say "not here yet" (`epic.unsupported`) |

The size and the hash were read on 12.12.2026 from the release page of the
tag (the values GitHub lists for each file), three times from two pages,
without downloading the program (`asobia_legendary::pin`).

**GPL obligations, as Asobia meets them:**

- legendary is a separate program. Asobia never links, copies, patches or
  repacks it: it runs the official release file **unmodified**, checked
  against the pinned size and SHA-256 before every run. A file that differs
  never runs.
- It is **never in Asobia's package**. It is downloaded only when the user
  adds the first Epic account and agrees to the question that names the
  program, its version, its licence and the link to the source of exactly
  that version, into Asobia's data folder (`tools/legendary/<version>/`).
  Asobia does not distribute it, so no written offer is needed; should Asobia
  ever mirror or bundle it, the GPL text and the source of that exact version
  must come along.
- The window names it in "About", "Made with": legendary, its version, its
  licence and its source link.
- Its LICENSE file is not downloaded next to it (not done: the window and this
  page link to it at the tag).

## The commands

The closed table of `asobia_legendary::command`: every argument comes from a
checked value (an app name of `[A-Za-z0-9][A-Za-z0-9_.-]{0,63}`, a folder for
games that is absolute, plain and passed as `--base-path=<folder>`), never
from the window's text.

| Command | Arguments | Online | Limits (Windows job) |
|---|---|---|---|
| version | `-V` | no | 1 min, 8 processes, 1 GiB |
| status | `status --offline --json` | no | as above |
| list | `list --json` | yes | as above |
| sign-in | `auth` | yes | 10 min, 48 processes (its browser window), 3 GiB |
| sign-out | `auth --delete` | no | 1 min |
| install | `-y install <app> --base-path=<folder> --skip-dlcs --disable-sdl` | yes | no end, but 10 min without a line end it; 96 processes (its download workers), 6 GiB |
| update | `-y install <app> --update-only --skip-dlcs --disable-sdl` | yes | as install |
| repair | `-y install <app> --repair --skip-dlcs --disable-sdl` | yes | as install |
| uninstall | `-y uninstall <app> --skip-uninstaller` | no | 30 min |
| launch plan | `launch <app> --json [--offline]` | without `--offline` | 1 min |

- `status` always with `--offline`: without it legendary asks its own server
  (`api.legendary.gl`) for news, whatever its configuration says. `auth` asks
  that server once all the same; the question before the download says that
  Epic sees legendary as its own launcher.
- `--disable-sdl`, not `--skip-sdl`: the second still asks legendary's server
  for the lists of optional parts. Games come whole.
- **Windows components (prerequisites).** legendary 0.21.1 has no flag of its
  own to skip them; `-y` is its way (it answers "no" to them on Windows).
  The components a game lists are read from its output and kept in
  `epic/prerequisites.json` for the day Asobia offers them (with Windows' own
  administrator prompt).
- A game's own uninstaller (`--skip-uninstaller`) is not run either, for the
  same reason.
- Never: `-v` (its debug output holds tokens), `launch` without `--json`,
  `auth --import` (it signs the user out of Epic's own launcher, and Epic's
  new launcher keeps its sign-in where legendary cannot read it; Asobia never
  reads Epic's `auth` folder), `--code`, `--token`, `egl-sync`.

**Launching** (the plan's launch step, not built): legendary's `launch` starts
a game through `cmd.exe` and exits at once, which a job with a process limit
and the session's tracking would both get wrong. Asobia will ask
`launch <app> --json`, read the program, folder, arguments and environment
(`output::launch_plan`; the arguments hold a one-time code, so that output is
not scrubbed, goes only to its parser and never to a log) and start the game
itself through its own `LaunchSpec`, under the launch rules L1-L8.

## Accounts

One legendary configuration folder per Epic account, so every account is
signed in at once and switching is instant (legendary keeps one sign-in per
folder and has no command to switch; the author's decision, 11.12.2026):

```text
<data>/epic/accounts.json          key, display name, games owned, when added (oldest first, at most 8)
<data>/epic/prerequisites.json     Windows components games listed
<data>/epic/<key>/                 LEGENDARY_CONFIG_PATH of the account
  config.ini                       written by Asobia: disable_update_check, disable_update_notice
  user.json                        legendary's tokens: Asobia only looks whether it is there,
                                   deletes it on sign-out and moves it whole to a row that
                                   is there already (below); it never opens it
  installed.json                   what legendary installed for this account (Asobia reads its keys;
                                   one that cannot be read is not "no games")
<data>/tools/legendary/0.21.1/legendary.exe
<data>/tools/legendary/tmp/        legendary's TEMP; `_MEI*` of earlier runs go when the daemon starts
```

- The key is 16 hex digits Asobia makes up; Epic's id is never kept. The
  display name is personal: it goes to the window only, never to a log.
- The same account signed in twice stays one (found by its name; the new
  folder goes). Signed in with Add as an account that is listed signed out
  (it kept its games): the new sign-in moves to that row, so it keeps its
  games and stays one row.
- **Sign-in again** (`epic.sign_in {account}`, a row that is signed out): as
  another Epic account than the row's (the name `status` gives), it is
  refused (`epic.other_account`) and that sign-in forgotten, since the row's
  games would pass to it. Cancelled at any step before the account is kept,
  nothing changes.
- **A sign-in or a sign-out holds its account:** it starts only while no run
  of the account is on its way (`epic.account_busy`), and no run of it starts
  meanwhile (an install goes to the next account; an update, a repair or an
  uninstall ends `install.failed`, retryable). A run is marked before its
  program is checked, so no sign-out slips in between. A run of an account
  that left the list does not start (its folder is not made again).
- **Sign-out** runs `auth --delete`, then deletes `user.json` if it stayed. An
  account through which legendary installed games stays listed, signed out
  (its games keep their owner and can be signed in again), and so does one
  whose `installed.json` cannot be read (legendary writes it in place: a crash
  can cut it short); any other goes with its folder (the folder first: one
  that cannot go keeps the row).
- **Install** goes through each signed-in account, oldest first, until one
  owns the game. "Not in its list", a sign-in that no longer works and an
  account held by a sign-in or a sign-out go to the next; the disk and the
  network end it (they would fail for every account). None owns it:
  `install.signed_out` when a sign-in went on the way (that account may own
  it), else `install.not_owned`. Update, repair and uninstall go through the
  account whose folder lists the game (its owner).
- **After a run** that changed an account (legendary drops a sign-in it finds
  expired, as 0.21.1 does with `user.json`; a game came or went), the window
  hears it (`epic.changed`), and when the sign-in went, Epic games say
  `sign_in` again.
- **Installed:** a game whose owner engine still lists it is installed in the
  listings (`installed: true`), whatever Epic's launcher's files say, so the
  window offers "Check files" and "Delete from disk" and no second Download.
  Starting such a game is not built yet (`launch.no_plan`).
- Never imported: the sign-in of Epic's own launcher.

## A run

Every run goes through `asobia_legendary::Legendary::run`:

- the program is checked (size and SHA-256) right before;
- the environment is Asobia's own with `LEGENDARY_CONFIG_PATH` (the account's
  folder), `PYTHONIOENCODING=utf-8`, `PYTHONUNBUFFERED=1`, `TEMP` and `TMP`
  (legendary's own), and without `XDG_CONFIG_HOME`, `PYTHONHOME`,
  `PYTHONPATH`, `PYTHONSTARTUP` and legendary's `LGDRY_*` launch variables;
- the working folder is the account's folder;
- Windows: a Job Object made at the start (no moment outside it) that ends
  everything with the daemon, caps processes and memory by the command
  (table above), and lets a crash end at once; no console window. Linux: a
  process group, no limits yet;
- its input is none; its error output is read line by line, every line
  **scrubbed** (`-AUTH_PASSWORD=` and similar launch codes, `eg1~` tokens, JSON
  web tokens, the values of `access_token`, `refresh_token`, `code`,
  `displayName` and other secret keys, runs of 32 or more hex digits; in JSON a
  hidden value that is not a string becomes the string `"[hidden]"`, so the
  answer stays JSON) before anything sees it, in one pass per line however
  many secrets it holds; the last 400 lines are kept in memory;
- its standard output is a JSON answer for `status`, `list` and `launch`: kept
  up to 32 MiB and scrubbed too. For the others (downloads, sign-in,
  sign-out, uninstall) it is read like the error output, a line ending at
  `\n` or `\r`, and never kept: legendary prints there the check of a
  repair's files (one line written over itself with `\r` per file, nothing on
  the error output meanwhile) and the components a game lists. Its lines keep
  the run alive like the error output's (the 10 minutes of silence count both);
- the log gets the command's name, its exit code and its time, and nothing
  else (`legendary: install ended 0 in 1234 ms`).

**Progress** comes only as text. The parser (`asobia_legendary::output`)
knows these lines exactly and nothing else: `Install size: <n> MiB`,
`Download size: <n> MiB (...)`, `= Progress: <p>% (...)`,
` - Downloaded: <n> MiB, ...`, `Skipping <n> files based on resume data.`,
the list of components (standard output, after its announcement),
`Finished installation process in ...`, `Game has been uninstalled.`, and a
few failures (not enough space, no write access, the sign-in gone, not in the
account's list, no network, not installed, files an uninstall could not
delete, the user closing the sign-in window). Bytes done are the download size
times the share; a line it does not know changes nothing (a bar without a
percentage, never a guess). Going on from an earlier run, legendary counts
only what is left (its sizes, share and bytes start from nothing): after its
resume line the bytes of the earlier run (`Work::resume_from`) are added to
both. The check of a repair's files has no percentage yet (a bar without
one). The lines were taken
from legendary 0.21.1's source and written in Asobia's words; only the fake
legendary prints them so far.

**Stopping** (pause, a game starts, cancel, the daemon stops) ends the
program's whole job; what it downloaded stays, and the next run goes on from
legendary's own resume file.

**The network switch** (`trailers.download`, D11): while it is off nothing
that goes online starts (sign-in, list, install, update, repair: the job
ends `install.network_off`, retryable; a sign-in is `epic.network_off`), and
a run online is ended when the switch turns off (a sign-in's window and its
listing too: the sign-in ends `epic.network_off`). Offline commands (`status
--offline`, `auth --delete`, `uninstall`) still run. legendary's own
download goes through the same switch.

## Failures

| What legendary says | The job's error |
|---|---|
| not enough available disk space | `install.no_space` |
| no write access, the folder is not there | `install.cannot_write` |
| login failed, stored credentials no longer valid | `install.signed_out` (when no other account owns it) |
| deleting the files failed, "please remove manually" (an uninstall) | `install.files_left` (legendary forgot the game all the same) |
| not installed, cannot uninstall (it ends with 0) | `install.failed` |
| not in the list of available games (every account) | `install.not_owned` |
| no connection | `install.unreachable` (retryable) |
| the switch is off | `install.network_off` (retryable) |
| silent for 10 minutes, ran out of time, could not start, anything else | `install.failed` (retryable) |
| the program is not there or not the pinned one | `install.failed` |

## Tests

- `crates/asobia-legendary/src/tests.rs`: sign-in, sign-out, the engine and
  the scrubber against the fake legendary run inside the test
  (`fake::FakeSpawner`), each failure kind, stop, the network switch, a busy
  account, a program that is not the pinned one, and a check that no code
  opens the token file.
- `crates/asobia-legendary/tests/program.rs`: the fake as a real program
  (`fake-legendary`, never shipped) through the platform's tool process.
- `crates/asobia-daemon/tests/epic_accounts.rs`: the protocol over the real
  channel: sign-in, Download through legendary, sign-out, the download of
  legendary only after a yes and only when it is the pinned one, the switch.
- `crates/asobia-platform/src/processes/tool.rs`: the environment, both
  outputs, the exit code, kill, the process limit.

## Not verified

- **The real legendary was never run** (not downloaded either). Every line
  the parser knows, the JSON of `status`, `list` and `launch --json`, and the
  effect of `-y` on the components, come from reading its source at the tag.
- Whether its sign-in window (pywebview with WebView2) works inside the job
  (48 processes, 3 GiB), and whether downloads fit 96 processes and 6 GiB.
- Whether its sign-in window closes by itself once the code is caught (its
  source loads a goodbye page and then closes it).
- The redirect host of the download (`release-assets.githubusercontent.com`)
  was seen once; GitHub may change it.
- PyInstaller's unpacking (`_MEI*`) on every run: its time and size.
- Linux: no program is pinned, and the tool process has no limits there.
