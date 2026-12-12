# Plugins: providers in their own process

A *plugin* is a program that serves one provider (`docs/spec/providers.md`)
to the daemon. The daemon starts it, talks to it over its standard input
and output, and answers its requests for files, folders and registry
values, but only those its manifest grants. The plugin never touches the
computer itself.

The first plugin is Asobia's own Steam provider, `asobia-plugin-steam`. It
runs the same code as the built-in provider, so the two can be compared
answer by answer (see "Parity"). The second is the Epic provider,
`asobia-plugin-epic` (`docs/spec/provider-epic.md`), the first with a
narrow grant: Epic's data folder to read, `stat` anywhere, nothing else.

**What this protects against, and what not (stage 1).** The plugin host
contains a plugin that is broken: one that crashes, hangs, stops reading,
floods, lies about the shape of its answers or asks for more than it was
granted. It does **not** contain a hostile one. A plugin still runs with
the user's rights: it can read the user's files itself, and ask the system
to start a program for it (WMI on Windows, `setsid` and a double fork on
Linux), outside its job. The Job Object contains crashes and runaway
children, not intent. That is acceptable for Asobia's own Steam and Epic
plugins, built from this repository, and for nothing else: **third-party plugins
are not enabled until stage 2** (an OS sandbox, below).

Code: `crates/asobia-plugin` (the protocol, both sides, the permission
check; no OS code), `crates/asobia-plugin-steam` and
`crates/asobia-plugin-epic` (the programs),
`crates/asobia-platform/src/processes/plugin.rs` (starting and ending the
process), `crates/asobia-daemon/src/plugins.rs` (which provider runs where).

Version of this protocol: **1.2**.

| Version | What it added |
|---|---|
| 1.0 | the protocol |
| 1.1 | the known folder `local_app_data` and the permission `read_files` (exact files). A daemon of 1.0 knows neither: the descriptor of a 1.1 plugin that uses them does not parse there, the handshake fails and the plugin is stopped, so nothing else is ever granted in their place. Today both sides are built together from this repository |
| 1.2 | the permission `account_files` (the files of account folders, under opaque names) and the scan's `not_installed_incomplete` and `not_installed_kept` (`providers.md`). A daemon of 1.1 does not know the permission: the handshake fails as for 1.1 above. A plugin of 1.1 does not know it either and fails to read `initialize` (its `granted` names it): the plugin stops, Epic is not served that run, nothing is granted in its place. Both sides ship together from this repository, so neither meets the other |

## Processes

```text
asobia-daemon ──starts──> asobia-plugin-steam      (no window, no focus)
      │  stdin:  requests of the daemon, answers to host calls
      │  stdout: answers of the plugin, host calls
      │  stderr: nowhere
      └── Windows: the plugin is alone in a Job Object
```

- **On demand.** The daemon starts the plugin at the first call that needs
  it, not at its own start.
- **Idle stop.** After 60 s without a call, the daemon closes the plugin's
  input; the plugin ends by itself, or is killed after 1 s. The next call
  starts it again. Once a game is seen running the daemon calls nothing (the
  library watch sleeps, the launch stops asking Steam's log), so the plugin
  ends a minute into play and stays away until the game is over.
- **Job Object (Windows).** The plugin is created inside a job of its own:
  the job is an attribute of the creation (`PROC_THREAD_ATTRIBUTE_JOB_LIST`),
  so there is no moment in which it runs, or waits, outside it. It inherits
  exactly its two pipe ends (`PROC_THREAD_ATTRIBUTE_HANDLE_LIST`) and shows
  no "app starting" cursor. The job:
  - ends the plugin when the daemon closes the job, exits or crashes
    (`KILL_ON_JOB_CLOSE`);
  - holds **one** process: the plugin cannot start another program
    (`ACTIVE_PROCESS` limit 1). Starting a game or a store client is never
    the plugin's job: it describes a launch plan, the daemon runs it;
  - caps the memory of the job at 1 GiB (`JOB_MEMORY`);
  - ends the plugin at once after a crash, without Windows Error Reporting
    (`DIE_ON_UNHANDLED_EXCEPTION`).
- **Linux:** the plugin leads its own process group, and ending it ends the
  group. The leader is not reaped before the group is killed (`waitid` with
  `WNOWAIT`), so the group id cannot belong to another program by then. No
  memory or process limit, and a child that calls `setsid` leaves the group
  (stage 2: a cgroup).
- **A kill never waits.** Ending a plugin ends its job (or group) and
  returns. On Linux the leader is handed to one reaper thread, started
  with the first plugin (no plugin starts without it).
- **No game takes the pipes along.** The plugin's two pipe ends are
  inheritable only while it starts; every start in Asobia that inherits
  handles (the plugin's, a tracked game's through `std::process::Command`)
  takes one process-wide lock for that moment
  (`asobia-platform`'s `processes::inherit_lock`).
- **Error output** goes nowhere. The daemon's log never takes text from a
  plugin: it could hold paths, which carry the user's name.

The program is found next to the daemon's own program (or in
`ASOBIA_PLUGIN_DIR`), named `<program>` plus the system's ending (`.exe` on
Windows). It starts in its own folder with the daemon's environment and no
arguments.

## Where Steam runs

| `ASOBIA_STEAM_PROVIDER` | Steam provider |
|---|---|
| unset, empty, `plugin` | in `asobia-plugin-steam` |
| `in-process` | inside the daemon (as before plugins) |
| anything else | the daemon does not start (`daemon: ASOBIA_STEAM_PROVIDER must be ...`) |

When the plugin's program is not there (a broken install, a build without
it), the daemon writes one line to its log and runs Steam inside itself.
The log's first lines always say which way Steam runs. The switch stays
until the plugin has proven itself in daily use; then the in-process path
and the daemon's dependency on `asobia-provider-steam` go.

## Where Epic runs

| `ASOBIA_EPIC_PROVIDER` (or `--epic-provider`) | Epic provider |
|---|---|
| unset, empty, `plugin` | in `asobia-plugin-epic` |
| `in-process` | inside the daemon |
| `off` | not at all (the daemon's own tests: they must never see the computer's Epic) |
| anything else | the daemon does not start |

In every mode but `off`, the daemon first looks for Epic's data itself,
through its own host: the new launcher's install list
(anything at `<LocalAppData>\com.epicgames.eglv2\installations.jsonl`, or its `.prev`)
or the old launcher's manifest folder
(`<ProgramData>\Epic\EpicGamesLauncher\Data\Manifests`). When neither is
there, Epic is left out: no provider, no plugin, one log line (`epic: no
Epic launcher data (old or new) on this computer`). It looks once, at its
start. An Epic installed while the daemon runs shows at its
next start. When the plugin's program is not there, Epic runs inside the
daemon, as Steam does. The daemon never needs the plugin to admit a launch
or to find a game's folder: it reads Epic's files itself for those (below),
so `asobia-provider-epic` stays a dependency of the daemon.

When Epic is not served in a run (`off`, or its data folder not there),
its games stay in the database with their copies, copies of saves and
play history: the library lists them as not installed (as an uninstalled
game), Play is `launch.not_launchable`, "Open folder" is
`library.not_installed` (the stored path may be stale), and neither the plan gate nor the
save roots read Epic's files for them (`plan_gates` and `trusted_roots`
get no Epic setup). The next run that serves Epic shows them as they are
again.

Epic's games are scanned with Steam's at the first scan. After that the
library watch follows each store on its own (`live.rs`): Epic's change
stamp (the manifest folder's listing and each manifest's size and time, to
the nanosecond where the system keeps it) has its own settle wait, gap and
retries, and a change rescans Epic alone. Steam giving no stamp, or its
scans failing, never holds Epic's changes (or their `library.changed`)
back, nor the other way round. Epic is also rescanned every 5 minutes
whatever its stamp says, as a backstop for what file times cannot show,
and also while it gives no stamp at all. Such a rescan tells two things
apart: Epic confirmed absent (its manifest folder gone,
`provider.store_not_found`) is a look that worked, and its games then
show as not installed, with their copies and history kept, until a later
scan finds Epic again; any other failure is temporary, what is shown
stays, and the scan is tried again with the usual growing gaps. The stores
are asked one after another on the watch's one thread: every call into a
plugin has its own deadline (above), so no store gets a thread of its own.

## Messages

JSON-RPC 2.0, one message per line, UTF-8, no batches: the framing and the
message rules of `docs/spec/ipc.md` ("Framing", "Messages", "Ids").

The daemon reads a plugin's lines with its own reader and parser
(`asobia-plugin`'s `host/reader.rs`, `host/incoming.rs`), not with the
window's: a line is never turned into a JSON tree. Its envelope keeps its
parts as slices of the line, and the part that is needed is read straight
into its own type. Unknown members are refused (a padded message is not a
message), and the reader gives up on a line as soon as it passes its limit,
without waiting for its end.

| What | Longest line |
|---|---|
| an answer of the plugin (a result) | 64 MiB; longer is a protocol failure (below) |
| a host call or an error of the plugin | 64 KiB; a longer host call is answered `rpc.invalid_params` (`reason: too_large`), a longer error is a protocol failure |
| daemon to plugin | what the plugin asked for: a file read of the host's cap (128 MiB) is about 171 MiB of base64; the plugin's side reads up to that and measures base64 before decoding it |

**One call at a time.** The daemon sends a request and sends nothing else
until its answer comes, except answers to the plugin's host calls. The
plugin calls the host only while it serves a request, and waits for each
answer before the next call. So both sides are plain loops. Calls that run
at the same time on the daemon's side wait their turn (a scan of a few
hundred milliseconds holds a launch plan back that long). Concurrent calls
may come with a later minor version, agreed in `initialize`.

Notifications are not used yet. The daemon ignores those of a plugin (a
newer plugin may send some), and they do not count as progress (below); the
plugin ignores those of the daemon.

**Nothing waits without a deadline.** Every call has one deadline, from the
moment it is asked, also while it waits for another call. The daemon writes
to a plugin through a bounded queue (one file answer at the read cap plus
1 MiB) and a writer thread of its own: a plugin that stops reading fails
the call at its deadline and is killed, it cannot block the daemon. The
plugin's process sits behind its own small lock, so it can be killed while
a call holds it (the daemon's shutdown does that first), and a kill never
waits.

## The handshake

The daemon's first request:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocol":{"major":1,"minor":1},
  "host":{"name":"asobia-daemon","version":"0.1.0","os":"windows"},
  "plugin_id":"steam",
  "granted":[
    {"kind":"read_registry","key":{"hive":"current_user","path":"Software\\Valve\\Steam","value":"SteamPath"}},
    {"kind":"known_dirs"},
    {"kind":"read_store_folders"}],
  "settings":{"steam_dir":"D:\\Steam"}}}
```

- `host.os` is the only answer to "which system is this": there is no
  `host.os` call.
- `granted` is what the daemon will answer. Asking for more is refused per
  call (below), so a plugin can check here and say early that it cannot
  work.
- `settings` belong to the provider. The Steam plugin reads `steam_dir`
  (text or absent; anything else refuses the start).

The plugin answers:

```json
{"jsonrpc":"2.0","id":1,"result":{"protocol":{"major":1,"minor":1},
  "descriptor":{"id":"steam","capabilities":["playtime","launch","change_stamp"],
                "permissions":[...]}}}
```

or an error: `plugin.version_mismatch` (it speaks another major version),
`plugin.refused` (it cannot start with these settings). The daemon checks
the answer and stops the plugin unless:

- the major version is the daemon's;
- the descriptor's `id` is the manifest's id;
- every capability and permission in the descriptor is in the manifest. A
  plugin may claim less than its manifest, never more.

A call before `initialize` is answered `plugin.not_initialized`; a second
`initialize` is refused.

## Provider calls (daemon to plugin)

The calls of the provider contract, with the same types
(`crates/asobia-api`), as JSON-RPC methods:

| Method | Params | Result |
|---|---|---|
| `provider.health` | `{}` | `ProviderHealth` |
| `provider.accounts` | `{}` | `AccountsReport` |
| `provider.scan` | `ScanRequest`: `{"include_not_installed": bool}` | `ScanReport` |
| `provider.playtime` | `{}` | `PlaytimeReport` |
| `provider.launch_plan` | `{"copy": CopyRecord}` | `LaunchPlan` |
| `provider.launch_news` | `{"copy": CopyRecord, "since": ClientCursor \| null}` | `ClientNews` |
| `provider.change_stamp` | `{}` | `{"stamp": u64}` |
| `shutdown` | `{}` | `{}`, then the plugin exits |

The descriptor has no method: it comes with `initialize`. The daemon shows
the manifest's descriptor before the plugin ever runs.

A call of an optional capability (`playtime`, `launch` for the two launch
calls, `change_stamp`) that the manifest does not list is answered
`provider.unsupported` by the daemon itself; the plugin is not started for
it. A plugin answering `rpc.method_not_found` means the same.

`change_stamp` is the cheap "has anything a scan reads changed?" of
`docs/spec/providers.md`, "Noticing changes": the daemon asks every 5 s
while nobody plays. It is a full 64-bit number; a plugin in a language with
only floating point numbers should keep it below 2^53. It compares only
with stamps of the same plugin version.

## Host calls (plugin to daemon)

| Method | Params | Result |
|---|---|---|
| `host.known_dir` | `{"which": "home" \| "program_files_x86" \| "program_files" \| "program_data" \| "local_app_data"}` (the last from 1.1) | a path (text) |
| `host.stat` | `{"path": text}` | `FsStat` |
| `host.list_dir` | `{"dir": text, "max_entries": u32}` | `[DirEntry]`, at most `max_entries` |
| `host.read_file` | `{"path": text, "max_bytes": u64}` | the bytes as one base64 text (standard alphabet, padded), at most `max_bytes` |
| `host.read_registry` | `{"key": RegistryKey}` | `RegistryValue` or `null` |

There is no write, no network and no call to start a program: the
provider contract has none in v0.1 (`docs/spec/providers.md`). They come
with milestone M5 (`host.http`, `host.exec` through a broker), each with
its own permission.

The real host's rules all hold (`docs/spec/providers.md`, "The host"):
local absolute paths only, no links on Windows, regular files only, limits
counted while reading. Whatever the plugin asks, the daemon caps one read
at 128 MiB (Steam's appinfo shards are at most 64 MiB; the old single file
is about 6 MiB for a few hundred games; inside the daemon the provider
allows it 512 MiB, through a plugin a bigger one is a `too_large` issue)
and one listing at 200 000 entries. It writes the answer to a read into the
pipe as it encodes it, so the base64 text is never whole in its memory.

An answer that does not fit the call (more entries or bytes than asked,
text that is not base64) is a broken answer: the plugin's host call fails
with `protocol`.

## Permissions

The manifest's permissions are a grant. Every host call is checked against
it before the real host sees it (`asobia-plugin`'s `GuardedHost`):

| Call | Needs |
|---|---|
| `host.known_dir` | `known_dirs` |
| `host.read_registry` | `read_registry` with exactly that hive, key and value |
| `host.stat`, `host.list_dir`, `host.read_file` | `read_store_folders` (any local path), or a `read_folders` root the path is in |
| `host.stat`, `host.read_file` | also a `read_files` file the path names exactly (from 1.1). Never `host.list_dir`, of the file or of its folder |
| `host.stat` alone | also `stat_paths` (any local path: kind, size, time; no listing, no contents). A path inside a `read_folders` root is still walked from that root by handle; a path in an `account_files` root gets that grant's answer only |
| `host.list_dir` of its root | an `account_files` grant (from 1.2): only the account folders, each under an opaque name |
| `host.stat`, `host.read_file` | also an `account_files` file, `<root>/<opaque name>/<a granted file>` (from 1.2). Never a listing of an account's folder, never the root's `stat` |

`read_folders` is `{"kind":"read_folders","roots":[{"known":"home","path":"Games/X"}]}`:
a known folder and a path below it, never `..`. The root's names are
matched only to choose the root (whole names; on Windows letters compare
without case for ASCII only, so a twin folder whose name differs in a
letter NTFS keeps apart, such as the Kelvin sign for `K`, never matches).
The path is then **walked by the host by handle**, one plain name at a
time, starting at the known folder the grant names (so the names down to
the granted folder are walked too: a link on the way to it leads nowhere),
with `HostApi::stat_within` and friends, built on `asobia-platform`'s
`plain_dir`: no link or reparse point is followed, no `..`, no device name,
the bytes come from the handle that was opened, and a listing stops at the
first entry over its limit. Nothing a path spells can lead out of the root. A path that is not local
and absolute, or that names a stream (a `:` after the drive), is refused for
any grant.

`read_files` (from 1.1) is
`{"kind":"read_files","files":[{"known":"local_app_data","path":"com.epicgames.eglv2/installations.jsonl"}]}`:
exact files, each a known folder and the path of the file below it (never
empty, never `..`). A path matches only when it has exactly the file's
names (compared as for `read_folders`), so a twin beside it
(`installations.jsonl.evil`), anything below it and its folder are refused.
The host then walks **the grant's own names**, not the path's spelling,
from the known folder by handle (`stat_single_file_within`,
`read_single_file_within`): no link on the way or in place of the file is
followed, the bytes come from the handle that was opened, and **a file with
a second name (a hard link) is refused** (`invalid_path`; the count of names
is read from that handle: `NumberOfLinks` on Windows, `st_nlink` on Unix):
through a second name the granted name could be any file of the volume. A
listing is never answered for a file grant. The walk beneath a
`read_folders` root does not count names yet: a hard link made inside a
granted folder to a file elsewhere on the volume is read like any file there
(known, left for the stage 2 sandbox, which also stops the plugin from
making such a link itself). A
`read_folders` root that names a file would not do: its walk ends at a
folder (`read_file_within` of the root itself is `invalid_path`), and it
would allow whatever lies below a folder of that name.

A refused call is answered with `plugin.host_error`, `params.error:
"not_allowed"`, and the real host is not touched. The plugin keeps running:
a provider usually reports such a failure as an issue. The daemon writes
one log line per call that had refusals, with counts by kind only:
`plugin steam: host calls refused (not granted): paths 3`.

`account_files` (from 1.2) is
`{"kind":"account_files","root":{"known":"local_app_data","path":"com.epicgames.eglv2/cache/prod/account"},"files":["library-cache.json"]}`:
the files named by `files` (plain names: no separator, `.`, `..` or `:`)
in each folder right below `root` that is named like an account's id, 32
lower-case hex digits. A grant with any other name, or with an empty root,
allows nothing.

- **The listing.** `host.list_dir` of the root walks it by handle and
  answers with its folders of that shape only: no file, no link or
  junction, no other name. More than 8 (`MAX_ACCOUNT_FOLDERS`), or more
  than 256 entries in the root, is `too_many_entries`. Each folder comes
  under an **opaque name**: 32 hex digits made from the real name with keys
  drawn at the plugin's start (`RandomState`), the same for as long as the
  plugin runs, others at its next start. The real name (a personal id of
  the store) never reaches the plugin.
- **The files.** `host.stat` and `host.read_file` of
  `<root>/<opaque name>/<file>`: the host lists the root again, finds the
  folder the opaque name stands for (none: `not_found`; the real name in
  its place is `not_found` too) and walks the root's names, the real
  folder's name and the grant's own spelling of the file from the known
  folder by handle (`stat_single_file_within`, `read_single_file_within`):
  no link on the way or in place of the file, and no file with a second
  name.
- **Nothing else.** Not the root's `stat`, not a listing of an account's
  folder, not another file in it, nothing below it. A `stat_paths` grant
  beside it (Epic's manifest has one) never answers in the root either: any
  path whose names start with the root's (on Windows without ASCII case and
  without the dots and spaces Windows drops at the end of a name) is
  answered by the account grant's rules alone, so the real name of an
  account folder or its login files give no kind, size or time. Not caught:
  an 8.3 short name of a folder on the way (`COM~1.EPI`); such a path
  could tell the size and time of a file whose real path the plugin knows,
  never its contents, and no granted file holds an account's id.
- **The granted files must not hold the id.** The opaque name hides the
  folder's name only: a granted file that holds the account's id would hand
  it over. Epic's play time file (`playtime-cache.json`) does, so it is not
  granted (checked on real files, `provider-epic.md`).

The red team test `an_account_grant_holds_on_a_real_disk`
(`crates/asobia-daemon/tests/redteam_plugin.rs`) stages a real folder with a
hard link and a junction where account folders should be.

**Be plain about Steam.** Its manifest grants `read_store_folders`, because
`libraryfolders.vdf` names library folders on any drive. That is any local
path, within the host's rules: the same reach the built-in provider has.
Narrow roots (`read_folders`) are for plugins whose folders are known in
advance.

**Epic's grant is narrow.** `known_dirs`; `read_folders` with three
roots: `ProgramData` + `Epic` (the old launcher's manifests,
`LauncherInstalled.dat` and catalog), and under the local application data
`com.epicgames.eglv2/import-scan/v1-items` (old manifests the new launcher
kept from its import) and `com.epicgames.eglv2/images` (its own copies of
covers and wide pictures); `read_files` with two files of the new
launcher, `com.epicgames.eglv2/installations.jsonl` and
`com.epicgames.eglv2/cache/prod/catalog-cache.json`; `account_files` (from
1.2) on `com.epicgames.eglv2/cache/prod/account` with the files
`library-cache.json` and `platform-availability-cache.json` (the owned list
of each account folder, under opaque names; `provider-epic.md`, "Owned
games"); and `stat_paths`,
because the lists name install folders on any drive and the launch plan
names the launcher's program: the plugin only asks whether they are there.
**There is no root on `com.epicgames.eglv2` itself**: that folder also
holds the new launcher's login (`auth\`, `device.json`), its browser
profile and its logs, and none of it is reachable; nor is anything of an
account folder but its two granted files. The plugin cannot list
or read anything else, read the registry, or read the launcher's login. The
plugin's own test runs the real program on made-up folders of both
launchers through this grant and checks that nothing it asks is refused,
and that a file next to Epic's data folder, the new launcher's login, a
twin of its list and a junction in place of its folder are
(`crates/asobia-plugin-epic/tests/plugin.rs`).

**What `stat_paths` still tells.** It answers for any local path the
user can read: whether it exists, whether it is a file or a folder, its
size and its last change time. That is enough to learn which programs are
installed, whether a document exists, or when a file was last touched.
Epic needs it only for folders the daemon could name itself: the install
folders its manifests list and the launcher's program. Narrowing it to
those (a grant per folder, or the daemon answering "is it there" from its
own reading) is a question for the author, and is not done yet.

## The manifest

What the daemon knows about a plugin before it starts it:

```json
{"id":"steam","name":"Steam","version":"0.1.0","license":"MIT OR Apache-2.0",
 "runtime":{"kind":"process","program":"asobia-plugin-steam"},
 "provides":["library"],
 "capabilities":["playtime","launch","change_stamp"],
 "permissions":[...]}
```

The fields are the start of the plugin manifest of milestone M5
(`asobia-plugin.toml` in the architecture plan): an SPDX `license`, a
`runtime` (only `process` today), what it `provides` (only `library`). The
Steam plugin's manifest is built by the daemon from the built-in provider's
own descriptor, so the plugin gets exactly what Steam had inside the daemon.
Epic's the same way:

```json
{"id":"epic","name":"Epic Games","version":"0.1.0","license":"MIT OR Apache-2.0",
 "runtime":{"kind":"process","program":"asobia-plugin-epic"},
 "provides":["library"],
 "capabilities":["launch","change_stamp"],
 "permissions":[{"kind":"known_dirs"},
   {"kind":"read_folders","roots":[{"known":"program_data","path":"Epic"},
     {"known":"local_app_data","path":"com.epicgames.eglv2/import-scan/v1-items"},
     {"known":"local_app_data","path":"com.epicgames.eglv2/images"}]},
   {"kind":"read_files","files":[
     {"known":"local_app_data","path":"com.epicgames.eglv2/installations.jsonl"},
     {"known":"local_app_data","path":"com.epicgames.eglv2/cache/prod/catalog-cache.json"}]},
   {"kind":"account_files","root":{"known":"local_app_data","path":"com.epicgames.eglv2/cache/prod/account"},
    "files":["library-cache.json","platform-availability-cache.json"]},
   {"kind":"stat_paths"}]}
```

The Epic plugin gets no settings: it finds Epic's folders through the
host's known folders, the only places its grant lets it look. Its manifest
also names the one host its pictures may come from:
`"media_hosts":["cdn1.epicgames.com"]`.

### Media hosts

`media_hosts` (optional; absent from an older manifest, which is read as
empty) lists the only hosts the daemon may download this plugin's
`remote_assets` from (`providers.md`, "Remote assets"). It is the host's
word, like the permissions: the plugin cannot add to it, and an answer's
URL on any other host is dropped without a request. An entry must be a
plain DNS name (letters, digits and hyphens in dot-separated labels, at
least two labels, the last not all digits; no address, port, user part,
wildcard or path); anything else is ignored, never repaired. At most 8
entries are read. Whoever shows what a plugin may do shows these hosts next
to the permissions. A plugin that has none has no pictures by address. A host
that is an IPv4 address in any notation (every dot-separated part a number,
decimal, octal or `0x` hex, one trailing dot ignored: `0x7f.0x1`, `1.0x1`,
`127.1`, `0x7f000001`) is refused: by `asobia_net::is_ipv4_host`, the one check,
which the URL type of `asobia-net` and the daemon's list of a provider's hosts
both use (the manifest type checks the shape only: `asobia-plugin` cannot see
the network crate, which stays a leaf). A name with a number-looking label among
names (`images.0xface`) is a name. At most 8 hosts a plugin may have are counted
after the addresses are left out (the manifest type reads up to 64 entries).

The hosts are the plugin's owner's only (`store-media.md`, "Owners and their
hosts"): the daemon's own owners (`steam-store`) have fixed hosts of their own,
and a plugin whose id is one of their names gets no hosts.

**Before third-party plugins** (their manifests are not in the daemon's code,
as Steam's and Epic's are), two conditions: the hosts are shown to the user
when the plugin is installed, next to the permissions, and the daemon checks
the address a host name resolves to (after DNS, at each connection) and
refuses loopback, link-local and private ranges, so a plugin cannot aim the
daemon at the user's own network through a name it controls.
Manifest files, the user's consent, repositories and signatures come with
M5.

## Errors

The error object is the one of `docs/spec/ipc.md` (`code`, `message` =
`kind`, `data.kind`, `data.retryable`, `data.params`).

| Code | Kind | When |
|---|---|---|
| 4001 to 4005 | `provider.*` | the provider's own errors (`docs/spec/providers.md`), with the error itself in `params.error` (`{"kind":"host","cause":"access_denied"}`) |
| 5001 | `plugin.host_error` | a host call failed; `params.error`: `not_found`, `access_denied`, `too_large`, `too_many_entries`, `not_supported`, `not_allowed`, `invalid_path`, `io`, `protocol` |
| 5002 | `plugin.not_initialized` | a call before `initialize` |
| 5003 | `plugin.version_mismatch` | another major version of this protocol |
| 5004 | `plugin.refused` | the plugin cannot start with the given settings |
| 5005 | `plugin.result_too_large` | the answer would be longer than the line limit; it was not sent |
| -32601 | `rpc.method_not_found` | a method the other side does not know |
| -32602 | `rpc.invalid_params` | params of the wrong shape |

A provider error is believed only when its code matches the error in
`params.error`; anything else from a plugin is `provider.protocol` to the
core.

## Containment

The daemon never waits without end on a plugin and never fails with it.
What the core sees in every case is a provider error (`provider.protocol`,
or for `health` the state `unavailable`), and the daemon's log says why,
with a fixed text:

| The plugin | The daemon |
|---|---|
| sends no host call and no answer for 20 s during a call (notifications do not count) | kills it (`silent in the middle of a call`) |
| is still busy when the call's time is up: 10 s for `initialize`, 5 min for a scan, the accounts or the play time, 60 s for the rest, counted from when the call was asked | kills it (`the call took too long`) |
| does not read its input until the call's time is up | kills it (`it does not read its input`) |
| writes a line over its limit, a line that is not UTF-8, not a message of this protocol (unknown members too), or an answer to another id | kills it |
| answers with more values than the budget: 1 200 000 array elements and object members in one answer (30 000 copies of 40 values: above the provider's own caps, 20 000 copies of libraries not plugged in), 100 000 in one array, 64 KiB in one string (measured before the answer is read into its type) | kills it (`an answer over the budget`) |
| answers with a result of the wrong shape | kills it (`an answer of the wrong shape`) |
| ends in the middle of a call | (`it ended in the middle of a call`) |
| claims more than its manifest at the handshake | kills it (`claims more than its manifest`) |
| sends a host call that is too long, of the wrong shape or with unknown members | answers it `rpc.invalid_params`; the plugin keeps running |
| answers a call with an error | the error is the answer; the plugin keeps running |
| fails 3 times in a row | is not started for 30 s, doubling with each further failure up to 10 min; a good answer resets it; calls fail at once meanwhile |
| is stuck when the daemon stops | `ProcessProvider::shutdown` kills it first; the stuck call fails at once. A call stuck in a host read of a disk that does not answer is not waited for: every wait of the stop comes out of one 10 s budget, the library watch and then the database's writer are let go when it is spent, the log says so |

A call that waits for another call gives up at its own deadline, so a slow
scan cannot hold a launch plan for its whole five minutes.

The daemon's library watch judges nothing at a poll where the plugin gave
no stamp. A stamp counts as seen only after a scan that worked and a view
that refreshed (the first scan included: until then nothing is seen, and
the first stamp the plugin gives is a change); a failed scan is tried again
after the usual 30 s, doubling with each failure in a row (up to 32
times).

The plugin's side is as strict: a line from the daemon that is not a
message, or anything but the answer while it waits for a host call, ends
the plugin (exit code 1). The end of its input between calls, or
`shutdown`, ends it normally (exit code 0).

## Parity

`crates/asobia-plugin-steam/tests/parity.rs` runs the Steam provider
inside the daemon and as the real `asobia-plugin-steam` program, both made
by the daemon's own `plugins::steam_provider` and both reading through the
daemon's real host, on made-up Steam folders in a temp folder (two
libraries, one not plugged in, a game being updated, a broken manifest, a
tool, a DLC, Steam Cloud entries, two accounts with play time, an avatar,
pictures, a console log with a refusal; also a missing Steam and broken
files). Every call must give the same answer both ways, and the daemon must
build the same library from both. A real Steam folder is never read by
tests, and Steam is never started.

The Epic plugin has a test of its own
(`crates/asobia-plugin-epic/tests/plugin.rs`): the real program, started
as the daemon starts it, on made-up Epic folders (a game, its DLC, a game
on a drive that is not plugged in, a broken manifest, the launcher), with
the known folders moved into a temp folder so its narrow grant is the one
checked. It must answer as the provider inside the daemon (descriptor,
health, accounts, scan, launch plans, change stamp), be refused nothing,
be unable to read next to Epic's data folder, give the library one game
per Epic game named "Epic Games", and have its plan pass the daemon's gate
only as built there.

The containment table is tested with fake plugins on in-memory pipes
(`crates/asobia-plugin/tests/host.rs`), with system programs as
misbehaving plugins through the real process code
(`crates/asobia-daemon/src/plugins.rs`), and by the red team's tests
(`crates/asobia-plugin/tests/redteam*.rs`,
`crates/asobia-daemon/tests/redteam_plugin.rs`,
`crates/asobia-core/src/launch/tests/redteam_plugin_plans.rs`). The one
red team test still ignored is stage 2 (a plugin asking WMI for a
process).

## What the daemon takes from a plugin's answers

A plugin describes; the daemon decides what it believes.

- **Launch plans.** The core asks a plan gate (`PlanGate::admit`,
  `asobia-launch-host`'s `plans.rs`) before it starts anything, and the
  gate hands back the step that runs. A `ClientCommand` is admitted only
  when it names the very file of a client the daemon found itself (the
  file system compares, not the spelling) with the arguments its rules
  build; the step that runs is then **built by the daemon**: its own
  program path, its own arguments, the copy's id checked as digits. For
  Steam: the `steam.exe` (`steam.sh`) the provider inside the daemon finds
  through the daemon's own host, and `-silent steam://rungameid/<id>`.
  Nothing of the plugin's text reaches the command line but that id.
  For Epic: the `EpicGamesLauncher.exe` the provider inside the daemon
  finds through the daemon's own host (the new launcher's,
  `%LOCALAPPDATA%\Epic Games\Launcher\EpicGamesLauncher.exe`, first; then
  under `Program Files (x86)`, then `Program Files`,
  `Epic Games\Launcher\Portal\Binaries\Win64`, then `Win32`), with exactly
  one argument,
  `com.epicgames.launcher://apps/<namespace>%3A<item>%3A<app>?action=launch&silent=true`,
  which the daemon builds for **this** copy (the gate is made per launch,
  with the copy): it reads the game's manifest (or the new launcher's
  install list) again, takes the three ids
  only when each is a plain id (letters, digits, `-`, `_`, `.`), and only
  for a complete, playable install whose folder is there
  (`EpicProvider::launch_command`). Nothing of the plugin's text reaches
  the command line at all; its plan only has to be that same command.
  That one reading of the manifest also gives the folder the game is
  followed by (`PlanGate::tracking_dirs`, instead of the plan's) and its
  `<base>`. As the last step before the start (after the copy of the
  saves, the session row and the client's words), the manifest is read
  again the same way (`PlanGate::still_holds`), with the install folder's
  identity in the file system; a different command or folder, or a folder
  replaced under the same name, ends the launch with
  `launch.plan_changed`, nothing starts, and the session row is closed
  with nothing played. The launcher's program itself is compared by the
  file system when admitted and run by path a moment later: a program
  swapped in between needs write access to the launcher's folder, and
  whoever has that owns the user already, so it is not chased further.
  A `Spawn` runs only for games added by hand (built in, the user picked
  the program); a plugin's `Spawn`, Steam's and Epic's included, is refused.
- **Where saves are** (`asobia-daemon`'s `trust.rs`). For a Steam copy the
  daemon does not take the plugin's `<root>` or `<base>` at all: `<root>`
  is the Steam folder the daemon finds itself, `<base>` the app's install
  folder as Steam's own files say it (the library `libraryfolders.vdf`
  lists it in, the app's `appmanifest_<id>.acf` and its `installdir`), both
  read by the provider inside the daemon through the daemon's host;
  `<storeGameId>` is the copy's id, checked as digits; `<storeUserId>`
  values are taken only when they are digits; Steam Cloud entries only
  within the provider's own caps (64 entries, 16 platforms or transforms
  each, 1 KiB a text), checked before anything is copied, otherwise none.
  What the entries mean stays the save engine's job (known roots only, no
  `..`, no whole folders). Whether an entry's folder belongs to this game
  is the same trust as before the provider moved out (it read appinfo's
  `ufs` inside the daemon too); for a third-party plugin, reading such
  rules independently or asking the user is stage 2.
  For an Epic copy the daemon takes none of the plugin's roots either:
  `<base>` is the install folder the game's manifest names now, read by
  the provider inside the daemon, when the folder is there; Epic has no
  `<root>` and no `<storeGameId>`. Which rules apply comes from the
  ludusavi manifest, by the game's title or install folder's name
  (`docs/spec/save-paths.md`), never from the plugin.
- **Pictures by address** (`remote_assets`). The daemon downloads one only
  when its URL is `https:` on a host of the manifest's `media_hosts`; the
  provider never gets the network. What is downloaded must be a JPEG or a
  PNG by its bytes (the window's Qt draws no WebP). The window gets the local file, never the URL.
- **Pictures by name** (`store_art`). Only the Steam plugin's are used, and
  only as names in the shapes Steam writes (a file of the app's folder, a
  hash): the daemon builds the addresses itself, on Steam's two hosts that
  are fixed in the daemon (`store-media.md`). A wrong name can only make the
  daemon download another Steam picture of that app, or none; where the
  logo sits only moves it on the game page.
- **What the plugin says it is followed by.** The plan's `tracking` (for
  Steam and Epic, the install folder) is still the plugin's: the daemon
  does not check it against its own reading yet. A wrong folder can only
  make the daemon watch the wrong processes (the session ends early or
  late); it starts nothing.

## Stage 2: an OS sandbox before third-party plugins

Not built. Until it is, only Asobia's own plugins run.

- **Windows:** the plugin in an AppContainer (or LPAC) with a restricted
  token, so it cannot read the user's files or reach the network itself,
  and cannot ask WMI or COM servers for processes; the broker (`host.*`)
  stays its only door. The red team's test
  `rt8_a_plugin_starts_a_program_outside_its_job_through_wmi` shows the gap
  today and stays ignored with that reason.
- **Linux:** a cgroup of its own (memory, process count, and a kill that
  reaches children which left the process group with `setsid`), with
  `no_new_privs`, and Landlock for files.
- An honest badge per plugin ("sandboxed" or "user's rights"), as the
  architecture plan says; consent before a plugin is enabled.
- **A plugin's `Spawn`.** Refused today. To allow one, the daemon must
  bind the start to the very file it checked (Windows looks `game` up as
  `game.exe` first, and the file may change between the check and the
  start) and take the folder from an install it verified itself, not from
  the plugin's scan.
- **Save rules from a third-party plugin** (Steam Cloud entries and the
  like): read independently, or confirmed by the user.
- **A broker that can be stopped mid-read.** A host call that reads a disk
  that does not answer holds its thread until the read ends. The daemon's
  stop no longer waits for it (the library watch is let go after the close
  wait), but the thread stays until the disk answers.
  The host calls also run on the thread that keeps the call's deadline
  (`asobia-plugin`'s `host/mod.rs`, `exchange`): a `stat` or a read held by
  such a disk holds the deadline with it, so the plugin is killed only once
  the read returns. Moving the host calls to a thread of their own, with
  the deadline kept beside it, changes the broker's whole loop and is left
  for this stage (review of 06.12.2026). What was done meanwhile: the plan
  gate no longer opens files where it need not; Epic's launcher is matched
  by its path as the daemon found it (`ProgramMatch::SamePath`), without
  file I/O, after the arguments matched. Steam's is still matched by the
  file system (`same_file`), because its two sources spell the path
  differently.

- **The profile as a game's folder, by file id.** Epic's install folder
  is refused when it is the user's home or a folder above it, compared as
  text (`HostPath::comparison_key`) after each part was checked as a plain
  name. A spelling that names the same folder otherwise (an 8.3 short name
  of the profile, `C:\PROGRA~1`-style) passes that check. The fix is on the
  host side: compare the folder with the profile and its parents by file id
  (`same_place::identity`). Until then the text check plus the name check
  are the documented limit.

## Not done yet

- **CPU of the poll.** A change stamp through the plugin is one host call
  per library listing and per manifest `stat`, every 5 s: hundreds of
  small round trips for a big library. Not measured yet. The plan: the
  plugin names what to watch, and the daemon polls that itself.
- **Concurrent calls**, notifications, `host.log` with fixed keys (so a
  plugin's own words can reach the log safely).
- **Epic knowledge in the daemon:** the launch command and the install
  folder are read by the provider inside the daemon (on purpose: the gate
  and the save roots must not take the plugin's word), the key of an Epic
  game and the store's name for the window (`library.rs`), and the ludusavi
  lookup by title or folder (`launch/home.rs`, `save_sources.rs`).
- **Steam knowledge still in the daemon:** reading Steam Cloud entries into
  save folders (`save_sources.rs`), `steam://install`, the store's web data
  (trailers, descriptions, `library.identify`), quieting Steam's helpers
  during play, the `online_only` check. The daemon still links the Steam
  provider for the switch back.
- **The command line** still runs Steam inside itself.
- **Linux limits** (memory, processes) and the OS sandbox: stage 2 above.
- Manifest files, consent, repositories, other languages' SDKs: M5.
