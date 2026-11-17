# Providers: the contract, and what the Steam provider reads

A *provider* is a source of games: a store (Steam), or the user's own list
(manual games). It finds copies of games on this computer and describes
them. It does not launch, write or decide anything; the core does.

Code: `crates/asobia-api` (the contract), `crates/asobia-provider-steam`
(the built-in Steam provider).

## The contract

### The host: the provider's only door

A provider never touches the operating system itself. It asks a
`HostApi`, which in v0.1 can:

| Call | What it does |
|---|---|
| `os` | which system this is (Windows, Linux, macOS) |
| `known_dir` | a well-known folder: home, `Program Files (x86)`, `Program Files` |
| `stat` | what is at a path (file, folder), following links |
| `list_dir` | the entries of a folder, links shown as links; with a limit on the count |
| `read_file` | a whole file, with a limit on the size |
| `read_registry` | one registry value (Windows only) |

There is **no write call** and no network call. Principle 4 says Asobia
never writes into a store client's folders; without a write call, a
provider cannot break that promise even by mistake.

Limits are given by the caller and enforced by the host: a file over the
limit is refused with `too_large` before it is read.

The real host lives in `asobia-platform`. Tests use `FakeHost` from
`asobia-api` (feature `fake-host`): files, folders, links and registry
values in memory.

**Synchronous.** The architecture plan sketched `async` calls. In v0.1
every call is a local read, the core calls providers on a worker thread,
and a plain trait works as `&dyn HostApi` without extra crates. A plugin
host can still implement it by blocking on its pipe. If waiting starts to
matter (network, later), an async variant can be added next to it.

### The provider

`LibraryProvider` has five calls:

| Call | Answer |
|---|---|
| `descriptor` | id (`steam`), optional capabilities (`playtime`), permissions it uses |
| `health` | a quick check: is the store there? |
| `accounts` | store accounts that used this computer, plus health |
| `scan` | every copy found (`CopyRecord`), the accounts, plus health |
| `playtime` | the store's own play time per account and game, plus health |

Permissions are declared (and shown to the user under "Sources"); checking
each host call against them comes with the plugin host.

### Whole failures and partial answers

A call fails as a whole only when it cannot answer at all. The errors are
codes in the 4xxx range of the protocol, with a stable key the window
translates:

| Code | Key | When |
|---|---|---|
| 4001 | `provider.store_not_found` | the store client is not installed, or not found |
| 4002 | `provider.host_failed` | a host call the provider cannot work without failed |
| 4003 | `provider.unsupported` | the provider has no such capability |
| 4004 | `provider.protocol` | a call or answer did not survive the wire |

Everything partial is an answer with a health and a list of issues. A
game must never disappear without a word, so every file or entry the
provider skipped is an issue.

| Health | Meaning |
|---|---|
| `ok` | everything was read |
| `degraded` | there are results, but something was skipped (see the issues) |
| `needs_setup` | the user must act first: install the store, or point Asobia to it |
| `unavailable` | the provider cannot work now (access was refused on the way) |

An issue has a kind (`store_not_found`, `library_missing`, `unreadable`,
`malformed`, `unknown_format`, `too_large`, `entry_skipped`), an optional
host error as the cause, and a subject. The subject never holds an
absolute path: it is a path relative to the store folder
(`steamapps/libraryfolders.vdf`), a library number (`library 2`), an
account number (`account 0`) or an app id. At most 256 issues are listed;
one more says how many were left out.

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
- `cloud`: whether the store syncs saves (`true`, `false`, unknown).
- `flags`: anti-cheat (unknown in v0.1), parent game of a DLC.

`Debug` output never shows paths or persona names: `HostPath` prints only
its length, and an account's name is hidden.

### Save roots: filling the placeholders

The save engine (`save-paths.md`) needs real values for four
placeholders. The provider gives them per copy:

| Placeholder | Field | Steam |
|---|---|---|
| `<root>` | `roots`, most useful first | the Steam folder, then the game's library if it is another folder |
| `<base>` | `base` | `<library>/steamapps/common/<installdir>`; none if not installed |
| `<storeUserId>` | `store_user_ids` | every account: the 32-bit account id **and** the SteamID64 |
| `<storeGameId>` | `store_game_id` | the app id |

Why two `<root>` values. In the ludusavi manifest, almost every Steam
rule is `<root>/userdata/<storeUserId>/<appid>/...`, and `userdata` exists
only in the Steam folder, not in other libraries. A few rules point inside
the library (`<root>/steamapps/...`). So the core tries a rule with each
value; under the wrong one it simply finds nothing.

Why two forms of `<storeUserId>`. Steam names its own folders with the
32-bit account id (`userdata/12345678`, form `store_folder`). Many games
name their save folders with the SteamID64 (`7656119...`, form
`store_global`). ludusavi puts `*` there; we give the real ids instead,
so a rule never matches folders of strangers. A rule that does not fit
one form finds nothing under it. Two accounts give four values, well
under the engine's limit of 64 combinations.

## The Steam provider

Everything is read-only, local, without the network, and through the
host. Steam is never started.

### Finding Steam

1. If the user set a folder, only that one.
2. Windows: the registry value `HKCU\Software\Valve\Steam\SteamPath`
   (Steam writes it with `/` and in lower case; we switch to `\`), then
   `Program Files (x86)\Steam`, then `Program Files\Steam`.
3. Linux: `~/.steam/steam`, `~/.local/share/Steam`, then the Flatpak
   folder `~/.var/app/com.valvesoftware.Steam/.local/share/Steam`.
4. macOS: `~/Library/Application Support/Steam`.

A folder counts only if it has `steamapps`. Not found: `needs_setup`, or
`unavailable` if access was refused somewhere on the way.

### What it reads

| File | What we take | Limit |
|---|---|---|
| `steamapps/libraryfolders.vdf` | library folders and the apps each lists | 4 MiB |
| `<library>/steamapps/appmanifest_<id>.acf` | name, `installdir`, `StateFlags`, `SizeOnDisk`, `buildid` | 4 MiB each |
| `appcache/appinfo.vdf` (binary, v28 and v29) | `common.name`, `common.type`, `common.parent`, `ufs` quota | 512 MiB |
| `userdata/` (folder names) | accounts with local data | 200 000 entries |
| `config/loginusers.vdf` | SteamID64, `PersonaName`, `MostRecent`, `Timestamp` | 4 MiB |
| `appcache/librarycache/<id>/` and one level of subfolders | cover, hero, logo, header, icon, with language variants | 1 000 entries |
| `userdata/<id>/config/localconfig.vdf` | `Playtime` (minutes), `LastPlayed` per app | 64 MiB |

Not read: `AccountName` (half of a login, not needed), passwords and
tokens of any kind, `library_hero_blur.jpg` (the window blurs live).

Rules for the data:

- The Steam folder is library 0. Entry `"0"` of `libraryfolders.vdf` is
  Steam's own spelling of it; when it names the same folder (the registry
  gives lower case; on Linux `~/.steam/steam` is a link), that spelling
  is used, so one folder is never scanned twice.
- `StateFlags & 4` means fully installed (`installed`); without it the
  app is downloading, updating or broken (`incomplete`).
- A manifest whose `appid` differs from its file name, or whose
  `installdir` is not one plain folder name (`..\..\Windows`, `C:x`, empty),
  is skipped with an issue: it must never become a game folder.
- The same app in two libraries: the first library wins (Steam's order),
  the other is an issue.
- A library that cannot be reached: an issue, and the apps it lists
  become `unavailable` copies instead of disappearing.
- The title is the manifest's `name`; appinfo's name is the fallback.
- `common.type`: `Game`, `Demo`, `DLC`, `Tool` and `Config` (tools and
  redistributables), `Application`, music and video. Steam's tools
  (Proton, Steamworks Common Redistributables) are returned with their
  kind, and the core leaves them out of the library.
- `ufs` with a quota or a file count means Steam Cloud is on; `ufs`
  without either means off; no `ufs` means unknown.
- Not installed games (on request only): apps with a folder in the
  library cache that appinfo calls a game or demo, with a name. Steam
  keeps pictures for owned games, so this is a good guess at "owned",
  not proof.
- The most recent account: the one with `MostRecent` set, or, since newer
  clients dropped the flag, the newest `Timestamp`.
- `Playtime` is minutes by community knowledge; no official source says
  so (spike S9). Asobia shows `max(own count, Steam's)` and never adds
  them up; it never writes Steam's number back.

### Hostile files

All of Steam's files are user-writable and may be garbage. The provider:

- reads every file with a size limit (table above), and folders with a
  count limit;
- parses text VDF with its own parser: nesting deeper than 32 is refused,
  a cut-off file is refused as a whole (it may be missing exactly the
  entries that matter), invalid UTF-8 is read lossily;
- parses binary appinfo with every read bounds-checked and nesting
  limited to 32; a broken record is skipped alone, a cut-off file keeps
  the records before the cut, an unknown version is `unknown_format`;
- never panics: property tests feed random bytes to both parsers and to a
  whole scan.

Why our own text parser and not the `keyvalues-parser` crate (0.2.4,
MIT OR Apache-2.0): it is built on `pest`, its recursion has no depth
limit of its own, it calls `unwrap` inside, and it needs valid UTF-8
text. What we need is about 150 lines with a depth limit, typed errors and
lossy UTF-8.

### The loop test

The architecture plan promises that Steam uses nothing a plugin could
not. The loop test runs the provider twice on the fake Steam: directly,
and through `LoopbackProvider`, which sends every call and answer, in both
directions (core to provider, provider to host), through JSON. The
answers must be equal, for good files, broken files and a missing Steam.

## How the CLI and the core call it

```rust
use asobia_api::{LibraryProvider, ScanRequest};
use asobia_provider_steam::{SteamConfig, SteamProvider};

let steam = SteamProvider::new(SteamConfig::default()); // or a folder the user chose
let report = steam.scan(&host, &ScanRequest::default())?; // host: from asobia-platform
for copy in report.copies.iter().filter(|c| c.kind.is_playable()) {
    // copy.save_roots -> asobia_saves::Placeholders (one set per `<root>`
    // value, since set_folder replaces): set_folder(Anchor::Root, root),
    // set_folder(Anchor::Base, base), add_value(Var::StoreUserId, v) for
    // each id, add_value(Var::StoreGameId, id). HostPath -> PathBuf there.
}
// report.health.state and report.health.issues go to the "Sources" screen.
```

## Not done yet

- **Launch plan** (`steam.exe -silent steam://rungameid/<id>` plus tracking
  by install folder): comes with the launch pipeline.
- **Real host:** `HostApi` for the real computer belongs in
  `asobia-platform` (registry read included). Until then the provider was
  checked on a real Steam folder with a throwaway `std::fs` host.
- **Permission checks** on each host call: declared only.
- **Anti-cheat flag:** no local Steam file says it reliably; always
  unknown.
- **Several `<root>` values in one snapshot:** the save engine takes one
  folder per placeholder. The core must run a rule once per root (or the
  engine must learn several); not decided.
- **appinfo is read whole** (about 6 MiB here). A large library may make
  it much bigger; reading it in pieces needs a ranged read in `HostApi`.
- **v28** of appinfo is checked only on generated files; the real Steam
  here writes v29.
- **Play time** unit not confirmed (spike S9).
- **Big Picture shortcuts, non-Steam games added to Steam, family
  sharing:** not read.
