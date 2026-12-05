# The Epic provider, layer A: installed games

The games the Epic Games Launcher has installed on this computer, read
from the launcher's own files. **Layer A** means: no account, no network,
no program of Epic's or anyone else's is run, nothing is written. Layer B
(owned games that are not installed, installing, updating, cloud saves,
launching without the launcher) needs a login and an external tool and is
a separate piece of work (`docs/research/epic-games-plugin.md`).

Contract and host rules: `docs/spec/providers.md`. Code:
`crates/asobia-provider-epic`. The provider talks to the computer only
through `HostApi`, so it can later run as a plugin process unchanged (the
loop test runs it through JSON to prove that).

## Where it looks

| What | Where | Used for |
|---|---|---|
| Install manifests | `<ProgramData>\Epic\EpicGamesLauncher\Data\Manifests\*.item` | the truth: one JSON file per install |
| Install list | `<ProgramData>\Epic\UnrealEngineLauncher\LauncherInstalled.dat` | a cross-check only |
| The launcher program | `<Program Files (x86)>` then `<Program Files>`, `Epic Games\Launcher\Portal\Binaries\Win64` (then `Win32`) `\EpicGamesLauncher.exe` | launch plans only |

`<ProgramData>` and the two `Program Files` folders come from
`HostApi::known_dir`. This added `KnownDir::ProgramData` (Windows
`FOLDERID_ProgramData`; `not_supported` on Linux, where Epic has no
launcher). `EpicConfig` can name another data folder or launcher folder
(tests, a copied folder); a chosen folder is the only place looked at.

Never read, on purpose: the launcher's login file
(`GameUserSettings.ini` under `%LOCALAPPDATA%`). The provider has no
reason to open it, and no code path does.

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
| `LaunchExecutable`, `CatalogNamespace`, `CatalogItemId` | not in a copy record; kept in `InstalledGame` (`EpicProvider::list_installed`). The catalog ids are needed for the launch URL |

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
  characters. A refused location is a `refused_path` issue and no copy.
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
| `malformed` | a manifest or the install list is not a JSON object, or has no `InstallLocation` |
| `entry_skipped` | a bad `AppName`, a duplicate, or a link named like a manifest |
| `refused_path` | an install location that is a share, a device, relative or odd |
| `too_large` | over a limit (above) |
| `missing` | a game in `LauncherInstalled.dat` with no manifest; or a manifest whose install folder is not there |
| `unreadable` | the host refused or failed a read |

Subjects are never absolute paths: `Manifests/<file>`, `LauncherInstalled.dat`
or `install folder`, with the game's id in `external_id`.

Health: `needs_setup` when there is no manifest folder (no Epic launcher),
`unavailable` when the host refuses access to it, `degraded` when anything
above happened, else `ok`.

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

## Not wired yet

The provider is not registered in the daemon. Wiring is the daemon's
provider list (the plugin host decides how built-in and plugin providers
are listed), a setting to turn it on, and the window's source list. The
`asobia-cli` example `epic_scan` runs it against a real or copied folder.
