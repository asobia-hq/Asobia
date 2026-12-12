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
                                   and deletes it on sign-out; it never opens it
  installed.json                   what legendary installed for this account (Asobia reads its keys)
<data>/tools/legendary/0.21.1/legendary.exe
<data>/tools/legendary/tmp/        legendary's TEMP; `_MEI*` of earlier runs go when the daemon starts
```

- The key is 16 hex digits Asobia makes up; Epic's id is never kept. The
  display name is personal: it goes to the window only, never to a log.
- The same account signed in twice stays one (found by its name; the new
  folder goes).
- **Sign-out** runs `auth --delete`, then deletes `user.json` if it stayed. An
  account through which legendary installed games stays listed, signed out
  (its games keep their owner and can be signed in again); any other goes
  with its folder. An account with a run on its way cannot sign out
  (`epic.account_busy`).
- **Install** goes through each signed-in account, oldest first, until one
  owns the game ("not in its list" goes to the next; none: `install.not_owned`).
  Update, repair and uninstall go through the account whose folder lists the
  game (its owner).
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
  `displayName` and other secret keys, runs of 32 or more hex digits) before
  anything sees it; the last 400 lines are kept in memory; its standard
  output is kept up to 32 MiB (1 MiB for downloads) and scrubbed too;
- the log gets the command's name, its exit code and its time, and nothing
  else (`legendary: install ended 0 in 1234 ms`).

**Progress** comes only as text on legendary's error output. The parser
(`asobia_legendary::output`) knows these lines exactly and nothing else:
`Install size: <n> MiB`, `Download size: <n> MiB (...)`,
`= Progress: <p>% (...)`, ` - Downloaded: <n> MiB, ...`, the list of
components, `Finished installation process in ...`,
`Game has been uninstalled.`, and a few failures (not enough space, no write
access, the sign-in gone, not in the account's list, no network). Bytes done
are the download size times the share; a line it does not know changes
nothing (a bar without a percentage, never a guess). The lines were taken
from legendary 0.21.1's source and written in Asobia's words; only the fake
legendary prints them so far.

**Stopping** (pause, a game starts, cancel, the daemon stops) ends the
program's whole job; what it downloaded stays, and the next run goes on from
legendary's own resume file.

**The network switch** (`trailers.download`, D11): while it is off nothing
that goes online starts (sign-in, list, install, update, repair: the job
ends `install.network_off`, retryable; a sign-in is `epic.network_off`), and
a run online is ended when the switch turns off. Offline commands (`status
--offline`, `auth --delete`, `uninstall`) still run. legendary's own
download goes through the same switch.

## Failures

| What legendary says | The job's error |
|---|---|
| not enough available disk space | `install.no_space` |
| no write access, the folder is not there | `install.cannot_write` |
| login failed | `install.signed_out` |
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
- Whether its sign-in window closes by itself once the code is caught.
- The redirect host of the download (`release-assets.githubusercontent.com`)
  was seen once; GitHub may change it.
- PyInstaller's unpacking (`_MEI*`) on every run: its time and size.
- Linux: no program is pinned, and the tool process has no limits there.
