# The Epic provider, layer A: installed and owned games

The games the Epic Games Launcher has installed on this computer, and (new
launcher) the games the player owns that are not installed, read from the
launcher's own files. **Layer A** means: no sign-in, no network, no
program of Epic's or anyone else's is run, nothing is written. Layer B
(installing, updating, cloud saves, launching without the launcher) needs a
login and an external tool and is a separate piece of work
(`docs/research/epic-games-plugin.md`).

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
| New launcher (v2): install list | `<LocalAppData>\com.epicgames.eglv2\installations.jsonl` | the truth when it is there (below, "The new launcher (v2)"); its `.prev` only tells that the new launcher is here, it is never read |
| New launcher (v2): catalog | `<LocalAppData>\com.epicgames.eglv2\cache\prod\catalog-cache.json` | titles, kinds and pictures of installed games |
| New launcher (v2): old manifests, pictures | `...\com.epicgames.eglv2\import-scan\v1-items\<id>.item`, `...\images\` | a title or kind the catalog lacks; local copies of covers and wide pictures |
| New launcher (v2): owned games | `...\com.epicgames.eglv2\cache\prod\account\<32 hex>\library-cache.json`, `...\platform-availability-cache.json` (the newest account folder only) | the owned games that are not installed, and which of them run here (below, "Owned games") |
| The launcher program | `<LocalAppData>\Epic Games\Launcher\EpicGamesLauncher.exe` (the new launcher), then `<Program Files (x86)>` then `<Program Files>`, `Epic Games\Launcher\Portal\Binaries\Win64` (then `Win32`) `\EpicGamesLauncher.exe` | launch plans only |

`<ProgramData>`, `<LocalAppData>` and the two `Program Files` folders come
from `HostApi::known_dir`. This added `KnownDir::ProgramData` (Windows
`FOLDERID_ProgramData`) and, with the new launcher, `KnownDir::LocalAppData`
(Windows `FOLDERID_LocalAppData`); both `not_supported` on Linux, where Epic
has no launcher. `EpicConfig` can name another old data folder (`data_dir`),
new data folder (`v2_dir`) or launcher folder (tests, a copied folder); a
chosen folder is the only place looked at.

Never read, on purpose: the launcher's login file
(`GameUserSettings.ini` under `%LOCALAPPDATA%`) and **the launcher's browser
cache, `%LOCALAPPDATA%\EpicGamesLauncher\Saved\webcache_*`**: it is an
embedded browser's profile, with its cookies and session beside the cached
pages. The provider has no reason to open either, no permission to, and no
code names them (a test reads the source for it). Of the new launcher's
folder, everything but the places above is never read either (below,
"The new launcher (v2)", "Never read").

## Permissions

What the provider declares, and what the plugin's manifest grants
(`permissions()`):

| Permission | Why |
|---|---|
| `known_dirs` | to find `ProgramData`, the local application data and the two `Program Files` folders |
| `read_folders`: `ProgramData` + `Epic` | the old launcher's manifests, `LauncherInstalled.dat` and the catalog cache: listed and read, walked by handle |
| `read_folders`: local application data + `com.epicgames.eglv2/import-scan/v1-items`, `com.epicgames.eglv2/images` | the new launcher's old manifests and its copies of pictures |
| `read_files`: local application data + `com.epicgames.eglv2/installations.jsonl`, `.../cache/prod/catalog-cache.json` | the new launcher's list and catalog: exactly these files, never a listing, nothing beside them, never a file that has a second name (a hard link) (plugin protocol 1.1) |
| `account_files`: local application data + `com.epicgames.eglv2/cache/prod/account`, files `library-cache.json`, `platform-availability-cache.json` | the owned list of each account folder (named by 32 lower-case hex digits, at most 8) and which games run here. The plugin sees each folder under an opaque name, never the id; nothing else in an account folder is reachable, not even by `stat_paths` (plugin protocol 1.2, `plugins.md`). Epic's play time (`playtime-cache.json`) is **not granted**: it holds the account's id |
| `stat_paths` | whether an install folder (any drive) and the launcher's program are there. `stat` only: nothing outside the grants above is listed or read |

No registry, no network, no other folder, and **no grant on
`com.epicgames.eglv2` itself**: it holds the new launcher's login. As a
plugin, any other call is refused by the daemon before it reaches the
computer; a test checks that the grant names exact files, exactly the one
account grant (reviewed 11.12.2026) and no such folder.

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

Capability `change_stamp` (v1; the new launcher's: below, "Noticing
changes (v2)"): one listing of the manifest folder and a `stat`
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

`include_not_installed` adds, on the new launcher only, the owned games
that are not installed (below, "Owned games"). The old launcher keeps no
owned list: there it changes nothing.

## Accounts

None. The manifests do not say whose games they are; the login that would
say is in a file the provider never reads. `accounts()` is empty and no
copy has an account, also an owned one: an installed game and its owned
entry are **one copy**, keyed by `AppName` as before.

## Owned games (new launcher)

The new launcher caches the player's whole library, installed and not, in
an account folder named by the account's id. The provider reads it without
signing in (code: `owned.rs`):

```text
<LocalAppData>\com.epicgames.eglv2\cache\prod\account\
  <32 hex digits>\                     one folder per Epic account that signed in here (a personal id)
    library-cache.json                 the owned list: items with appId {namespaceId, itemId, appName}, owned, recordType, title
    platform-availability-cache.json   per game "available" or "incompatible" for this system
    anything else                      never read (other caches of the account; the play time
                                       file too: it holds the account's id)
```

- **One account, never a mix.** A computer may keep the folders of every
  account that ever signed in (a sibling's, an old one), and nothing the
  provider may read says whose is whose. Only the folder whose
  `library-cache.json` changed last is read (the account that used the
  launcher last); the others are counted in one `entry_skipped` issue
  ("... of N other Epic sign-ins (not shown)"). Two lists changed at the
  very same time cannot be told apart: none is read (the owned part is not
  whole), never one picked by its folder's name, which through the plugin
  is made up anew at each start. The folder names are only compared: never
  in a copy, an issue, a log or the stamp's hash.
- **What an item gives.** Taken when `owned` is `true` and `recordType`
  is `APPLICATION` in any case (or not text), with three plain ids
  (`names.rs`); `owned: false` is left out, and an `owned` that is no flag
  (missing, or of another type) is a doubt (below). Its
  catalog item (by `itemId`, the namespace matching) gives the title,
  kind and pictures; the list's own `title` stands in for a missing title.
  The date of purchase, the tags, the relationship id, the times and the
  state token are never read into anything.
- **Only games.** Add-ons, tools, programs and items of the `ue`
  namespace are left out, and so are games the availability file calls
  `incompatible` for this system. Each group is counted in an
  `entry_skipped` issue ("library-cache.json: 3 not for this system (not
  shown)").
- **Not shown yet, kept.** An owned item the catalog does not know (its
  cache is rewritten every half hour), or gives no kind this provider
  knows, is not shown, with a `missing` or `unknown_format` issue, and its
  `AppName` goes into the scan's `not_installed_kept` (`providers.md`): a
  copy of it from an earlier scan stays as it is, while every other copy
  the list no longer has goes. So one such item never keeps another
  account's games, or a refunded one, in the library for good.
- **The copy.** `not_installed`, no account, the `AppName` as id, the
  catalog title, its pictures by address (and the launcher's own copy of
  the cover when it keeps one), the store page keys. No `<base>`, no launch
  plan (`not_launchable`). An owned game that is installed is the install's
  copy and nothing else; an install line that could not be read (the scan
  `incomplete`) gives no owned copy at all, so an owned entry never stands in
  for an installed game.
- **Not whole.** The owned part is "not whole" (the scan says
  `not_installed_incomplete`, `providers.md`) when there is no account
  folder (nobody signed in, or signed out), none has a list, a list cannot
  be read, it is not JSON (or an array where an object is read: never taken
  as the fields in order) or has a key twice in a part that is read, its
  `schemaVersion` is not 3 (read all the same, with an `unknown_format`
  issue), it has more than 20 000 items, an item has an odd id or an
  `owned` that is no flag, two lists changed at the same time, more than 8
  account folders, or more than 5 000 owned games (or as many kept) are
  left to give. The daemon then removes no copy, but turns a copy it no
  longer sees that was installed into `not_installed`: a game uninstalled
  while the owned list is gone is never Play on a folder that is no longer
  there (it has no Download either, below), and owned games stay listed
  until a whole list no longer has them. A player who never signed in to the new launcher
  keeps a game uninstalled through the launcher as a game that is not
  installed (they own it).
- **Limits.** Each file at most 16 MiB; at most 20 000 items of the list
  and of the availability file; at most 8 account folders.
- **Personal data checked (11.12.2026, on the author's files, keys only):**
  `library-cache.json` and `platform-availability-cache.json` hold no
  token, no display name and no e-mail; the typed reader keeps only the
  fields above, so an unknown field never reaches the model. **12.12.2026,
  on one real account folder (only yes or no printed):** neither file holds
  the account folder's name (the id) anywhere, in any letter case, so the
  plugin learns nothing of the id from them; `playtime-cache.json` holds it
  as `accountId` in each entry, which is why it is not granted.
- **Download.** Not yet: the window shows the button off with a line that
  says why (`ipc.md`, `install_block`), and the daemon's `game.install`
  answers `library.not_installable` for any Epic game.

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

## The new launcher (v2)

In December 2026 Epic replaced its launcher (version 0.132, "eglv2"). The
update moves the installs over and **removes the old data folder's
`Data\Manifests`**; `ProgramData\Epic` itself stays (other Epic programs
keep files there). The new launcher keeps its data in
`<LocalAppData>\com.epicgames.eglv2\` (`KnownDir::LocalAppData`, Windows
`FOLDERID_LocalAppData`; not known on Linux yet) and its program in
`<LocalAppData>\Epic Games\Launcher\EpicGamesLauncher.exe`. Code:
`layout.rs` (which launcher), `v2.rs` (the list), `catalog_v2.rs` (the
catalog).

### Which launcher wins

| On disk | Read |
|---|---|
| **anything** stands at the name `installations.jsonl` (a file, a folder, a link), or at `installations.jsonl.prev` | **v2** only. Only a regular `installations.jsonl` is ever read; anything else fails the scan, so old manifests left beside it never make a complete scan that would remove the new launcher's games |
| only the old manifest folder is a folder | v1, as before |
| both | **v2**; the old manifests are not read, an `entry_skipped` issue says "Manifests (old launcher, not read)" (health `degraded`) |
| neither | `store_not_found` |

The launcher's own word on where its data is (a registry value) is never
read: any program may change it, and the plugin's grant names fixed
places. `EpicConfig::v2_dir` names another folder for tests or a copied
folder; when it or `data_dir` is set, only the folders set are looked at.
The daemon looks for either once, at its start.

### Same game, same key

The new list's `artifactId` is the old `AppName`, `itemId` the old
`CatalogItemId`, `namespace` the old `CatalogNamespace` and
`installationId` the old `InstallationGuid` (checked on two real installs,
December 2026). So a copy's `external_id`, its key `epic-<AppName>`, its
store page keys, its launch URL and its `<base>` are the same from either
launcher: history and copies of saves carry over without a migration (a
test scans one made-up game from both layouts and compares).

### `installations.jsonl`

The first line is a header (`{"version":1,"writtenAt":..,"entries":N}`, a
line without `installationId`); a version other than 1 is an
`unknown_format` issue, and the list is read all the same. Every other line
is one install, one JSON object:

| Field | Becomes |
|---|---|
| `installationId` | the line's key: **the last line of an id wins** (the launcher appends changes) |
| `artifactId` | `external_id` (the old `AppName`); required |
| `itemId`, `namespace` | the store page keys and the launch URL; required |
| `dir` | `installation.dir`, `<base>`; required, checked as `InstallLocation` was |
| `deleted: true` | a tombstone: the install is gone (not a doubt) |
| `complete: false`, or `pendingVersion` not null | `InstallState::Incomplete`, not launchable |
| `parentInstallationId` | an add-on of that install: kind `Dlc`, `flags.parent` its `AppName`, never a card |
| `platform` | on Windows only `Windows` (any case) is taken; another is left out without an issue |
| `version` | `installation.build` |
| `launchExecutable` | kept in `InstalledGame`, as before |

Other keys are ignored; a field of the wrong type is a missing one. Ids and
the folder follow "Ids and paths from files" below. Two installs of one
`AppName`: the first by install id wins, the other is `entry_skipped`.

**What the list does not say** comes from elsewhere:

- **Title:** the catalog's `title`, else the `DisplayName` of the old
  manifest the launcher kept from its import
  (`import-scan\v1-items\<installationId>.item`, the old format, used only
  when its `AppName` is this install's), else the install folder's name.
- **Kind:** the catalog's categories (`mainGameItem` naming another item, or
  `addons`, is `Dlc`; `plugins`/`engines` `Tool`; `games` `Game`;
  `applications`/`software` `Application`), else the old manifest's, else
  **`Game`** with a `missing` issue (subject `catalog-cache.json`, the game's
  id): the catalog cache is rewritten about every 30 minutes and may lack a
  game for a while, and a game must not vanish for that.
- **Size:** only from the old manifest, when it was read.

### When the list cannot be trusted

| What | Then |
|---|---|
| a line that is not JSON (cut short while written, or garbage), has **a key twice** at any level (which one would the launcher mean? two `deleted` keys could remove a game), is over 64 KiB, or lacks a required field | an issue (`malformed`, `too_large`, subject `installations.jsonl line <n>`); the line is not used (an earlier line of that install stands); **the scan is `incomplete`**, no copy is taken as gone |
| more than 100 000 lines | `too_large`, incomplete |
| an install line with no install id, or an install id, `artifactId`, `itemId` or `namespace` that is not a plain id | `entry_skipped`, **incomplete**: a line that is an install but cannot be one here is a doubt, never a removal |
| a `dir` that is a share, a device, relative, odd, a drive root or the home | `refused_path`, incomplete, the same way |
| fewer install lines (tombstones count) than the header's `entries` | a `missing` issue, incomplete: a read that ended right after the header must not say every game is gone. More lines than `entries` (changes appended) are fine |
| more than 5 000 installs still there after the last lines win | the first 5 000 by install id are kept, `too_large`, incomplete (keeps the report far below the channel's line limit, whatever the list holds) |
| **the list is not there** (also when its `.prev` is), not a regular file, unreadable, over 16 MiB, or **no line of it is a JSON object** (garbage, empty) | the scan **fails** (`provider.host_failed`, with the host's cause, `io` for garbage): never "no games", never the old launcher's data instead, and never `.prev`. The daemon keeps what it has |

`installations.jsonl.prev` is **never read**: a stale one could list a copy
that is gone, and writing a copy found clears its "removed" mark in the
library, so even an incomplete scan from it could bring the copy back.

### Pictures

The catalog's `keyImages` give the `cover` (`DieselGameBoxTall`) and the
`hero` (`DieselGameBox`) by address, under the same rules as the old cache
(below, "Pictures"). The launcher also keeps copies on disk, and the scan
adds them as `local_assets` when they are there: the cover as
`images\<md5>.jpg`, where `md5` is the key image's own field (taken only as
32 lower case hex digits), the hero as `images\heroes\<SHA-1 of its
URL>.jpg` (checked on the author's launcher: 62 covers and 53 wide pictures
matched). A local picture is taken only when it is a file of 1 byte to 16 MiB
whose first bytes are JPEG or PNG: the launcher names every copy `.jpg`
but keeps some (the wide ones) as WebP, which the window cannot draw, and
then the picture the daemon downloads from the address stands in. Only
playable copies get pictures.

### `catalog-cache.json`

`{schemaVersion, locale, items: {<itemId>: {cachedAt, expiresAt, item}}}`,
plain JSON. Only the items of the listed installs are read, by `itemId`
(and their `namespace` must agree when both have one; an item whose own
`id` differs from its key is not used). Read like the old cache: a typed
reader that builds no tree, at most 16 MiB, at most 50 000 items (one more
refuses the file), 64 images and 64 categories an item, nesting no deeper
than `serde_json`'s 128 levels for what is kept. **A key the reader uses
that comes twice** (in the item, in a category, in `mainGameItem`, in an
image, `item` twice in its entry, or the item's id twice in `items`) makes
the item count as missing, with a `malformed` issue: the fallbacks above
name and sort the game (a repeated `categories` must not turn a game into
an add-on). `items` twice refuses the file. A schema other than 1 is
an `unknown_format` issue; a file that is not a cache is one `malformed`
issue and no titles or pictures from it; no file at all is no issue.

### Noticing changes (v2)

`installations.jsonl` counts (its size and time, hashed after the word
`v2`, so the stamp moves when the new launcher replaces the old one), and
so does each account folder's `library-cache.json` and
`platform-availability-cache.json` (size and time, the folders taken in the
order of their lists' times, never by name), with the count of account
folders. The catalog cache is rewritten every half hour whatever happens:
counting it would rescan for nothing. A title or picture the cache gains
later shows at the next scan, the 5 minute backstop's at the latest.

### Never read

The new launcher's folder holds its login and more beside the list. The
provider has **no permission** for the folder itself and no code that names
any of these:

`auth\`, `device.json`, `EBWebView\` (its browser profile), `api.json`,
`logs\` (they hold the launcher's command lines, with `-AUTH_*`),
`telemetry\`, `settings\`, `account\`,
`cache\prod\launchdarkly\`, `playtime\`, `download\`,
`recently-played.json`, `last-played.json`, `ue\`, `update-splash\`; and of
`cache\prod\account\<id>\` everything but its three granted files
(`collections-cache.json`, `engines-cache.json`, `ue-gates-cache.json`,
`collection-items-*.json` and whatever comes). The test that reads the
source allows the words "account" and "playtime" only in a reviewed list of
names (the account folders' folder, the play time file, the helpers of
`asobia-api`, a copy's `account: None`; 11.12.2026), and checks `owned.rs`
and `stamp.rs` too.

### Not verified (v2)

- Launching a game on the new launcher: the URL is the old one, and other
  projects report the new launcher takes it; no game was started.
- Tombstones, add-on installs (`parentInstallationId`) and `pendingVersion`:
  not in the author's list; read as other projects describe them.
- Where the new launcher keeps its data on Linux (there is none today).
- Whether a picture file under `images\` is a picture: the provider does
  not read it, and the daemon does not check the bytes of local pictures
  yet (Steam's neither).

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
itself, `ASOBIA_EPIC_PROVIDER`), and only when either launcher's data is on
the computer (`EpicProvider::is_present`, asked once at the daemon's start;
`docs/spec/plugins.md`, "Where Epic runs"). What it does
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
- **Owned games.** Each is a game that is not installed, under the key an
  install of it would have. Their covers and wide pictures are downloaded
  like an installed game's (`store_media.rs`): the installed games' first,
  within the pass's budget, the next pass going on.
- **No Download.** The listing says `install_block` (`ipc.md`): `later`
  for an owned game (also one kept for its saves with no copy left),
  `folder_missing` for an unavailable one, `unfinished` for an incomplete
  one, and `store_missing` for one whose files the store said were there
  while Epic is not served this run. `game.install` stays Steam's only.
- **Play time and accounts:** none (layer A has neither).

Dragging an Epic game's `.exe` onto the window still adds it by hand as a
second game: the window does not yet tell an Epic install from any other
program. The `asobia-cli` example `epic_scan` runs the provider against a
real or copied folder.
