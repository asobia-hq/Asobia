# Snapshot vault format, version 1

The vault is where Asobia keeps save snapshots. It is the source of truth:
the database is only an index and can be rebuilt from the vault. The format
is open on purpose. You can get your saves back without Asobia, using only
`zstd` and a JSON reader.

Every version of Asobia from v0.1 on must be able to read format 1.

Code: `crates/asobia-saves` (start at `src/lib.rs`).

## Layout

```
vault/
  VAULT                        marker file, see below
  objects/ab/cdef0123...       one saved file's content, zstd-compressed
  snapshots/<game key>/<name>.json
                               one snapshot manifest, never changed after writing
  games/<game key>.json        game passport: title and external ids
  devices/<device id>.json     device name
  tmp/<uuid>.part              drafts; deleted when the vault is opened
  damaged/                     objects that failed their check right after writing, kept for a human
  locks/vault.lock             held by the one process that has the vault open
  pins/<game key>/<name>.json  a pin: retention never drops that snapshot
  trash/<batch>/...            the quarantine: what retention and GC took out, kept 7 days
  restores/<game key>/<op id>.json
                               journal of a restore that is not finished
```

`pins/` and `trash/` are created when first needed, so a vault without them
is a normal format 1 vault.

### `VAULT`

```json
{"format": 1, "vault": "0193a5e2-7c1d-7000-8000-000000000000", "hash": "blake3", "compression": "zstd"}
```

A reader must refuse a vault whose `format` it does not know.

A folder without `VAULT` is not a vault. Asobia creates a vault only in a
folder that is empty, or that holds nothing but what an interrupted create
leaves behind: the empty layout folders, drafts named `<uuid>.part` in
`tmp/` and `locks/vault.lock`. Anything else, and it refuses.

### One process at a time

Opening a vault takes an exclusive lock on `locks/vault.lock` and holds it
until the vault is closed. A second open fails with "the vault is in use"
instead of touching the first one's drafts. Creating a vault takes the lock
before writing `VAULT`, so two creates cannot both write one.

The lock works between processes on one computer. A vault folder synced
between two computers (Syncthing, OneDrive) is not protected by it; sync
between devices is a later feature with its own design.

Opening also deletes leftover drafts in `tmp/`, but only files named
`<uuid>.part`, and only those it can: a draft another program holds open
stays until the next open. Other files in `tmp/` are left alone. Layout
folders that are missing (some copy tools drop empty folders) are created
again.

### Objects

- The name of an object is the BLAKE3 hash of the **uncompressed** content,
  as 64 lowercase hex characters. The first two characters are the folder:
  `objects/9f/2c...`.
- The file holds the content compressed with zstd (one frame).
- Manifests refer to an object as `b3:<64 hex>`.
- The same content is stored once, no matter how many snapshots use it.
- A reader should check the hash after decompressing.
- When the same content is stored again, the existing object is checked
  first. If it is damaged, the fresh copy replaces it in one rename. If it
  cannot be read right now (locked, offline), it is used as it is; it was
  checked when it was written, and `verify` checks it again later.
- An object that fails its check right after being written is moved to
  `damaged/<hex>-<uuid>`. Nothing deletes `damaged/` automatically.

### Snapshot manifests

File name: `<UTC time>-<device id>-<snapshot id>.json`, where the time is
`YYYYMMDDTHHMMSSZ`. Names sort by time. A reader checks that the name
matches the content; a file under another name (for example a copy made by
a sync tool) is reported as invalid, not trusted.

```json
{
  "format": 1,
  "id": "0193a5e2-...",
  "game": {"key": "steam-1245620", "title": "ELDEN RING", "ext": {"steam": "1245620"}},
  "device": "0193a5e2-...",
  "created_at": "2026-11-16T18:02:55Z",
  "kind": "pre_launch",
  "session": null,
  "parent": null,
  "label": null,
  "context": {"provider": "steam", "asobia": "0.1.0"},
  "roots": {"winAppData": {"resolved": "<winAppData>"}},
  "entries": [
    {"root": "winAppData", "path": "EldenRing/ER0000.sl2", "object": "b3:9f2c...", "size": 28967888, "mtime_ns": 1763316123000000000}
  ],
  "skipped": [
    {"root": "winAppData", "path": "EldenRing/steam_autocloud.vdf", "reason": "excluded"}
  ],
  "complete": true,
  "rules": [
    {"rule": "<winAppData>/EldenRing", "patterns": ["<winAppData>/EldenRing"]},
    {"rule": "<home>/<storeUserId>/saves", "patterns": []}
  ],
  "exclusions": ["**/steam_autocloud.vdf"]
}
```

| Field | Meaning |
|---|---|
| `id` | snapshot id, a UUIDv7 |
| `game.key` | stable game key: `steam-<appid>` or `local-<uuid>`. Lowercase letters, digits and `-` only |
| `device` | id of the device that took the snapshot |
| `kind` | `pre_launch`, `post_exit`, `pre_restore`, `manual`, `external_change` or `baseline` |
| `session`, `parent`, `label` | optional links and a user label |
| `context` | free-form string map: provider, game build, rules version and so on |
| `roots` | the save roots the entries are relative to. `resolved` keeps the placeholder form (`<winAppData>`), never an absolute path with a user name |
| `entries` | the files in the snapshot. `path` is relative to its root and uses `/`. `mtime_ns` may be `null` when the time is unknown |
| `skipped` | files that were seen but not stored, with a reason (below) |
| `complete` | `false` if anything that should have been stored was not |
| `rules` | optional: the rules the scan used. `rule` as written; `patterns` the rule with its value placeholders filled in, one per combination of values, empty if the rule did not resolve. Missing in snapshots written file by file and in snapshots older than this field |
| `exclusions` | optional: the exclusions the scan used, as written |

`rules` and `exclusions` say what the snapshot *covered*: a restore
removes a current file only when a pattern covers it and no exclusion
does (`restore.md`, "What a snapshot covered"). A pattern holds values
(a store account id, and with `<osUserName>` the user's name, which is in
the paths anyway), never an absolute path. Readers check that every
`rule` and `pattern` is a valid rule, that patterns have no value
placeholders left, start with the same folder placeholder as their rule
and use a declared root, and that every exclusion is valid.

Skip reasons:

| Reason | Failure? | Meaning |
|---|---|---|
| `excluded` | no | left out on purpose by a rule (logs, shader caches) |
| `unsupported_name` | yes | the name breaks the path rules below; the file (or the whole folder) is missing |
| `not_a_file` | yes | a symbolic link, junction or special file; never followed or stored, and saves may be behind it |
| `busy` | yes | another program held the file open |
| `changed_during_snapshot` | yes | the file kept changing while it was read |
| `cloud_only` | yes | a cloud placeholder whose content is not on this PC |
| `read_error` | yes | reading the file failed |
| `store_error` | yes | the file was read, but the vault could not store it |

A skipped path may be a folder (an excluded folder, a link, or a folder
that could not be listed); it then stands for everything inside it. For
`unsupported_name`, the recorded name is a display form that passes the
path rules: `%`, forbidden and control characters become `%XX`, a dot or
space at the end becomes `%2E` or `%20`, the first letter of a device name
becomes `%XX`, and a name over 255 bytes is cut and ends with `~`. It is
for showing to the user, not for restoring.

Rules a writer must follow, and a reader may rely on:

- `complete: true` means no skip has a failure reason.
- Every part of a path is a plain name: not empty, not `.` or `..`, at
  most 255 UTF-16 units (the NTFS limit; restoring such a name onto a
  Linux file system, which allows 255 bytes, may fail), none of `\ : < > " | ? *` or control characters, no dot
  or space at the end, and not a Windows device name (`CON`, `PRN`, `AUX`,
  `NUL`, `CONIN$`, `CONOUT$`, `COM1`-`COM9`, `LPT1`-`LPT9`, also with ¹²³
  and with any extension). A root's folder name is at most 255 bytes too.
- No two stored files are the same name to Windows, no stored path is
  both a file and a folder, and no two roots are the same folder to
  Windows. "The same to Windows" means equal after folding letter case one
  character at a time, the way NTFS compares names, erring towards "the
  same" where the two differ (`case_key` in `names.rs` says how). So every
  snapshot can be restored on Windows. Skipped paths are only shown, never
  restored, and need not be unique.
- Readers list only folders in `snapshots/` that are valid game keys and
  files that end in `.json`; anything else there is ignored.
- Every `object` in `entries` exists in `objects/` before the manifest is
  written.
- Unknown fields must be ignored by readers. A `kind` or skip `reason` a
  reader does not know is read as "unknown" and never written back. New
  optional fields and new enum values can be added to format 1; anything
  else needs format 2.

### Restore journals

`restores/<game key>/<op id>.json` exists only while a restore of save files is
under way, or was cut short. It lists every step of the restore and how
far it got, so the next start can roll it back or finish it. It holds no
absolute paths: roots in placeholder form, paths relative. The format,
the states and the recovery rules are in `restore.md`. A reader that only
wants snapshots can ignore this folder; a vault that has a journal here
may have save folders in a half-restored state until Asobia recovers it.

Files in `restores/<game key>/` not named `<uuid>.json` are not pending
restores. A journal given up by `Vault::abandon_restore` is renamed to
`<op id>.abandoned.json` and kept for a human. It keeps its target and its
`pre_restore` snapshot from retention until
`Vault::forget_abandoned_restore` deletes it. Other files there are
ignored. A vault from
before this folder existed gets it the next time it is opened.

### Game passports and devices

`games/<game key>.json` is `{"key": ..., "title": ..., "ext": {...}}`, the
same shape as `game` in a manifest. `devices/<id>.json` is `{"id": ...,
"name": ...}`. Both may be rewritten when a title or name changes; they are
labels, not history. Losing one loses nothing, because every manifest
carries its own game info.

### Pins

`pins/<game key>/<manifest file name>` marks the snapshot with that
manifest as pinned. Content: `{"pinned_at": "2026-11-17T09:00:00Z"}`.
Manifests never change, so a pin lives next to them instead of inside.
Unpinning deletes the pin file. A pin without a manifest means nothing.
Readers list only folders that are valid game keys and files that end in
`.json`.

### The quarantine (`trash/`)

What retention and garbage collection take out of the vault is not
deleted on the spot. It is moved into a batch folder:

```
trash/<UTC time>-<uuid>/objects/ab/cdef0123...
trash/<UTC time>-<uuid>/snapshots/<game key>/<name>.json
trash/<UTC time>-<uuid>/seen-<device id>.json
```

- One batch per run of retention or GC. The time is when the batch was
  made, `YYYYMMDDTHHMMSSZ`, like manifest names, by the clock of the
  device that made it.
- Inside a batch, a file keeps the path it had in the vault. Moving it back
  is one rename to that path.
- `seen-<device id>.json` is `{"device": "<id>", "first_seen": "<time>"}`:
  when that device's garbage collection first listed the batch, in a run
  after the one that made it. Only the marker of the device running GC
  counts.
- A batch is emptied only when its name time and this device's
  `first_seen` are both 7 days or more in the past, and only in a vault
  one device uses. Only object files (`objects/<2 hex>/<62 hex>`),
  manifests with the exact manifest name pattern
  (`snapshots/<game key>/<time>-<device>-<id>.json`) that have no pin,
  and, once nothing else of the batch is left, markers are deleted, then
  the folders that are empty. Anything else in `trash/`, folders not named
  like a batch, and anything behind a link are left alone.
- An object that a manifest in `snapshots/` uses is moved back to
  `objects/` by the next garbage collection, and is deleted from the
  quarantine only when `objects/` holds a copy checked intact. A manifest
  in the quarantine that has a pin is moved back to `snapshots/`.

By hand: to get a dropped snapshot back within 7 days, move its manifest
from the batch back to `snapshots/<game key>/`. The next garbage
collection brings its objects back too.

How retention and GC decide: `docs/spec/retention-and-gc.md`.

## Write order

1. Each object: compress into `tmp/`, `fsync`, rename into `objects/`.
   If the object already exists and is intact, the draft is dropped.
   A newly created folder has its parent synced.
2. The manifest: write into `tmp/`, `fsync`, rename into `snapshots/`.
3. The game passport, best effort (a failure there does not fail the
   snapshot).
4. Only then the database row (outside the vault; see `store.md`).

A crash leaves at most unused objects (garbage collection removes them) or
a manifest without a database row (the start-up check picks it up). It
never leaves a manifest that points at a missing object.

## Getting files out

By hand:

1. Open the manifest you want in `snapshots/<game key>/`.
2. For each entry, take `object`, drop the `b3:` prefix, and decompress
   `objects/<first 2 chars>/<the rest>` with `zstd -d`.
3. Put the result at `<the folder the root stands for>/<path>`.

With Asobia (the library function `Vault::export_snapshot` today; the
command `asobia saves export` is planned): the snapshot is laid out as
plain folders, one per root, with `snapshot.json` next to them. The target
must be empty and outside the vault. Each file is written as a draft
(`~asobia-<uuid>.part`) and gets its name only after its hash was checked,
and never by renaming over a file that is already there (on Windows a
short name like `LONGFI~1.TXT` can stand for another file). While the
export runs, `EXPORT-IN-PROGRESS.txt` sits in the folder; if it is still
there, the export did not finish.
