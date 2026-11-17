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

The games file and the device id sit next to the vault, not inside it. The
vault may later be shared between devices; the device id never is, and the
games file will be replaced by the database.

Overrides, strongest first:

| Option | Environment | What it changes |
|---|---|---|
| `--vault <dir>` | `ASOBIA_VAULT` | the vault only |
| `--data <dir>` | `ASOBIA_DATA_DIR` | the data folder (and with it the default vault) |
| `--folder <name>=<dir>` | | one known folder, such as `--folder winAppData=<dir>`; repeatable |

`--folder` exists for tests and for a folder the OS reports wrongly. A
snapshot stores placeholders, never real folders, so a restore must be run
with the same overrides as the snapshot to land in the same place.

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
- It is written whole through a temporary file and a rename. Two `add`
  commands at the same moment may lose one of them.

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
  incomplete (a busy file, a lost folder), it refuses unless
  `--allow-incomplete` is given.
- **status** scans and compares the files with the newest snapshot.
- **restore** scans, prints the plan of `Vault::plan_restore`, and asks.
  Without a terminal it refuses unless `--yes` is given. After the answer
  it scans again; if the plan changed meanwhile, it stops. Then it takes a
  `pre_restore` snapshot and restores (`docs/spec/restore.md`).
- **undo** restores the newest `pre_restore` snapshot of the game. That
  takes a new `pre_restore` snapshot, so a second undo takes the first one
  back.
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
| 3 | done, but incomplete: an incomplete snapshot, files a restore did not put back or kept aside, an unreadable manifest in a list |

## Not there yet

- `vault reindex` comes with the database.
- `<root>`, `<base>` and value placeholders, until games come from the
  library and its providers.
- Checking that the game is not running before a restore.
