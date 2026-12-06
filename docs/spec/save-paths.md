# Save paths: rules, placeholders and the walk

How Asobia gets from a rule like `<winAppData>/Game/*.sav` to the list of
files that goes into a snapshot. Taking a snapshot only reads the game's
files; it never changes them (invariant 1 in `saves-invariants.md`).

Code: `crates/asobia-saves`, modules `rules` (reading rules), `placeholders`
(filling them in), `glob` (matching names), `scan` (finding files) and
`capture` (reading them into the vault). The known folders of the computer
come from `asobia-platform` (`known_folders.rs`).

## The three steps

1. **Rule.** A text pattern that starts with a placeholder:
   `<winAppData>/EldenRing`, `<base>/saves/*.sav`,
   `<root>/userdata/<storeUserId>/1245620/remote`. The syntax follows the
   ludusavi manifest, so almost all of its paths can be used as they are
   (the differences are listed under "Paths from the ludusavi manifest").
2. **Expansion.** The placeholders get real values on this computer, for
   this game. The first placeholder becomes the snapshot's *root*; the rest
   of the rule becomes a pattern relative to it.
3. **Scan, then read.** The scan lists matching files without reading them
   and reports what it found (count, size, warnings). Only then, if the
   caller agrees, the files are read into the vault. A rule that matches
   far too much can be stopped before a single byte is copied.

## Rules

- Parts are separated by `/`. A trailing `/` is ignored.
- The first part is a *folder placeholder* and nothing else (table below;
  `Anchor` in the code).
- The other parts are names, which may contain:
  - *value placeholders* (`<game>`, `<storeUserId>`, `<storeGameId>`,
    `<osUserName>`; `Var` in the code), anywhere in a part;
  - `*` (any run of characters, also none) and `?` (exactly one
    character), which never match across `/`;
  - `**` as a whole part: any number of folders, also none.
- `.` and `..` parts, empty parts, and characters Windows forbids in names
  (`\ : < > " |` and control characters) are refused when the rule is read.
- `[` and `]` are plain characters, not character classes.

### Why our own matcher

The wildcards are matched by a small matcher of our own
(`crates/asobia-saves/src/glob.rs`), not by a crate such as `globset`:

- **It matches during the walk, one folder at a time.** `globset` checks
  a whole path that is already known, so the scan would have to list
  everything below a root first and filter afterwards. Ours knows after
  each folder whether the rule can still match below it, and never enters
  a folder that cannot. A rule like `<winDocuments>/**/*.sav` in a shared
  folder must not read thousands of other programs' files. Every `**`
  keeps a set of positions in the rule instead of trying each choice in
  turn, so a folder costs one step however many `**` a rule has.
- **Brackets are plain characters.** Glob crates read `[...]` as a
  character class; real save folders have brackets in their names, and
  a class would never match them (see "Where our rules and ludusavi's
  paths differ").
- **Letter case follows the computer** (see "Letter case"): no case on
  Windows, exact on Linux, decided per scan rather than per compiled
  pattern.
- **It says when a rule takes a whole known folder** (`*`, `?` and dots
  name nothing of their own, so `*.*` is every file, as on Windows),
  which the scan turns into the "whole known folder" warning.
- It is small (three special tokens, no regular expressions) and needs no
  new dependency.

### Folder placeholders

The files a rule finds are stored under a root named like its folder
placeholder without the brackets: `<winAppData>` gives the root
`winAppData`.

| Placeholder | What it is |
|---|---|
| `<root>` | the store's own folder; for Steam, the Steam install folder (where `userdata` lives) |
| `<base>` | the game's install folder |
| `<home>` | the user's home folder |
| `<winAppData>` | `%APPDATA%` (Roaming) |
| `<winLocalAppData>` | `%LOCALAPPDATA%` |
| `<winLocalAppDataLow>` | `AppData\LocalLow` |
| `<winDocuments>` | Documents (may live in OneDrive) |
| `<winPublic>` | the shared Public folder (`%PUBLIC%`) |
| `<winProgramData>` | `C:\ProgramData` |
| `<winDir>` | `C:\Windows` |
| `<xdgData>` | `$XDG_DATA_HOME`, by default `~/.local/share` |
| `<xdgConfig>` | `$XDG_CONFIG_HOME`, by default `~/.config` |

The values come from the operating system (`SHGetKnownFolderPath` on
Windows), not from gluing strings together: Documents can be moved to
another drive or to OneDrive. A placeholder this computer does not have
(`<xdgData>` on Windows, `<base>` for a game that is not installed) makes
the rule *unresolved*: it is reported and skipped, not an error. A folder
the computer does have but cannot find right now (Documents on a drive
that is not plugged in) is different: rules starting there are unresolved
as a failure, and the snapshot says it is incomplete. If no rule of a scan
applies at all, the snapshot is incomplete too: nothing was looked at.

In a manifest the root keeps the placeholder form: `"winAppData":
{"resolved": "<winAppData>"}` (the field is called `resolved` for
historical reasons; today it always holds the placeholder itself).
Absolute paths with a user name never get into the vault.

### Value placeholders

`<game>`, `<storeUserId>`, `<storeGameId>` and `<osUserName>` stand for
one name each. A value placeholder may have several values (two Steam accounts give
two `<storeUserId>` values); the rule then expands once per value, at most
64 combinations. Every value must be a plain name (the `RelPath` rules in
`vault-format.md`, one part only), so it can never add a `/`, a `..` or a
wildcard to the rule.

A value placeholder with no value makes the rule unresolved, and the
snapshot incomplete. It is never turned into `*`: `<winDocuments>/<game>`
without a game name would otherwise back up every folder in Documents.
And it is a failure, not "no saves": a Steam rule
(`<root>/userdata/<storeUserId>/...`) whose account id was not given
would otherwise give an empty snapshot that says it is complete. Whoever
applies a rule with a value placeholder must give its values.

### Letter case

On Windows (and for Windows games in general) a rule matches names in any
letter case, the way NTFS compares names. On Linux it matches exactly. The
computer's rule comes from `asobia-platform`. Either way, the manifest
records each name as it is on disk, not as the rule spells it.

### From a folder back to a rule

When the user points at a folder by hand, the folder is turned into a rule
right away: the deepest folder placeholder that contains it, plus the rest
(`...\AppData\Roaming\Game` becomes `<winAppData>/Game`). A folder
outside every known folder, or with a name that breaks the `RelPath` rules,
cannot become a rule; the user is told so.

## The scan

For each expanded rule, starting at its root folder:

- A part of the rule matches the entries of a folder by name.
- When the whole rule has matched, a file is taken; a folder is taken with
  everything inside it, at any depth.
- **Links are never followed.** A symbolic link, a junction or any other
  entry that is neither a plain file nor a plain folder is never entered.
  Only the root folder itself is taken as the operating system gives it.
- A name that breaks the `RelPath` rules (for example `aux.sav`, or a name
  that is not valid Unicode) cannot be stored, and a folder with such a
  name cannot be entered.
- Such an entry (a link, or an odd name) is recorded as skipped, with
  reason `not_a_file` or `unsupported_name`, when saves are surely behind
  it: the rule names it outright (`<winAppData>/Game`, and `Game` is a
  junction), or it completes the rule. Both reasons are failures: people
  move save folders to another drive with a junction, and an empty backup
  must never look like a good one. Met only through a wildcard with more
  rule to come (`<home>/*/Game`, and the wildcard meets a link), the entry
  is passed over, like any folder where nothing matches: every Windows
  profile holds old junctions (`Application Data`, `My Music`), and
  recording them would make every such rule incomplete forever. A save
  behind a link reached that way is not noticed; that is the price.
- Exclusions: patterns in the same syntax without a placeholder, matched
  against the path inside the root, that is, from the placeholder folder
  on, not from the folder the rule names. So `cache` excludes only
  `<winAppData>/cache`; to exclude a `cache` folder anywhere, write
  `**/cache`. An excluded file or folder is recorded as skipped with reason
  `excluded`; the scan does not enter an excluded folder.
- Names that start with `~asobia-restore-` are passed over without a
  record: they are a restore's own drafts and work folders
  (`restore.md`), never saves.
- Folders that must never be entered (the vault itself, when it sits
  inside a save folder) are recorded as `excluded` too. If the root folder
  itself is inside such a folder, it is reported as *lost* (below).
- A folder that cannot be listed is recorded as skipped with reason
  `read_error`, which makes the snapshot incomplete. A game that has not
  saved yet is no problem: its folder is simply not there among the
  root's entries. But the root folder itself is a placeholder folder the
  computer has, so a root that is missing or cannot be listed means a
  drive that is not there. It has no path to be recorded under; the scan
  reports it as *lost*, which makes the snapshot incomplete.
- A file deleted while its folder is being listed (a game's temporary
  file) is left out; it is gone.
- The same file reached twice (two rules, or `<home>/AppData/Roaming/Game`
  and `<winAppData>/Game`) is taken once, under the first rule that found
  it. Two paths count as the same file only when they are equal byte for
  byte, so two different files are never mistaken for one. Two names that
  differ only in letter case (possible in a case-sensitive folder) are
  both reported; the snapshot stores the first and, since Windows could
  not restore both, says it is incomplete.
- The scan goes at most 64 folders deep below a root. Deeper folders are
  reported as *lost* (the snapshot is then incomplete); saves are never
  that deep, and the limit keeps a strange tree from crashing the scan.

### Warnings and limits

The scan never refuses on its own; it reports, and the caller (in the end,
the user) decides:

| Warning | When |
|---|---|
| whole known folder | a rule is a folder placeholder with nothing after it, or with only `**`, `*`, `?` and dots (`<winDocuments>`, `<home>/**`, `<home>/**/*.*`) |
| many bytes | the files found add up to more than the byte limit |
| many files | more files than the file limit; **the scan stops there** |

A scan that stopped early cannot be turned into a snapshot (it would miss
files). The caller scans again with a higher limit once the user agrees.

A rule that cannot be expanded because it has more than 64 combinations
makes the snapshot incomplete: it applies, and nothing of it was looked
at. A rule whose placeholder this computer or game does not have is
normal and does not.

## Where a game's rules come from

A game's rules come in layers (decision D10). The daemon asks them in
this order:

| Source | Code | When it is used |
|---|---|---|
| `user` | the database's `save_config`, else the games file (`games.json`) | always, alone: rules a person wrote or picked are never mixed with guesses |
| `steam_cloud` | `asobia_saves::steam_cloud`, from the copy's Steam Cloud setup in `appinfo` | for a Steam game without rules of the user's |
| `ludusavi` | `asobia_saves::ludusavi`, the manifest downloaded on this computer | for a game without rules of the user's: a Steam game by its app id; an Epic game by its title, else its install folder's name (both loosely), only when exactly one entry fits, with the rules for Epic or for any store; a game added by hand by what the user said it is |

**How the two guessed layers merge.** Steam Cloud and ludusavi are joined,
not ranked: the game gets every rule of both, each kept once (two rules
are the same when their text is equal), Steam Cloud's first. A copy that
holds a few files too many costs some disk; a copy that misses the save
loses the player's progress (task 3). Neither layer can take a rule away
from the other, and neither has exclusions. Each rule remembers every
layer that gave it, so the window can say where the saves are and why
("from Steam Cloud", "from the ludusavi list").

A layer that has nothing for the game adds nothing. A game without rules
from any layer has unknown saves: a launch asks first
(`launch.unknown_save_paths`).

Rules a guessed layer gives are never a whole known folder: a rule that is
a folder placeholder alone, or a placeholder with only `**` and names of
wildcards and dots after it (`<base>`, `<winDocuments>/**`,
`<home>/**/*.*`: `*.*` is every file), is dropped and counted with the
reason `whole_folder`. A Steam Cloud root that is itself a shared folder
(`WinSavedGames`, `MacAppSupport`, `MacDocuments`) needs a name of the
entry's own after it too. A whole game folder can be many gigabytes; only a person
may ask for it.

Nor do they walk a shared folder deep: a rule with `**` before any name of
its own (`<home>/**/*.sav`, `<winDocuments>/*/**/save.dat`) would pick up
every game's files there, so it is dropped with the same reason
(`SaveRule::walks_shared_folder`; decision of the author 27.11.2026 after
the red team). The game's own install folder may be walked deep
(`<base>/**/*.sav`).

## Paths from Steam Cloud (layer 1)

Module `steam_cloud` turns the Steam Cloud setup of one app into rules.
Steam keeps that setup in `appinfo` (section `ufs`); the Steam provider
reads it and hands it over as plain text in `CopyRecord.cloud`
(`docs/spec/providers.md`), and this module alone decides what it means.

**Steam Cloud API storage.** Every app whose `ufs` has a quota or a file
count above 0 (`cloud.store_cloud` is true) gets the rule
`<root>/userdata/<storeUserId>/<storeGameId>/remote`: games that save
through Steam's own storage API keep their files there, and for the
others the folder is simply missing (no files, no failure).

**Auto-Cloud files** (`ufs.savefiles`). Each entry has a `root`, a `path`
inside it, a file `pattern`, `recursive` and `platforms`:

1. `platforms`: an entry that lists platforms and names neither this
   computer's (`Windows`, `Linux`, `MacOS`) nor `all` is skipped
   (`other_platform`, not a failure). No list means every platform.
2. Root overrides (`ufs.rootoverrides`): the first override whose `root`
   equals the entry's root (letter case ignored) and whose `os` matches
   this computer (`oscompare` `=` or missing: the same OS; `<>`: any
   other) applies: its `useinstead` becomes the root, its `addpath` goes
   between the root and the path, and its `pathtransforms` replace text
   in the path (`find` to `replace`, each once, in order; an empty `find`
   is skipped).
3. The root becomes a folder placeholder:

   | Steam root | Rule start |
   |---|---|
   | `gameinstall` | `<base>` |
   | `WinMyDocuments` | `<winDocuments>` |
   | `WinAppDataLocal` | `<winLocalAppData>` |
   | `WinAppDataLocalLow` | `<winLocalAppDataLow>` |
   | `WinAppDataRoaming` | `<winAppData>` |
   | `WinSavedGames` | `<home>/Saved Games` |
   | `WindowsHome`, `LinuxHome`, `MacHome` | `<home>` |
   | `LinuxXdgDataHome` | `<xdgData>` |
   | `LinuxXdgConfigHome` | `<xdgConfig>` |
   | `MacAppSupport` | `<home>/Library/Application Support` |
   | `MacDocuments` | `<home>/Documents` |

   Any other root (`SteamCloudDocuments`, whose folder Steam does not
   document for Windows, or a name we do not know) refuses the entry
   (`unknown_root`).
4. The path: `\` becomes `/`, leading, trailing and doubled `/` go.
   `{64BitSteamID}` and `{Steam3AccountID}` become `<storeUserId>` (it
   holds both forms of every account's id, so each form finds only its own
   folders). Any other `{...}` refuses the entry (`unknown_variable`).
5. The pattern joins the path: `*` alone takes the whole folder
   (`<root>/<path>`); otherwise `<root>/<path>/<pattern>`, with `**/`
   before the pattern when `recursive` is 1. An empty pattern counts as
   `*`.
6. The text goes through `SaveRule::parse`; a refusal keeps the entry
   with the reason (`bad_rule`). A whole known folder is dropped
   (`whole_folder`, above).

Nothing is dropped silently: each entry that gives no rule is reported
with its reason, so the window can say the Steam layer was partial. The
provider reads at most 64 entries and 64 overrides per app, each text at
most 1024 bytes; an app over those limits is read without its Auto-Cloud
entries, and says so (`too_many_entries`).

Counted on a real Steam folder (November 2026): of about 1 200 games,
about 570 use Steam Cloud, about 350 of them list Auto-Cloud files, and
about 220 only Steam's storage API. The entries' roots are mostly
`gameinstall`, `WinAppDataLocal`, `WinAppDataLocalLow` and
`WinMyDocuments`; paths use `\` about one time in fifteen.

## Paths from the ludusavi manifest

Module `ludusavi` reads the manifest from bytes or a reader the caller
hands over (the data is downloaded on the user's computer and is never
part of the repository or a release). Reading the full file takes a few
seconds, so it runs on a worker thread, never on the thread that answers
the window, and the result is kept.

### Getting the file (layer 2 in the daemon)

The daemon (`crates/asobia-daemon/src/ludusavi.rs`) keeps one copy in the
data folder, `cache/ludusavi/manifest.yaml`, with its ETag and the time
it was last checked in `state.json` next to it:

- At start, on a thread of its own: a copy checked less than 24 hours ago
  is read as it is. Otherwise the network module asks
  `https://raw.githubusercontent.com/mtkennerly/ludusavi-manifest/master/data/manifest.yaml`
  (the project's own published file; the only host this asks) with
  `If-None-Match` (and `If-Modified-Since` when the server gave a date).
  A `304` keeps the copy. A `200` goes into a draft, at most
  `MAX_MANIFEST_BYTES` (64 MiB; the download stops one byte later), within
  10 minutes at no less than 16 KiB/s on average. The draft replaces the
  copy only once it reads as a manifest; a file that does not read, a
  failure or a timeout keeps the old copy, and the next start asks again
  an hour later at the earliest.
- **The daemon does not keep the parsed manifest.** Parsed, 53 000 games
  cost about 100 MB of memory for a library that asks about a few hundred.
  Next to the copy the daemon keeps `index.bin` (about 8 MB;
  `crates/asobia-daemon/src/ludusavi_index.rs`): per game its name,
  install folders, Steam ids and rules, and sorted tables of keys (Steam
  id, hash of the loose name, hash of the loose install folder). The
  daemon reads the verified file into memory (8 MB, not the file at each
  lookup: bytes that were checked cannot change under it) and answers a
  lookup by a binary search and the records found, decoded one by one
  against a memory budget (32 MiB). The whole YAML is read only to make
  the index, once per copy: the copy is read once into memory and that one
  snapshot is both hashed and parsed. The index names the hash of the copy
  it came from, ends with its own hash, and its tables and records are
  checked when it is loaded; one that does not match, or does not decode,
  is made again from the copy and never trusted. A lookup the index cannot
  answer (over the budget, or an index that does not fit itself, which then
  goes out of use and is removed) is answered the old way, from the copy
  (checked against the same hash), whole, never in part. If the file cannot
  be put in place, the index just made is used from memory. A leftover
  `.part` draft is removed only when it is older than ten minutes (it may
  be another process's). The ETag is stored with the hash of the copy it
  belongs to and offered only for that copy. Aliases, refused paths,
  registry keys and notes are not kept (no lookup of the daemon asks for
  them).
- No copy and no download: the manifest is "unavailable"; Steam Cloud
  still works. Until it is read (a few seconds after start), launches use
  Steam Cloud alone.
- Network is on by default (decision D11); there is no switch of its own
  yet (the trailer switch does not cover it).
- A cache folder that is a link or a junction is not used. Nothing is
  deleted but this module's own drafts.

Measured in November 2026: about 17.8 MB, downloaded in some seconds,
read in about 1.4 s (release build). Of 372 games of a real Steam
library, the two layers together knew 289 (26 from Steam Cloud alone,
65 from the manifest alone, 198 from both); 83 stay unknown.

**Matching a Steam game:** every entry that lists the app id (main or
extra id) gives its rules that apply on this system for a game from
Steam (`when`), whatever their tags (saves, config, none: a copy of a
config file costs little). An app id several entries share gives the
rules of all of them. `<game>` gets the install folder names of every
entry that gave a rule.

### Reading the file

- Each file path goes through `SaveRule::parse` unchanged. A path it
  refuses is kept with the reason, never dropped, so a game whose paths
  are all refused shows up as "paths unknown", not as "nothing to back up".
- A path under `files` that starts with `HKEY_` is a registry key listed
  in the wrong place. It is counted as a registry key, not refused.
- Registry keys are kept and counted, not read. Their text is not checked;
  whatever reads the registry later must check it.
- A game whose value does not fit the manifest's schema (a list where a
  map belongs, a negative id, a key listed twice) is left out on its own,
  with the reason. Missing and null values mean "empty". Only a file that
  is not YAML, is not a map of games, lists a game name twice, uses a
  non-text key, or breaks the size limits is refused as a whole.
- `when` is a filter: a rule whose every condition names another
  operating system or store is not scanned (thousands of `<home>` rules
  are marked Linux or Mac only). A condition without a field we know holds
  everywhere. The manifest's README allows checking such paths anyway; we
  do not.
- `<game>` is the game's `installDir`, or its name when it has none. A
  game may have several install folders; the rule is then tried with each.
- Finding a game: by Steam app id (main and extra ids), or by the exact
  name. Names are compared exactly: letter case counts and Unicode is not
  normalised (about 56 names in the manifest differ from another only in
  case). An alias is followed one step.
- For guessing what a game added by hand is (never to apply rules on its
  own): by a loose name or a loose install folder name (`loose_key`:
  lower case, only letters and digits of any script, `&` as `and`, so
  `DOOM™ Eternal` and `Doom: Eternal` are one key). Aliases are not in
  these lookups; several games may share a key, and all are returned.

### Refused paths

Counts from the manifest of November 2026: about 45 000 file paths, of
which about 300 are refused (under 1%). Almost all are mistakes in the
data, not gaps in our syntax:

| About | What | Made-up example |
|---|---|---|
| 105 | an absolute Windows path | `C:/Games/Game/save.dat` |
| 75 | text that is not a path, or a path without a placeholder | `Not confirmed`, `Documents/Game` |
| 30 | two paths in one, or a placeholder in the middle | `<base>/a.ini or <base>/b.ini` |
| 30 | text glued to a placeholder | `<winLocalAppData>Low/Game` |
| 25 | `.` or `..` parts | `<winAppData>/../LocalLow/Game` |
| 20 | an environment variable or `~` | `$HOME/.game` |
| 10 | an absolute Unix path | `/usr/share/game` |
| 10 | quotes in the path | `<base>/"saves"` |

About 20 more were registry keys under `files`; they are now counted as
registry keys.

### Where our rules and ludusavi's paths differ

- **Absolute paths:** ludusavi accepts them, we refuse them. A rule must
  start with a placeholder, so a snapshot never records a path with a
  user name in it.
- **`.` and `..` parts:** ludusavi resolves them, we refuse them.
- **Text glued to a placeholder:** ludusavi replaces placeholders as text,
  so `<winLocalAppData>Low/Game` works there by accident; we refuse it.
- **`[...]`:** ludusavi's glob reads it as a character class (`[0-3]`),
  we read it as plain characters. Most such paths are notes written into
  the path (`[profile name]`) that match nothing either way; a few are
  real folder names with brackets, which only our reading matches.
- **`<storeUserId>`:** ludusavi puts `*` there; we fill in the real
  account ids, and a rule with no known id is unresolved.

## Reading the files

For each file the scan found, in order:

1. Look at its size and modification time.
2. Read it into the vault (the object is hashed while it is read).
3. Look at size and time again. If they changed, or the number of bytes
   read differs from the size, the file was being written: wait and try
   again. After the last try, it is recorded as `changed_during_snapshot`.
4. A file that is gone by now is recorded as `changed_during_snapshot`
   too: it may be in the middle of a "write new, rename over old" save.
5. A file another program holds open is retried the same way, then
   recorded as `busy`. Any other read error is recorded as `read_error` at
   once.
6. If the vault itself fails (disk full, vault folder gone), the snapshot
   stops and no manifest is written.
7. A file inside the vault itself is never read, even if the scan found
   it (the vault sits inside a save folder and the caller did not list it
   as never to enter). It is recorded as `excluded`.

Read the files right after the scan: a file created in between is not in
the report.

Files are opened for reading only, and on Windows with sharing allowed for
reading, writing and deleting, so a running game is not disturbed.

## Not done yet

- Cloud-only files (OneDrive "Files On-Demand") are read like any other
  file, which makes OneDrive download them. Recognising them needs file
  attributes from `asobia-platform`; they will then be recorded as
  `cloud_only` without being downloaded.
- On Windows, a file another program opened without sharing is reported as
  `read_error`, not `busy`: telling the two apart needs the Windows error
  code, which belongs in `asobia-platform` as well.
- Registry keys from the manifest are recognised and counted, not read or
  restored yet.
- A link to a save folder is reported, not followed. Following links whose
  target is a known safe place (another drive the user picked) is a later
  feature.
- Between the scan and the read, a folder on the way could be swapped for
  a link, and the read would follow it. Opening files without following
  links, and checking the file id, needs `asobia-platform`.
- A rule with `<osUserName>` puts the user's name into the paths of the
  manifest. The vault is private to the user, but an exported snapshot
  carries it too.
