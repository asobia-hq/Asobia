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

Resources: the daemon will cap the number of open connections and close a
connection that has not sent `core.hello` within a short idle time. The
numbers are set together with the real transport.

**Not built yet.** The OS transports belong in `asobia-platform` (the only
crate with OS code). Until then the window talks to an in-process fake
daemon over `asobia_rpc::loopback`, an in-memory transport that runs the
same framing code. Open questions for the pipe: how `interprocess` (or plain
`windows-sys`) sets the DACL, the "dead pipe" when a client disconnects
before `accept` (spike S5), and how closing a connection unblocks a write to
a client that stopped reading (see "Back-pressure").

## Framing

- UTF-8 text. Each message is one JSON value followed by `\n`. A `\r`
  before the `\n` is dropped; blank lines are skipped.
- Compact JSON never contains a raw line break (inside strings it is
  escaped as `\n`), so a line is always exactly one message.
- **Size limit: 16 MiB per line** (`Limits::max_frame_bytes`), not counting
  the `\n` and the `\r` of a `\r\n`. The biggest expected message, the
  library of a few thousand games, is well under 1 MiB. A sender refuses to
  send a longer line. A receiver never holds one in memory: it drops the
  bytes as they stream by, answers `protocol.frame_too_large` (id `null`)
  and reads the next line.
- A line that is not UTF-8 is answered with `rpc.parse_error` (id `null`).
- JSON nested deeper than 127 levels (the message object counts as one) is
  refused as a parse error, the limit of `serde_json`, so hostile input
  cannot overflow the stack.
- Only an I/O error, the end of the stream, or a connection closed for
  back-pressure end a connection. A stream that ends in the middle of a
  line counts as the end.

## Messages

JSON-RPC 2.0 (<https://www.jsonrpc.org/specification>) with these rules:

- Every message is one object with `"jsonrpc": "2.0"`.
- **No batches.** An array is answered with `rpc.invalid_request`.
- `params` is always an object; a missing `params` means `{}`.
- A request has `method` and `id`; a notification has `method` and no
  `id` (it is never answered); a response has `id` and exactly one of
  `result` and `error`.
- **Unknown fields are ignored** by both sides, in messages and in params
  and results. That is what lets a newer daemon talk to an older window.
- Method names are `namespace.verb` in lower case, such as `library.list`
  or `saves.restore.plan`. Names starting with `rpc.` are the protocol's
  own (JSON-RPC reserves them for that); a request for one is
  `rpc.method_not_found`, and a daemon cannot register a handler under one.
- Times are RFC 3339 strings. The daemon always sends UTC with `Z`
  (`2026-11-17T18:04:11Z`); readers also accept an offset
  (`+04:00`) and read it as the same instant.

### Ids

- An id is an integer from `-9223372036854775808` (`i64::MIN`) to
  `18446744073709551615` (`u64::MAX`), or a string of at most 128 bytes. A
  fraction, `null`, a larger number or a longer string as a request id is
  `rpc.invalid_request`, answered with id `null`: an id that is refused is
  never echoed back.
- `1` and `"1"` are different ids.
- An id may be used again once its answer has arrived. An id that is still
  running is refused with `protocol.duplicate_id`. The Rust client counts up
  from 1 and never reuses one.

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
  optional fields, new enum values. The daemon answers the hello with its
  own minor. **A client uses only what both sides have:** it must not call
  a method or rely on a field newer than `min(client minor, daemon minor)`.
  Unknown fields are ignored both ways; `features` lists optional parts of
  this daemon.
- A second hello on the same connection is `protocol.hello_repeated`.
- Events start flowing only after the hello (earlier ones are not sent and
  not kept). An event may arrive before the hello's own answer.

## Requests run in parallel

- The daemon runs every request (except the hello) on its own worker, so a
  slow call does not hold up the others. **Answers can come in any order;**
  the client matches them by id.
- At most 64 requests of one connection run at once
  (`Limits::max_in_flight`). More are answered `protocol.busy`, which is
  retryable.
- A handler that panics is answered `rpc.internal`; the connection lives on.
  So is any bug while reading one line: nothing a client sends can kill
  its connection, and nothing it sends ends up in a log line or a thread
  name.
- An answer that would be longer than the frame limit is not sent; the
  caller gets `protocol.result_too_large` (with `params.limit`) under the
  same id instead. If even that does not fit (only with a tiny limit), it
  comes with id `null`.
- Calls are meant to be short (reading state, starting things). Anything
  that can take seconds is a **job**: the method answers at once with
  `{"job": "<id>"}` and reports through `job.progress` events.
- The client gives up on an answer after 30 s by default; it then sends
  `rpc.cancel` for that id.
- **An error with id `null`** means the daemon could not read one of the
  client's lines and cannot say which. A correct client never sends such
  lines, so the Rust client fails every call it is waiting for with that
  error at once (rather than each waiting for its timeout).

## Cancellation and hang-ups

- **A running request:** the notification
  `{"jsonrpc":"2.0","method":"rpc.cancel","params":{"id":17}}`. It sets the
  request's cancel flag; the request is still answered (every request is).
  The handler decides: if it stops early, the answer is `rpc.cancelled`
  (code -32800, as in LSP); **if it finishes anyway, the answer is its real
  result or error**, so a side effect (a job that was started) is never
  hidden. A cancel for an id that is not running (unknown, or already
  answered) is ignored.
- **A job:** the method `jobs.cancel {"job": "<id>"}`. It answers `{}` at
  once; the job ends with state `cancelled` (or `done`, if it was too late)
  in its last `job.progress` event. A save job only stops at a point where
  nothing is half done (the save engine's own rules).
- **The client hangs up** (end of stream or an I/O error): every running
  request of that connection gets its cancel flag set. The daemon waits up
  to 2 s (`server::DETACH_AFTER`) for them to end, then stops serving the
  connection; a handler that ignores the flag finishes on its own and its
  answer goes nowhere.
- The Rust client closes its connection when its last handle is dropped
  or on `Client::close`; waiting calls then fail with "disconnected".
  Neither ever blocks, even when the daemon stopped reading.

## Back-pressure

- On the daemon, everything a connection receives (answers and events)
  goes through **one queue per connection, drained by one writer thread**.
  Nobody else touches the transport, so a slow client never blocks a
  handler, the reader, the event bus or another connection.
- The queue is bounded in bytes (`Limits::max_queued_bytes`, 64 MiB, so any
  single frame fits). When a frame does not fit, the client is not reading:
  **the daemon closes that connection**, drops what is queued for it, and
  logs one line (without any data from the client). The reader of that
  connection stops at the next line it gets.
- **Open (spike S5):** the threads of such a dead connection are released
  only when the OS transport closes. Its reader waits for a line that a
  silent client never sends, and its writer may be stuck in a write to a
  client that never reads. Closing the pipe or socket handle (the OS
  transport's job) ends both; until then they cost two idle threads.
- The client has the same shape: what it sends goes through a bounded
  queue and one writer thread, so a daemon that stops reading never blocks
  a call (its timeout still applies), `close` or a drop.
- On the client, events wait in a bounded queue too
  (`Limits::max_queued_events`, 1024, at least 1). A program that does not
  take them in time loses the newest ones; `EventStream::missed()` counts
  them (a gap in `seq` would not show events dropped at the end of a
  burst). When it is not zero, the program reads the state again. A program
  that does not use events drops its `EventStream`.

## Errors

Every failed call answers with this error object:

```jsonc
{"jsonrpc":"2.0","id":17,"error":{"code":2002,"message":"saves.plan_changed",
 "data":{"kind":"saves.plan_changed","retryable":false,"params":{}}}}
```

- `data.kind` is a stable machine key. The window translates it; **the
  daemon never sends text for people**. `message` repeats the kind so that
  generic JSON-RPC tools still show something.
- `data.retryable`: the same call may succeed if sent again later. It comes
  from the table below (one table in code, `asobia_rpc::error::codes`, and
  a test compares it with this one). Not retryable: fix the request or ask
  the user.
- `data.params`: values for the translated message.
- **Never an absolute path** in an error (or anywhere else in the
  protocol): it carries the user's name and ends up in logs and bug
  reports. A file is named by a placeholder root and a relative path:
  `{"root": "winAppData", "path": "Game/slot1.sav"}`.
- The protocol's own errors never echo raw input back: `rpc.invalid_params`
  has no params, `rpc.invalid_request` has only a short machine `reason`,
  and `rpc.method_not_found` names the method only when it looks like a
  method name (`a-z`, `A-Z`, `0-9`, `.`, `_`, at most 64 characters).

| Code | Kind | Retryable | Meaning |
|---|---|---|---|
| -32700 | `rpc.parse_error` | no | not JSON, or not UTF-8 |
| -32600 | `rpc.invalid_request` | no | valid JSON, not a valid message; `params.reason` is a short machine reason |
| -32601 | `rpc.method_not_found` | no | unknown or reserved method |
| -32602 | `rpc.invalid_params` | no | `params` has the wrong shape |
| -32603 | `rpc.internal` | no | a bug on the server |
| -32800 | `rpc.cancelled` | no | the handler stopped because the caller cancelled |
| 1001 | `protocol.hello_required` | no | a request before `core.hello` |
| 1002 | `protocol.version_mismatch` | no | different major version |
| 1003 | `protocol.frame_too_large` | no | a line over the limit (`params.limit`) |
| 1004 | `protocol.busy` | yes | too many running requests |
| 1005 | `protocol.duplicate_id` | no | the id is already running |
| 1006 | `protocol.hello_repeated` | no | a second hello |
| 1007 | `protocol.result_too_large` | no | the answer would be over the limit (`params.limit`) |
| 1101 | `library.unknown_game` | no | no such game |
| 1102 | `library.cursor_expired` | no | the library changed since the first page; list again from the start |
| 1201 | `jobs.unknown_job` | no | no running job with this id |
| 2001 | `saves.unknown_snapshot` | no | no such snapshot of this game |
| 2002 | `saves.plan_changed` | no | the files changed since the plan; plan again |
| 2003 | `saves.nothing_to_undo` | no | no restore of this game that ran and can be taken back |
| 2004 | `saves.game_running` | no | wait until the game exits |
| 2005 | `saves.game_busy` | yes | another save operation of this game runs |
| 2006 | `saves.unknown_paths` | no | Asobia does not know where the saves are |

Ranges: 1xxx protocol and core, 2xxx saves, 3xxx launch, 4xxx providers,
5xxx plugins. A code never changes meaning once released.

## Events

Events are notifications from the daemon. The notification's method is the
event's name; its params are the event's fields plus `seq`:

```jsonc
{"jsonrpc":"2.0","method":"job.progress","params":{"seq":4813,
 "job":"0193...","operation":"saves.snapshot","game":"steam-1245620",
 "state":"running","done":3,"total":14}}
```

- `seq` grows by one with every event of the daemon (all names share it).
  The daemon's event bus assigns it under the same lock that queues the
  event for every greeted connection, so **on every connection events
  arrive in `seq` order**; a gap has one of the causes below.
- **A missed event** means the client missed state changes and reads the
  state again. It shows as a gap in `seq` (an event too large for the
  connection's frame limit is not sent) or, for events the client itself
  dropped because the program did not take them, in
  `EventStream::missed()`.
- Methods that return state (`library.list`, `game.get`, `saves.list`)
  return the `state_seq` they were taken at. The daemon reads the `seq`
  before it reads the state, so an event in between is applied twice
  (harmless: events carry the new state), never missed.
- **The client's rule:** while a state call is pending, hold the events
  that arrive. When the answer comes, apply only the held and later events
  with `seq > state_seq`.
- There is no subscription in v1: a greeted connection gets every event.
  (`events.subscribe` with topics may come later as an addition.)

## Methods of protocol v1

Types are written TypeScript-style. `?` marks a field that may be missing
or `null`. `Time` is an RFC 3339 string, sent in UTC with `Z`.
`GameId` is the vault's game key (`steam-1245620`, `local-<uuid>`),
`SnapshotId` a manifest UUID, `JobId` an opaque string. Enum values a
client does not know read as `unknown`.

| Method | Params | Result | Errors besides the protocol's |
|---|---|---|---|
| `core.hello` | `HelloParams` | `HelloResult` | `protocol.version_mismatch` |
| `library.list` | `{cursor?: string, limit?: u32}` | `{games: GameSummary[], state_seq: u64, next_cursor?: string}` (one page) | `library.cursor_expired` |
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
  provider_name?: string,      // as people call it, for providers the window does not know (plain text)
  installed: bool,
  playtime_s: u64,             // seconds played as far as Asobia knows (0: never)
  last_played?: Time,
  cover?: string,              // key in the local media cache, never a path
  seed_color?: string,         // "#rrggbb": the cover's source colour, for the window's scheme
  protection: Protection,
  trailer?: string,            // a short video the window plays muted, see below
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

**Trailers.** `GameSummary.trailer` (an optional field: a daemon that
knows no trailers leaves it out, and the window treats a missing value as
no trailer, so it needs no new minor version) names a short video the window plays without sound as a lit card's preview
and behind the game page's title: an absolute local path or `file:` URL of
a file in the daemon's media cache, or an `https:` URL. The window plays
nothing else (other schemes, relative paths) and never plays sound. The
daemon decides where trailers come from (the Steam store data, through its
network module); a game without one leaves the field out.

**Paging.** `library.list` answers one page of at most 2000 games.
`limit` asks for fewer: 1 to 2000; more is cut to 2000, and 0 is
`rpc.invalid_params`. `next_cursor` is opaque: the client passes it back as
`cursor` unchanged until a page comes without one, and a cursor the daemon
did not make (malformed or forged) is `rpc.invalid_params`.

Each page carries the `state_seq` it was taken at; events keep flowing
while a client pages, so pages may differ, and the client applies events
newer than its first page's `state_seq`. A cursor expires only when the
library itself changes (games added, removed or changed; the daemon keeps
a library version for that, separate from `seq`), never because of other
events such as job progress. The next page is then refused with
`library.cursor_expired` and the client lists again from the start.
Libraries of tens of thousands of games are expected; pages keep every
answer far below the frame limit.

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
runs, and exactly one final event (`done`, `failed` or `cancelled`). A
state the client does not know (from a newer daemon) counts as final for
waiting: the client stops waiting and reads the state again. That is a
deliberate trade-off: a newer daemon's non-final state (say `paused`) makes
an older client stop tracking the job early. It reads the state instead,
which is always correct, only less live.

## Not built yet

- The OS transports (named pipe, Unix socket) and the daemon itself.
- The handlers of `saves.*` and `jobs.cancel`: the types are fixed, the
  in-process fake daemon answers only `library.list`, `game.get` and
  `saves.list` with made-up data.
- Subscriptions to event topics, `core.shutdown`, `ui.requestShow` and the
  rest of the method catalogue of the architecture plan.
- A JSON schema of the types for plugin authors in other languages.
- The other direction, the daemon calling a plugin process over stdio, is
  out of scope for v1: it gets its own section or spec with the plugin host.
  In v1 the daemon never sends requests, so a client never answers any.
