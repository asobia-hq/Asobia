# The `asobia` command line

The command line runs the save engine by hand: take snapshots, list them,
put one back, undo that, check and shrink the vault. It runs the engine in
its own process; there is no daemon and no database yet. Until the game
library exists, a game is named on the command line and its save rules come
from a small games file.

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
      "exclusions": ["**/*.log"]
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

## Commands

```text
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
  games file or from `--rule`.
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
| 1 | failed; nothing was changed unless the message says so |
| 2 | the command line is wrong, or it needs `--yes` and has no terminal |
| 3 | done, but incomplete: an incomplete snapshot, files a restore did not put back or kept aside, an unreadable manifest in a list or behind an undo, a game retention left alone (`vault gc`, with or without `--apply`) |

## Not there yet

- `vault reindex` comes with the database.
- `<root>`, `<base>` and value placeholders, until games come from the
  library and its providers.
- Checking that the game is not running before a restore.
- `vault recover` does not update `restores.json`: after it settles an
  interrupted restore, undo still refuses that one, and the snapshot to go
  back to is restored by name.
