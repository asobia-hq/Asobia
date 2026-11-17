# IPC: the protocol between the daemon and its clients

How the Asobia window, the command line and (later) plugins talk to the
daemon. One protocol for all of them: JSON-RPC 2.0, one JSON message per
line, over a local channel that only the current user can open.

Code: `crates/asobia-rpc` (start at `src/lib.rs`). The method and event
types are in `src/methods/`; this document and those types must agree.

## Layers

```text
method types      library.list, saves.restore, job.progress ...   (methods/)
messages          request, notification, response, error           (message.rs, error.rs)
dispatch          Router (name -> handler), Server, Client          (router.rs, server.rs, client.rs)
framing           one line per message, size limit                  (codec.rs)
transport         a byte stream: named pipe, Unix socket, memory    (transport.rs)
```

Every layer above the transport is OS-free. A transport only has to give a
byte stream to read and one to write; `StreamTransport` adds the framing.

## Transport

| OS | Channel | Who may connect |
|---|---|---|
| Windows | named pipe `\\.\pipe\asobia-<id>-v1`, where `<id>` is a short hash of the user's SID | a security descriptor that grants access to the current user only; remote clients refused (`PIPE_REJECT_REMOTE_CLIENTS`); the first instance is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, so another program cannot squat the name first |
| Linux | Unix socket `$XDG_RUNTIME_DIR/asobia/daemon.sock` | the folder has mode `0700`, the socket `0600` |

The threat model: any process of the same user can read the database and
the saves anyway, so the channel does not defend against it. It keeps out
other users of the machine and the network. There is no network listener.

**Not built yet.** The OS transports belong in `asobia-platform` (the only
crate with OS code). Until then the window talks to an in-process fake
daemon over `asobia_rpc::loopback`, an in-memory transport that runs the
same framing code. Open questions for the pipe: how `interprocess` (or plain
`windows-sys`) sets the DACL, and the "dead pipe" when a client disconnects
before `accept` (spike S5).

## Framing

- UTF-8 text. Each message is one JSON value followed by `\n`. A `\r`
  before the `\n` is dropped; blank lines are skipped.
- Compact JSON never contains a raw line break (inside strings it is
  escaped as `\n`), so a line is always exactly one message.
- **Size limit: 16 MiB per line** (`Limits::max_frame_bytes`). The biggest
  expected message, the library of a few thousand games, is well under
  1 MiB. A sender refuses to send a longer line. A receiver never holds one
  in memory: it drops the bytes as they stream by, answers
  `protocol.frame_too_large` (id `null`) and reads the next line.
- A line that is not UTF-8 is answered with `rpc.parse_error` (id `null`).
- JSON nested deeper than 128 levels is refused as a parse error (the
  limit of `serde_json`), so hostile input cannot overflow the stack.
- Only an I/O error or the end of the stream ends a connection. A stream
  that ends in the middle of a line counts as the end.

## Messages

JSON-RPC 2.0 (<https://www.jsonrpc.org/specification>) with these rules:

- Every message is one object with `"jsonrpc": "2.0"`.
- **No batches.** An array is answered with `rpc.invalid_request`.
- `id` is an integer (fits in 64 bits) or a string. A fraction or `null` as
  a request id is refused. Ids are chosen by the caller; the client counts
  up from 1.
- `params` is always an object; a missing `params` means `{}`.
- A request has `method` and `id`; a notification has `method` and no
  `id` (it is never answered); a response has `id` and exactly one of
  `result` and `error`.
- **Unknown fields are ignored** by both sides, in messages and in params
  and results. That is what lets a newer daemon talk to an older window.
- Method names are `namespace.verb` in lower case, such as `library.list`
  or `saves.restore.plan`. Names starting with `rpc.` are the protocol's
  own (JSON-RPC reserves them for that).

## Handshake

`core.hello` must be the first request of every connection.

```jsonc
// client -> daemon
{"jsonrpc":"2.0","id":1,"method":"core.hello",
 "params":{"client":{"name":"asobia-ui","version":"0.1.0"},"protocol":{"major":1,"minor":0}}}
// daemon -> client
{"jsonrpc":"2.0","id":1,
 "result":{"protocol":{"major":1,"minor":0},"server":{"name":"asobia-daemon","version":"0.1.0"},
           "features":["saves"]}}
```

- Any other request before the hello is answered `protocol.hello_required`.
- A different `major` is answered `protocol.version_mismatch` with
  `{"server_major": 1, "client_major": 2}`; the window then asks the user to
  restart Asobia (or, later, the daemon to restart itself for the update).
- Within one major version changes only add: new methods, new events, new
  optional fields, new enum values. The minor tells which additions a side
  has; `features` lists optional parts of this daemon.
- A second hello on the same connection is `protocol.hello_repeated`.
- Events start flowing only after the hello (earlier ones are dropped, not
  queued). An event may arrive before the hello's own answer.

## Requests run in parallel

- The daemon runs every request (except the hello) on its own worker, so a
  slow call does not hold up the others. **Answers can come in any order;**
  the client matches them by id.
- At most 64 requests of one connection run at once
  (`Limits::max_in_flight`). More are answered `protocol.busy`, which is
  retryable.
- An id that is already running is answered `protocol.duplicate_id`.
- A handler that panics is answered `rpc.internal`; the connection lives on.
- Calls are meant to be short (reading state, starting things). Anything
  that can take seconds is a **job**: the method answers at once with
  `{"job": "<id>"}` and reports through `job.progress` events.
- The client gives up on an answer after 30 s by default; it then sends
  `rpc.cancel` for that id.

## Cancellation

- **A running request:** the notification
  `{"jsonrpc":"2.0","method":"rpc.cancel","params":{"id":17}}`. The request
  is still answered (every request is); the answer is `rpc.cancelled`
  (code -32800, as in LSP), or the normal result when the cancel came too
  late. Handlers check for it and stop early where they can.
- **A job:** the method `jobs.cancel {"job": "<id>"}`. It answers `{}` at
  once; the job ends with state `cancelled` (or `done`, if it was too late)
  in its last `job.progress` event. A save job only stops at a point where
  nothing is half done (the save engine's own rules).

## Errors

Every failed call answers with this error object:

```jsonc
{"jsonrpc":"2.0","id":17,"error":{"code":2002,"message":"saves.plan_changed",
 "data":{"kind":"saves.plan_changed","retryable":false,"params":{}}}}
```

- `data.kind` is a stable machine key. The window translates it; **the
  daemon never sends text for people**. `message` repeats the kind so that
  generic JSON-RPC tools still show something.
- `data.retryable`: the same call may succeed if sent again later (busy,
  file locked). Not retryable: fix the request or ask the user.
- `data.params`: values for the translated message.
- **Never an absolute path** in an error (or anywhere else in the
  protocol): it carries the user's name and ends up in logs and bug
  reports. A file is named by a placeholder root and a relative path:
  `{"root": "winAppData", "path": "Game/slot1.sav"}`.
- The protocol's own errors never echo raw input back: `rpc.invalid_params`
  has no params, and `rpc.method_not_found` names the method only when it
  looks like a method name.

| Code | Kind | Meaning |
|---|---|---|
| -32700 | `rpc.parse_error` | not JSON, or not UTF-8 |
| -32600 | `rpc.invalid_request` | valid JSON, not a valid message; `params.reason` is a short machine reason |
| -32601 | `rpc.method_not_found` | unknown method |
| -32602 | `rpc.invalid_params` | `params` has the wrong shape |
| -32603 | `rpc.internal` | a bug on the server; never retryable |
| -32800 | `rpc.cancelled` | the caller cancelled the request |
| 1001 | `protocol.hello_required` | a request before `core.hello` |
| 1002 | `protocol.version_mismatch` | different major version |
| 1003 | `protocol.frame_too_large` | a line over the limit (`params.limit`) |
| 1004 | `protocol.busy` | too many running requests; retryable |
| 1005 | `protocol.duplicate_id` | the id is already running |
| 1006 | `protocol.hello_repeated` | a second hello |
| 1101 | `library.unknown_game` | no such game |
| 1201 | `jobs.unknown_job` | no running job with this id |
| 2001 | `saves.unknown_snapshot` | no such snapshot of this game |
| 2002 | `saves.plan_changed` | the files changed since the plan; plan again |
| 2003 | `saves.nothing_to_undo` | no restore of this game that ran and can be taken back |
| 2004 | `saves.game_running` | wait until the game exits |
| 2005 | `saves.game_busy` | another save operation of this game runs; retryable |
| 2006 | `saves.unknown_paths` | Asobia does not know where the saves are |

Ranges: 1xxx protocol and core, 2xxx saves, 3xxx launch, 4xxx providers,
5xxx plugins. A code never changes meaning once released. The table lives
in code as `asobia_rpc::error::codes`.

## Events

Events are notifications from the daemon. The notification's method is the
event's name; its params are the event's fields plus `seq`:

```jsonc
{"jsonrpc":"2.0","method":"job.progress","params":{"seq":4813,
 "job":"0193...","operation":"saves.snapshot","game":"steam-1245620",
 "state":"running","done":3,"total":14}}
```

- `seq` grows by one with every event of the daemon (all names share it).
- Methods that return state (`library.list`, `game.get`, `saves.list`)
  return the `state_seq` they were taken at. A client applies only events
  with a higher `seq` and never needs a replay: when in doubt, it reads
  the state again.
- There is no subscription in v1: a greeted connection gets every event.
  (`events.subscribe` with topics may come later as an addition.)

## Methods of protocol v1

Types are written TypeScript-style. `?` marks a field that may be missing
or `null`. Times are RFC 3339 strings in UTC (`2026-11-17T18:04:11Z`).
`GameId` is the vault's game key (`steam-1245620`, `local-<uuid>`),
`SnapshotId` a manifest UUID, `JobId` an opaque string. Enum values a
client does not know read as `unknown`.

| Method | Params | Result | Errors besides the protocol's |
|---|---|---|---|
| `core.hello` | `HelloParams` | `HelloResult` | `protocol.version_mismatch` |
| `library.list` | `{}` | `{games: GameSummary[], state_seq: u64}` | |
| `game.get` | `{game: GameId}` | `GameDetails` | `library.unknown_game` |
| `saves.list` | `{game: GameId}` | `{snapshots: SnapshotSummary[], state_seq: u64}` (newest first) | `library.unknown_game` |
| `saves.snapshot` | `{game: GameId, label?: string}` | `{job: JobId}` | `library.unknown_game`, `saves.game_running`, `saves.game_busy`, `saves.unknown_paths` |
| `saves.restore.plan` | `{game: GameId, snapshot: SnapshotId}` | `RestorePlan` | `library.unknown_game`, `saves.unknown_snapshot`, `saves.game_running`, `saves.game_busy` |
| `saves.restore` | `{game: GameId, snapshot: SnapshotId, plan: string}` | `{job: JobId}` | the plan's, plus `saves.plan_changed` |
| `saves.undo` | `{game: GameId}` | `{job: JobId}` | `library.unknown_game`, `saves.nothing_to_undo`, `saves.game_running`, `saves.game_busy` |
| `jobs.cancel` | `{job: JobId}` | `{}` | `jobs.unknown_job` |

```ts
type HelloParams = { client: PeerInfo, protocol: ProtocolVersion }
type HelloResult = { protocol: ProtocolVersion, server: PeerInfo, features: string[] }
type PeerInfo = { name: string, version: string }
type ProtocolVersion = { major: u32, minor: u32 }

type GameSummary = {
  id: GameId,
  title: string,               // as shown
  sort_title: string,          // lower case, no leading article, no TM marks
  provider: string,            // "steam", "manual", later plugin ids
  installed: bool,
  playtime_s: u64,             // seconds played as far as Asobia knows (0: never)
  last_played?: Time,
  cover?: string,              // key in the local media cache, never a path
  seed_color?: string,         // "#rrggbb": the cover's source colour, for the window's scheme
  protection: Protection,
}
type Protection = "protected" | "stale" | "partial" | "unknown_paths" | "no_saves"
                | "needs_confirm" | "error" | "off"
type GameDetails = {
  game: GameSummary, state: PlayState, snapshot_count: u32,
  last_snapshot?: SnapshotSummary, state_seq: u64,
}
type PlayState = "idle" | "launching" | "running" | "exiting"

type SnapshotSummary = {
  id: SnapshotId, kind: SnapshotKind, created_at: Time, label?: string,
  pinned: bool, complete: bool, files: u64, bytes: u64,   // bytes before compression
}
type SnapshotKind = "pre_launch" | "post_exit" | "pre_restore" | "manual"
                  | "external_change" | "baseline"

type RestorePlan = {
  game: GameId, snapshot: SnapshotId,
  plan: string,                // token for saves.restore: a digest of the state planned against
  totals: { replace: u64, add: u64, remove: u64, unchanged: u64 },
  changes: PlannedChange[],    // only the files that change
  warnings: Notice[],          // e.g. cloud sync is on for this game
}
type PlannedChange = { root: string, path: string, action: "replace" | "add" | "remove" }
type Notice = { kind: string, params: object }   // same rules as error params
```

A restore is always two calls, so the user sees what changes before saying
yes: `saves.restore.plan`, then `saves.restore` with the plan's token. The
daemon scans again before restoring; if the files no longer match the plan
it refuses with `saves.plan_changed` and the window plans again. Undo puts
back the `pre_restore` snapshot of the last restore of the game that really
ran (the rules of `docs/cli.md`, "undo"); the window shows its own
confirmation first.

## Events of protocol v1

| Event | Payload |
|---|---|
| `job.progress` | `JobProgress` |
| `game.state` | `{game: GameId, state: PlayState, session?: string, since: Time}` |

```ts
type JobProgress = {
  job: JobId,
  operation: string,           // the method that started it: "saves.snapshot", ...
  game?: GameId,
  state: "queued" | "running" | "done" | "failed" | "cancelled",
  done: u64, total?: u64,      // units (files for save jobs)
  result?: object,             // only with "done", per operation:
                               //   saves.snapshot: {snapshot: SnapshotSummary | null}
                               //     (null: nothing changed since the last snapshot)
                               //   saves.restore, saves.undo: {undo: SnapshotId}
  error?: Error,               // only with "failed": the error object above
}
```

A job sends one event when it starts, a few per second at most while it
runs, and exactly one final event (`done`, `failed` or `cancelled`).

## Not built yet

- The OS transports (named pipe, Unix socket) and the daemon itself.
- The handlers of `saves.*` and `jobs.cancel`: the types are fixed, the
  in-process fake daemon answers only `library.list`, `game.get` and
  `saves.list` with made-up data.
- Subscriptions to event topics, `core.shutdown`, `ui.requestShow` and the
  rest of the method catalogue of the architecture plan.
- A JSON schema of the types for plugin authors in other languages.
