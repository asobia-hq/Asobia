# Restore: putting a snapshot back

How Asobia puts the files of a snapshot back into the game's save folders,
and how it takes a restore back. This is the most dangerous code of the
save engine: a bug here destroys the user's current saves. So every rule
below has one aim: at any moment, every byte the user had is either still
in place or provably in the vault.

Code: `crates/asobia-saves/src/restore/` (start at `mod.rs`). The
invariants are 3, 4, 5, 6, 9 and 12 in `saves-invariants.md`.

## The flow

The caller (the daemon) does this, in order:

1. Checks the game is not running (not the save engine's job).
2. Scans the current state with the game's rules (`scan`).
3. Shows the user the plan: `Vault::plan_restore(target, scan, places)`.
   Nothing is changed by a plan; it only lists folders and reads files.
4. Takes a `pre_restore` snapshot of the same scan
   (`capture_scan` with kind `pre_restore`). It must be complete.
5. Restores: `Vault::restore(target, pre_restore, scan, places)`.

Undo is the same call with the `pre_restore` snapshot as the target (and a
new `pre_restore` of the state the restore made).

At start-up, right after opening the vault, the daemon calls
`Vault::recover_restores(places)`. It needs the placeholders, because the
journal holds no absolute paths (see "The journal"); that is why it does
not run inside `Vault::open`. While an unfinished journal exists, a new
restore is refused.

## The plan

The plan compares the target snapshot with the current files, root by
root:

| Plan list | Meaning |
|---|---|
| replace | in the snapshot, and a file is there now with other content |
| add | in the snapshot, and nothing is there now |
| remove | found by the scan now, not in the snapshot |
| unchanged | in the snapshot, and the file there has exactly this content |
| left alone | found by the scan, but the restore does not touch it (below) |

**How the current files are found.** By the scan the caller passes, made
with the game's current rules and exclusions. The snapshot does not record
its rules, so there is no other honest source. The same scan becomes the
`pre_restore` snapshot, so every file the restore may move is in that
snapshot. A target file whose place is taken by a file the scan did not
report (excluded now, or outside the rules) is still found: the plan looks
at every target path on disk. Such a file is then "replace", and the
restore refuses it unless the `pre_restore` snapshot holds its exact
content.

**Left alone**, never touched, even though the snapshot does not hold
them:

- files in a root the snapshot does not declare (a rule added since);
- files at or below a path the snapshot recorded as skipped (excluded,
  busy, unreadable): the snapshot does not know what was there;
- files inside the vault.

A file is "unchanged" only when its content hashes to the snapshot's
object; size alone is not trusted.

**Letter case.** Snapshot files and current files are matched by name the
way this computer compares names (`Placeholders::case`). On Windows,
`Game/SAVE.sav` now and `Game/save.sav` in the snapshot are one file: it is
replaced, and the restored file gets the snapshot's name (undo gives the
old name back). Where letter case counts, they are two files: one added,
one removed. When the rule says "same name" but the two paths resolve to
different real files, they are treated as two files.

A scan that is not complete (`ScanReport::looks_complete` is false) is
refused: a busy or unreadable file the scan missed could be overwritten
without being in the `pre_restore` snapshot.

## What is refused, before any change

All of these are checked before the first file is written anywhere:

| Refusal | Why |
|---|---|
| a restore journal is unfinished | recover first; two half states must never mix |
| the `pre_restore` snapshot is not of kind `pre_restore`, not complete, or of another game | invariant 3 |
| a file the restore would replace or remove is not in the `pre_restore` snapshot with the same content, or its object there is not intact | invariant 3 and 5: undo must be able to give it back |
| the current scan is not complete or stopped early | see above |
| a root whose placeholder form is not a folder placeholder alone (`<winAppData>`) | the scan writes only this form; anything else would be a guess |
| the root `<root>` (the store library) or `<winDir>` | invariant 12, see below |
| a root the placeholders do not give, a root folder that is missing, or a root folder that is a link | a missing drive is not a place to write to; a link could lead anywhere |
| a folder on the way to a target file that is a link, or a file | links are never followed (invariant 9) |
| a target that is a folder or a link | a folder where a file should go is never replaced |
| a root or a target inside the vault | the vault never restores into itself |
| two target files that are one file on this computer | the second would land on the first |

Every target path is built with `RelPath::under` from the root folder,
and checked once more to start with the root folder.

### Store client folders (invariant 12)

Restore refuses the `<root>` placeholder outright. `<root>` is the store
library the game is installed in; for Steam it holds `userdata/`, which
belongs to the client and is synced by Steam Cloud. Writing there is
writing into the client's files. `<winDir>` is refused as well: a save
never lives in the Windows folder, and a rule pointing there is a mistake.

`<base>` (the game's install folder) is allowed. The install folder
belongs to the game, and some games keep their saves there. Files that a
store client puts into a save folder (`steam_autocloud.vdf`) should be
excluded by the rules; an excluded file is never in a snapshot and never
in the scan's file list, so restore never touches it.

## Where the work happens

Each root gets one work folder, right in the root folder:
`<root folder>/~asobia-restore-<op id>/`, with `stage/` and `old/` inside.
Being inside the root folder, and with no link on the way, it is on the
same volume as every target, so every move is a rename.

| Work file | What it is |
|---|---|
| `stage/<n>` | the new content for step `n`, laid out from the vault and checked |
| `old/<n>` | the file step `n` moved out of the way (the user's current file) |

`<n>` is the step's number in the journal: short names that never hit the
255-byte limit.

## The journal

`restores/<op id>.json` in the vault. Written through a draft with `fsync`
and a rename, like every vault file. It holds no absolute paths: roots are
stored in placeholder form, and paths are relative.

```json
{
  "format": 1,
  "op": "0193a5e2-...",
  "game": "steam-1245620",
  "target": "<snapshot id>",
  "pre_restore": "<snapshot id>",
  "state": "swapping",
  "roots": {"winAppData": {"resolved": "<winAppData>"}},
  "steps": [
    {"action": "make_dir", "root": "winAppData", "path": "Game/sub"},
    {"action": "remove", "root": "winAppData", "live": "Game/extra.sav", "old": "b3:..."},
    {"action": "replace", "root": "winAppData", "live": "Game/A.sav", "path": "Game/a.sav", "old": "b3:...", "new": "b3:..."},
    {"action": "add", "root": "winAppData", "path": "Game/sub/b.sav", "new": "b3:..."}
  ]
}
```

- `live` is the current file as the scan saw it (its letter case on disk);
  `path` is the snapshot's path. They differ only in letter case.
- `old` is the hash of the current file; the `pre_restore` snapshot holds
  the same object. `new` is the snapshot's object.
- Steps run in order: folders first (parents before children), then
  removes, replaces and adds.

States:

| State | Meaning | Recovery |
|---|---|---|
| `staging` | the work folders are being filled; no live file was touched | delete the staged files and the work folders |
| `swapping` | live files may be changed | roll back from `old`, then clean up |
| `rolled_back` | a rollback put everything back | clean up |
| `committed` | the result was checked and is final | finish the clean-up |

The journal is written as `staging` with every step before the first work
folder is made, rewritten as `swapping` before the first live file is
touched, and as `committed` after the result was checked. A rollback
rewrites it as `rolled_back` once the live files are back and before the
work folders are cleared. It is deleted when the clean-up is done.

## The steps of `restore`

1. Refusals (above), the plan, and the `pre_restore` checks.
2. Journal, state `staging`.
3. For each root, make the work folder. For each step with new content,
   write the object into `stage/<n>`, `fsync`, then read the file back and
   check its hash.
4. Journal, state `swapping`, with `fsync`.
5. The swap, step by step:
   - `make_dir`: create the folder;
   - `remove`: rename the live file to `old/<n>`;
   - `replace`: rename the live file to `old/<n>`, then `stage/<n>` to the
     target path;
   - `add`: rename `stage/<n>` to the target path.

   Before every rename, the destination is checked to be free; a rename
   never replaces a file.
6. Check: every snapshot file is on disk and hashes to its object; every
   removed file is gone. If not, roll back and report the first file that
   is wrong.
7. Journal, state `committed`.
8. Clean up: delete each `old/<n>` whose content still hashes to its `old`
   object; remove the empty work folders; delete the journal.

Any error before step 7 rolls back right away, and `restore` returns that
error. If the rollback fails too (the disk is gone), the journal stays and
recovery finishes it later. If the rollback has to keep a file (see below),
the error is still what `restore` returns; the kept file is in the work
folder, which stays. Reporting it with the error is not done yet.

## Rollback

Rollback looks at the disk, not at how far the journal says it got, so it
can run any number of times, also after a crash in the middle of a
rollback. It runs only from state `swapping`; from `staging` there is
nothing live to undo. Steps are undone last first:

- `add`: if the target file is there and `stage/<n>` is not, and the file
  hashes to `new`, it is ours: delete it.
- `replace`: if `old/<n>` is there: delete the target file if it hashes to
  `new`; then, if the target place is free, rename `old/<n>` back to
  `live`.
- `remove`: if `old/<n>` is there and the place is free, rename it back.
- `make_dir`: remove the folder if it is empty.

Then the journal is rewritten as `rolled_back`, the staged files are
deleted (they were created by this restore and are copies of vault
objects) and the empty work folders removed. Without the `rolled_back`
state, a crash while clearing the work folders would leave a `swapping`
journal without work folders, which recovery must read as "the root
folder moved" (the crash test of recovery found this).

## What is deleted, and when

The save engine never deletes a file it did not create, with one exception
here: a user's file moved to `old/`. It is deleted only

- after the journal says `committed` (the result was checked), and
- after its content was hashed again and found equal to its `old` object,
  which is held, intact, by the `pre_restore` snapshot.

A file in `old/` that fails the check is kept, with its work folder, and
reported (`kept` in the summary). Rollback never deletes anything from
`old/`: a file it cannot put back (the place was taken in the meantime)
stays there and is reported too. Such a leftover work folder is never
deleted automatically; it is for a human to look at.

## Crash recovery

`Vault::recover_restores(places)` handles every journal in `restores/`:

- unreadable journal, or a format it does not know: an error; the journal
  stays and restores stay blocked;
- `staging`: delete the staged files, remove the work folders, delete the
  journal;
- `swapping`: rollback, as above;
- `rolled_back`: clear the work folders, delete the journal;
- `committed`: the clean-up of step 8.

If a root's work folder is missing while the journal says `swapping`, the
placeholder now points at another folder (the user moved Documents): the
journal is not touched and recovery reports an error rather than move
files in the wrong place. In the other states a missing work folder only
means it was never made or is already cleaned up.

The crash tests (`crash_tests.rs`) stop the file system after N
operations, for every N through a whole restore, then recover with the
real file system: the files are always exactly the state before or the
snapshot, no work folder is left, and the vault passes `verify`. Another
test crashes the recovery itself at every step and recovers again.

## Not done yet

- Modification times are not restored: restored files get the current
  time. The policy (keep the snapshot's time or not) waits for spike S3
  (how store clouds react).
- Folders are not part of a snapshot. Empty folders the restore leaves
  behind after removing files stay; folders it created are removed again
  only by a rollback.
- Recovery is not automatic on `Vault::open`: the daemon must call it.
- Nothing stops a snapshot (`capture_scan`) while a restore journal is
  unfinished; the daemon recovers first.
- Between the plan and the swap, a folder on the way could be swapped for
  a link by another program and a rename would follow it. Opening by file
  id needs `asobia-platform`, as for the scan.
- A work folder kept for a human sits in the root folder, so a rule that
  takes the whole root (`<home>/**`) would back it up like any other file.
  The scan does not know the name yet.
- Free disk space is not checked before staging; a full disk fails the
  staging and rolls back.
- A root folder that is a link (AppData moved with a junction) is refused,
  although the scan reads it.
- On Windows a rename is durable only as far as NTFS makes it (see
  "What crash means" in `saves-invariants.md`).
