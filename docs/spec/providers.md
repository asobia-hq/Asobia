# Providers: the contract, and what the Steam provider reads

A *provider* is a source of games: a store (Steam), or the user's own list
(manual games). It finds copies of games on this computer and describes
them. It does not launch, write or decide anything; the core does. For a
launch it only describes how the game starts (the launch plan).

Code: `crates/asobia-api` (the contract), `crates/asobia-provider-steam`
(the built-in Steam provider), `crates/asobia-provider-manual` (games
added by hand), `crates/asobia-provider-epic` (installed Epic games, read-only: `docs/spec/provider-epic.md`).
The daemon runs the Steam provider in its own process
(`asobia-plugin-steam`) by default, and the Epic provider too
(`asobia-plugin-epic`) when Epic's data folder is there:
`docs/spec/plugins.md`.

## The contract

### The host: the provider's only door

A provider never touches the operating system itself. It asks a
`HostApi`, which in v0.1 can:

| Call | What it does |
|---|---|
| `os` | which system this is (Windows, Linux, macOS) |
| `known_dir` | a well-known folder: home, `Program Files (x86)`, `Program Files`, `ProgramData`, the user's local application data (`local_app_data`, Windows `FOLDERID_LocalAppData`; not known on Linux yet; plugin protocol 1.1) |
| `stat` | what is at a path (file, folder); a last part that is a link is `invalid_path` |
| `list_dir` | the entries of a folder, links shown as links; with a limit on the count |
| `read_file` | a whole file, with a limit on the size |
| `read_registry` | one registry value (Windows only) |

Three more calls walk beneath a folder by handle, for a grant that names
folders (`docs/spec/plugins.md`, "Permissions"): `stat_within`,
`list_dir_within`, `read_file_within` take a root and plain names below it,
open each name relative to its parent's handle and follow no link. Two
more, `stat_single_file_within` and `read_single_file_within`, do the same
for one exact file and also refuse a file that has a second name (a hard
link), for a grant of that file. A host that cannot do these answers
`not_supported`.

There is **no write call** and no network call. Principle 4 says Asobia
never writes into a store client's folders; without a write call, a
provider cannot break that promise even by mistake.

Rules every real host keeps (the one in `asobia-platform` must too):

- **Limits are the host's job.** A file over the caller's limit is
  refused with `too_large`. The host counts the bytes it actually reads
  and stops at the limit; it never trusts the size the file system
  reported before (a file can grow between the two).
- **Only regular files are read.** `read_file` refuses devices, pipes and
  sockets (a FIFO or `/dev/zero` would never end).
- **Only local paths.** The host refuses network shares (`\\server\share`,
  `//server/share`: opening one makes Windows send the user's NTLM hash
  to that server), device and verbatim paths (`\\?\`, `\\.\`, `\??\`,
  `\\?\GLOBALROOT\...`), relative paths and `..` parts. Providers check
  paths from store files themselves first (the Steam provider does), but
  the host must not rely on that.

The same rules are written on the `HostApi` trait itself, and
`HostPath::is_local_absolute` is the shared check. The real host is
`asobia_platform::LocalHost` (the daemon gives it to the Steam provider).
Store folders are user-writable (Steam's even by every user of the
computer), so on top of the shared check it:

- refuses Windows paths with a device name in them (`C:\x\CON`,
  `nul.txt`, `NUL:`: opening one opens the device);
- Windows: refuses a path on a drive that is not local (a network drive)
  and any path with a reparse point (symbolic link, junction, mount point,
  any kind) below the drive's root, each part looked at without following
  it, from the root down; opens a file without following a reparse point,
  with `SECURITY_IDENTIFICATION`, and keeps it only if it is a disk file
  (`FILE_TYPE_DISK`) on a drive letter's volume. So on Windows `stat` and
  reads never follow a link (`InvalidPath`); listings show links as links.
  A link in a Steam folder could otherwise send a read to a network share
  (and the user's credentials with it) or to a pipe that never answers
  (red team H2, M1);
- Unix: opens a file with `O_NOFOLLOW | O_NONBLOCK` and keeps only a
  regular file; `stat` does not follow a last part that is a link
  (`InvalidPath`), but links on the way are the system's
  (`~/.steam/steam/steamapps` goes through the `steam` link);
- reads at most one byte past the limit, and only local disk files, so no
  read waits on another program.

The Steam provider takes `appcache/librarycache/<appid>` only when it is a
real folder: a linked one gives no pictures.

Tests use `FakeHost` from `asobia-api` (feature `fake-host`): files,
folders, links and registry values in memory. Like a real system, it
treats `\` as a separator only on Windows, and it refuses paths that are
not local and absolute with `invalid_path`.

**Synchronous.** The architecture plan sketched `async` calls. In v0.1
every call is a local read, the core calls providers on a worker thread,
and a plain trait works as `&dyn HostApi` without extra crates. A plugin
host can still implement it by blocking on its pipe. If waiting starts to
matter (network, later), an async variant can be added next to it.

### The provider

`LibraryProvider` has eight calls:

| Call | Answer |
|---|---|
| `descriptor` | id (`steam`), optional capabilities (`playtime`, `launch`), permissions it uses |
| `health` | a quick check: is the store there? |
| `accounts` | store accounts that used this computer, plus health |
| `scan` | every copy found (`CopyRecord`), the accounts, the `<storeUserId>` values, plus health |
| `playtime` | the store's own play time per account and game, plus health |
| `launch_plan` | how to start one copy and how to tell it runs (`LaunchPlan`) |
| `launch_news` | what the store client said about a launch since a cursor (`ClientNews`) |
| `change_stamp` | one cheap number that moves when a new scan could find something else (capability `change_stamp`) |

Permissions are declared (and shown to the user under "Sources"). A
provider in its own process gets every host call checked against them
(`docs/spec/plugins.md`, "Permissions"); one inside the daemon is trusted
to keep to them. Besides `read_registry`, `known_dirs` and
`read_store_folders` there is `read_folders` with roots (a known folder and
a path below it), for providers that know their folders in advance;
`read_files` with exact files (a known folder and the path of the file
below it; `stat` and the content of that one file, no listing, nothing
beside or below it; plugin protocol 1.1), for a store whose data folder
also holds what must never be read (the new Epic launcher keeps its login
next to its install list); and `stat_paths`: `stat` of any local path,
without listing or reading it (the Epic provider: its lists name install
folders on any drive, and it only needs to know they are there).

Be plain about what `ReadStoreFolders` means: the provider may read any
path that the store's own files name, not only the store's install
folder. `libraryfolders.vdf` names library folders anywhere on the
computer, and that file is user-writable. What keeps this safe is the
host, not the permission: it opens only local absolute paths and only
regular files (the rules above), so a store file cannot send a read to a
network share, a device or a pipe.

### Whole failures and partial answers

A call fails as a whole only when it cannot answer at all. The errors are
codes in the 4xxx range of the protocol, with a stable key the window
translates:

| Code | Key | When | Health says |
|---|---|---|---|
| 4001 | `provider.store_not_found` | the store client is not there | `needs_setup` |
| 4002 | `provider.host_failed` | a host call the provider cannot work without failed (access denied on the way to the store) | `unavailable` |
| 4003 | `provider.unsupported` | the provider has no such capability | |
| 4004 | `provider.protocol` | a call or answer did not survive the wire | |
| 4005 | `provider.not_launchable` | the copy cannot be launched: not installed, unknown to the provider, its program missing, or an id the provider would not pass on | |

Everything partial is an answer with a health and a list of issues. A
game must never disappear without a word, so every file or entry the
provider skipped is an issue. A scan that could not look at every entry
whole (a file the host could not read, garbage, more entries than a limit)
also says `incomplete: true`: a copy it did not see may still be there, and
the daemon then marks nothing removed. Epic sets it for a manifest it
could not read or that reads as garbage; Steam for a library whose
`steamapps` could not be listed or a manifest the host could not read (a
garbage manifest of Steam's keeps its game as `unavailable` instead).

`not_installed_incomplete: true` (plugin protocol 1.2; absent means false)
is the narrow form: every **installed** copy was seen, but the games that
are not installed could not be looked at whole (Epic: the list of owned
games is not there, cut short, of a format it does not know, or not asked
for). The daemon then marks no copy removed, but a copy it did not see that
was installed, incomplete or unavailable becomes `not_installed` (its
folders and size cleared): a game uninstalled by hand while the owned list
is gone is never Play on a folder that is no longer there.
With `incomplete: true` as well, `incomplete` wins and nothing changes.

`not_installed_kept` (plugin protocol 1.2; absent means none) is narrower
still: a complete scan names the not-installed games it could not show yet
but that may still be the user's (Epic: an owned game whose catalog entry is
not cached, or has no kind the provider knows). The daemon removes every
copy the scan did not see **but those**, which it keeps (one that was
installed becomes `not_installed`). So one such game never keeps another
account's games, or a refunded one, in the library. Ignored when either
flag above is set (they keep everything).

| Health | Meaning |
|---|---|
| `ok` | everything was read |
| `degraded` | there are results, but something was skipped (see the issues) |
| `needs_setup` | the user must act first: install the store, or point Asobia to it |
| `unavailable` | the provider cannot work now (access was refused on the way) |

An issue has:

- a kind: `store_not_found`, `library_missing`, `refused_path` (a path
  from a store file that is not a local absolute path; never opened),
  `unreadable`, `missing` (a file or folder the store's own files promise
  is not there), `malformed`, `unknown_format`, `too_large`,
  `entry_skipped`;
- an optional host error as the cause;
- a subject that never holds an absolute path: a path relative to the
  store folder (`steamapps/libraryfolders.vdf`), a library number
  (`library 2: steamapps/appmanifest_10.acf`), an account number
  (`account 0`) or an app id;
- the game it is about (`external_id`), when known. A game left out of a
  scan because of the issue (a broken manifest) can keep its card in the
  library as "unknown state" instead of vanishing.

At most 256 issues are listed; one more says how many were left out.

### A copy

`CopyRecord` is one copy of a game in one store:

- `external_id`: the store's id (Steam: the app id).
- `account`: the owning account, if the store ties installs to one
  (Steam does not: `None`).
- `title`, `kind` (`game`, `demo`, `dlc`, `tool`, `application`, `media`,
  `other`, `unknown`). The library shows only `game` and `demo` as cards.
- `install`: `installed` or `incomplete` (with library, folder, size,
  build), `not_installed`, or `unavailable` (its library cannot be reached
  now, for example a drive that is not plugged in).
- `save_roots`: the values of the save-rule placeholders (next section).
- `local_assets`: pictures the store already keeps on disk.
- `remote_assets` (optional, absent from an older plugin's answer): pictures
  the store publishes at an address, each `{kind, url, language?, width?,
  height?}` with `kind` one of `cover`, `hero`, `logo`, `header`, `icon`.
  See "Remote assets" below.
- `store_page` (optional, absent from an older plugin's answer): where the
  store's public page of the game is found, `{namespace, item_id?,
  app_name?}`. See "Store page" below.
- `store_art` (optional, absent from an older plugin's answer): the files
  the store names for the game's pictures on its own servers and where it
  sets the logo, `{cover?, hero?, logo?, icon?, client_icon?,
  logo_position?: {pin, width_pct?, height_pct?}}`. See "Store art" below.
- `cloud`: whether the store syncs saves (`true`, `false`, unknown), and
  which files it syncs, as the store writes them (Steam: `ufs.savefiles`
  and `ufs.rootoverrides`; see "The Steam provider"). The database does not
  keep those entries: the daemon holds the last scan's in memory
  (`save-paths.md`, "Paths from Steam Cloud").
- `flags`: anti-cheat (unknown in v0.1), parent game of a DLC.

`Debug` output never shows paths, persona names or account ids:
`HostPath` prints only its length, and an account's name, id and
`<storeUserId>` values are hidden (a SteamID leads to a public profile).

### Remote assets

A provider that knows where its store keeps a game's pictures (Epic: the
launcher's catalog cache lists them) says so in `remote_assets`; it
**never downloads anything itself** (no provider has network access). The
daemon does, and the provider's word is only a proposal. Which kinds are
downloaded, in what order, and what the cache keeps is the store media's
policy (`store-media.md`): the provider is the owner of its copies'
pictures, and the daemon has owners of its own with fixed hosts.

- the URL must be `https:` and its host one of the provider's
  `media_hosts` (`plugins.md`, "Media hosts"), else it is dropped without a
  request; a provider with no `media_hosts` gets no download at all;
  a store the daemon does not serve this run (Epic uninstalled, or off)
  keeps its manifest's `media_hosts` for the copies it left in the
  library, so their pictures still show; a provider whose id is a daemon
  owner's name (`steam-store`) gets no hosts at all;
- only the kinds the media plan downloads: `cover`, `icon`, `logo`, `hero`
  (never `header`);
- at most 8 per copy, each URL at most 2048 characters (the daemon keeps
  only that much of an answer);
- only a picture whose first bytes are JPEG or PNG and whose end is
  the format's own is kept; the type the server says does not count. A WebP
  is refused (logged as `media.not_drawable`, remembered as the URL's
  failure): the window's Qt has no WebP plugin and would draw nothing; its
  download ends at its first piece. A WebP file an older daemon kept is not
  shown and is taken away the first time the folder is used in a run (with
  the network off too) and by the cache's trim;
- the window never sees the URL. It gets the local file of a picture that
  is already in the cache, in the same `cover`, `icon`, `hero` and `logo`
  fields a store's own local pictures fill (a local file wins when both
  exist: it needs no network; the order is the media plan's,
  `store-media.md`);
- the setting "pictures and trailers from stores" (`trailers.download`) is
  the one switch for Steam's and every other store's downloads: off, nothing
  is downloaded and the pictures already kept still show. The stored value is
  read **before the first scan**, so a switch left off never lets a first pass
  out; turned off while a pass runs, the pass ends at its next picture;
- no download runs while a game runs: a worker asks before each picture, as
  it asks about the switch;
- only copies that are `installed` are looked at: a copy that is not there
  gets no download;
- a picture is kept only when its own header says at most 4096 pixels a side
  and 16 million in all (JPEG start of frame, PNG `IHDR`); the sizes a store
  lists are not believed. The header must hold
  together: a JPEG frame's declared length fits its components, a PNG's `IHDR`
  is 13 bytes with a right CRC, a PNG has image
  data, a JPEG's scan names no more components than its frame has; a picture whose header does not is not
  kept (and a file found in the cache that fails the same rule is taken
  away). A body whose `Content-Length` (as the HTTP library reads it) is over
  the size limit is refused before it is read;
- a pass that stops for the switch or for a game is remembered, and goes on at
  the first poll of the library watch after pictures may be asked for again,
  not at the next scan. A list of jobs that cannot be read, or a thread that
  cannot start, leaves the pass remembered the same way. When a pass is
  stopped by the daemon going away (the launcher is gone), pictures are not
  asked for.
- the pass's result tells whether the cache changed (a picture kept, or a file
  the trim took away): the view is built again and the windows told, so none
  keeps the path of a picture that is gone.

The loader is `asobia-daemon`'s `store_media.rs`, built on the picture
cache of `game.media` (`trailers/pictures.rs`): https only, the checks
above, a size limit (8 MiB), a plain-file cache
`cache/store-media/<owner>/` with the oldest files taken away past
256 MiB, no links in the folder, and at most 3 downloads at once for the
whole library (pictures are fetched in the background after a scan, for every
installed copy that has them, not when a card is shown).

- **Failures** wait ten minutes, then an hour, then a day, until the URL
  changes (a file is named by its URL's hash) or the daemon restarts; a success
  ends the run; the table of failures gives up its oldest entry, one at a time,
  when it is full. A "too large" failure belongs to the limit it was asked with,
  not to the URL: the same URL asked for in another size is not held back, and
  a success clears the wait of every limit the file fits. A file found in the
  cache that the size rule refuses is only looked at by readers; the ask that
  fetches the picture takes it away, under the picture's lock.
- **Budgets, pins and a set that does not fit the cache** are written in
  `store-media.md` ("A pass", "The cache"): 400 requests and 128 MiB per
  pass of one owner; covers and icons pinned, logos and heroes kept while
  they fit and not downloaded past half the cache.
- **Where the window's trust ends.** The daemon checks a file when it puts it
  in the window's answer; the window opens it by path afterwards. A program
  that runs as the same user could swap the cache folder for a junction in
  between. That is the same border as Steam's pictures and `restore.md`: what
  runs as the user can already do everything the user can, so this is not
  defended against. The
addresses are kept in the database (`game_copy.remote_assets_json`,
`store.md`, schema 5), so a start shows the covers of the last run before
the first scan ends.

### Store art

A provider whose store names its pictures by file on its own servers
(Steam: appinfo's `common.library_assets_full`, `icon` and `clienticon`)
says so in `store_art`: **names, never addresses**. Only the Steam
provider's are used, and the daemon builds the addresses on Steam's hosts
itself (`store-media.md`, "Steam's art for the gaps"):

- `cover`, `hero`, `logo`: one file each, as appinfo writes it under the
  app's folder (`library_600x900.jpg`, `<40 hex>/library_hero.jpg`): the
  English normal size, else the English double size, else the first other
  language's normal size, else its double size;
- `icon`: the community icon's hash (a JPEG); `client_icon`: the program's
  icon's hash (an ICO, not downloaded);
- `logo_position`: `pin` one of `bottom_left`, `upper_center`,
  `center_center`, `bottom_center` (Steam's `BottomLeft`, `UpperCenter`,
  `CenterCenter`, `BottomCenter`; another word gives no position), and the
  logo's box in whole percent of the hero's box (`width_pct`, `height_pct`;
  Steam writes them as text or as numbers, both are read and rounded, a
  binary float too; 0 and less,
  and over 1000, are left out). A pin a newer plugin names that this side
  does not know reads as no position, not as a broken answer;
- the provider keeps a name of at most 128 bytes; the daemon takes only the
  shapes Steam writes (`store-media.md`) and drops the rest.

The database does not keep it: the daemon holds the last scan's (the
wants are in memory anyway, and a scan runs at every start). A plugin of
before this field sends none; no protocol version was needed (an optional
field, as `remote_assets` and `store_page`).

### Store page

A provider that knows how its store names the game's public page says so
in `store_page` (Epic: the install manifest's `CatalogNamespace`,
`CatalogItemId` and `AppName`). Like `remote_assets` it is a proposal, and
the provider never asks the store anything:

- the daemon keeps a key only when it is a plain id (ASCII letters and
  digits, `-`, `_`, `.`, starting with a letter or digit, at most 64): a
  namespace that is not one drops the whole reference, an item id or app
  name that is not one is left out;
- only the Epic provider's references are looked up, and only for a game
  with no Steam copy (Steam's page wins);
- what the daemon asks of the store, and how, is its own business:
  `ipc.md`, "Epic store page". The provider's word only picks which page.

The reference is kept in the database (`game_copy.store_page_json`,
`store.md`, schema 6).

### Save roots: filling the placeholders

The save engine (`save-paths.md`) needs real values for four
placeholders:

| Placeholder | Where | Steam |
|---|---|---|
| `<root>` | `copy.save_roots.root` | the Steam install folder (where `userdata` lives), for every Steam game |
| `<base>` | `copy.save_roots.base` | `<library>/steamapps/common/<installdir>`, only if that folder is there |
| `<storeUserId>` | `report.store_user_ids`, once per scan | both forms of the id of every account with a `userdata` folder |
| `<storeGameId>` | `copy.save_roots.store_game_id` | the app id |

`<root>` is one folder, the store's own, as the ludusavi manifest uses
it: almost every Steam rule there is
`<root>/userdata/<storeUserId>/<appid>/...`, and `userdata` exists only in
the Steam install folder. Paths inside a game's library go through
`<base>`.

`<base>` is given only if the game's folder is on disk. A game Steam
calls installed whose folder is gone is `incomplete`, with a `missing`
issue, and has no `<base>`.

`<storeUserId>` has two forms per account. Steam names its own folders
with the 32-bit account id (`userdata/12345678`, form `store_folder`).
Many games name their save folders with the SteamID64 (`7656119...`, form
`store_global`). ludusavi puts `*` there; we give the real ids instead, so
a rule never matches folders of strangers. A rule that does not fit one
form finds nothing under it.

Only accounts with a `userdata` folder give values: an account that only
logged in has no saves under its id on this computer. The most recent
account comes first.

**The limit.** The save engine expands one rule into at most 64
combinations of values. A Steam rule has one `<storeUserId>` and one
`<storeGameId>`, so the provider gives at most 64 `<storeUserId>`
values (32 accounts, taken whole: both forms or none). Without the cut,
every rule would be unresolved and every snapshot incomplete. With more
accounts:

- the accounts that did not fit are listed in
  `report.accounts_left_out` (their ids; `Debug` hides them), and an
  issue (`too_large`, subject `accounts: <storeUserId> values`) says so;
- while that list is not empty, the core marks every snapshot of a game
  with a `<storeUserId>` rule incomplete: the saves of those accounts
  were not looked at.

The cut of 64 assumes one placeholder with several values per rule
(`<storeUserId>`; `<storeGameId>` and the folder placeholders have one
value). A rule that combined `<storeUserId>` with another multi-valued
placeholder could still go over. The provider cannot see rules, so the
core must check the engine's combination limit itself (the engine
reports such a rule as unresolved with "too many combinations").

## The Steam provider

Everything is read-only, local, without the network, and through the
host. Steam is never started.

### Finding Steam

1. If the user set a folder, only that one.
2. Windows: the registry value `HKCU\Software\Valve\Steam\SteamPath`
   (Steam writes it with `/` and in lower case; we switch to `\`), then
   `Program Files (x86)\Steam`, then `Program Files\Steam`.
3. Linux, under home: `.local/share/Steam`, `.steam/debian-installation`,
   `.steam/steam` (usually a link to one of the first two), the Flatpak
   folder `.var/app/com.valvesoftware.Steam/.local/share/Steam`, the Snap
   folder `snap/steam/common/.local/share/Steam`.
4. macOS: `~/Library/Application Support/Steam`.

A folder counts only if it is a local absolute path (the registry value
is user-writable: a network share there is refused) and has `steamapps`.
Not found: `needs_setup` and error 4001; access refused somewhere on the
way: `unavailable` and error 4002.

### What it reads

| File | What we take | Limit |
|---|---|---|
| `steamapps/libraryfolders.vdf` | library folders and the apps each lists | 4 MiB |
| `<library>/steamapps/appmanifest_<id>.acf` | `appid`, name, `installdir`, `StateFlags`, `SizeOnDisk`, `buildid` | 4 MiB each |
| `<library>/steamapps/common/<installdir>` | whether it is there (one `stat`) | |
| `appcache/appinfo/appinfo_XX.vdf` (binary v42 shards), else `appcache/appinfo.vdf` (binary v40 or v41) | `common.name`, `common.type`, `common.parent`, `ufs` quota and file count, `ufs.savefiles`, `ufs.rootoverrides`, `common.library_assets_full` (the cover's, hero's and logo's files, the logo's place), `common.icon`, `common.clienticon` (see "Store art") | 512 MiB (shards: 64 MiB each, 512 MiB together) |
| `userdata/` (folder names) | accounts with local data | 200 000 entries |
| `config/loginusers.vdf` | SteamID64, `PersonaName`, `MostRecent`, `Timestamp` | 4 MiB |
| `config/avatarcache/<SteamID64>.png` | the account's avatar picture, one listing of the folder per scan | 4 MiB each |
| `appcache/librarycache/<id>/` and one level of subfolders | cover, hero, logo, header, icon, with language variants | 1 000 entries |
| `userdata/<id>/config/localconfig.vdf` | `Playtime` (minutes), `LastPlayed` per app: the play time counts, and which games not installed are in the library | 16 MiB |

An account that `loginusers.vdf` does not name was deleted from the computer
(Steam leaves its `userdata/<id>` folder): `Account::in_login_list` is
`Some(false)` and the daemon counts neither its hours nor shows it in the
game's ledger (`docs/spec/store.md`, "Gone accounts"). A list that is
missing, broken or names no account marks nobody (`None` for every
account), so a failed read never turns the whole library into ghosts.

Not read: `AccountName` (half of a login, not needed), passwords and
tokens of any kind, `library_hero_blur.jpg` (the window blurs live).

Rules for the data:

- **The Steam folder is library 0**, the one found or chosen. Entry `"0"`
  of `libraryfolders.vdf` is Steam's own record of that folder: its app
  list belongs to library 0, and if it spells the same folder differently
  (the registry gives lower case), its spelling is used. It never adds a
  library and never moves library 0: a copy of Steam on another drive
  still names the original folder there, and the user's choice wins.
  When entry `"0"` names another folder, it is left out whole, its app
  list too (that list describes the other folder). On Linux,
  `.steam/steam` as a link to the real folder is therefore not scanned
  twice.
- **Library paths** from the file must be local absolute paths whose
  every part is a plain name (the same rule as for `installdir` below:
  no `...`, no device names, no trailing dot or space, no `.` part, no
  empty part except one trailing separator). A network share, a device
  path, a relative path, one with `..` or with such a part is a
  `refused_path` issue; the host is never asked to open it, and the apps
  it lists become `unavailable` copies.
- **The same folder spelled twice** (`D:\Lib`, `d:/lib/`, `D:\Lib\.`,
  `D:\Lib.`) is one library: a later spelling of an accepted library is
  dropped quietly. A refused spelling does not hide a good one after it.
  Only the spelling is compared: a junction or an 8.3 short name
  (`PROGRA~2`) to the same folder is not caught.
- **Ids are strict:** digits only, no sign, no leading zero, not 0. So
  `appmanifest_+7.acf`, `appmanifest_07.acf` and an inner `appid` of
  `7x` are not app 7.
- `StateFlags & 4` means fully installed (`installed`); without it the
  app is downloading, updating or broken (`incomplete`).
- **A manifest is skipped** (an issue naming its app) if its `appid` is
  missing or differs from its file name, or if `installdir` is not one
  plain folder name: empty, `.`, `..`, `...`, ending in a dot or a space
  (Windows drops those: `Game.` opens `Game`), with a separator, a drive
  colon, `* ? < > | "`, a control character or an invisible format
  character (Unicode category Cf, such as the right-to-left override
  U+202E or the marks U+200E, U+200F, U+2066-U+2069), a Windows device
  name (`NUL`, `CON`, `AUX`, `PRN`, `COM0`-`COM9`, `LPT0`-`LPT9`, also
  with an extension), or longer than 255 UTF-16 units (the Windows
  limit, so 128 emoji are too long). This holds on every OS: the disk may
  come from Windows.
- **The same app in two libraries:** the library whose `apps` list names
  it wins; if none or several do, the first library in Steam's order.
  The other manifest is an issue. If the manifest in the library that
  lists the app is broken, a good leftover elsewhere does **not** win (it
  would give the wrong folder as `<base>`): no copy is made, and the
  broken manifest's issue names the app, so the core keeps the card as
  "unknown".
- **An app a reachable library lists without a manifest** there is a
  `missing` issue.
- **A library that cannot be reached:** an issue, and the apps it lists
  become `unavailable` copies instead of disappearing (at most 20 000
  over all such libraries; more is a `too_large` issue).
- **appinfo versions** use Steam's numbering, the low byte of the magic
  number (`0x07564428` is v40, `0x07564429` v41, `0x0756442A` v42; older
  notes here called the first two v28 and v29). Since November 2026
  Steam splits the single `appcache/appinfo.vdf` into 256 shards
  `appcache/appinfo/appinfo_XX.vdf` (`XX` the shard index in hex), each
  with its own header, index, string table and data, and deletes the old
  file. **If `appinfo.vdf` is there, it is read and the shards are
  not;** only when it is absent are the shards read (an `appinfo.vdf`
  that is there but cannot be read is an issue, with no fall back to the
  shards). Both are on disk only while Steam converts the old file (the
  shards may be half written) or after going back to an older Steam
  client (it writes a fresh `appinfo.vdf` and leaves stale shards
  behind); in both cases the old file is the right one. SteamAppInfo's
  own tool chooses the same way (decided 26.11.2026). In the shard
  folder, names other than `appinfo_XX.vdf` are ignored. Both layouts
  give the same fields, always from the KeyValues (the shard index's
  summary of type and parent is skipped). The layout comes from the
  README and
  `AppInfo.cs` of SteamDatabase/SteamAppInfo (MIT); the parser is our
  own (`appinfo.rs` and `appinfo/shard.rs` hold the layout tables).
- **A shard is trusted only whole:** both CRC-32 checksums (header; index
  and string table) must match, its index must match its file name and
  be below the shard count (at most 256), and the sizes in its header
  must fit in the file. Otherwise it is skipped with an issue
  (`malformed`, or `unknown_format` for another version) and the other
  shards still count. Issues of broken shards are grouped by kind
  (`appcache/appinfo/appinfo_00.vdf and 255 more shards`), so a newer
  Steam gives one clear `unknown_format` issue, not 256. Shards the
  headers promise but that are not on disk are one `missing` issue
  (`appcache/appinfo: 3 of 256 shards`). Shards are read one at a time;
  when the 512 MiB for all of them are spent, the rest are not read (one
  `too_large` issue for `appcache/appinfo`).
- The title is the manifest's `name`; appinfo's name is the fallback.
- `common.type`: `Game`, `Demo`, `DLC`, `Tool` and `Config` (tools and
  redistributables), `Application`, music and video. Steam's tools
  (Proton, Steamworks Common Redistributables) are returned with their
  kind, and the core leaves them out of the library.
- `ufs` with a quota or a file count above 0 means Steam Cloud is on;
  `ufs` with neither means off; no `ufs` means unknown.
- `ufs.savefiles` (root, path, pattern, recursive, platforms) and
  `ufs.rootoverrides` (root, os, oscompare, useinstead, addpath,
  pathtransforms) go into `cloud.save_files` and `cloud.root_overrides`
  as written, nothing checked (letter case of keys ignored, `recursive`
  as a number or text). At most 64 entries of each and 16 platforms or
  transforms per entry, each text at most 1024 bytes; an app over a cap
  keeps no entries and says `too_many_entries`.
- Not installed games (on request only): apps played on at least one
  account of this computer (in its `localconfig.vdf`, a `Playtime` above
  0 or a `LastPlayed` above 0) that appinfo calls a game or demo, with a
  name. An app that the file names with neither is not played. The
  library cache gives pictures only: it once stood for "owned" too, but
  Steam keeps pictures of everything it showed (store pages, friends'
  games), and in one real library it listed about 1200 games never
  played there (22.11.2026). Games owned but never played on this
  computer are therefore not listed; the full list of licenses is a
  later step.
- The most recent account: the one with `MostRecent` set, or, since newer
  clients dropped the flag, the newest `Timestamp`. At most 256 accounts
  are kept (those with a `userdata` folder first).
- **Avatars.** Steam keeps the avatar of every account that signed in on
  this computer in `config/avatarcache/<SteamID64>.png`. Each account the
  scan reports carries that path as its `avatar` when the file is there,
  and `None` otherwise. The folder is listed once per scan (like the
  library cache), and only a plain file counts: a link is never followed
  (it could lead anywhere, and Steam makes none), and the file must be
  within the table's limit. A missing, linked or too big avatar is
  skipped without an issue: it is a nicety, not a fact about the
  library. The daemon sends the path on only after the host passed it as
  a plain file, under the cover's rules (`docs/spec/ipc.md`,
  "Accounts").
- `Playtime` is minutes by community knowledge; no official source says
  so (spike S9). Asobia shows `max(own count, Steam's)` and never adds
  them up; it never writes Steam's number back.

### Noticing changes

`LibraryProvider::change_stamp(host)` (Steam: `crates/asobia-provider-steam/src/watch.rs`)
is one number that stays the same while nothing a scan reads changes. It is an
optional call of the contract (capability `change_stamp`), so it works the same
for a provider in its own process; the daemon asks it to know when to scan
again (`docs/spec/ipc.md`, "The library follows Steam"). The same build gives
the same stamp in another process, so a plugin started again does not look like
a change. It hashes, from listings and `stat` only (size and
change time, never file contents):

- which Steam folder was found, and each library folder with whether it is
  reachable (a drive plugged in or out moves it);
- `steamapps/libraryfolders.vdf` and `config/loginusers.vdf`;
- the names, sizes and change times of each reachable library's
  `appmanifest_<id>.acf` files;
- each account's `userdata/<id>/config/localconfig.vdf` (the play time).

It leaves out `appinfo` and the pictures: Steam rewrites them while it runs and
the scan does not need them at once. The rules of a scan hold, because the stamp
goes through the same host and the same library reading: a library folder the scan
refuses is not looked at; a link where a folder or file should be is treated as
the scan treats it (Windows: refused, it counts as missing; Linux: followed, as
Steam's own folder is a link there; a link among a folder's entries is never a
manifest); and a folder that is not there is the same as one that is empty. The stamp compares only with stamps of
the same run. Cost: a listing per library and a `stat` per manifest, plus the
read of `libraryfolders.vdf`. Not seen: a rewrite that keeps a file's size and
its change time to the second.

### Hostile files

All of Steam's files are user-writable and may be garbage. The provider:

- reads every file with a size limit (table above), and folders with a
  count limit;
- keeps memory bounded by the file sizes: a text VDF tree borrows its
  strings from the file and holds at most 500 000 pairs; the appinfo
  parser builds no tree and never copies a key (the string table shrinks
  to one byte per string), and sizes no list from a count in the file.
  A test with a counting allocator checks that a hostile file costs less
  than four times its size plus 8 MiB, and that a scan at the cap of
  20 000 unavailable copies with 256 accounts stays under 40 MB;
- parses text VDF with its own parser: nesting deeper than 32 is refused,
  a cut-off file is refused as a whole (it may be missing exactly the
  entries that matter), invalid UTF-8 is read lossily, conditions like
  `[$WIN32]` after a key or a value are ignored;
- parses binary appinfo with every read bounds-checked and nesting
  limited to 32; a broken record is skipped alone, a cut-off file keeps
  the records before the cut, a broken v42 shard is skipped alone (see
  the rules above), an unknown version is `unknown_format` with no
  metadata and no guess;
- never panics: property tests feed random bytes to the text parser and
  to a whole scan, and to the appinfo parser both files of random bytes
  and files with a valid header and records of random KeyValues (so the
  record parsing is reached, not only the magic check); v42 shards get
  random indexes and data behind valid checksums, so the index and the
  KeyValues are reached too. The appinfo parsers are also checked
  against hand-written bytes, not only against the test writer.

Why our own text parser and not the `keyvalues-parser` crate (0.2.4,
MIT OR Apache-2.0): it is built on `pest`, its recursion has no depth
limit of its own, it calls `unwrap` inside, and it needs valid UTF-8
text. What we need is small: a depth limit, a size limit on the tree,
typed errors and lossy UTF-8.

### The loop test

The architecture plan promises that Steam uses nothing a plugin could
not. The loop test runs the provider twice on the fake Steam: directly,
and through `LoopbackProvider`, which sends every call and answer, in both
directions (core to provider, provider to host), through JSON. The
answers must be equal, for good files, broken files and a missing Steam.
The same comparison runs against the real plugin program
(`docs/spec/plugins.md`, "Parity").

### The launch plan

A provider answers "how does this copy start, and how do you tell it
runs" with plain data; it never starts anything itself. The pipeline in
`asobia-core` runs the plan (`docs/spec/launch.md`).

```rust
pub struct LaunchPlan {
    pub steps: Vec<LaunchStep>,      // v0.1 runs exactly one
    pub tracking: TrackingHint,
    pub expect: LaunchExpectations,  // start_timeout_secs, client_may_prompt
}
pub enum LaunchStep {               // #[non_exhaustive]
    Spawn { exe: HostPath, args: Vec<String>, cwd: Option<HostPath> },
    ClientCommand { client: HostPath, args: Vec<String> },
    Unknown,                        // a kind from a newer plugin; never written
}
pub enum TrackingHint {             // #[non_exhaustive]
    ProcessTree,
    InstallDir { dirs: Vec<HostPath>, exclude: Vec<String> },
    Unknown,
}
```

Both enums are `#[non_exhaustive]` and read a kind they do not know as
`Unknown` (`#[serde(other)]`), so a plan from a newer plugin is refused by
the core with `launch.unsupported_plan` instead of failing to parse or
being guessed at. `OpenUri`, `ActivateApp` and `BrokeredTool` (Xbox,
legendary, umu) are planned and not built.

The call and its answer travel over the wire like every other call
(`ProviderCall::LaunchPlan`, `ProviderReply::LaunchPlan`), and the loop
tests compare the plan given directly and through JSON.

| Provider | Plan | Refused (`provider.not_launchable`) |
|---|---|---|
| Steam | `ClientCommand`: `<Steam folder>/steam.exe` (`steam.sh` on Linux; macOS is `unsupported`) with `-silent steam://rungameid/<appid>`; `InstallDir` with the copy's folder; start timeout 300 s, the client may prompt | not `installed` (updating, broken, not there), an app id that is not one strict Steam id (`10 -shutdown`, `+10`, `010`), an install folder that is not a local absolute path |
| manual | `Spawn` with the user's program, arguments and working folder (default the game's folder); `ProcessTree`; start timeout 60 s | a game it does not know, a program that is not a file or not a local absolute path |

The Steam folder comes from the same search as the scan (`<root>`), not
from the copy, and the client program must be a file there (otherwise
`provider.store_not_found`). Steam is never started by the provider or by
its tests.

## The manual provider

Games the user adds by hand (`crates/asobia-provider-manual`). Its list is
its whole store: `ManualProvider::new(games)`, each with an id, a title,
the program, arguments, an optional working folder and an optional game
folder (default: the program's folder). It looks at the user's own paths
only with `stat`.

- `scan`: one copy per game, sorted by id: `installed` if the program is
  a file, `incomplete` if only the game's folder is there, `unavailable`
  otherwise (a drive that is not plugged in) or for a path that is not
  local and absolute (a `refused_path` issue, never opened). `<base>` is
  the game's folder for an installed or incomplete copy; no `<root>`, no
  `<storeGameId>`, no accounts.
- `launch_plan`: built from its own list, not from the copy's fields (the
  copy only names the game).
- A game's icon (a picture the daemon keeps, the program's own icon) is
  the copy's `icon` asset when `stat` says it is a file now.
- Where the list comes from: the data folder's games file (`games.json`),
  whose format lives in the crate (`games_file`): the command line keeps
  save rules and `launch add` there, the daemon adds the window's games
  (`library.add`, `docs/spec/ipc.md`). Its games with a `launch` entry are
  the provider's; the crate only reads and writes the format, the callers
  the file. The daemon launches them too: its provider registry holds the
  manual provider as the games file says at each call (`ManualLaunches`
  in `crates/asobia-daemon/src/manual.rs`), so a game added a moment ago
  plays; their save rules come from the same file.
- **Reserved keys.** Keys starting with a store's prefix (`steam-`,
  `epic-`: `games_file::STORE_KEY_PREFIXES`) belong to that store's games.
  The window never makes such keys (it makes `local-*`); only the command
  line or a hand-edited games file has them. An entry under a reserved key
  gives its save rules to the store's game of that key (as `launch add`
  and `rules` on `steam-10` always did), and its `launch`, if any, is
  ignored: the entry never becomes a game added by hand, and the daemon's
  log counts it as skipped. It is not renamed.

## How the CLI and the core call it

```rust
use asobia_api::{LibraryProvider, ScanRequest};
use asobia_provider_steam::{SteamConfig, SteamProvider};

let steam = SteamProvider::new(SteamConfig::default()); // or a folder the user chose
let report = steam.scan(&host, &ScanRequest::default())?; // host: from asobia-platform
for copy in report.copies.iter().filter(|c| c.kind.is_playable()) {
    // asobia_saves::Placeholders for this copy (HostPath -> PathBuf):
    //   set_folder(Anchor::Root, copy.save_roots.root)
    //   set_folder(Anchor::Base, copy.save_roots.base)
    //   add_value(Var::StoreUserId, v) for each v in report.store_user_ids
    //   add_value(Var::StoreGameId, copy.save_roots.store_game_id)
}
// report.health.state and report.health.issues go to the "Sources" screen.
```

## Not done yet

- **Real host:** `HostApi` for the real computer belongs in
  `asobia-platform` (registry read included), with the rules above. Until
  then the provider was checked on a real Steam folder with a throwaway
  `std::fs` host.
- **Permission checks** on each host call: only for a provider in its own
  process (`docs/spec/plugins.md`).
- **Anti-cheat flag:** no local Steam file says it reliably; always
  unknown.
- **Same folder under another name:** junctions, links (other than entry
  `"0"`) and 8.3 short names are not recognised; such a library would be
  scanned twice (its manifests then show up as duplicates). Needs the host
  to compare real folders.
- **Letter case:** Windows compares names with NTFS's own case table; we
  use Unicode lower case. For a few rare letters two spellings of one
  folder may not match (ASCII and common letters agree).
- **appinfo v40 and v41 are read whole** (about 6 MiB here). A large
  library may make the file much bigger; reading it in pieces needs a
  ranged read in `HostApi`. v42 shards are read one at a time.
- **v40** of appinfo is checked only on generated and hand-written files;
  the real Steam here writes v41.
- **v42 is checked only against the format description** (README and
  `AppInfo.cs` of SteamDatabase/SteamAppInfo, November 2026) and on
  generated and hand-written shards: no real v42 file was at hand. Not
  confirmed on a real file: the CRC-32 variant (we use the common IEEE
  one, as in Valve's Source SDK), that the header checksum covers all ten
  fields before it, and that Steam writes
  all 256 shards even when some are empty (if not, the `missing` issue
  would show up on every scan).
- **Play time** unit not confirmed (spike S9).
- **Big Picture shortcuts, non-Steam games added to Steam, family
  sharing:** not read.
