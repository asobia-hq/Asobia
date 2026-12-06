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

1. Checks the game is not running (not the save engine's job). For a
   Steam game it also checks, read-only, whether Steam runs, and says so
   in the options (`StoreClient`, see "Steam Cloud's folder (D27)"). The
   command line holds the game's launch lock for the whole restore (so no
   `asobia launch` follows the game and none starts meanwhile), and also
   refuses while any process runs from the game's folders, the same check
   a launch makes before it starts (`saves.game_running`). The lock alone
   is not enough: it dies with the `asobia launch` process, and a launch
   that stopped following the game (killed, `tracking_lost`,
   `game_not_seen`, an exit it could not be sure of) leaves the game
   running. A restore under a running game would be overwritten when the
   game exits and writes its state. The folders are the game's own (from
   `launch add`); a game Asobia knows no folder of cannot be checked.
2. Scans the current state with the game's rules (`scan`).
3. Shows the user the plan: `Vault::plan_restore(target, scan, places)`
   (`plan_restore_with` with the options).
   Nothing is changed by a plan; it only lists folders and reads files.
4. Takes a `pre_restore` snapshot of the same scan
   (`capture_scan` with kind `pre_restore`). It must be complete.
5. Restores: `Vault::restore(target, pre_restore, scan, places)`
   (`restore_with` with the options).

Undo is the same call with the `pre_restore` snapshot as the target (and a
new `pre_restore` of the state the restore made).

At start-up, once its first scan is in (it brings the Steam account ids),
the daemon settles every game's journals with
`Vault::recover_restores_of(game, places)`, each with that game's own
placeholders (its `<root>`, `<base>` and ids), and settles a game's
journals again before any saves call of that game. (`Vault::recover_restores(places)`
does all games with one set of placeholders, as the command line does.)
Recovery needs the placeholders, because the journal holds no absolute
paths (see "The journal"); that is why it does not run inside
`Vault::open`. While a game has an unfinished journal, a new
restore of that game and a new snapshot of it (`capture_scan`) are
refused. Other games are not affected.

## What a snapshot covered

A restore must never remove a file the target snapshot did not look at.
So a snapshot records what it looked at, in two optional manifest fields
(`vault-format.md`):

- `rules`: every rule the scan used, as written, with `patterns`: the
  rule with its value placeholders filled in, one per combination of
  values (`<root>/userdata/<storeUserId>/remote` becomes
  `<root>/userdata/111/remote`). A rule that did not resolve on that
  computer has no patterns.
- `exclusions`: the exclusions the scan used.

A path is *covered* by a snapshot when one of its patterns matches it (the
path, or a folder above it, matches the whole pattern, as in the scan) and
none of its exclusions does. `capture_scan` writes both fields from the
scan report. A snapshot written file by file (`SnapshotWriter`) has
neither, and covers nothing.

The current scan covers paths the same way, with the rules and exclusions
the caller scanned with (the scan report carries them).

## The plan

The plan compares the target snapshot with the current files, root by
root:

| Plan list | Meaning |
|---|---|
| replace | in the snapshot, and a file is there now with other content |
| add | in the snapshot, and nothing is there now |
| remove | found by the scan now, not in the snapshot, and covered by it |
| unchanged | in the snapshot, and the file there has exactly this content |
| left alone | found by the scan, but the restore does not touch it (below) |
| not restored | in the snapshot, but outside what the current scan covers (below) |

**How the current files are found.** By the scan the caller passes, made
with the game's current rules and exclusions. The same scan becomes the
`pre_restore` snapshot, so every file the restore may move is in that
snapshot.

**Left alone**, never touched, even though the snapshot does not hold
them:

| Reason | When |
|---|---|
| `snapshot_incomplete` | the target snapshot is not complete: it may have lost a root or missed files, so nothing is ever removed |
| `not_covered` | no pattern of the target snapshot covers the file (a rule added or widened since, a rule that did not resolve then, a snapshot without the `rules` field) |
| `root_not_in_snapshot` | the file's root is not declared by the snapshot |
| `skipped_in_snapshot` | the snapshot recorded this path, or a folder above it, as skipped |
| `inside_vault` | a file of the vault itself |

**Not restored.** A snapshot file the current scan does not cover (its
path is excluded now, or no current rule reaches it) is not put back. If
it were, the restore would add a file the next scan cannot see, and undo
could never take it away again (invariant 5). Its current file, if any,
stays as it is.

A file is "unchanged" only when its content hashes to the snapshot's
object; size alone is not trusted. An unchanged file is not touched at
all, so it keeps the name it has, even where that name differs from the
snapshot's in letter case only (Windows).

**Letter case.** Snapshot files and current files are matched by name the
way this computer compares names (`Placeholders::case`). On Windows,
`Game/SAVE.sav` now and `Game/save.sav` in the snapshot are one file. If
its content differs, it is replaced and the restored file gets the
snapshot's name (undo gives the old name back). Where letter case counts,
they are two files: one added, one removed. When the rule says "same
name" but the two paths resolve to different real files, they are two
files.

A scan that is not complete (`ScanReport::looks_complete` is false) is
refused: a busy or unreadable file the scan missed could be overwritten
without being in the `pre_restore` snapshot.

## What is refused, before any change

All of these are checked before the first file is written anywhere:

| Refusal | Why |
|---|---|
| this game has an unfinished restore journal | recover (or abandon) first; two half states must never mix |
| the `pre_restore` snapshot is not of kind `pre_restore`, not complete, or of another game | invariant 3 |
| a file the restore would replace or remove is not in the `pre_restore` snapshot with the same content, or its object there is not intact | invariants 3 and 5: undo must be able to give it back |
| the current scan is not complete or stopped early | see above |
| a root whose placeholder form is not a folder placeholder alone (`<winAppData>`) | the scan writes only this form; anything else would be a guess |
| (not a refusal) files of the root `<root>` (the store's folder) or `<winDir>`: left as they are, listed in `client_owned`; the game's Steam Cloud folder with Steam closed is restored, with Steam running listed in `waiting_for_client` | invariant 12 and D27, see below |
| a path inside a store client's own folder | invariant 12, see below |
| a root the placeholders do not give, a root folder that is missing, or a root folder that is a link | a missing drive is not a place to write to; a link could lead anywhere |
| a folder on the way to a target file that is a link, or a file | links are never followed (invariant 9) |
| a target that is a folder or a link | a folder where a file should go is never replaced |
| a root or a target inside the vault | the vault never restores into itself |
| two target files that are one file on this computer | the second would land on the first |

Every target path is built with `RelPath::under` from the root folder,
and checked once more to start with the root folder.

**Threat model of the confirmation (review of 06.12.2026).** The token the
window confirms (`saves.restore.plan`, then `saves.restore`) is bound to
what the user saw: the plan, the files' sizes and times, every folder and
value the placeholders resolve to, and the file system identity of
`<root>` and `<base>` (`asobia-daemon`'s `launch/copies.rs`). That catches
the legitimate changes in between: the game moved (Epic rewrote its
manifest), its store's folder moved, a save changed. It does **not** defend
against a program of the same user replacing a folder at the same path
between the plan and the confirmation, or between the token check and the
writes: such a program can already write those saves directly, so this is
not a boundary Asobia defends.

### Store client folders (invariant 12)

Restore never writes into, or removes from, the `<root>` placeholder.
`<root>` is the store's own folder; for Steam it holds `userdata/`, which
belongs to the client and is synced by Steam Cloud. `<winDir>` is the
same: a save never lives in the Windows folder.

A snapshot may still hold files under `<root>` (almost every Steam game
copies `userdata/<id>/<appid>/remote`, `save-paths.md`): such files are
left as they are, and the plan lists them in `client_owned` ("the store's
own folder; its cloud puts them back"), so the window can say so. The
current files under those roots are left alone too
(`LeftAlone::StoreClientRoot`). The rest of the snapshot is restored as
usual. (Until 27.11.2026 a snapshot with any `<root>` file was refused as
a whole, so no Steam game's copy could be put back.) The one exception
follows.

### Steam Cloud's folder (D27)

Many games keep their saves only in Steam's storage API folder,
`<root>/userdata/<account>/<appid>/remote`; leaving it to Steam Cloud
means their copies could never be put back. Decision D27 (27.11.2026)
allows restoring there, exactly under these conditions:

- The folder is the game's own: `<appid>` is the game's `<storeGameId>`
  and `<account>` one of the `<storeUserId>` values of the placeholders
  (this computer's Steam accounts), as `steam_cloud::REMOTE_RULE` gives
  them. Without both values there is no cloud folder. Only files inside
  `remote` are written or removed; Steam's other files (`remotecache.vdf`
  next to `remote`, `config/`, another game's folder) stay
  `client_owned` or `StoreClientRoot`.
- The caller passes `RestoreOptions { store_client }`, and the save engine
  acts on it; it does not look at processes itself:

  | `StoreClient` | What happens to the cloud folder |
  |---|---|
  | `NotChecked` (the default; `plan_restore` and `restore` use it) | left alone, `client_owned`, as before D27 |
  | `SteamRunning` | planned, but its replaces, adds and removes are taken out of the plan and listed in `waiting_for_client`; the rest of the copy is restored. The same restore once Steam is closed puts them back |
  | `SteamClosed` | restored like any save folder |

- Everything else of a restore holds there too: the files it replaces or
  removes are in the complete `pre_restore` snapshot first, undo puts them
  back, drafts sit next to their targets, every move is checked.
- Restore never makes Steam's own folders: when `userdata/<account>/<appid>`
  is missing, that account's cloud files stay `client_owned`. It may make
  `remote` and folders below it.
- The work folder of `<root>` is `~asobia-restore-<op>` at the top of
  Steam's folder, as for every root; it holds the files moved out of the
  way only while the restore runs and is removed at the end.
- On Linux Steam's `userdata` is a client folder of `<home>` or `<xdgData>`
  (table below); the cloud folder through `<root>` is the one way in.
  Through any other placeholder it stays refused.
- Recovery of a journal with steps in `<root>` checks that every one of
  them lies inside the cloud folder (folders: the folder itself or below)
  with the placeholders it is given; otherwise the journal is refused
  (`ProtectedRoot`) and stays. Recovery does not ask about Steam: putting
  back the state before the restore, or finishing one that was checked, is
  safer than leaving half of each.

**The daemon** checks, right before the plan and again right before the
restore, whether any process runs from Steam's folder (or, where the OS
hides a process's path, one named like Steam's programs), read-only; it
never closes Steam. Steam can still start between the check and the end of
the restore; the save engine cannot see it.

**The risk, told to the author:** Steam Cloud keeps its own record of
which files it last synced (`remotecache.vdf`, which restore does not
touch). When Steam starts after a restore, it finds the files changed and
either uploads them or, if the cloud also changed since, asks which
version to keep ("Cloud Sync Conflict"). Picking the cloud's version there
throws the restored files away (the undo copy still has them). Modification
times are not restored (see "Not done yet"), so the restored files look
newer than the cloud's.

Client folders can also be reached through allowed placeholders. Restore
refuses any path (to write or to remove) inside one of these, compared
part by part, ignoring letter case, from the real folder of the
placeholder, whichever placeholder the path came through:

| Placeholder | Client-owned folder |
|---|---|
| `<winLocalAppData>` | `Packages/*/SystemAppData/wgs` (Xbox and Game Pass cloud saves) |
| `<winLocalAppData>` | `EpicGamesLauncher` |
| `<home>` | `.steam/steam/userdata`, `.steam/root/userdata`, `.local/share/Steam/userdata`, `.var/app/com.valvesoftware.Steam/.local/share/Steam/userdata` |
| `<xdgData>` | `Steam/userdata` |

The list lives in `restore/plan.rs` (`CLIENT_FOLDERS`) and grows with the
stores Asobia knows.

`<base>` (the game's install folder) is allowed. The install folder
belongs to the game, and some games keep their saves there. Files that a
store client puts into a save folder (`steam_autocloud.vdf`) should be
excluded by the rules; an excluded file is never in a snapshot, never
covered and never in the scan's file list, so restore never touches it.

## Where the work happens

Two kinds of work files, both named after the restore (`<op>` is its id):

| Work file | What it is |
|---|---|
| `<target folder>/~asobia-restore-<op>-<n>.part` | the new content for step `n` (a *draft*), laid out from the vault and checked, right next to its target |
| `<root folder>/~asobia-restore-<op>/old/<n>` | the file step `n` moved out of the way (the user's current file) |

A draft is made in the folder of its target, so on NTFS it inherits that
folder's permissions (a `Packages/<app>/LocalState` folder gives its files
the app's access rights; a draft made elsewhere would carry the wrong
ones). `old/` is in the root folder; a file moved there keeps its own
permissions, and gets them back when it moves back. With no link on the
way, both are on the same volume as the target.

`<n>` is the step's number in the journal: short names that never hit the
255-byte limit. The scan passes over every name that starts with
`~asobia-restore-`, so a draft or a kept work folder never ends up in a
snapshot.

File attributes of a replaced file (read-only, hidden, the Unix mode) are
not carried over to the restored file; it gets the folder's defaults.

### Moving without replacing

Every move of a restore (a draft into place, a live file to `old/`, a file
back from `old/`) must never replace a file that is there. Checking first
and then renaming leaves a gap: a game or a sync tool writing in between
would be overwritten, because a rename replaces on Windows. So a move is
`Fs::move_no_replace`: make a hard link under the new name (which fails if
the name is taken), then remove the old name. A crash between the two
leaves both names on the same content; rollback and recovery treat that
as "moved" (see "Rollback").

Where the file system has no hard links (FAT, exFAT), the move falls back
to check-then-rename; the gap is not closed there. The restore counts such
moves (`unguarded_moves` in the summary). Export still uses check-then-
rename and could use the same move.

"Is the destination free" never follows links: a dangling link is not free.

## The journal

`restores/<game key>/<op>.json` in the vault. Written through a draft with
`fsync` and a rename, like every vault file. It holds no absolute paths:
roots are stored in placeholder form, and paths are relative.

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
| `staging` | folders and drafts are being made; no live file was touched | delete the drafts, remove the folders it made |
| `swapping` | live files may be changed | roll back, then clean up |
| `rolled_back` | a rollback put everything back | clean up |
| `committed` | the result was checked and is final | check again, then clean up |
| `cleared` | the work folders are emptied; only removing them is left | remove the empty work folders |

The journal is written as `staging` with every step before anything is
made; as `swapping` before the first live file is touched; as `committed`
after the result was checked; as `rolled_back` by a rollback once the live
files are back; and as `cleared` once every file to delete is deleted,
before the empty work folders are removed. It is deleted at the very end.

The `cleared` state is why a missing work folder means something: in
`swapping`, `rolled_back` and `committed`, the work folder of every root
with steps exists (it is made before `swapping` and removed only after
`cleared`). If one is missing, the placeholder points elsewhere now (the
user moved Documents) or someone deleted the folder. Recovery then touches
nothing, keeps the journal and reports it (`WorkFolderMissing`). In
`staging` a missing work folder only means it was not made yet; nothing of
the user's is ever in a work folder in that state.

## The steps of `restore`

1. Refusals (above), the plan, and the `pre_restore` checks.
2. Journal, state `staging`.
3. For each root with steps, make the work folder. Make the folders of the
   `make_dir` steps. For each step with new content, write the object into
   its draft, `fsync`, then read the file back and check its hash.
4. Journal, state `swapping`, with `fsync`.
5. The swap, step by step:
   - `remove`: move the live file to `old/<n>`;
   - `replace`: move the live file to `old/<n>`, then its draft to the
     target path;
   - `add`: move its draft to the target path.
6. Check: every snapshot file the plan restores or found unchanged is on
   disk and hashes to its object; every removed file is gone. If not, roll
   back and report the first file that is wrong.
7. Journal, state `committed`.
8. Clean up as recovery does for `committed` (below).

Any error before step 7 rolls back right away, and `restore` returns that
error. If the rollback had to keep files, the error is
`RestoreRolledBack`, which carries the first error and the kept files. If
the rollback fails too (the disk is gone), the journal stays and recovery
finishes it later.

## Rollback

Rollback looks at the disk, not at how far the journal says it got, so it
can run any number of times, also after a crash in the middle of a
rollback. First every draft of the restore is deleted (drafts are made by
this restore and are copies of vault objects). Then steps are undone, last
first:

- `add`: if the target file is there and hashes to `new`, it is the
  restored file: delete it.
- `replace`: if `old/<n>` is there: delete the target file if it hashes to
  `new`; then move `old/<n>` back to `live`. If `live` is taken: when it
  hashes to `old`, it is the same file under two names (a crash between
  link and unlink), so `old/<n>` is only a second name and is removed;
  otherwise `old/<n>` stays and is reported as kept.
- `remove`: like the second half of `replace`.
- `make_dir`: remove the folder if it is empty.

From `staging`, only the drafts and the `make_dir` folders are undone.

## What is deleted, and when

The save engine never deletes a file it did not create, with one exception
here: a user's file moved to `old/`. It is deleted only

- after the journal says `committed`, and
- after the live files were checked again: the target of the step holds
  `new` (for `replace`) or nothing is at the live path (for `remove`),
  and
- after this vault was checked to hold the `old` object intact, and the
  file in `old/` hashes to it.

On any doubt the file stays and is reported (`kept`). A draft still there
after `committed` is never deleted either: it means the move into place
was lost (a power cut on Windows, where folder syncs do nothing), so it is
kept and reported. Rollback never deletes anything from `old/` except a
second name of a file that is back in place. A work folder with kept files
is never deleted; it is for a human to look at.

## Crash recovery

`Vault::recover_restores(places)` handles every journal in `restores/`,
one game at a time. One journal that cannot be settled is reported in its
`Recovered` entry and does not stop the others:

- unreadable journal, or a format it does not know: an error; the journal
  stays;
- `staging`: delete the drafts, remove the folders it made and the work
  folders;
- `swapping`: rollback, as above;
- `rolled_back`: clean up;
- `committed`: the checks of "What is deleted", then clean up;
- `cleared`: remove the empty work folders.

While a journal is pending or abandoned, retention keeps its target and
its `pre_restore` snapshot, so garbage collection keeps their objects
(`retention-and-gc.md`, reason `UnfinishedRestore`). Neither ever touches
`restores/`; the work folders are outside the vault.

A journal that cannot be settled blocks restores and snapshots of its game
only. `Vault::abandon_restore(game, op)` is the way out: it changes no
save file and deletes nothing, keeps every work folder and draft, renames
the journal to `<op>.abandoned.json` (no longer pending), and reports the
undo snapshot and where to look for leftovers. The user can then restore
the `pre_restore` snapshot.

An abandoned journal stays until the user removes it. It still holds its
target and its `pre_restore` snapshot against retention, because the
leftovers it lists may still need them. `Vault::abandoned_restores()`
lists the abandoned journals. `Vault::forget_abandoned_restore(game, op)`
deletes the file `<op>.abandoned.json`, and nothing else: no save file, no
work folder, no snapshot. From then on retention judges the two snapshots
by its usual rules. Only the user decides that; nothing calls it on its
own. An abandoned journal that cannot be read keeps retention away from
its whole game (it could name any snapshot) until it is forgotten.

The crash tests (`crash_tests.rs`) stop the file system after N
operations, for every N through a whole restore, then recover with the
real file system: the files are always exactly the state before or the
snapshot, no work file is left, and the vault passes `verify`. Another
test crashes the recovery itself at every step and recovers again.

## Not done yet

- Modification times are not restored: restored files get the current
  time. The policy (keep the snapshot's time or not) waits for spike S3
  (how store clouds react).
- Folders are not part of a snapshot. Empty folders the restore leaves
  behind after removing files stay; folders it created are removed again
  only by a rollback.
- Recovery is not automatic on `Vault::open`: the caller must call it. The
  daemon does, game by game with each game's placeholders
  (`Vault::recover_restores_of`), once its first scan is in and before
  every saves call of a game; the command line has `asobia vault recover`.
- Between the plan and the swap, a folder on the way could be swapped for
  a link by another program and a move would follow it. Opening by file
  id needs `asobia-platform`, as for the scan.
- Free disk space is not checked before staging; a full disk fails the
  staging and rolls back.
- A root folder that is a link (AppData moved with a junction) is refused,
  although the scan reads it.
- On Windows a rename is durable only as far as NTFS makes it (see
  "What crash means" in `saves-invariants.md`); the check after `committed`
  is what catches a lost rename.
- The list of client folders is short; it only knows Steam, Xbox and Epic.
- The command line (`asobia restore`) does not check Steam and so never
  writes into Steam Cloud's folder (`StoreClient::NotChecked`); only the
  daemon does.
