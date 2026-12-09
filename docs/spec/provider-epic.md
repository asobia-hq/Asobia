# The Epic provider, layer A: installed games

The games the Epic Games Launcher has installed on this computer, read
from the launcher's own files. **Layer A** means: no account, no network,
no program of Epic's or anyone else's is run, nothing is written. Layer B
(owned games that are not installed, installing, updating, cloud saves,
launching without the launcher) needs a login and an external tool and is
a separate piece of work (`docs/research/epic-games-plugin.md`).

Contract and host rules: `docs/spec/providers.md`. Code:
`crates/asobia-provider-epic`. The provider talks to the computer only
through `HostApi`, so it runs as a plugin process unchanged:
`asobia-plugin-epic` (`docs/spec/plugins.md`, "Where Epic runs").

## Where it looks

| What | Where | Used for |
|---|---|---|
| Install manifests | `<ProgramData>\Epic\EpicGamesLauncher\Data\Manifests\*.item` | the truth: one JSON file per install |
| Install list | `<ProgramData>\Epic\UnrealEngineLauncher\LauncherInstalled.dat` | a cross-check only |
| Catalog cache | `<ProgramData>\Epic\EpicGamesLauncher\Data\Catalog\catcache.bin` | the cover and the wide picture of installed games (below) |
| The launcher program | `<Program Files (x86)>` then `<Program Files>`, `Epic Games\Launcher\Portal\Binaries\Win64` (then `Win32`) `\EpicGamesLauncher.exe` | launch plans only |

`<ProgramData>` and the two `Program Files` folders come from
`HostApi::known_dir`. This added `KnownDir::ProgramData` (Windows
`FOLDERID_ProgramData`; `not_supported` on Linux, where Epic has no
launcher). `EpicConfig` can name another data folder or launcher folder
(tests, a copied folder); a chosen folder is the only place looked at.

Never read, on purpose: the launcher's login file
(`GameUserSettings.ini` under `%LOCALAPPDATA%`) and **the launcher's browser
cache, `%LOCALAPPDATA%\EpicGamesLauncher\Saved\webcache_*`**: it is an
embedded browser's profile, with its cookies and session beside the cached
pages. The provider has no reason to open either, no permission to, and no
code names them (a test reads the source for it).

## Permissions

What the provider declares, and what the plugin's manifest grants
(`permissions()`):

| Permission | Why |
|---|---|
| `known_dirs` | to find `ProgramData` and the two `Program Files` folders |
| `read_folders`: `ProgramData` + `Epic` | the manifests, `LauncherInstalled.dat` and the catalog cache: listed and read, walked by handle |
| `stat_paths` | whether an install folder (any drive) and the launcher's program are there. `stat` only: nothing outside Epic's data folder is listed or read |

No registry, no network, no other folder. As a plugin, any other call is
refused by the daemon before it reaches the computer.

## Pictures (the catalog cache)

`catcache.bin` is the launcher's cache of catalog items: base64 of a JSON
array whose items have `id`, `namespace` and `keyImages` (`type`, `url`,
`width`, `height`, and more). Checked December 2026 against one real file
(keys and shapes only, nothing of it is in the repository): `id` is the
`CatalogItemId` of the install manifest, and the images of the games that
have them include `DieselGameBoxTall` (tall, 3:4) and `DieselGameBox`
(wide, 16:9) on `cdn1.epicgames.com`. The file lists many more items than are
installed; **it is a source of pictures for installed games only**, never a
list of what the user owns (that it is one was not shown).

- The item is found by `CatalogItemId`; when the manifest and the item both
  have a namespace, they must agree.
- `DieselGameBoxTall` becomes the `remote_assets` `cover`, `DieselGameBox`
  the `hero`: the first of each with an acceptable address. Other types
  (`Thumbnail`, `ESRB`, offer images, icons) are not used. Only playable
  entries (games and demos) get pictures; a DLC or an engine plugin gets
  none.
- An address is taken only as `https://cdn1.epicgames.com/<path>` with
  visible ASCII, at most 2048 characters, none of the characters
  `\ " < > ^ ` { | } #`. The fixed prefix means no other host, user part,
  port or address fits. The daemon checks the address again against the
  plugin manifest's `media_hosts` (`["cdn1.epicgames.com"]`) before any
  request.
- Limits against a hostile file (any program of the user may write the
  folder): the file at most 16 MiB; at most 50 000 items (one more refuses
  the file); at most 64 images read of an item; at most 8 pictures a copy;
  the JSON is read by a typed reader that builds no tree and skips what it
  does not keep without recursion, so depth costs neither stack nor
  memory; a field of the wrong type counts as missing.
- No file: no pictures, no issue (the launcher never ran, or has not cached
  yet). A file that is not base64 of a JSON array, or is over a limit: one
  issue (`malformed` or `too_large`, subject `Catalog/catcache.bin`, no path)
  and no pictures; the scan itself goes on.
- Not noticed by `change_stamp` (it does not look at the catalog): the
  pictures of a game already scanned appear at the next scan, which the
  5 minute backstop makes at most 5 minutes late.

## Store page keys

A playable entry with a `CatalogNamespace` gets a `store_page`
(`providers.md`, "Store page"): the namespace, the `CatalogItemId` and the
`AppName`, as checked when the manifest is read. The daemon looks the
store's public page up with them (`ipc.md`, "Epic store page"); one
namespace may hold several games, and the item id or app name tells them
apart. DLC, engine plugins and an entry without a namespace get none.

## Noticing changes

Capability `change_stamp`: one listing of the manifest folder and a `stat`
of each `.item` (size, time with the nanoseconds where the host gives
them) and of `LauncherInstalled.dat`, hashed (FNV-1a, stable across
runs). No file is read. The daemon also rescans Epic every 5 minutes
whatever the stamp says (a backstop). A game's folder appearing
or going does not move it: the launcher rewrites the manifest when it
installs, moves or removes a game, and an unplugged drive shows at the
next scan anyway. With no Epic data folder the call fails
(`store_not_found`).

## What a manifest gives

A `.item` file is read as JSON (at most 1 MiB). Each field is picked out
with its type checked: a field of the wrong type is treated as missing.

| Field | Becomes |
|---|---|
| `AppName` | `external_id`. Must be a plain id (below), else the file is skipped |
| `DisplayName` | `title`, cleaned of control and invisible characters, cut at 256 characters |
| `AppVersionString` | `installation.build` |
| `InstallLocation` | `installation.dir`; `installation.library` is its parent folder (Epic has no library folders); `save_roots.base` when the folder exists |
| `InstallSize` | `installation.size_bytes` |
| `bIsIncompleteInstall`, `bNeedsValidation` | `InstallState::Incomplete` |
| `MainGameAppName` | for DLC: `flags.parent` |
| `AppCategories`, `CompatibleApps`, `bIsFab` | `kind` (below) |
| `CatalogNamespace`, `CatalogItemId` | `store_page` of a playable entry (with the `AppName`; below, "Store page keys"); also kept in `InstalledGame` (`EpicProvider::list_installed`): the launch URL needs them |
| `LaunchExecutable` | not in a copy record; kept in `InstalledGame` |

Not in any record: `anti_cheat` stays unknown (no manifest field says),
`cloud` is empty (nothing local says whether Epic syncs saves), there are
no local pictures (the manifest only has a web address), and
`save_roots.root` and `store_game_id` stay empty: Epic keeps no save
locations on this computer. The save engine finds saves for an Epic game
the way it does for any game: the ludusavi manifest, matched by title,
with `<base>` set to the game's folder.

### Kinds

| Kind | When |
|---|---|
| `Dlc` | `MainGameAppName` is set and is not the entry's own `AppName`. Parent in `flags.parent` |
| `Other` | `bIsFab`: a Fab asset pack for engine users |
| `Tool` | category `plugins` or `engines`, or `CompatibleApps` lists only `UE_...` engines (Unreal Engine plugins and engine installs; Playnite filters on the same marks) |
| `Game` | category `games` |
| `Application` | category `applications` or `software` without `games` |
| `Unknown` | anything else, including no category at all |

The library shows only `Game` and `Demo`. DLC and engine plugins are
returned with their kind and are not cards. **Known limit:** a real game
whose manifest has no `games` category would be `Unknown` and not show.
Both real manifests checked in December 2026 have `games` and
`applications`. If one turns up without, widen the rule rather than
guess.

### Games managed by another launcher

EA app and Ubisoft Connect games are listed by Epic's account service, not
by a local file. In layer A they do not exist: a game those launchers
installed has no `.item` in this folder (not verified on a machine that has
one). Layer B decides how to show them ("managed elsewhere", not
launchable). The manifest has a `bIsManaged` flag whose exact meaning is not
documented anywhere checked, so the provider does not act on it.

## Installed, incomplete, unavailable

| State | When |
|---|---|
| `Installed` | the install folder is there and the manifest does not say incomplete |
| `Incomplete` | the folder is there, and `bIsIncompleteInstall` or `bNeedsValidation` is set |
| `Unavailable` | the manifest exists, the folder does not (a drive not plugged in, or deleted by hand), with a `missing` issue for that game. The card stays; it does not vanish |

`include_not_installed` changes nothing: owned but not installed games are
in no local file.

## Accounts

None. The manifests do not say whose games they are; the login that would
say is in a file the provider never reads. `accounts()` is empty and no
copy has an account.

## The launch plan

Capability `Launch`. The plan is one `ClientCommand`: the launcher's
program with one argument, the launcher's own protocol URL:

```text
EpicGamesLauncher.exe "com.epicgames.launcher://apps/<namespace>%3A<catalogItemId>%3A<appName>?action=launch&silent=true"
```

Tracking is by install folder (`TrackingHint::InstallDir`), as for Steam:
the launcher stays running after the game, may show a window of its own (a
login, an update), and starts the game itself, so only the install folder
says which process is the game. The start timeout is 300 seconds and
`client_may_prompt` is set.

How the plan is built:

- The provider reads the manifests **again** at the moment of the call and
  takes the three ids from the matching manifest, never from the copy
  record's text.
- All three ids must be plain ids; any failure is `not_launchable`.
- The copy must be `Installed` (and the manifest not incomplete), a playable
  kind, and its folder must exist. DLC, plugins, incomplete, missing and
  unknown copies are `not_launchable`.
- No launcher program found is `store_not_found`. Not on Windows is
  `unsupported`.
- The short URL with only the app name is deprecated by Epic and is not used.
- The same checks and the same command are public as
  `EpicProvider::launch_command(host, app_name)`: the daemon calls it with
  its own host to build the only command its plan gate admits for an Epic
  copy, so a plugin's plan runs only when it is exactly that command
  (`docs/spec/plugins.md`, "What the daemon takes from a plugin's answers").
  `EpicProvider::install_folder` gives the daemon the game's `<base>` the
  same way.

What a plan cannot do yet, and why it is fine for layer A: a game that
runs without the launcher (`LaunchExecutable` directly) is not offered.
Games with `bRequiresAuth` (both real manifests have it) need the launcher
anyway, and starting the executable directly would skip the launcher's
license check. Direct start belongs with layer B.

### Not verified

The URL form comes from Epic's protocol documentation as quoted by other
projects and the Vortex and r2modman notes. It has never been run from this
provider: no launcher was started. Whether `silent=true` keeps the launcher
window away, and whether the launcher accepts the URL as a command-line
argument the way its URL handler passes it, is untested.

## Ids and paths from files: what is refused

The manifests sit in a folder every program of the user can write to, so
nothing in them is trusted.

- **Ids** (`AppName`, `CatalogNamespace`, `CatalogItemId`, `MainGameAppName`)
  are 1 to 64 characters of `A-Z a-z 0-9 - _ .`, starting with a letter or
  digit. This is stricter than Epic's own ids, and it means nothing needs
  escaping in the launch URL: no `%`, `&`, `?`, `#`, space or quote can get
  in. A bad `AppName` skips the manifest; a bad catalog id only makes that
  one game not launchable.
- **`InstallLocation`** must be a local absolute path whose every part is a
  plain name: no network share (`\\server\share`), no device or verbatim
  path (`\\?\`, `\\.\`), no relative path, no `..`, no names Windows
  rewrites (`NUL`, trailing dot or space), no control or invisible
  characters, and never a drive root or `/`, the user's home folder or a
  folder above it (the one that holds every profile): as `<base>` such a
  folder would make the whole drive or profile the game's saves. A refused
  location is a `refused_path` issue and no copy, so no launch command,
  `<base>` or install folder comes from it either.
- **`LaunchExecutable`** must be a relative path of plain names, or it is
  dropped.
- **Sizes and counts:** a manifest over 1 MiB, a folder over 20 000
  entries, more than 5 000 manifests, an install list over 4 MiB, and more
  than 256 issues in one report are cut and counted (`too_large`). Strings
  in lists and titles are cut. JSON nesting is limited by the parser (128
  levels), so a deeply nested file is `malformed`, not a stack overflow.
- **Links:** a `.item` that is a link or a folder is not followed
  (`entry_skipped`); the host refuses links anyway.
- **Duplicates:** two manifests for one `AppName`: the first by file name
  wins, the other is an `entry_skipped` issue, so two scans of one disk
  agree.
- **Nothing panics:** the tests feed random bytes and random field values
  and check that every result has a safe id and path.

## Issues

| Kind | When |
|---|---|
| `malformed` | a manifest or the install list is not a JSON object, or has no `InstallLocation`; the catalog cache is not base64 of a JSON array |
| `entry_skipped` | a bad `AppName`, a duplicate, or a link named like a manifest |
| `refused_path` | an install location that is a share, a device, relative or odd |
| `too_large` | over a limit (above) |
| `missing` | a game in `LauncherInstalled.dat` with no manifest; or a manifest whose install folder is not there |
| `unreadable` | the host refused or failed a read |

Subjects are never absolute paths: `Manifests/<file>`, `LauncherInstalled.dat`,
`Catalog/catcache.bin` or `install folder`, with the game's id in `external_id`.

Health: `needs_setup` when there is no manifest folder (no Epic launcher),
`unavailable` when the host refuses access to it, `degraded` when anything
above happened, else `ok`.

A manifest folder that is there but cannot be listed (an I/O error, more
than 20 000 entries) fails the scan with `provider.host_failed`, never an
empty list. A manifest the host could not read, one that reads as garbage
(a file caught half-written), or more manifests than the limit make the
scan `incomplete`: the daemon then keeps every Epic copy it has, and marks
copies removed only after a complete scan.

## What was checked, and what was not

Checked (December 2026): the format against legendary's reading of the
same files and against two real manifests on a machine with the launcher
(keys and value shapes only; nothing from them is in the repository: the
fixtures in `crates/asobia-provider-epic/tests/fixtures` are invented). The
provider ran read-only against the real data folder: both installs were
found, both are games, both installed, both got a launch plan, no issues.
Tests: unit tests for every parser and check, scan, launch and hostile
file tests on a fake computer, a property test on random bytes, and the
JSON loop test.

Not checked: the launch URL on a real launcher; third-party launcher
games; a manifest of a game with no `games` category; Epic data on a
non-default drive or a launcher older than the files studied; Linux and
macOS (Epic has no native launcher there, and Heroic's data is layer B).

## In the daemon

The daemon runs the provider as the plugin `asobia-plugin-epic` (or inside
itself, `ASOBIA_EPIC_PROVIDER`), and only when Epic's data folder is on
the computer (`docs/spec/plugins.md`, "Where Epic runs"). What it does
with the answers:

- **Library.** Each playable copy (`Game`, `Demo`) is a game of its own,
  keyed `epic-<AppName>` when the `AppName` is lower case letters and
  digits only, else `epic-<AppName made readable>-<16 hex of a BLAKE3 hash
  of the exact AppName>` (keys allow only `a-z 0-9 -`, and two `AppName`s
  differing only in case must not share a vault folder). The `AppName` is
  kept under the external id `epic`. The window shows the store as "Epic
  Games" (on the card's menu, the game page's "From" row, the filters).
  A game owned on Steam and Epic is two games: nothing merges them yet.
  The `epic-` prefix is reserved like `steam-`: a game added by hand under
  such a key (an older build, the games file edited by hand) is refused,
  left out of the games added by hand and counted as skipped in the log;
  its save rules in the games file still apply to the Epic game of that
  key. A store's copy reuses a game row only when the row is that game (the
  same `AppName` under `epic`, no copy of another provider); otherwise the
  copy is skipped, never merged into another game's history.
- **Saves.** `<base>` is the install folder the manifest names, read by
  the daemon itself. Rules come from the ludusavi manifest: the entry for
  the game's title, else for its install folder's name (both loosely),
  only when exactly one entry fits, with the rules for Epic or for any
  store (`docs/spec/save-paths.md`). No match: the launch asks "without a
  copy?", as for any game with unknown saves.
- **Launch.** Only the command the daemon builds itself
  (`launch_command`), never a `Spawn`.
- **Play time and accounts:** none (layer A has neither).

Dragging an Epic game's `.exe` onto the window still adds it by hand as a
second game: the window does not yet tell an Epic install from any other
program. The `asobia-cli` example `epic_scan` runs the provider against a
real or copied folder.
