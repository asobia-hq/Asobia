# Plugins: providers in their own process

A *plugin* is a program that serves one provider (`docs/spec/providers.md`)
to the daemon. The daemon starts it, talks to it over its standard input
and output, and answers its requests for files, folders and registry
values, but only those its manifest grants. The plugin never touches the
computer itself.

The first plugin is Asobia's own Steam provider, `asobia-plugin-steam`. It
runs the same code as the built-in provider, so the two can be compared
answer by answer (see "Parity").

Code: `crates/asobia-plugin` (the protocol, both sides, the permission
check; no OS code), `crates/asobia-plugin-steam` (the program),
`crates/asobia-platform/src/processes/plugin.rs` (starting and ending the
process), `crates/asobia-daemon/src/plugins.rs` (which provider runs where).

Version of this protocol: **1.0**.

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
- **Job Object (Windows).** The plugin starts suspended, goes into a job of
  its own and only then runs. The job:
  - ends the plugin when the daemon closes the job, exits or crashes
    (`KILL_ON_JOB_CLOSE`);
  - holds **one** process: the plugin cannot start another program
    (`ACTIVE_PROCESS` limit 1). Starting a game or a store client is never
    the plugin's job: it describes a launch plan, the daemon runs it;
  - caps the memory of the job at 2 GiB (`JOB_MEMORY`);
  - ends the plugin at once after a crash, without Windows Error Reporting
    (`DIE_ON_UNHANDLED_EXCEPTION`).
- **Linux:** the plugin leads its own process group, and ending it ends the
  group. No memory or process limit yet.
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

## Messages

JSON-RPC 2.0, one message per line, UTF-8, no batches: the framing and the
message rules of `docs/spec/ipc.md` ("Framing", "Messages", "Ids"), with the
same code (`asobia-rpc`'s codec and `Message`).

| Direction | Longest line |
|---|---|
| plugin to daemon | 64 MiB; longer is a protocol failure (below) |
| daemon to plugin | what the plugin asked for: a file read of the host's cap (512 MiB) is about 683 MiB of base64; the plugin's side reads up to 1 GiB |

**One call at a time.** The daemon sends a request and sends nothing else
until its answer comes, except answers to the plugin's host calls. The
plugin calls the host only while it serves a request, and waits for each
answer before the next call. So both sides are plain loops. Calls that run
at the same time on the daemon's side wait their turn (a scan of a few
hundred milliseconds holds a launch plan back that long). Concurrent calls
may come with a later minor version, agreed in `initialize`.

Notifications are not used yet. The daemon ignores those of a plugin (a
newer plugin may send some); the plugin ignores those of the daemon.

## The handshake

The daemon's first request:

```json
{"jsonrpc":"2.0","id":1,"method":"initialize","params":{
  "protocol":{"major":1,"minor":0},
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
{"jsonrpc":"2.0","id":1,"result":{"protocol":{"major":1,"minor":0},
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
| `host.known_dir` | `{"which": "home" \| "program_files_x86" \| "program_files"}` | a path (text) |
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
counted while reading. The daemon caps one read at 512 MiB whatever the
plugin asks (Steam's own cap for `appinfo.vdf`). It writes the answer to a
read into the pipe as it encodes it, so the base64 text is never whole in
its memory.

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

`read_folders` is `{"kind":"read_folders","roots":[{"known":"home","path":"Games/X"}]}`:
a known folder and a path below it, never `..`. A path is inside a root when
it is the root or below it, compared by whole parts with Windows' letter
case rules (`D:\Games\X\a` is inside `d:/games/x`, `D:\Games\X2` is not). A
path with `..` or one that is not local and absolute is refused before any
comparison.

A refused call is answered with `plugin.host_error`, `params.error:
"not_allowed"`, and the real host is not touched. The plugin keeps running:
a provider usually reports such a failure as an issue. The daemon writes
one log line per call that had refusals, with counts by kind only:
`plugin steam: host calls refused (not granted): paths 3`.

**Be plain about Steam.** Its manifest grants `read_store_folders`, because
`libraryfolders.vdf` names library folders on any drive. That is any local
path, within the host's rules: the same reach the built-in provider has.
Narrow roots (`read_folders`) are for plugins whose folders are known in
advance; they are tested with fake plugins only.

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
| says nothing for 20 s during a call | kills it (`silent in the middle of a call`) |
| is still busy when the call's time is up: 10 s for `initialize`, 5 min for a scan, the accounts or the play time, 60 s for the rest | kills it (`the call took too long`) |
| writes a line over 64 MiB, a line that is not UTF-8, not JSON-RPC, or an answer to another id | kills it |
| answers with a result of the wrong shape | kills it (`an answer of the wrong shape`) |
| ends in the middle of a call | (`it ended in the middle of a call`) |
| claims more than its manifest at the handshake | kills it (`claims more than its manifest`) |
| answers a call with an error | the error is the answer; the plugin keeps running |
| fails 3 times within 60 s | is not started for 30 s; calls fail at once meanwhile |

The daemon's library watch takes a failed stamp as one fixed value: a
broken plugin looks like one change (one rescan, which fails with its own
log line), not a change at every poll.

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

The containment table is tested with fake plugins on in-memory pipes
(`crates/asobia-plugin/tests/host.rs`) and with system programs as
misbehaving plugins through the real process code
(`crates/asobia-daemon/src/plugins.rs`).

## Not done yet

- **CPU of the poll.** A change stamp through the plugin is one host call
  per library listing and per manifest `stat`, every 5 s: hundreds of
  small round trips for a big library. Not measured yet. The plan: the
  plugin names what to watch, and the daemon polls that itself.
- **Concurrent calls**, notifications, `host.log` with fixed keys (so a
  plugin's own words can reach the log safely).
- **Steam knowledge still in the daemon:** reading Steam Cloud entries into
  save folders (`save_sources.rs`), `steam://install`, the store's web data
  (trailers, descriptions, `library.identify`), quieting Steam's helpers
  during play, the `online_only` check. The daemon still links the Steam
  provider for the switch back.
- **The command line** still runs Steam inside itself.
- **Linux limits** (memory, processes) and an OS sandbox (AppContainer,
  Landlock): milestone M5 and track P6.
- Manifest files, consent, repositories, other languages' SDKs: M5.
