# The `asobia` command line

The command line runs the save engine by hand: take snapshots, list them,
put one back, undo that, check and shrink the vault. It also launches games
added by hand through the core's launch pipeline (`asobia launch`). It runs
everything in its own process, without the daemon (which launches the
window's games with the same adapters, `crates/asobia-launch-host`, and the
same launch locks, so the two never follow one game at once). Until the game
library exists, a game is named on the command line and its save rules and
its program come from a small games file.

Code: `crates/asobia-cli` (start at `src/main.rs`). The engine and its
rules are described in `docs/spec/`.

## Where things live

Everything the command line keeps is in the **Asobia data folder**:

| What | Where | Notes |
|---|---|---|
| the data folder | `<winLocalAppData>/Asobia` on Windows, `<xdgData>/asobia` on Linux (`~/.local/share/asobia` when `XDG_DATA_HOME` is not set) | from `asobia_platform::asobia_data_dir` |
| the vault | `<data folder>/vault` | the layout is in `docs/spec/vault-format.md` |
| the games file | `<data folder>/games.json` | the rules of each game, see below |
| this device | `<data folder>/device.json` | `{"id": "<uuid>"}`, made on first use |
| the restores that ran | `<data folder>/restores.json` | what `saves undo` takes back, see below |
| play sessions | `<data folder>/asobia.db` | the index database (`docs/spec/store.md`); `launch` writes the game's row and its sessions |
| launch locks | `<data folder>/locks/launch-<game>.lock` | held while a launch of the game runs; see `launch` below |

These files sit next to the vault, not inside it. The vault may later be
shared between devices; the device id never is, and the games file and the
restore list will be replaced by the database. Each is written whole: into
a draft with its own name, synced, then renamed (`device.json` only if it
does not exist yet), so a crash leaves the old file or the new one.

Overrides:

| Option | Environment | What it changes |
|---|---|---|
| `--vault <dir>` | `ASOBIA_VAULT` | the vault only |
| `--data <dir>` | `ASOBIA_DATA_DIR` | the data folder (and with it the default vault) |
| `--folder <name>=<dir>` | | one known folder, such as `--folder winAppData=<dir>`; repeatable |

An option beats a variable: `--vault` first, then `--data` (its own
`vault` folder, whatever `ASOBIA_VAULT` says), then `ASOBIA_VAULT`, then
`ASOBIA_DATA_DIR`. An empty option (`--data ""`) is a mistake (exit code
2); an empty variable counts as not set.

`--folder` exists for tests and for a folder the OS reports wrongly. A
snapshot stores placeholders, never real folders, so a restore must be run
with the same overrides as the snapshot to land in the same place. **Every
command of one game must be run with the same `--data`, `--vault`,
`--folder` (and, where used, `--rule` and `--exclude`) options.** When a
message suggests a next command, it says which of these options it needs
again; it does not repeat their values, which are folders that may hold the
user's name.

Output never shows an absolute path. A folder is shown in placeholder form
(`<winLocalAppData>/Asobia/vault`) when it lies inside a known folder, and
otherwise only as "set by an option".

## The games file

```json
{
  "format": 1,
  "games": {
    "local-mygame": {
      "title": "My Game",
      "rules": ["<winAppData>/MyGame"],
      "exclusions": ["**/*.log"],
      "launch": {
        "exe": "<absolute path of the program>",
        "args": ["-windowed"],
        "cwd": "<optional working folder>",
        "install_dir": "<optional game folder>"
      }
    }
  }
}
```

- A key is a game key of the vault: `a-z`, `0-9` and `-`, such as
  `local-mygame` or `steam-1245620`.
- Rules must start with a known folder. `<root>`, `<base>` and value
  placeholders (`<storeUserId>`, `<game>`) need a game library and are
  refused for now.
- A rule that takes a whole known folder (`<winAppData>`, `<home>/**`,
  `<home>/*`) is refused by `saves add`: a restore of it could remove
  other programs' files.
- A mistake found in the file (a bad rule) names `games.json` and exits
  with 1, not 2.
- Two `add` commands at the same moment each write a whole file; the later
  one wins and the other's game is lost.
- The daemon reads the same file (its games with a `launch` entry are the
  library's games added by hand; a Steam game's, `steam-<app id>`, stays
  Steam's game there, started through Steam) and adds the window's games to it
  (`local-<title>` keys, a `launch` entry, and `icon` and `color`: the
  program's icon as a file name in the data folder's `icons` folder, and
  its colour `#rrggbb`). The commands keep those two fields as they are.
  The daemon reads the file when it starts: a game added here meanwhile
  shows in the window after the daemon's next start.
- `launch` is optional and written by `launch add`. It holds absolute
  paths (the program, and the folders if given): the file is local data,
  and no command prints them. `saves add` keeps it, `launch add` keeps the
  rules. A game added only by `launch add` has no rules; the save
  commands refuse it until it has some, and `launch` needs
  `--without-snapshot` for it. Older builds ignore the field.

## Commands

```text
asobia [options] launch add <game> --exe <file> [--arg <text>]... [--cwd <dir>] [--install-dir <dir>] [--title <text>]
asobia [options] launch <game> [--allow-incomplete] [--without-snapshot]
asobia [options] saves add <game> [--title <text>] --rule <rule>... [--exclude <pattern>...]
asobia [options] saves games
asobia [options] saves scan <rule>...
asobia [options] saves status <game>
asobia [options] saves snapshot <game> [--label <text>] [--allow-incomplete]
asobia [options] saves list <game>
asobia [options] saves restore <game> <snapshot> [--yes]
asobia [options] saves undo <game> [--yes]
asobia [options] saves verify
asobia [options] saves export <game> <snapshot> <folder>
asobia [options] saves pin <game> <snapshot>
asobia [options] saves unpin <game> <snapshot>
asobia [options] vault info
asobia [options] vault gc [--apply]
asobia [options] vault recover
asobia [options] vault abandon <game> <restore id>
```

`status`, `snapshot`, `restore` and `undo` also take `--rule` and
`--exclude`: given there, they replace the game's rules (or exclusions)
from the games file for this one run. A game that is not in the games file
needs `--rule`. Restore with the same rules the snapshot was taken with: a
restore never adds a file that the current rules do not cover.

- **launch add** remembers how a game added by hand starts: the program
  (`--exe`, which must exist), its arguments (`--arg`, repeatable, in
  order; `--arg=-x` or `--arg -x` for one that starts with a dash), its
  working folder (`--cwd`, default the game's folder) and the game's
  folder (`--install-dir`, default the program's folder; a launcher stub
  that hands over is followed there). Relative paths are taken from the
  current folder.
- **launch** runs the launch pipeline (`docs/spec/launch.md`) and waits
  until the game has exited. It prints each state (`state: running`), each
  snapshot and each notice as it happens, then the "before" and "after"
  snapshots, the play time of this session and the game's play time
  (`max(Asobia's count, the store's)`, never the sum). In order:
  - it takes the game's launch lock, so a second `launch` of the same game
    is refused (`launch.already_running`); so is a game whose processes run
    already. Sessions a dead `launch` left open are closed at their last
    heartbeat;
  - it compares the save files with the last state Asobia knows and takes
    the "before" snapshot (`pre_launch`, or `external_change` if they
    changed outside Asobia). **No snapshot, no launch:** if the scan says
    the snapshot would be incomplete, nothing is saved and the game does
    not start, unless `--allow-incomplete` is given. A game without save
    rules needs `--without-snapshot`, which starts it without any
    snapshot;
  - it opens the session in `asobia.db`, starts the program, follows its
    process tree (and its folder), writes a heartbeat every 60 s, and does
    not count sleep;
  - after the exit (4 s without a game process) it waits until the save
    files stop changing (2 s, at most 30 s) and takes the "after" snapshot
    (`post_exit`), even an incomplete one;
  - when another command holds the vault (a list, a GC, a restore), each
    snapshot waits for it, up to 2 minutes, and says so.
  Exit codes: 0 finished; 3 finished, but the "after" snapshot is
  incomplete; 1 failed (the message ends with the error key, such as
  `launch.pre_snapshot_incomplete`). Ctrl+C ends `asobia` itself, never
  the game: no "after" snapshot is taken then, and the next launch closes
  the session. Only games added by hand can be launched for now: a Steam
  game needs the Steam library scan, which the command line does not have.
- **snapshot** scans, prints what it found and every warning, and takes a
  snapshot of kind `manual`. When the scan says the snapshot would be
  incomplete (a lost folder, a link where a save should be), it saves
  nothing unless `--allow-incomplete` is given. A file can also fail later,
  while it is read (the game holds it open). Then the snapshot is **kept**,
  because part of a backup beats none: the output says it is incomplete and
  names the files it lacks, the manifest says `complete: false`, and the
  exit code is 3.
- **status** scans and compares the files with the newest snapshot.
- **restore** scans, prints the scan's warnings and the plan of
  `Vault::plan_restore`, and asks. Without a terminal it refuses unless
  `--yes` is given. After the answer it scans again; if the plan changed
  meanwhile, it stops. Then it takes a `pre_restore` snapshot (labelled
  `before restoring <id>`) and restores (`docs/spec/restore.md`). A rule
  that takes a whole known folder is refused, whether it comes from the
  games file or from `--rule`. While `asobia launch` follows the game
  (or another restore or undo of it runs), the restore is refused: it
  holds the game's launch lock from the plan to the end, so no launch
  starts in the middle of it either. It is also refused while any program
  runs from the game's folder (known from `launch add`), checked before
  the plan and again after the answer, with the message ending in
  `saves.game_running`: a game whose `asobia launch` was killed still
  runs, and would overwrite the restored files when it exits. The vault
  is not held while the question waits for an answer; it is opened again
  afterwards and the plan made again.
- **undo** puts back the undo snapshot of the last restore of the game
  that really ran. A `pre_restore` snapshot is taken before every restore,
  but the restore may then be refused or fail, so the newest one is not
  always an undo point. The command line records each restore in
  `restores.json`: `started` right before it runs, then `done` or `failed`.
  Undo takes the newest record of this vault and game that did not fail.
  If that one is still `started` (the command was stopped), undo refuses:
  nobody knows whether it ran. It also refuses when a snapshot newer than
  the undo point cannot be read, and exits with 3 when an older one cannot.
  Undo is a restore too, so a second undo takes the first one back. Only
  restores made by this data folder are known; any other snapshot can be
  restored by name.
- **verify** checks every manifest and object of the vault.
- **export** writes a snapshot as plain folders into an empty or new folder.
- **pin** and **unpin** mark a snapshot that retention must never drop.
- **vault gc** shows what retention would drop. Only with `--apply` does it
  move dropped snapshots and unused objects into the quarantine and empty
  batches that are due (`docs/spec/retention-and-gc.md`). The default
  policy is used.
- **vault recover** settles restores that were interrupted. A restore that
  cannot be settled blocks its game; **vault abandon** gives it up without
  changing or deleting any file and names the snapshot that undoes it.

A `<snapshot>` is any unique start of the snapshot id or of its manifest
file name. `saves list` shows ids just long enough to be unique.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | done |
| 1 | failed; nothing was changed unless the message says so (`launch`: the snapshots and the session it made stay) |
| 2 | the command line is wrong, or it needs `--yes` and has no terminal |
| 3 | done, but incomplete: an incomplete snapshot (also the "after" snapshot of `launch`), files a restore did not put back or kept aside, an unreadable manifest in a list or behind an undo, a game retention left alone (`vault gc`, with or without `--apply`) |

## Not there yet

- `vault reindex` comes with the database.
- `<root>`, `<base>` and value placeholders, until games come from the
  library and its providers.
- Checking that a game without a `launch add` entry is not running
  before a restore (Asobia knows no folder of it).
- Launching Steam games, and cancelling a launch other than by ending
  `asobia`.
- `vault recover` does not update `restores.json`: after it settles an
  interrupted restore, undo still refuses that one, and the snapshot to go
  back to is restored by name.
