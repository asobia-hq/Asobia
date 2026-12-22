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

Code: `crates/asobia-platform/src/channel/` (`Listener`, `Stream`; the
daemon and the window wrap a stream's halves in `StreamTransport`).

| OS | Channel | Who may connect |
|---|---|---|
| Windows | named pipe `\\.\pipe\asobia-<id>-v1`, where `<id>` is 16 hex digits of a hash (FNV-1a) of the user's SID | the pipe's security descriptor is `O:<user>D:P(A;;GA;;;<user>)`: owned by the user, one entry granting the user everything, nothing inherited, so other users and app containers are refused by the system, and low integrity processes by the default mandatory label; remote clients refused (`PIPE_REJECT_REMOTE_CLIENTS` on every instance); a client checks the pipe and the server process before it sends anything (below) |
| Linux | Unix socket `$XDG_RUNTIME_DIR/asobia/daemon.sock` (without the variable: `<data folder>/run/daemon.sock`) | the folder is created with mode `0700` and, before binding and before connecting, must be a real folder (no link) owned by this user with no rights for anyone else; the socket has mode `0600`; a client checks the server process (below) |

Tests and development use channels of their own (`ASOBIA_CHANNEL`,
`--channel`), so they never meet the user's daemon.

The threat model: any process of the same user can read the database and
the saves anyway, so the channel does not defend against it. It keeps out
other users of the machine and the network. There is no network listener.

**Who owns the name.** The first daemon does. Windows: the first instance
is created with `FILE_FLAG_FIRST_PIPE_INSTANCE`, which fails when the name
exists, whoever made it. Linux: the daemon holds an exclusive lock on
`daemon.lock` next to the socket for as long as it runs; only the lock
holder removes a socket file a crashed daemon left behind. A daemon that
finds the name held asks who holds it (the check below, against its own
program): another copy of the daemon serves already, and it exits with
code 3 before it touches anything; or someone else holds it (see "The name
held by someone else").

**The pipe is always full** (Windows). The daemon makes all its instances
(`MAX_CONNECTIONS` + 1 = 17) at bind, with `nMaxInstances` set to that
number, and never closes one while it runs: an instance whose connection
ended is disconnected and waits again. So nobody, not even another process
of the user (the user may create instances of the user's pipe), can add an
instance and wait for the next client there (red team M3). A check on the
client could not catch that: tested 22.11.2026, `GetNamedPipeServerProcessId`
answers the pipe's first creator for every instance, also one another
process made. Test `nobody_can_add_an_instance_and_ended_connections_free_theirs`.

**Who is at the other end.** Any process of the user may create a pipe of
the name first (the name is predictable: SIDs are not secret), even a low
integrity one (a sandboxed browser tab), and its pipe is owned by the user
(red team H1). So the window, before it sends a byte:

- opens the pipe with `SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION`
  (the server may identify the window but never act as it);
- checks that the pipe's owner is its own user (`GetSecurityInfo`);
- checks the server process (`GetNamedPipeServerProcessId`,
  `OpenProcess` with `PROCESS_QUERY_LIMITED_INFORMATION`, its token): this
  user, integrity medium or higher, a token that is not restricted and not
  an app container's, and its program (`QueryFullProcessImageNameW`) is
  the same file (volume and file id) as `asobia-daemon` next to the window
  (or `ASOBIA_DAEMON_PROGRAM` in development; tests name their own);
- Linux: the peer's user id (`SO_PEERCRED`) is this process's effective
  user id (`geteuid`), and `/proc/<pid>/exe` is the same file (device and
  inode) as the daemon's program. So the channel is Linux-only for now
  (`SO_PEERCRED` and `/proc`).

Anything else is `channel.not_ours`. Tests:
`a_low_integrity_squatter_is_refused` (a copy of PowerShell labelled low,
so even its program matches), `a_server_running_another_program_is_refused`.

**The name held by someone else** (red team M2). Another local user can
create the predictable pipe name before the daemon starts and keep it. The
daemon then listens on an alternative name (`<name>-<8 random hex digits>`)
and records it in `daemon-channel` in its data folder (two lines: the
usual name and the alternative; written whole). The window, meeting a
server that is not the daemon, reads that file and tries the alternative;
the same checks apply there, so the file is no trust anchor (a forged one
only leads to a channel the window refuses). It lives in the user's data
folder (`%LOCALAPPDATA%\Asobia`, which only the user, the system and
administrators can open). When the name is held and no daemon answers at
the alternative either, the window says so: `link.channel_taken` ("Another
program holds the channel of the Asobia service"). Test
`a_squatted_channel_moves_the_daemon_to_an_alternative`.

**Resources.** At most 16 connections at once (`MAX_CONNECTIONS`); one more
is accepted and closed at once. Greeted connections are never closed for
being idle, so 16 idle greeted clients lock a 17th out; only processes of
the user (and, on Windows, of medium integrity or above) can be clients,
so that stays inside the same-user boundary. A connection that has not been greeted
(`core.hello` answered) within 5 s (`HELLO_WITHIN`) is closed. A write that
makes no progress for 10 s (`WRITE_STALL_TIMEOUT`: the other side stopped
reading) fails, and the connection is closed. Writes go to the system in
chunks of at most 64 KiB, so the limit applies per chunk, not per message.

**Who starts the daemon, and when it stops.** The window connects; when
nobody listens (`channel.not_running`), it starts `asobia-daemon` from its
own folder in the background (no console window, no "app starting" cursor,
no focus; out of the window's job object when the job allows it;
`asobia_platform::background`) and tries again for up to 2 s. A daemon
that hangs up during the handshake was stopping just then: the window
starts one and tries again, once.
The daemon takes the channel before it opens the database, so the window
can connect while the first scan still runs (a listing waits for that scan,
up to 15 s). It stops by itself once no client was connected for 30 s:
it stops accepting, closes every connection and the database, and exits
with code 0. Later the tray keeps it running.

### Spike S5: answers

- **Library:** plain `windows-sys` (already the platform crate's only
  Windows dependency) and the standard library's `UnixListener`, not
  `interprocess` (2.4.9, `0BSD OR Apache-2.0`). The channel needs the
  security descriptor, the first-instance flag, remote clients refused, the
  client's owner check and I/O that a close can interrupt; with the handles
  in hand that is a few hundred lines, and there is no new dependency.
- **The DACL:** `ConvertStringSecurityDescriptorToSecurityDescriptorW` with
  the SDDL above, passed to every `CreateNamedPipeW`.
- **The "dead pipe"** (a client connects and hangs up before the daemon
  calls `ConnectNamedPipe`): `ConnectNamedPipe` answers `ERROR_NO_DATA`;
  the instance is disconnected and waits again, so the next client is
  served (test `a_client_that_left_before_accept_does_not_block_the_next`).
  On Linux such a client is accepted as a connection that ends at once.
- **Closing unblocks:** all pipe I/O is overlapped. Every wait also waits
  on the connection's "closed" event; closing sets it, cancels what runs
  (`CancelIoEx`), waits for the cancelled operation to end and then closes
  the handle (the daemon's end also disconnects the client first). A
  blocked read then returns end of stream, a blocked write fails. On Linux
  `shutdown(Both)` does the same. Dropping a stream's writing half closes
  the whole connection (there is no half close), so the other side sees the
  end as soon as one side is done writing.
- **A client that stopped reading:** its writes stall and fail after 10 s,
  which closes the connection and frees the daemon's reader and writer
  threads (see "Back-pressure").
- **Not testable here:** a client of another user (needs a second account)
  and a remote client (needs a second computer). They rest on the security
  descriptor, the remote flag and the folder mode, and on the owner check.

### Known gaps

- A process of the same user at medium integrity can do what the user can
  (read the database, run its own daemon); the channel does not defend
  against it (the threat model).
- Idle greeted connections are never closed (see "Resources").
- Another user can hold the usual name for good; the daemon moves to an
  alternative name (above), but a window started without access to the
  data folder (another `ASOBIA_DATA_DIR`) does not find it.
- Linux only among the Unix systems (peer credentials, `/proc`).
- The daemon reads the library once, at start: changes the command line
  makes meanwhile show after the daemon's next start. Re-reading on such
  changes comes later.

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
 "params":{"client":{"name":"asobia-ui","version":"0.1.0"},"protocol":{"major":1,"minor":3}}}
// daemon -> client
{"jsonrpc":"2.0","id":1,
 "result":{"protocol":{"major":1,"minor":3},"server":{"name":"asobia-daemon","version":"0.1.0"},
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
- Minor versions so far: 1.1 `game.install` and `game.trailer`; 1.2
  `settings.*` and the trailer cache; 1.3 `game.get`; 1.4 `game.launch`
  and `jobs.cancel`; 1.5 adding games (`library.inspect`, `library.add`);
  1.6 saves, `library.identify` and the card menu's `game_actions`; 1.7
  `game.sessions` (feature `history`), `game.about` (feature `about`) and
  `game.open_folder` (feature `open_folder`); 1.8 `game.media` (feature
  `media`) and the media lists of `game.about`; 1.9 `game.trailer`'s
  `movie` and `lang` and `game.media`'s `retry` (feature `movies`); 1.10
  `game.trailer`'s `quality` (in the params and in the answer) and the
  `trailers.quality` setting (feature `trailer_quality`); 1.11 the
  `library.changed` event (feature `live_library`); 1.12 `game.trailer`'s
  `from_ms` and `release` and the answer's `start_ms` (feature
  `trailer_switch`); 1.13 `GameSummary.header`; 1.14
  `GameDetails.logo_position`; 1.15 `GameSummary.install_block`; 1.16 Asobia's
  own downloads (`game.install`
  answers a job for a store Asobia downloads itself, `game.update`,
  `game.repair`, `game.uninstall`, `installs.*`, the `install.changed` event,
  `GameSummary.installed_by`; feature `installs`, see `install.md`); 1.17 Epic
  accounts through legendary (`epic.accounts`, `epic.sign_in`,
  `epic.sign_in_cancel`, `epic.sign_out`, the `epic.changed` event,
  `install_block: sign_in`, the jobs' `install.signed_out`, `install.not_owned`
  and `install.network_off`, `InstallJob.files_unfinished`; feature
  `epic_accounts`, see `legendary.md`); 1.18 two ways to sign in to Epic:
  Asobia's own sign-in window or the system browser with a pasted code
  (`epic.sign_in`'s `way`, the `waiting_code` phase with `browser_url`,
  `epic.sign_in_code`, `epic.code_bad`, `epic.window_unavailable`,
  `epic.not_waiting`; feature `epic_sign_in_ways`).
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
- The threads of such a dead connection are released when the OS
  transport closes: its reader waits for a line that a silent client never
  sends, and its writer may be stuck in a write to a client that never
  reads. The channel ends both: a write that makes no progress for 10 s
  fails and closes the connection, which ends the read too (see
  "Transport", "Resources"). A connection that never greets is closed by
  the daemon after 5 s.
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
  the user. One exception: the `error` of a failed install job
  (`InstallJob.error`) carries the retryable of the failure its engine or
  the copy of the saves gave (an `install.no_space` may say yes: once room
  is made, the same job works).
- `data.params`: values for the translated message.
- **Never an absolute path** in an error (or anywhere else in the
  protocol, except the local media locations `cover` and `trailer`, which
  the window needs to load the file): it carries the user's name and ends
  up in logs and bug reports. A file is named by a placeholder root and a relative path:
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
| 1103 | `library.not_installable` | no | `game.install`: no store copy Asobia can install from, or installed already |
| 1104 | `library.store_unavailable` | yes | `game.install`: the store's client could not be opened |
| 1105 | `library.not_saved` | yes | (1.6) `game.set_hidden`, `game.set_no_saves`: the database could not be written just now |
| 1106 | `library.not_manual` | no | (1.6) `game.remove`: the game was not added by hand (a store's game comes from the store) |
| 1107 | `library.not_installed` | no | (1.7) `game.open_folder`: the game has no installed copy, so no folder is known |
| 1108 | `library.folder_missing` | no | (1.7) `game.open_folder`: the folder the copy names is not there any more |
| 1109 | `library.folder_refused` | no | (1.7) `game.open_folder`: the folder is a link, a junction, a file or not an absolute path; it is never followed |
| 1110 | `library.folder_not_opened` | yes | (1.7) `game.open_folder`: the system's file manager did not take the folder |
| 1201 | `jobs.unknown_job` | no | no running job with this id |
| 1301 | `net.unavailable` | yes | a network request failed now or a moment ago (offline, a timeout, an odd answer) |
| 1302 | `net.rate_limited` | yes | Asobia holds back to stay under the service's limit |
| 1401 | `settings.unknown_key` | no | `settings.get`, `settings.set`: no setting with this key (`params.key` when it looks like one) |
| 1402 | `settings.invalid_value` | no | `settings.set`: the value does not fit the key's type or choices (`params.key`) |
| 1403 | `settings.not_saved` | yes | `settings.set`: the database could not be written just now |
| 1501 | `add.unsupported_file` | no | `library.inspect`, `library.add`: not a program, a shortcut or a Steam link (`params.ext`: the extension, when it is a short plain one) |
| 1502 | `add.not_found` | no | the file, or the shortcut's target, is not there |
| 1503 | `add.broken_shortcut` | no | a shortcut that does not say where it leads in a way Asobia reads (an installer's "advertised" one, a damaged file) |
| 1504 | `add.not_a_program` | no | it says `.exe`, but it is not a Windows program |
| 1505 | `add.other_link` | no | a `.url` that is not a Steam game (a web page, another launcher) |
| 1506 | `add.not_local` | no | not on this computer's own drives: a network share, a link or junction on the way, a device name |
| 1507 | `add.unreadable` | yes | the file could not be read just now (no permission, a disk error) |
| 1508 | `add.already_added` | no | `library.add`: the program is in the library already (`params.game`) |
| 1509 | `add.steam_game` | no | `library.add`: a Steam game; Steam's games come from Steam |
| 1510 | `add.not_saved` | yes | `library.add`, (1.6) `game.remove`: the games file could not be read or written just now |
| 1601 | `install.not_ours` | no | (1.16) `game.update`, `game.repair`, `game.uninstall`: no engine of Asobia installed the game (its store's own launcher did, or another engine): Asobia does not touch it |
| 1602 | `install.game_busy` | no | (1.16) the game has a job of another kind in the queue already (`params.job`) |
| 1603 | `install.no_space` | no | (1.16) a job failed: not enough free space on the disk |
| 1604 | `install.cannot_write` | no | (1.16) a job failed: the folder cannot be written to |
| 1605 | `install.unreachable` | yes | (1.16) a job failed: the store's servers did not answer |
| 1606 | `install.failed` | yes | (1.16) a job failed for another reason of its engine |
| 1607 | `install.files_going` | no | (1.16) `installs.pause`, `installs.cancel`: an uninstall whose files already go is not stopped; it ends by itself |
| 1608 | `install.queue_unavailable` | no | (1.16) the queue's file of an earlier run could be neither read nor put aside, or a newer Asobia wrote it: no new job this run (its owner could not be kept) |
| 1609 | `install.signed_out` | no | (1.17) a job failed: the store account the engine needs is signed out, or its sign-in no longer works |
| 1610 | `install.not_owned` | no | (1.17) a job failed: no signed-in account owns the game |
| 1611 | `install.network_off` | yes | (1.17) a job failed: the games' network switch (`installs.download`) is off |
| 1612 | `install.files_left` | no | (1.17) an uninstall could not delete all of the game's files; what stays is to be deleted by hand (the engine forgot the game all the same, so the owner goes and the library changes). `params.folder`: the folder files stayed in, when known (for the window only) |
| 1613 | `install.not_installed` | no | (1.17) a job failed: an update or a repair of a game its engine no longer has (its record of the game went): there is nothing to update; Download offers it again |
| 1614 | `install.files_unfinished` | no | (1.17) `game.launch`: an update, a repair or an uninstall of the game began and did not finish (cancelled, failed): its files may be half done until an update, a repair, an install or an uninstall of it finishes ("Check files"). Not after a job whose engine failed before it touched a file (the network switch off, the sign-in gone) |
| 1701 | `epic.unsupported` | no | (1.17) `epic.sign_in`: no legendary is pinned for this system |
| 1702 | `epic.tool_missing` | no | (1.17) `epic.sign_in`: legendary is not downloaded; the window asks the user, then calls again with `get_tool` |
| 1703 | `epic.busy` | no | (1.17) `epic.sign_in`: a sign-in is on its way already |
| 1704 | `epic.unknown_account` | no | (1.17) `epic.sign_in`, `epic.sign_out`: no such account |
| 1705 | `epic.account_busy` | yes | (1.17) `epic.sign_out`, `epic.sign_in {account}` (at once, or in `epic.changed`): a run of the account (a download, an update) is on its way |
| 1706 | `epic.network_off` | no | (1.17) `epic.sign_in`: the network switch is off; in `epic.changed`: it was turned off during the sign-in, which ended |
| 1707 | `epic.too_many` | no | (1.17) `epic.sign_in`: 8 accounts already |
| 1708 | `epic.sign_in_failed` | yes | (1.17) in `epic.changed`: the sign-in did not work (legendary said why not, or it ran out of time). The sign-in window (1.18: Asobia's) closed by the user without a sign-in is `cancelled`, not this |
| 1709 | `epic.unreachable` | yes | (1.17) in `epic.changed`: Epic's servers did not answer during the sign-in |
| 1710 | `epic.tool_bad` | yes | (1.17) in `epic.changed`: the legendary downloaded or on the disk is not the pinned one; it never runs |
| 1711 | `epic.tool_download_failed` | yes | (1.17) in `epic.changed`: legendary could not be downloaded |
| 1712 | `epic.other_account` | yes | (1.17) in `epic.changed`: `epic.sign_in {account}` signed in as another Epic account than that row's (its games would pass to it): refused, that sign-in forgotten. The row's account is the one with its name, or, under another name, one that owns every game the row installed (renamed) |
| 1713 | `epic.already_signed_in` | no | (1.17) `epic.sign_in {account}`: that row is signed in; sign it out first |
| 1714 | `epic.code_bad` | no | (1.18) `epic.sign_in_code`: no code in the pasted text, or it is longer than 4 KiB. The sign-in keeps waiting; another paste may work |
| 1715 | `epic.window_unavailable` | no | (1.18) `epic.sign_in {way: "window"}` (at once, or in `epic.changed`): Asobia's sign-in window could not open (no WebView2 runtime, the helper missing); the window offers the browser way |
| 1716 | `epic.not_waiting` | no | (1.18) `epic.sign_in_code`: no sign-in waits for a code (none runs, it is in another phase, or it goes the window way) |
| 2001 | `saves.unknown_snapshot` | no | no such snapshot of this game |
| 2002 | `saves.plan_changed` | no | the files changed since the plan; plan again |
| 2003 | `saves.nothing_to_undo` | no | no restore of this game that ran and can be taken back |
| 2004 | `saves.game_running` | no | wait until the game exits |
| 2005 | `saves.game_busy` | yes | another save operation of this game runs |
| 2006 | `saves.unknown_paths` | no | Asobia does not know where the saves are |
| 2007 | `saves.scan_incomplete` | yes | (1.6) the current files could not all be looked at (a folder that cannot be read, a drive not there, a rule that takes a whole known folder): nothing was changed |
| 2008 | `saves.restore_failed` | yes | (1.6) the restore failed; the files are as they were |
| 2009 | `saves.vault_unavailable` | yes | (1.6) the vault could not be opened or read just now |
| 2010 | `saves.no_saves_found` | no | (1.7) `saves.snapshot` looked everywhere the saves can be and found no file; no empty copy is made |
| 3001 | `launch.already_running` | no | the game runs already, or the daemon follows a launch of it already |
| 3002 | `launch.no_plan` | no | the game's store gives no way to start it (`params.cause`: the provider's error key) |
| 3003 | `launch.unsupported_plan` | no | the store's plan is not one this version runs |
| 3004 | `launch.preflight_failed` | yes | the game's lock or the process list could not be checked |
| 3005 | `launch.unknown_save_paths` | no | nobody knows where the saves are; `pre_snapshot: "skip"` launches without a copy |
| 3006 | `launch.pre_snapshot_incomplete` | no | the copy before the launch would miss files (`params.missing`, `params.too_many`); `"allow_incomplete"` goes on |
| 3007 | `launch.pre_snapshot_failed` | yes | the copy before the launch failed (a full disk, an unfinished restore, a vault busy for 2 minutes); nothing started |
| 3008 | `launch.session_store_failed` | yes | the play session could not be recorded; nothing started |
| 3009 | `launch.spawn_failed` | no | the game, or its store's client, could not be started |
| 3010 | `launch.needs_elevation` | no | the game asks for administrator rights |
| 3011 | `launch.game_not_seen` | yes | the store's client never brought the game up (it may still); 1.6: `params.client_started` true when the client said it started it (the game runs from elsewhere, or closed at once) |
| 3012 | `launch.tracking_lost` | no | looking at the processes kept failing; the game may still run |
| 3013 | `launch.post_snapshot_failed` | no | the copy after the game failed; the one before and the game's files are intact |
| 3014 | `launch.plan_invalid` | no | the store's plan names a path that cannot be used (`params.what`) |
| 3015 | `launch.not_launchable` | no | no installed copy of the game from a store this daemon launches |
| 3016 | `launch.store_not_found` | no | the game's store client (Steam) is not on this computer |
| 3017 | `launch.busy` | yes | another Asobia program holds the game now (a restore, a launch from the command line) |
| 3018 | `launch.store_refused` | yes | 1.6: the store's client said it will not start the game; `params.reason`: `not_owned` (the account signed in to the client does not own it), `not_installed` or `other`. Nothing started |
| 3019 | `launch.plan_changed` | yes | what the launch was checked against changed before the start: the store's files now name another command or folder (an Epic game updated or moved while the copy before it was made); `params.what`. Nothing started |

Ranges: 1xxx protocol and core (14xx settings, 15xx adding games, 16xx Asobia's own downloads, 17xx Epic accounts), 2xxx saves, 3xxx launch, 4xxx providers,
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
- **The library changes by itself** (1.11, feature `live_library`): the
  daemon follows Steam while it runs (see "The library follows Steam"
  below) and tells every window with `library.changed`. It has no fields but
  `seq`. The client's rule is the one for any missed event: list again
  (`library.list` from the start), keeping what the user is looking at (scroll
  position, the open game) by game id. A cursor in use is expired by then
  (`library.cursor_expired`), which is the same answer: list again. A daemon
  before 1.11 never sends it.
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
| `library.list` | `{cursor?: string, limit?: u32, include_hidden?: bool}` (1.6: `include_hidden`, feature `game_actions`) | `{games: GameSummary[], state_seq: u64, next_cursor?: string}` (one page) | `library.cursor_expired` |
| `game.get` (the daemon answers it from 1.3, feature `details`) | `{game: GameId}` | `GameDetails` | `library.unknown_game` |
| `game.set_hidden` (1.6, feature `game_actions`) | `{game: GameId, hidden: bool}` | `{}` | `library.unknown_game`, `library.not_saved` |
| `game.remove` (1.6, feature `game_actions`) | `{game: GameId}` | `{}` | `library.unknown_game`, `library.not_manual`, `add.not_saved`, `library.not_saved` |
| `game.set_no_saves` (1.6, feature `game_actions`) | `{game: GameId, no_saves: bool}` | `{}` | `library.unknown_game`, `library.not_saved` |
| `game.install` (1.1, feature `install`; 1.16: a job, feature `installs`) | `{game: GameId}` | `{job?: JobId}` (`{}` for Steam's own dialog and before 1.16) | `library.unknown_game`, `library.not_installable` (also a game an engine of Asobia installed and still has), `library.store_unavailable`; 1.16: `install.game_busy`, `install.not_ours`, `install.queue_unavailable` |
| `game.update` (1.16, feature `installs`) | `{game: GameId}` | `{job: JobId}` | `library.unknown_game`, `library.not_installable` (the engine that installed it is not there this run), `install.not_ours`, `install.game_busy`, `install.queue_unavailable`; the job's: `saves.game_running` (a program runs from the game's folder), `saves.game_busy` (the game's launch lock is held while its files change, or an engine installed it and its folder is not known), the engine's `install.*` |
| `game.repair` (1.16, feature `installs`) | `{game: GameId}` | `{job: JobId}` | as `game.update` |
| `game.uninstall` (1.16, feature `installs`) | `{game: GameId, pre_snapshot?: "required" \| "allow_incomplete" \| "skip"}` | `{job: JobId}` | at once: `rpc.invalid_params` (an unknown `pre_snapshot`), `library.unknown_game`, `library.not_installable`, `install.not_ours`, `install.game_busy`, `install.queue_unavailable`, `saves.game_running`, `saves.game_busy`, `saves.unknown_paths`, `saves.vault_unavailable`; the job's: the copy's `saves.*`, `launch.pre_snapshot_incomplete`, the engine's `install.*` |
| `installs.list` (1.16, feature `installs`) | `{}` | `{jobs: InstallJob[], state_seq: u64}` | |
| `installs.pause` (1.16, feature `installs`) | `{job: JobId}` | `{}` | `jobs.unknown_job`, `install.files_going` |
| `installs.resume` (1.16, feature `installs`) | `{job: JobId}` | `{}` | `jobs.unknown_job` |
| `installs.cancel` (1.16, feature `installs`) | `{job: JobId}` | `{}` | `jobs.unknown_job`, `install.files_going` |
| `installs.plan` (draft, feature `install_plan`; without `disk`, a game with a download left by its last job is planned on that job's disk and folder; `pick_folder` waits for the user's choice inside the call, so the window waits longer for it) | `{game: GameId, disk?: string, pick_folder?: bool}` | `InstallPlan`: `{plan, download_bytes?, disk_bytes?, disks: [{id, name, free_bytes, total_bytes}], disk, folder, folder_refused?, can_pick_folder, saves: "known" \| "later", windows_parts, accounts?}` (`asobia_rpc::methods::install_plan`; only the window's fake daemon answers it so far) | `library.unknown_game`, `library.not_installable`, `install.game_busy` |
| `installs.start` (draft, feature `install_plan`) | `{game: GameId, plan: string}` | `{job: JobId}` | those of `game.install`, and `rpc.invalid_params` for a plan the daemon no longer holds |
| `epic.accounts` (1.17, feature `epic_accounts`) | `{}` | `EpicState` | |
| `epic.sign_in` (1.17, feature `epic_accounts`; 1.18: `way`, feature `epic_sign_in_ways`) | `{get_tool?: bool, account?: string, way?: "window" \| "browser"}` (default `window`) | `{}` (the steps come as `epic.changed`) | `epic.unsupported`, `epic.tool_missing`, `epic.network_off`, `epic.busy`, `epic.too_many`, `epic.unknown_account`, `epic.account_busy`, `epic.already_signed_in`, (1.18) `rpc.invalid_params` (an unknown `way`), `epic.window_unavailable` |
| `epic.sign_in_code` (1.18, feature `epic_sign_in_ways`) | `{text: string}` (at most 4 KiB: the code, the URL it is in or Epic's whole JSON page) | `{}` (a code was found and handed to legendary; the rest comes as `epic.changed`) | `epic.not_waiting`, `epic.code_bad` |
| `epic.sign_in_cancel` (1.17, feature `epic_accounts`) | `{}` | `{}` | |
| `epic.sign_out` (1.17, feature `epic_accounts`) | `{account: string}` | `{}` | `epic.unsupported`, `epic.unknown_account`, `epic.account_busy` |
| `game.trailer` (1.1, feature `trailers`) | `{game: GameId, playing?: bool, movie?: string, lang?: string, quality?: "480" \| "720" \| "1080", from_ms?: u32, release?: bool}` (1.9: `movie`, `lang`, feature `movies`; 1.10: `quality`, feature `trailer_quality`; 1.12: `from_ms`, `release`, feature `trailer_switch`) | `{trailer?: string, pending?: bool, complete?: bool, progress?: u8, length_ms?: u32, quality?: string, start_ms?: u32}` (1.9: `length_ms`; 1.10: `quality`; 1.12: `start_ms`) | `library.unknown_game`, `net.unavailable`, `net.rate_limited`; with `movie` also `rpc.invalid_params` (an id that is not one of the game's movies, or a game with no Steam copy) |
| `game.sessions` (1.7, feature `history`) | `{game: GameId, limit?: u32}` (default 200, at most 1000: more is clamped) | `{sessions: PlaySession[], count: u32, total_s: u64, longest_s: u64}` (newest first) | `library.unknown_game` |
| `game.open_folder` (1.7, feature `open_folder`) | `{game: GameId}` | `{}` | `library.unknown_game`, `library.not_installed`, `library.folder_missing`, `library.folder_refused`, `library.folder_not_opened` |
| `game.about` (1.7, feature `about`) | `{game: GameId, lang?: string}` | `{about?: GameAbout, pending?: bool, screenshots?: ScreenshotRef[], movies?: MovieRef[]}` (1.8: the two lists, feature `media`; missing when empty) | `library.unknown_game`, `net.unavailable`, `net.rate_limited` |
| `game.media` (1.8, feature `media`) | `{game: GameId, id: string, size: "thumb" \| "full", lang?: string, retry?: bool}` (1.9: `retry`, feature `movies`) | `{path: string}` (an absolute path of a JPEG, PNG or WebP file in the daemon's cache) | `library.unknown_game`, `rpc.invalid_params` (an id that is not one of the game's pictures, or a game with no store page: neither a Steam copy nor an Epic copy whose page is known), `net.unavailable`, `net.rate_limited` |
| `game.launch` (1.4, feature `launch`) | `{game: GameId, pre_snapshot?: "required" \| "allow_incomplete" \| "skip"}` | `{job: JobId}` | at once: `library.unknown_game`, `launch.already_running`, `launch.not_launchable`, `launch.unknown_save_paths`, `launch.busy`, (1.16) `install.game_busy` (an update, a repair or an uninstall of the game is on its way, `params.job`), (1.17) `install.files_unfinished`; the job's: every `launch.*` (see "Launching") |
| `saves.list` | `{game: GameId}` | `{snapshots: SnapshotSummary[], state_seq: u64}` (newest first) | `library.unknown_game` |
| `saves.snapshot` (the daemon answers it from 1.6, feature `saves`) | `{game: GameId, label?: string}` (a label of at most 200 characters, no control characters) | `{job: JobId}` (the job's result: a copy of kind `manual`, or `null` when the files equal the newest copy) | `library.unknown_game`, `saves.game_running`, `saves.game_busy`, `saves.unknown_paths`, `rpc.invalid_params`; the job fails with (1.7) `saves.no_saves_found` when no save file is there, or `saves.scan_incomplete` when none was found but not every place could be looked at |
| `saves.restore.plan` (the daemon answers it from 1.6) | `{game: GameId, snapshot: SnapshotId}` | `RestorePlan` (1.6 warnings: `saves.client_owned` (files in the store's own folder, left to its cloud), `saves.waiting_for_steam` (files of the game's Steam Cloud folder that would change, left as they are while Steam runs, see "Steam Cloud's folder" below), `saves.not_restored`, `saves.copy_incomplete`, each with `files`) | `library.unknown_game`, `saves.unknown_snapshot`, `saves.game_running`, `saves.game_busy`, `saves.unknown_paths`, `saves.scan_incomplete` |
| `saves.restore` | `{game: GameId, snapshot: SnapshotId, plan: string}` | `{job: JobId}` | the plan's, plus `saves.plan_changed` |
| `saves.undo` | `{game: GameId}` | `{job: JobId}` | `library.unknown_game`, `saves.nothing_to_undo`, `saves.game_running`, `saves.game_busy` |
| `jobs.cancel` (the daemon answers it from 1.4, for `game.launch` jobs) | `{job: JobId}` | `{}` | `jobs.unknown_job` |
| `settings.get` (1.2, feature `settings`) | `{keys?: string[]}` | `{values: {[key: string]: SettingValue}}` | `settings.unknown_key` |
| `settings.set` (1.2, feature `settings`) | `{key: string, value: SettingValue}` | `{value: SettingValue}` (as stored) | `settings.unknown_key`, `settings.invalid_value`, `settings.not_saved` |
| `trailers.cache.get` (1.2, feature `trailer_cache`) | `{}` | `{bytes: u64, trailers: u32, limit_bytes: u64}` | |
| `trailers.cache.clear` (1.2, feature `trailer_cache`) | `{}` | `{freed_bytes: u64, left_bytes: u64}` | |
| `library.inspect` (1.5, feature `add_games`) | `{path: string}` | `InspectResult` | `add.unsupported_file`, `add.not_found`, `add.broken_shortcut`, `add.not_a_program`, `add.other_link`, `add.not_local`, `add.unreadable`, `add.not_saved` |
| `library.identify` (1.6, feature `identify`, a prototype) | `{path: string}` | `{candidates: {title: string, steam_app?: string, source: "ludusavi_folder" \| "ludusavi_name" \| "steam_store", save_rules: u32}[]}` (best first, at most 3; empty for a Steam game or no match) | those of `library.inspect` |
| `saves.overview` (1.6, feature `saves`) | `{}` | `SavesOverview` | `saves.vault_unavailable` |
| `saves.locations` (1.6, feature `saves`) | `{game: GameId}` | `SaveLocations` | `library.unknown_game` |
| `saves.pin` (1.6, feature `saves`) | `{game: GameId, snapshot: SnapshotId, pinned: bool}` | `{}` | `library.unknown_game`, `saves.unknown_snapshot`, `saves.vault_unavailable` |
| `library.add` (1.5, feature `add_games`) | `{path: string, title: string, args?: string[], guess?: IdentifyCandidate}` (1.6: `guess`, the candidate of `library.identify` the user said yes to) | `{game: GameSummary}` | those of `library.inspect`, `add.already_added`, `add.steam_game`, `rpc.invalid_params` (a title empty, over 200 characters or with control characters; over 256 `args`, or one with a NUL; a `guess` whose title is not plain, whose `steam_app` is not digits, or whose `source` is not one of the three) |

```ts
type HelloParams = { client: PeerInfo, protocol: ProtocolVersion }
type HelloResult = { protocol: ProtocolVersion, server: PeerInfo, features: string[] }
type PeerInfo = { name: string, version: string }
type ProtocolVersion = { major: u32, minor: u32 }
type SettingValue = bool | string | string[]   // per key, see "Settings" below

type GameSummary = {
  id: GameId,
  title: string,               // as shown
  sort_title: string,          // lower case, no leading article, no TM marks
  provider: string,            // "steam", "manual", later plugin ids
  provider_name?: string,      // as people call it, for providers the window does not know (plain text)
  installed: bool,
  playtime_s: u64,             // seconds played as far as Asobia knows (0: never)
  last_played?: Time,
  cover?: string,              // a local picture: the absolute path of a file, see below
  seed_color?: string,         // "#rrggbb": the cover's source colour, for the window's scheme
  protection: Protection,
  trailer?: string,            // a short video the window plays muted, see below
  accounts?: GameAccount[],    // 1.1: the store accounts of this computer that have it, see below
  state?: PlayState,           // 1.4: what Asobia does with it now; missing: "idle"
  icon?: string,               // 1.5: a game added by hand: its program's icon, see "Adding games"
  header?: string,             // 1.13: the store's wide picture (cover rules), see "Covers"
  hidden?: bool,               // 1.6: the user hid it from the library (see "Hiding and removing games");
                               // sent only when true, and only to a listing that asked for hidden games
  install_block?: InstallBlock, // 1.15: a game that is not installed has no Download, and why (see "Installing")
  installed_by?: string,       // 1.16: the install engine of Asobia that installed it (see "Asobia's own downloads")
}
type InstallBlock = "later" | "folder_missing" | "unfinished" | "store_missing"   // a value the window does not know: still no Download
  | "sign_in"                  // 1.17
  | "start_later"              // 1.17: with installed: true; Asobia downloaded it but cannot start it yet
type GameAccount = {
  key: string,                 // opaque and stable: `steam-` and 10 hex digits, see below
  name?: string,               // as the store shows it (personal data, see below)
  played: bool,                // a play time or a last play time on this account
  playtime_s: u64,              // what the store counted for this account
  last_played?: Time,
  avatar?: string,              // 1.6: the account's picture (Steam's `avatarcache`), see below
}
type Protection = "protected" | "stale" | "partial" | "unknown_paths" | "no_saves"
                | "needs_confirm" | "error" | "off"
                | "known"   // 1.6: the save layers know where the saves are, no copy yet
                | "online"  // 1.6: played only with others (store categories), nothing to copy
type GameDetails = {
  game: GameSummary, state: PlayState, snapshot_count: u32,
  last_snapshot?: SnapshotSummary, state_seq: u64,
  hero?: string,               // 1.3: the wide art across the top of the game's page, see below
  logo?: string,               // 1.3: the game's logo, a picture with transparency, see below
  logo_position?: LogoPosition,  // 1.14: where the store sets the logo on its art, see below
}
type LogoPosition = {           // 1.14
  pin: "bottom_left" | "upper_center" | "center_center" | "bottom_center",
  width_pct?: u16,             // the logo's box, whole percent of the hero box's width and height
  height_pct?: u16,            // (100: the whole box; more is possible); missing: not said
}
type PlayState = "idle" | "launching" | "running" | "exiting"

type PlaySession = {            // 1.7: game.sessions
  started_at: Time,
  ended_at?: Time,             // missing while the session still runs
  played_s: u64,               // seconds the game really ran (sleep left out)
}
type GameAbout = {              // 1.7: game.about, all of it plain text
  description?: string,        // at most 2000 characters, a line break between lines
  developers: string[],        // at most 10 of at most 100 characters
  publishers: string[],
  release?: string,            // as the store writes it ("12 Nov, 2026"), not a date to parse
  genres: string[],
  requirements_min?: string,   // "Label: value" lines, at most 2000 characters
  requirements_rec?: string,
}

type ScreenshotRef = {          // 1.8: game.about, a store screenshot; no URL
  id: string,                  // "s<n>", n from the store's own id; ask game.media with it
  w?: u32, h?: u32,            // the full picture's size, when the store's file name says it
}
type MovieRef = {               // 1.8: game.about, a store trailer; no URL
  id: string,                  // "m<n>" (played by a later step)
  name: string,                // plain text, at most 100 characters, may be empty
  thumb_id?: string,           // "t<n>": its still picture, for game.media
}

type SaveLocations = {         // 1.6: saves.locations
  game: GameId,
  from: "user" | "guessed" | "none",   // the user's own rules, the layers of save-paths.md, nobody
  rules: { rule: string,               // placeholder form, never an absolute path
           sources: ("user" | "steam_cloud" | "ludusavi")[] }[],
  steam_partial: bool,         // Steam Cloud lists files that gave no rule
  manifest: "loading" | "ready" | "unavailable",   // the ludusavi manifest now
}
type SavesOverview = {         // 1.6: saves.overview
  games: { game: GameId, title: string, copies: u32, pinned: u32,
           last_at: Time, bytes: u64 }[],   // newest copy first; bytes: its files
  bytes: u64,                  // the newest copies together, before compression
}

type InspectResult = {         // 1.5
  kind: "program" | "steam",
  title?: string,              // program: the title to suggest (plain text, never empty)
  file_name?: string,          // program: its own file name ("Game.exe"), no folder
  from_shortcut?: bool,        // program: the path given was a shortcut to it
  icon?: string,               // program: its icon, a PNG in the daemon's data folder (cover rules)
  seed_color?: string,         // program: the icon's colour, "#rrggbb"
  steam_app?: string,          // steam: the Steam app
  in_library?: GameId,         // the game of the library this already is
}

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
no trailer, so it needs no new minor version) names a short video the
window plays without sound as a lit card's preview and behind the game
page's title: the absolute local path of a file in the daemon's media
cache, nothing else. The window turns the path into a `file:` URL itself,
with the checks it makes for covers (no network share, device path or
device name, no relative path), and plays no URL of any scheme, not even
a `file:` one (`file:////server/share` and `file://localhost/C$/...` would
send the user's credentials to a server). The window opens no network
connection at all: its FFmpeg may open only `file`
(`QT_FFMPEG_PROTOCOL_WHITELIST`, set by the window before Qt starts, in the
C runtime's environment that Qt reads, and read back there; until
22.11.2026 it was set with Rust's `std::env::set_var`, which Qt never saw:
FFmpeg's own default for a local file, `file,crypto,data`, applied), also
for the files a playlist names; the window also pins Qt Multimedia to its
FFmpeg backend there (`QT_MEDIA_BACKEND=ffmpeg`), the one that honours the
list. (Red team H1, 22.11.2026: the window once played
Steam's https streams itself; Qt's FFmpeg checked no certificate, a
self-signed one for any name played, and a playlist could pull local files,
network shares and any host.)

**Accounts** (1.1). `GameSummary.accounts` lists the store accounts of
this computer that have the game: for Steam, every account whose
`userdata/<id>/config/localconfig.vdf` names the app, with Steam's own
counts. Played ones come first, then by play time; at most 16 per game,
one per key (two counts under one key are merged). `key` is
`<provider>-<10 hex digits>`: the start of a keyed BLAKE3 hash of the
provider and the store's account id, under a random key of this
installation kept in the database (setting `accounts.key_secret`). So it
is the same from listing to listing and run to run, a new account changes
no other key, and the store's id cannot be worked out of it; a new
database makes new keys, which only resets the window's account filter.
The window filters by it. `name` is the persona name from
`loginusers.vdf`, cleaned by the daemon and again by the window: control
and bidirectional formatting characters dropped, letters that draw nothing
(Hangul fillers U+3164, U+115F, U+1160, U+FFA0, the blank Braille pattern
U+2800, variation selectors) dropped, at most two combining marks on one
letter, spaces joined, at most 64 characters; a name with nothing visible
left is no name (the window shows "Unnamed account"). An account that has
no name at all in `loginusers.vdf` (Steam drops the accounts the user
signed out of, but keeps their `userdata` folder) is not listed, and a game
that is not installed and that no named account played is not in the
library (27.11.2026; the database keeps such accounts, and their saves
still count for `<storeUserId>`). The name is personal
data: it goes over the channel because the window shows it, and into no
log, error or file of the daemon (the database keeps it, see `store.md`).
`GameAccount`'s `Debug` hides it.

Epic profiles use the same key format, with the local profile handle in
place of a store id. Each profile owning or having installed an exact app
name can appear once on its Epic game. These entries supply no play time.
The window uses their keys to filter the library and omits hidden profiles
from the game page. See `legendary.md` for the local ownership data.

`avatar` (1.6) is the account's picture, which the window shows round and
small beside the name: Steam keeps the avatar of every account that signed
in on this computer in `config/avatarcache/<SteamID64>.png`, and the scan
names it when it is there (`docs/spec/providers.md`, "Avatars"). It
follows the rules of covers to the letter: the absolute local path of a
picture the store keeps on disk, sent only after the daemon's host passed
it as a plain file just then, and the window turns it into a `file:` URL
with the checks it makes for covers, or shows nothing. Missing (also from
daemons before 1.6, which never send it): no avatar, the name alone. Like
the name, the avatar is personal data: it goes to the window, and into no
log, error or file of the daemon.

**Online trailers** (1.1). `game.trailer` gives a game's trailer from the
store's public data when the window opens the game's page; it is never
asked for the whole library at once (Steam limits how often its store API
may be called). The daemon does all the network work through its network
module (`crates/asobia-net`, the only code that speaks HTTP: https only,
pinned hosts, certificates checked by the system, no redirect, no proxy)
and hands the window a local file:

1. **The movie list.** `https://store.steampowered.com/api/appdetails?appids=<id>&filters=movies`
   (no key, no cookies; an answer `success: false` is asked once more with
   `&cc=us`, see "A store that hides a game" below), cached in `cache/steam-store/<appid>.json` for 7
   days, a game without movies for 1 day, a failure for 10 minutes (then
   `net.unavailable` without asking again). One lookup per game at a time
   (two calls for one game make one lookup, which is one request, or two for
   a game the store hides here; a slow game holds up no
   other); Steam is asked at most once every 1.5 s with bursts of 4
   (`net.rate_limited` beyond). Steam dropped its `mp4` and `webm` fields
   in 2025: the movies come as `dash_av1`, `dash_h264` and `hls_h264`, and
   Qt's FFmpeg reads HLS (DASH needs FFmpeg with libxml2), so the daemon
   takes the `hls_h264` master playlist of the first highlighted movie. A
   URL is kept only when it is `https:` on one of Steam's own video hosts
   (`video.akamai.steamstatic.com`, `video.fastly.steamstatic.com`,
   `video.cloudflare.steamstatic.com`) with a plain host (no port, no user
   part) and nothing but a path and a query, at most 2048 characters.
2. **The download** (`crates/asobia-daemon/src/trailers/media.rs`), in
   the background. One video variant: of those at most the quality's
   ceiling (480: 1.5, 720: 2.7, 1080: 6.0 Mbit/s; at most four fifths of the
   rate of the last download, on a slow link), the tallest at most the
   quality's height (1.10, see "Trailer quality" below; 720 before), and its
   audio rendition when the audio is separate. Steam's H.264 master playlist
   has four variants (checked 04.12.2026 on the public `appdetails` answers
   of three games): 1920 x 1080 at 5.8, 1280 x 720 at 2.6, 854 x 480 at 1.4 and
   640 x 360 at 1.0 Mbit/s, with separate audio; there is no 4K. Its size is
   known from its playlist before a piece is fetched (the length times the
   variant's bandwidth): one that would not fit the cap gives way to the
   next lighter variant (three tried at most), else `media.too_large`. The
   init piece and every piece of both. Every playlist and piece URL is resolved
   against its playlist and checked again (https, the video hosts, no `.`
   or `..` part, no other scheme, no `//host`), all before the first piece
   is fetched; encryption (`EXT-X-KEY`, `EXT-X-SESSION-KEY`), byte ranges
   and live playlists (no `EXT-X-ENDLIST`) are refused; what a playlist
   lists after its `EXT-X-ENDLIST` is not read. The pieces are fetched in
   the order they play (the track that is behind in time first), each
   streamed into a draft file in pieces of 64 KiB (never whole in memory)
   and put into place by a rename; each must start with an ISO BMFF box of
   its kind (`styp`, `moof`, `sidx`, `emsg`, `prft`; an init piece `ftyp`
   or `moov`), so no piece can be a playlist FFmpeg would follow; an init
   piece may describe only H.264 video (`avc1`, `avc3`) or AAC audio
   (`mp4a`) in its `stsd`, anything else (an encrypted track included) is
   `media.codec`. Limits: 80 MiB per trailer, 16 MiB per piece, 600 pieces
   per track, 256 KiB per playlist, two downloads at once; a download goes
   on as long as it keeps 64 KiB/s on average after its first minute, for
   at most 30 minutes (a slow link that keeps up finishes; `media.too_slow`
   otherwise). A download that failed is not tried again for 10 minutes
   (`net.unavailable`), 30 s when it was this computer's failure
   (`media.io`). Each request has the module's 5 s to connect and 10 s to
   answer; a playlist 10 s in all, a piece 120 s as long as it comes at
   16 KiB/s or more on average after 10 s. Steam's old `mp4` field is not
   read (gone since 2025; one big file would neither stream nor stay out
   of memory).
3. **The cache.** `media/trailers/<appid>-v2-<16 hex>/` in the data
   folder, one folder per download: the pieces (`v-init.mp4`,
   `v-00001.mp4`, ..., `a-...` for the audio), then the daemon's own
   playlists of the whole trailer (`master.m3u8`, `video.m3u8`,
   `audio.m3u8`) that name only those files, and last `entry.json` with the
   source URL, the sizes and the durations: only a folder with it is an
   entry. Each time it is read, an entry must be whole: every file with its
   recorded size, every playlist byte for byte what the daemon would write
   from `entry.json`, the same source URL; otherwise it is downloaded again,
   into a new folder. Nothing is renamed or replaced in place, so a window
   that plays an entry never has it moved away. A folder without
   `entry.json` is a download: only the run that is downloading it hands it
   out (never a later run), and it is removed once nothing wrote to it for
   5 minutes. The cache keeps at most 512 MiB counted on disk (about 10 to
   20 trailers; 1 GiB before 27.11.2026), at start and after each download;
   the least recently played go first (a `played` mark, set by each answer
   that hands the entry or a view of it to a window). An entry not played
   for 14 days goes at the next trim whatever room is left: a game whose
   page is not opened again keeps no trailer. A download that no `game.trailer`
   asked about for 20 s stops and its folder goes (`media.abandoned` in
   the log, not a failure: the next ask downloads anew): the window asks
   every second while it follows one and stops when its page closes, so a
   page opened for a moment no longer fills the cache with a whole
   trailer. Asks that went on for 2 minutes before they stopped are the
   window's own limit (it follows a download for 150 s), not a closed page:
   that download goes on. Protected from that: the 3 entries last handed out within 10
   minutes, and only while the cache is under twice its cap; an entry
   never handed out is never protected. An entry another one of the game
   replaced goes as soon as it is not protected. An evicted entry loses
   `entry.json` first, so a file a window still holds open (Windows) leaves
   a folder that is no entry and goes with a later trim. Only names of
   this layout are touched (and the first layout's `<appid>`,
   `<appid>.part-<n>`, `<appid>.old-<n>`, an hour old); a folder of another
   layout, or an `entry.json` of another version, is left alone.
4. **Playing while it downloads.** Once 6 s of both tracks are there, an
   answer hands out a *view*: playlists of their own
   (`view-<n>.m3u8`, `view-<n>-v.m3u8`, `view-<n>-a.m3u8`) of the pieces so
   far, without `EXT-X-ENDLIST` and without `EXT-X-PLAYLIST-TYPE`, rewritten
   whole (a draft renamed over it) as pieces come. Qt's FFmpeg reads such a
   playlist as a live stream: it plays, reads the playlist again when it
   runs out (after the last piece's length, then every half target
   duration) and waits for the next piece; it gives up after 100 reads that
   bring nothing new (`max_reload`; about 150 s with Steam's 3 s pieces).
   The end of the download writes the end into every view (also when it
   failed: then a view ends where its pieces end). Why views, measured
   22.11.2026 with Qt 6.12.0's FFmpeg (`avformat-63`): FFmpeg starts a live
   stream three pieces before the end of what it reads first
   (`live_start_index`, -3), and Qt passes FFmpeg no such option (only the
   protocol list, `probesize`, a timeout and `fflags`), so a view lists at
   most 3 pieces for 5 s after it was made, the time the window has to open
   it, and then everything there is. `EVENT` playlists were no help: Qt
   took the length at the first read and stopped there, started three
   pieces before the end all the same, and waited out the skipped time
   before the first frame. Windows refuses a rename over a file another
   program reads (FFmpeg reads the playlists again and again): a rewrite is
   tried again for 250 ms and otherwise written with the next piece; the
   end of a download for 3 s, and an end that still did not land is
   written by a later answer or trim. These waits hold only the writing,
   never the download's bookkeeping. A view that is past its start is
   written at most once a second; at most 8 views per download (measured:
   16 views written per piece slowed a 49 MB download from 33 s to 107 s).
5. **The answer.** `{trailer: <master.m3u8>, complete: true}` for a whole
   trailer; `{trailer: <a view>, complete: false, progress}` while it
   downloads and plays (a new view for each answer, or the newest while it
   still holds back); `{pending: true, progress?}` before that (or while it
   waits for a place); `{}` for a game without a trailer. `progress` is
   how much of the trailer's play time is downloaded, in percent, once the
   daemon has read its playlists. With `complete: false` the answer also
   has `length_ms` (1.9): the whole trailer's play time in milliseconds
   (its longest track, from its playlists). A view has no end, so a player
   takes it for a live stream and knows no length; the window shows this
   one until the whole trailer is there, then moves its player over to it
   where it was. A daemon before it leaves it out. `playing: true` in the params says the
   window already plays a view and only asks how the download stands: no
   new view is made, the newest is named. A missing `complete` (a daemon
   before it, which answered only whole trailers) means complete; a daemon
   before `playing` ignores it.

The window asks on every opening of the page (so a trailer that plays is
marked played and kept), again every 250 ms while the answer is pending
and every second while it plays a view, with `playing`, for up to 150 s;
it stops asking when the page closes or video goes off (the Feather mode,
less motion). It shows the kit's loading indicator on the hero meanwhile
(with the progress), plays the view muted like any other trailer and
starts it again when it ends (Qt does not loop a stream that was live when
it opened), later each time it ends at once, and after three such ends it
gives up. An error, `{}` (the download failed), a player that cannot open
the file, or a stream that keeps ending puts the hero's colour back; when
150 s pass with no end, the indicator goes and what plays stays.

The log gets no app id and no URL. Measured 22.11.2026 against a Steam
trailer of 49 MB (150 s, 1280 x 720 at 2.6 Mbit/s), offscreen, on a home
connection, three runs: the first frame came 2.5, 4.2 and 4.9 s after the
first ask (0.4 to 0.8 s of it Qt opening the view), the download ended
after 22, 35 and 87 s, and before this step the window showed the first
frame only then (22.5, 36.6 and 87.1 s); a trailer from the cache shows
at once.

**Game history** (1.7, feature `history`). `game.sessions` answers the
game page's History tab from the daemon's own database (`play_session`,
see `store.md`); it asks no network and no store client.

- `sessions` are the game's own sessions (the ones Asobia saw, not a
  store's play-time count), newest first by start, at most `limit` of them
  (200 when missing, 1000 at most: a larger `limit` is clamped, `0` gives
  none).
- `count`, `total_s` and `longest_s` are over **all** the game's sessions,
  not only the page. `total_s` adds up with saturation.
- A session that still runs has no `ended_at`; its `played_s` is as of the
  last heartbeat. A session that was cut off by a crash was closed at its
  last heartbeat when the daemon started again, so it has an end.
- A game with no sessions gives an empty list and zeros. A game the
  library does not show is `library.unknown_game`; a hidden one is shown.

**The game's folder** (1.7, feature `open_folder`). `game.open_folder`
shows the game's install folder in the system's file manager (Explorer,
Finder, whatever `xdg-open` picks). The window sends only the game id; the
folder is the one the daemon holds for the game's installed copy: a Steam
game's `steamapps/common/<installdir>` in the library folder that holds it,
a game added by hand: its own folder (the program's, or the one it was added
with).

- A game without an installed copy answers `library.not_installed` (a copy
  Steam calls incomplete counts as not installed). A game the library does
  not show is `library.unknown_game`; a hidden one is shown.
- The folder is looked at right before it is opened, as an entry itself,
  without following it: not there is `library.folder_missing`; a link, a
  junction, a file or a path that is not absolute is `library.folder_refused`;
  one that cannot be looked at, or that the system did not take, is
  `library.folder_not_opened` (retryable).
- It goes through the same opener as `game.install`, as a path, never as a
  command line (Windows: `ShellExecuteEx` with the verb `open`, Linux
  `xdg-open`, macOS `open`). One call, one open. Nothing is started but the
  file manager; the daemon logs that a folder was opened, never which.

**About a game** (1.7, feature `about`). `game.about` gives a Steam game's
store text for the game page's About tab. For a game with a Steam copy (the
app id is the copy's) it is Steam's store, as below; for a game with an Epic
copy and no Steam copy it is the Epic store's page (**Epic store page**,
below), in the same answer; any other game answers `{}` (no `about`).

1. **The request.** `https://store.steampowered.com/api/appdetails?appids=<id>&l=<language>`
   (no key, no cookies; `success: false` is asked once more with `&cc=us`,
   see "A store that hides a game" below), through the same network module, pinned host
   and rate limit as the movie list of `game.trailer`, with a size limit of its own
   (2 MiB; the movie list's is 1 MiB)
   (they draw on one allowance: a burst of 4, then one every 1.5 s;
   `net.rate_limited` beyond). One request per app and language at a time.
   `lang` is a BCP 47 tag; its primary part picks the store's language:
   `en` english, `ru` russian, `zh` schinese (`zh-TW`, `zh-HK`, `zh-Hant`
   tchinese), `es` spanish (`es-419` and the Latin American regions latam),
   `pt` brazilian (`pt-PT` portuguese), `de` german, `fr` french, `ja`
   japanese, `ko` koreana. Missing or anything else: english, also a tag
   longer than 35 bytes (it is not looked at). The tag
   itself never goes into the URL.
2. **The text.** `short_description` (else `about_the_game`) is the
   `description`; `developers`, `publishers`, `release_date.date`,
   `genres[].description`, and `pc_requirements.minimum` / `.recommended`
   (Steam sends `[]` for an app that lists none) fill the other fields. The
   store sends HTML; the daemon makes it **plain text**
   (`crates/asobia-daemon/src/plain_text.rs`): tags and comments are
   removed (with the text of `script` and `style`; a tag that never closes
   drops the rest), `<br>`, `<li>`, `<p>` and the like become line breaks,
   entities are decoded once (`&amp;lt;` is the text `&lt;`), control
   characters but the line break, bidi controls and invisible format
   characters (zero-width space, word joiner, soft hyphen, tag characters;
   not the zero-width joiner and non-joiner, which emoji and some scripts
   need) are removed, runs of spaces and of blank lines collapse. A requirements block loses its leading
   "Minimum:" or "Recommended:" heading (any first line that is only a
   short label ending in a colon) and keeps the "Label: value" lines. Bounds,
   cut on a character boundary: 2000 characters for the description and for
   each requirements text, at most 10 items of at most 100 characters in
   each list and for `release`. No tag of the store's HTML and no URL of a
   tag's attribute reaches the window; a link written in the text itself
   is only text. It is plain text, not text without `<`: a `<` the store
   wrote as text (`&lt;`, or a `<` that starts no tag) stays a `<`, so a
   text can read like markup. **A window shows these texts as plain text
   only, never as rich text** (Qt: `Text.PlainText`, not the default
   `AutoText`), or a `<img src=...>` written as text would load an image
   from anywhere.
3. **The cache.** `cache/steam-about/<appid>-<language>.json` in the data
   folder: the parsed, plain result, 14 days; an app the store does not
   know (or with no text) 1 day (`{}`); a failure 10 minutes
   (`net.unavailable` without asking again). A fresh file is served with no
   network. The file is the user's to change: it is cut to the bounds again
   when read. The daemon also keeps each answer in memory while it runs, so
   a cache it cannot write (a full disk, a read-only folder) still asks the
   store at most once per freshness span. Like the movie list
   (`cache/steam-store`), the folder is not emptied by
   `trailers.cache.clear`, and an old file stays until its game is asked
   about again: one small file per game and language.
4. **No `pending`.** The request is made inside the call, with the
   network module's 5 s to connect and 10 s to answer (an answer is some
   kilobytes; a trailer, which downloads for minutes in the background, is
   the case for `pending`). The field is reserved: a daemon of this
   version never sends it, a window treats `pending: true` as "ask again
   in a moment".
5. **Network off.** With `trailers.download` off the daemon asks nothing:
   a fresh cached text is given, anything else is `{}`.

The log gets no app id, no URL and no text.

**A store that hides a game** (both `appdetails` asks above: the movie
list and the text with its pictures). The store reads a region from the
address it is asked from and answers `{"<id>": {"success": false}}` for an
app it does not show there (seen for big games in a region where the
store hides them; with `cc=us` the same request gave the whole page, text
still in the language asked, and its trailers). So an answer
`success: false`, and only that (not an answer without `success`, not one
that is no JSON, not a failure), is asked **once** more with `&cc=us`
added to the same URL, and that second answer is the one kept, whatever it
says: unknown in both regions is "unknown" as before, with no third ask.
The second ask takes its own place in the rate limit; without one the
call is `net.rate_limited` and nothing is kept. A call given up after the
first answer (`rpc.cancel`) makes no second ask. Either way the first
answer is not lost: the app is remembered as hidden here while the daemon
runs (at most 4096 apps), and its next ask, of the movies or of a text, goes
with `&cc=us` straight away, one request. Both asks belong to one operation
of the network switch (`trailers.download`): after a turn (off, or off and on
again) the second ask does not go out, and an answer the switch refused is
kept no more than a first one. The cache is keyed as before (`<appid>.json`,
`<appid>-<language>.json`, the region is not in the name), so a file kept
before this rule reads as it did, also an "unknown" until it ages out. The
log says only "asked again as region us", no app id. Steam's own soft
throttling can also answer `success: false` (`docs/research/game-metadata-sources.md`);
such an answer then costs one more request, never more, and that one takes
its own place in the same rate limit, so the daemon never asks faster than
the limit allows.

**Pictures of a game** (1.8, feature `media`). The About tab shows the
store's screenshots and trailers' stills. **The window opens no network
connection and is given no URL:** `game.about` lists ids, and `game.media`
turns an id into a local file the window only reads.

1. **The list.** The same `appdetails` answer that gives the text lists
   `screenshots` (`id`, `path_thumbnail`, `path_full`) and `movies` (`id`,
   `name`, `thumbnail`, `hls_h264`): no extra request, kept in the same
   cache file (`cache/steam-about/`, whose version is now 2: an older file
   is asked again; that file may now be up to 256 KiB, written and read
   with the same bound). `game.about` answers `screenshots` as
   `{id: "s<n>", w?, h?}` and `movies` as `{id: "m<n>", name, thumb_id?:
   "t<n>"}`. `n` is the store's own number (a `u32`), so ids stay the same
   from one answer to the next. At most 30 screenshots and 10 movies; a name
   is plain text of at most 100 characters; `w` and `h` come from the file
   name of the full picture (`...1920x1080.jpg`) and are missing when it
   has none. An entry with no usable URL or no plain number is left out
   (also a movie with no HLS playlist on Steam's video hosts: it could not
   be played). Movies are only listed in 1.8; 1.9 plays them (**A movie by
   id**, below).
2. **The picture.** `game.media {game, id, size, lang?}` accepts `s<n>`
   (a screenshot) and `t<n>` (a movie's still; it has one size, `thumb` and
   `full` give the same picture) and nothing else: a sign, a leading zero, a
   path, a URL are `rpc.invalid_params`, as is an id the game's answer does
   not list, and a game with no store page (for an Epic game: **Epic store
   page**, below). `lang` is the tag `game.about`
   was asked with; it only picks which stored answer is looked in (the
   ids are the same in every language), and a missing one reads as English.
   If that answer is not in the cache, it is asked for as `game.about` does.
   The id is always looked up first, so an id the store dropped or moved to
   another picture is never answered with an old file: the cache is named by
   the picture's URL (below).
3. **Download.** The URL comes from the stored answer, never from the
   window. It is `https` on one of Steam's picture hosts only
   (`shared.akamai.steamstatic.com`, `cdn.akamai.steamstatic.com`,
   `shared.fastly.steamstatic.com`, `cdn.cloudflare.steamstatic.com`,
   `shared.cloudflare.steamstatic.com`: `HttpsUrl`, so no port, no user
   part, no other host), through the same network module and switch as
   the rest. It is streamed into a draft (at most 300 KB for a URL that is
   the thumbnail, 8 MB for the full one; more is dropped) and its first bytes
   must be JPEG (`FF D8 FF`) or PNG and its end the
   format's own (JPEG `FF D9`, PNG's `IEND` chunk), and at least 24 bytes,
   else it is thrown away: the file's
   extension comes from the bytes, not the URL. A WebP (`RIFF`..`WEBP`) is
   thrown away too (the log says `media.not_drawable`, and it counts as the
   picture's failure): the window's Qt has no WebP plugin, so it could not
   draw it. The first 12 bytes decide: a body that starts as no JPEG or PNG
   (a WebP, a page of text) is cut there, at its first piece, not downloaded
   whole to be thrown away. Then it is renamed into
   place. If the store lists only one size, the other is answered with it,
   under the cap of the URL actually fetched; a movie's still has one URL,
   so `thumb` and `full` give one file. Every ask that misses the cache is
   counted as waiting from the start (also one that only waits for another
   ask of the same picture): at most 6 pictures download at once (4 before 1.9), at most 32
   asks wait, the next is `net.rate_limited` (a page asks for a dozen
   thumbnails together; this keeps a slow picture from using up a
   connection's 64 request slots). Two asks for one picture make one
   download, and asks that waited for one that failed do not try again. A
   picture that failed is not asked again for a minute (not counted while the
   network is switched off, nor when the failure was this computer's: the
   cache folder or the disk, then the next ask tries again). The folders are
   made by whichever ask comes first: one that another ask made meanwhile is
   looked at again and taken when it is a plain folder (before 1.9 the asks
   that lost that race failed). `retry: true` (1.9) is the user's own "try
   again": a failure remembered of that picture is forgotten first, under the
   picture's own lock (retries that come together make one fetch), and at most once every
   5 seconds per picture (a retry inside that time is answered as a plain ask: from the
   remembered failure, no fetch; not while the network is switched off); the
   window sends it only then. The log has one line per picture kept, in
   numbers only: its size (thumb or full), kilobytes, how long it took and
   how long it waited for a place. Any failure of the source (offline, a status, a
   wrong type, too large, cut short) is `net.unavailable`.
4. **The cache.** `cache/steam-media/<appid>-<16 hex>.<jpg|png>` in the
   data folder, where the hex is the start of the BLAKE3 of the picture's
   URL: one URL is one file whatever size or id asked, and a picture the
   store changed (its URL carries a new `t=`) is a new file. 256 MiB at most:
   past it the oldest files go (one clean-up at a time, never the file just
   written), and drafts of a download that died; a `.webp` an older daemon
   kept there is taken away by the same clean-up and never served (in a
   store's folder, `cache/store-media/<owner>`, also the first time the
   folder is used in a run, with the network off too). A picture in the cache is
   served with no network, also while the network is switched off, as long as
   the stored answer that names its URL is still fresh (anything else is then
   `net.unavailable`, nothing asked); it is looked at again each time (a
   plain file, opened only then, at least 24 bytes, at most the size cap, the
   first bytes right and the last ones the format's own end, and for a JPEG its
   marker segments add up to the first scan, so a file cut short, also right
   after an EXIF thumbnail's own end, is not served and is downloaded again). The daemon reads, writes and
   deletes there only when `cache` and `steam-media` are plain folders, never
   through a link or junction, and deletes only files with its own names. Both
   folders are opened by handle, one by one, and every read, new draft (made
   exclusively, a leftover one taken away first), rename and delete goes
   relative to that open folder, so a folder swapped for a link after the check
   is still the folder that was checked and nothing is written behind the link
   (`asobia_platform::plain_dir`). A full disk during a download is this
   computer's trouble, like the cache folder: the picture is not remembered
   as a bad source, and the next ask tries again. `trailers.cache.clear` does not empty it,
   like the other store caches.
5. **The log** gets no game, no id and no URL, only words such as
   `media.not_a_picture`.

**Epic store page** (no new protocol: the same methods and answers). A game
with an Epic copy and no Steam copy gets its About tab and its logo from the
Epic store's public content API, which needs no sign-in. A game with a Steam
copy keeps Steam's, unchanged. The API is not an official one: an answer of
an unexpected shape is "nothing to show" (an empty About, asked again after
10 minutes), a failure of the network `net.unavailable` (also remembered 10
minutes), never a broken page.
The store's GraphQL is behind a bot check and is never used, nor worked
around.

1. **Which page.** The Epic copy's store page keys (`providers.md`, "Store
   page": the manifest's namespace, item id and app name). The store's map
   of namespaces to products,
   `GET https://store-content-ipv4.ak.epicgames.com/api/content/productmapping`
   (some 70 KB, at most 1 MiB read, only plain entries kept; its file is
   bounded by the same size plus 4 KiB when written and when read, so what
   is written reads back), names the product; its page is
   `GET https://store-content-ipv4.ak.epicgames.com/api/<locale>/content/products/<product>`
   (at most 2 MiB). `lang` picks the locale through the same reading as
   Steam's language: `ru`, `de`, `fr`, `ja`, `ko`, `zh-CN`, `zh-Hant`,
   `es-ES`, `es-MX` (the Latin American regions), `pt-BR` (every `pt`),
   else `en-US`. The tag itself never goes into the URL.
2. **This game's page only.** The answer's entry whose `_slug` is `home`
   (not always the first). The answer names its namespace at its top, and
   the page's `item` may name a namespace, a catalog id and an app name
   (often all empty): an answer or page that names another namespace, or a
   page that names an item id or an app name of which neither is the copy's,
   is another game's (one namespace may hold several games) and nothing is
   shown. A page that names neither is taken on the namespace. One of these
   fields of another type than text (or an `item` that is no object) is
   taken as naming another game, never as missing; `null` and `""` are
   missing.
3. **The text.** `about.shortDescription` (else `about.description`, whose
   Markdown is made plain: headings lose their `#`, a link keeps its text, a
   picture goes) is the `description`; `meta.developer` and
   `meta.publisher` (else `about.developerAttribution` and
   `publisherAttribution`) the lists; `meta.releaseDate` as `YYYY-MM-DD`
   (else `meta.customReleaseDate`) the `release`; `requirements.systems`,
   the `Windows` entry, gives `requirements_min` and `requirements_rec` as
   "Label: value" lines. `meta.tags` are the store's machine words in every
   language (`OPEN_WORLD`): they become `genres` ("Open World") in English
   only. Everything goes through the same plain text and bounds as Steam's
   text.
4. **Screenshots.** `gallery.galleryImages[].src`, then the stills of the
   carousel's videos (the `thumbnail` output of the video's recipes, a JSON
   text inside the answer, read only up to 64 KiB) or the carousel item's own
   picture, each URL once, at most 30, in that order. The id `s<n>` is made
   from the picture's URL (`n` is the first eight bytes of its BLAKE3, a
   `u64` in plain digits, up to 20 of them), so an
   id names the same picture also after the page changed (a picture the
   store put in front moves no other id), and an id whose picture left the
   page is `rpc.invalid_params`. An answer that names an identity field
   (the namespaces, the item id, the app name) that is not a plain id is
   another game's page whatever the other fields say. (Steam's ids are the store's own numbers,
   which in practice count from 0 in the answer's order: the same change on
   Steam's side would move them; not changed here.) `w` and `h` come from
   the file name (`...-1920x1080-....jpg`). Only `https` URLs on
   `cdn2.unrealengine.com` with no query are kept. `game.media` gives the
   full picture, or for `thumb` the store host's own resize of it
   (`?resize=1&w=640&quality=medium`, some 30 to 60 KB), with the loader,
   checks and limits of Steam's pictures, in `cache/epic-media/` (and the
   size rule of the store media: 4096 pixels a side, 16 million in all).
5. **No trailers.** The page lists videos (`video-hls` with an HLS
   playlist on `media-cdn.epicgames.com` for newer games, only media ids
   for older ones), but Epic's HLS is MPEG-TS pieces cut out of one file by
   byte ranges (`EXT-X-BYTERANGE`), and its master lists an audio-only
   variant and I-frame playlists. The trailer download takes fragmented MP4
   pieces at URLs of their own and refuses byte ranges on purpose, and the
   network module makes no ranged request. So `game.about` lists no movie
   for such a game, `game.trailer` gives no trailer, and a movie id is
   `rpc.invalid_params`; the videos' stills are among the screenshots.
6. **The logo.** `hero.logoImage.src` (same host rule), unless its file name
   says it is about square (many pages put a square icon there: `-400x400-`),
   and never when the picture's own header says so once it is downloaded: a
   logo is at least 1.3 times as wide as tall. `game.get` gives it as `logo`
   when the copies have none, only once it is in the cache: `game.get` never
   waits for the network. When it is not there (and the switch is on), the
   page and the picture are fetched in the background, and the next
   `game.get` (the next opening of the page) has it. The page looked in is
   any already kept for the product, in the language the window last asked
   `game.about` in first, then English, then the others (a language with no
   page, a page without a logo or a failure does not end the search); with
   none, it is
   fetched in that last language (kept across runs in
   `cache/epic-store/last-locale.txt`, English before the first ask). The
   background work is one worker with a line of at most 64 namespaces (one
   entry each; more asks are dropped and come again with the next
   `game.get`), so a cold cache over a big library makes one thread, not one
   per game. A logo held back by the rate limit goes to the back of the line
   with a time one step of the limit later while the others go on (a try
   the limit held back never reached the network and is not counted; a logo
   waits at most twice the time the limit takes for a full line, some 3
   minutes); the worker sleeps only when no job's time has come.
7. **Limits and cache.** The same network switch, a rate limit of its own
   (a burst of 4, then one every 1.5 s), one request per thing asked at a
   time. `cache/epic-store/<product>-<locale>.json` is used for 14 days (a
   product with no page or nothing to show 1 day, a 404 too); kept in memory
   too once read. An answer of another shape or a failure is remembered 10
   minutes in memory only, never on disk (a file of an older build that
   records one is not read).
   `cache/epic-store/productmapping.json` is the last map fetched whole:
   asked for again after a day, but never replaced by a failure: while a
   new one cannot be had (the switch off, a failure remembered 10 minutes in
   memory, the rate limit, an answer with no product in it, such as
   `{"error": true, ...}` with a 200) the last good map, of any age, still
   names the products. Every file is checked again when read. The folder is opened by
   handle, `cache` and `epic-store` each refused when a link or junction,
   and every read, draft, rename and delete goes relative to it (as
   `cache/steam-media`). It holds at most 1024 answers and 16 MiB: at start
   and every 64 writes, answers older than 15 days and dead drafts go, then
   the oldest answers while over (the map and the language file stay). Only
   the daemon's names are deleted (`<product>-<locale>.json` with one of the
   locales above, the map, the language file, their drafts), and a trim and
   a write never run at once. A folder with more than 8192 entries (someone
   else's files) takes no new page until a trim can list it whole again
   (looked at again before a new page, at most once a minute; a folder that
   is gone is empty again). A page kept in memory while the folder took
   none is written once it takes pages again (at its next answer from
   memory). A trim deletes a file only when it is still the one it listed
   (same size, and the same time to the whole second, the finest a listing
   gives on every system), under the lock a rename takes, one file at a
   time. A draft keeps the folder it was written in: its rename and its
   removal never open the folder by path again.
   With the switch off only what is in the cache is given (`game.about`:
   else `{}`; `game.media`: else `net.unavailable`), and nothing is asked.
   **The switch is one word** (on or off, and how often it was turned), so
   it is never read halfway through a turn. Every download behind it
   (Steam's text and movie lists, Steam's, Epic's and the stores' pictures,
   trailers, Epic's pages and map) takes the switch's state when it starts,
   and puts what it brought in place (a rename into a cache, a cache entry,
   a trailer's whole entry) only under the lock every turn takes, and only
   when the switch was not turned since: a turn waits for a publication under
   way, and one that came first refuses it (`net.switched_off`, never
   remembered as a failure of the source, and the answer is not given out
   either: the caller answers from the cache). Under the lock only the
   memory and the rename run: drafts are written before, trims after, a
   draft that did not land is removed after, the lock a trim's deletion
   takes (Epic's pages) is taken before the switch's, and a rename that
   must wait for a reader takes the lock for each try alone. One state is
   taken for a whole trailer: each of its requests goes out under that
   state (never under one the switch came to later, off and on again) and
   each piece put where playback sees it checks it, so a turn between two
   pieces stops the download. A streamed body
   is also cut at its next piece after a turn; a buffered answer (the JSON,
   whole-request deadline 10 s) is not cut, only thrown away. A lookup the
   switch was turned under answers from the cache, as when it is off, also
   after a quick off and on. The log names no game, product, URL or text.
8. **Not in the trailers' cache figures.** `cache/epic-media/` (256 MiB at
   most, trimmed by itself) is, like `cache/steam-media/`, a store picture
   cache: `trailers.cache.get` does not count it and `trailers.cache.clear`
   does not empty it (the window says "downloaded trailers" there, and the
   pictures may be on screen).

**Trailer quality** (1.10, feature `trailer_quality`). The quality is
the tallest picture the daemon takes: `"480"`, `"720"` or `"1080"` lines.
It comes from `game.trailer`'s `quality`, else from the `trailers.quality`
setting (default `"720"`, what every version before 1.10 took), so the hero,
the cards and the mosaic's previews follow the setting and the media
viewer's own switch asks for its own. Any other value is `rpc.invalid_params`
(and nothing is fetched); an older daemon ignores the field.

1. **The variant.** The tallest at most the quality's height whose bandwidth
   is at most the quality's ceiling (above) and, on a slow link, at most four
   fifths of the last download's rate. A movie without the variant gives the
   nearest lower one; when none is that low, the lightest. One that would not
   fit the trailer's cap gives way to the next lighter one, as before
   (three tried at most). The cap is 80 MiB for 480 and 720 and 240 MiB for
   1080 (`HIGH_QUALITY_CAP_FACTOR`, 3 times: 1080p is 5.8 Mbit/s, and a
   2 to 3 minute trailer is 85 to 130 MB, over 80 MiB), about 5.5 minutes of
   1080p, under half of the 512 MiB cache.
2. **The cache is per quality.** An entry remembers the quality it was
   asked for (`quality` in `entry.json`; missing in entries before 1.10:
   `"720"`), and a download is told apart by its URL and quality, also across
   games: a complete entry of the same file and quality is found whichever game
   it was downloaded for (a demo or DLC that uses the same trailer is not
   downloaded twice). A movie in
   two qualities is two entries side by side: switching quality in the
   viewer downloads the other while the first plays, and neither replaces
   the other. A newer entry replaces an older one of the same game, movie
   and quality only (and of the same file: its source URL without the query, so
   the store's versions of one movie in other languages, which are other files,
   do not push each other out; a newer download of the same file replaces the
   older); the trim by size and by last play, and sparing only the
   entry that just finished, are as before. (A movie that lacks the quality
   asked for is cached under that quality, as the lower picture it got; asking
   for the lower quality itself downloads once more.)
3. **The answer says what the file is.** `quality` is the height in lines of
   the picture the file really has, as text: the one asked for, a lower one
   (the movie lacks it, the link or the cache's size ruled it out) or Steam's
   lowest, `"360"`. A window shows it as the quality of what plays. Missing
   when the daemon does not know it. It is there with `trailer`, for a file
   that still downloads as well as a whole one.

**Switching quality where the trailer is** (1.12, feature `trailer_switch`).
The media viewer's quality switch, as a video site does it: the trailer
plays on, and the other quality takes over at the same place as soon as it
can play there, not after its whole download (measured 05.12.2026 with Qt
6.12.1's FFmpeg: a growing file is a live stream to the player and cannot be
seeked, so before this a switch waited for the whole file).

1. **`from_ms`.** With a movie's `game.trailer`, the window wants to play
   from that time on (ms). A download under way, or the one it starts,
   fetches the pieces from there first (the video's piece that holds that
   time, and each other track's piece that holds that piece's start), then
   what comes before; the same order as before otherwise (the track that is
   behind in time first). The last `from_ms` asked is the download's; an
   ask without it changes nothing. Once 6 s of both tracks are there from
   that piece (or all the rest), the answer hands out a view that starts
   there: its playlists number their pieces from it
   (`#EXT-X-MEDIA-SEQUENCE`), they list at most 3 pieces for 5 s like any
   view, and a view that reaches the last piece of every track gets its end
   at once (the download may still be fetching what comes before its
   start). `start_ms` in the answer says where the view starts: the
   earliest of its tracks' first pieces. Qt's player counts the position of
   such a file from its own start (measured), so the window adds
   `start_ms`. With `playing`, the newest view of the same start is named;
   when a download has its 8 views, the newest is handed out wherever it
   starts, and `start_ms` says where. A whole trailer is answered as ever
   (the window seeks in it). An older daemon ignores `from_ms` and answers
   views from the start; a window then waits for the whole file.
2. **`release`.** The window follows a download no more (it switched to
   another quality, or left the trailer before it was whole). The answer is
   `{}`; the request starts nothing. The download stops once no ask came for
   2.5 s after the release (`RELEASE_GRACE`; another window, or the
   carousel's preview of the same movie, may follow it and keeps it going
   by asking), at its next piece, and its folder goes like any download
   nobody follows (`media.abandoned`). Before, a download nobody asked
   about stopped after 20 s, and one followed for 2 minutes never: quick
   switches held both download places (two at most) and the next quality
   waited. Not covered: a release that comes before the download has read
   its playlists (a few hundred ms after the first ask) is not remembered,
   and such a download then stops after the usual 20 s.

What the window does with it: `client/README.md`, "Trailers" (the viewer
opens the new file in a second player out of sight, at a place a little
ahead of the trailer, and it takes over when the trailer gets there).

**A movie by id** (1.9, feature `movies`). The About tab plays the
store's movies that `game.about` lists (`m<n>`): `game.trailer {game,
movie: "m<n>", lang?}` answers as for the game's own trailer (`pending`,
then a local file `complete: false` that grows, then `complete: true`; the
window asks again meanwhile, with `playing` once a file plays).

1. **The id, never a URL.** `m` and the store's number by the rules of
   `game.media`'s ids (no sign, no leading zero, a `u32`); anything else, an
   id the game's stored `appdetails` answer does not list, and a game with no
   Steam copy are `rpc.invalid_params`. `lang` picks the stored answer (the
   one `game.about` keeps, asked for as `game.about` does when it is not in
   the cache). The movie's `hls_h264` from there is checked again when read
   (https, Steam's video hosts, `.m3u8`): a movie whose playlist is anywhere
   else was never listed.
2. **The same way as the game's trailer.** The same download, checks and
   caps (one variant, 80 MiB per trailer, 512 MiB in all, two downloads at
   once, the rest `pending` until a place is free), the same cache, views and
   network switch, the same `net.unavailable` for 10 minutes after a failure
   of the source. Downloads are told apart by their URL, so a game's own
   trailer and a movie of it download side by side, and a movie that is the
   game's own trailer is the same entry (no second download). An entry
   remembers the movie it is (`movie` in `entry.json`, missing for the
   game's own trailer and in older entries): a newer entry replaces an
   older one of the same game and movie only, so the movies of one game do
   not push each other out.
3. **Network off.** A movie in the cache plays; any other is
   `net.unavailable` (not `{}` as for the game's own trailer: the user asked
   for this one and the window says why there is nothing), and nothing is
   asked.

The window plays a movie only after the user opened it (the viewer, with
sound) or while the pointer rests on its tile (muted, only while trailers
play by themselves); either stops asking when it leaves, so a download no
one follows stops after 20 s as before.

**Settings** (1.2). The daemon owns the user's settings and keeps them in
its database (`setting` table, one row per key, see `store.md`); the
window reads them at start and writes each change at once. Only the keys
of the allowlist exist (`asobia_rpc::methods::settings::SETTINGS`, one
table in code with each key's type, default and allowed values):

| Key | Values | Default | Who acts on it |
|---|---|---|---|
| `ui.theme` | `"system"`, `"light"`, `"dark"` | `"system"` | the window |
| `ui.color_source` | `"cover"` (the game you look at), `"custom"` (a colour of the user's own) | `"cover"` | the window |
| `ui.color_seed` | `#rrggbb` (the seed of `"custom"`, which the window builds its scheme from) | `#1e50a2` | the window |
| `ui.reduce_motion` | bool | `false` | the window, on top of the system's own setting |
| `ui.language` | `"system"`, `"en"`, `"ru"`, `"zh_CN"`, `"es"`, `"pt_BR"`, `"de"`, `"fr"`, `"ja"`, `"ko"` (Qt locale names; a daemon older than the nine refuses the newer ones, and the window takes the change back) | `"system"` | the window (live, no restart) |
| `library.show_not_installed` | bool | `true` | the window's library |
| `library.hidden_accounts` | store account keys (`GameAccount.key`), at most 64 | `[]` | The window hides a game when every known owner is hidden. The daemon rebuilds the listing and excludes hidden Steam accounts and their hours from imported counts. Epic ownership remains available to the window for filtering. |
| `trailers.play` | bool | `true` | the window |
| `trailers.sound` | bool | `false` | the window (trailers stay silent for now) |
| `trailers.volume` | a whole number from 0 to 100 (`60.0` is stored as `60`) | `100` | the window: the media viewer's trailer volume in percent, the same for every trailer and kept between runs (a daemon older than this key refuses it, and the window goes back to the default, as for any refused change) |
| `trailers.muted` | bool | `false` | the window: the media viewer's trailer sound switched off (the volume stays for when it is on again) |
| `trailers.quality` | `"480"`, `"720"`, `"1080"` (1.10) | `"720"` | the daemon: the tallest trailer picture it takes, for the hero, the cards and the mosaic's previews, and where the media viewer starts; `game.trailer`'s own `quality` wins for that request (the viewer's switch) |
| `trailers.download` | bool | `true` | the daemon: off, `game.trailer` answers only from the cache (a trailer downloaded whole before still plays, found by the URL a fresh store answer names or, once the answer has expired, by the file the request (game, movie, language, quality) was last bound to; anything else is `{}`, and a download under way is never handed out, neither as a partial file nor as `pending`; with a `movie`, anything else is `net.unavailable`) without asking the network, and a download under way stops at its next request (its views get their end); the window stops following downloads, as when a page closes |
| `play.quiet_steam` | bool | `true` | the daemon: while a game runs, Steam's helper processes run in efficiency mode and are put back afterwards (`docs/spec/launch.md`, "Keeping Steam quiet"); off puts them back at once |
| `installs.download` | bool | `true` | the daemon: the network switch of Asobia's own game downloads (D11), apart from `trailers.download`. Off, the engines that go online run nothing online: a running download ends `install.network_off` (retryable) and a new one ends so at its start; the window shows such a job as waiting for the switch and starts it again once the switch is back on and kept. Fails closed like `trailers.download` |

`settings.get` without `keys` answers every key. A value is always
there: the stored one, or the default when nothing (or nothing that
still fits the key) is stored; a value an older version stored under a
name the key no longer has is read as the name it became (`ui.color_source`
`"brand"`, from before the launcher stopped having a brand colour of its
own, reads as `"custom"`, and the seed's default is that old brand colour,
so nobody's window changes colour on the update). `settings.set` checks
the value against its key (`settings.invalid_value` otherwise), stores its
canonical form (account keys sorted, no repeats; a seed lowercase) and
answers it. The daemon stores a
value and acts on it under one lock. Its own switch fails closed: off
takes effect even when it cannot be stored, on only once it is stored,
and at start a stored switch that cannot be read or is not a bool is off
(and reads as off). There is no
`settings.changed` event yet: a second window learns a change at its next
start.

**The trailer cache** (1.2). `trailers.cache.get` sums the files of the
media cache (`media/trailers/` in the data folder) with the names the
daemon gives them; `trailers.cache.clear` deletes those files and then
the folders left empty, nothing else.

- No way out of the cache: `media` and `trailers` are opened one by one
  beneath the data folder and refused when either is a link or junction;
  every folder of the cache is opened by handle relative to the open cache
  folder (refused when it is a link or any other reparse point). A download
  is made the same way: its folder is created relative to the open cache
  folder, and every piece, playlist, view and mark is made new (never over a
  name that is taken, a leftover draft is taken away first), renamed and read
  relative to the entry's open folder, and a complete entry is looked at
  (its files, sizes and playlists) through the same handle that marks it
  played. A piece whose bytes stop inside an MP4 box, or after a `moof`
  before its `mdat` has all come, is refused (`media.cut_short`) and never
  lands in the cache; a cut exactly between a whole fragment and the next
  cannot be told from a whole piece. An entry from an earlier run has every
  piece read through once before it is served (a cut piece whose size
  `entry.json` recorded is not played), and housekeeping counts an entry as
  one that replaces another only when it is whole (a missing piece does not
  push out the older entry that plays). A finished download whose last
  playlist writes keep failing (a window holds the file) is let go ten
  minutes after it closed.
  **Bindings:** `bindings.json` in the cache folder maps (game, movie or own
  trailer, language, quality) to the source URL it was last asked for, so a
  demo that uses another game's trailer, the game's own trailer that is one
  of its movies, and a movie asked in another language each find their file
  offline after the store's answer has expired, and never another one.
  The window opens the path it is given again when it plays it, after the
  daemon's check: the cache is the user's own folder under the user's own
  account, so a program that already runs as the user could swap a file in
  that gap; this is accepted (the threat model of the daemon does not
  include the user's own account). Files are deleted relative to that
  handle (Windows: `NtCreateFile` with
  `FILE_OPEN_REPARSE_POINT`, delete by the file's own handle; Unix:
  `openat` with `O_NOFOLLOW`, `unlinkat`). A folder swapped for a link
  between a look and a delete is refused when it is opened; one swapped
  after it was opened is still the folder that was opened
  (`asobia_platform::plain_dir`).
- What goes: the daemon's files (the names of the cache layout:
  pieces, playlists, views, `entry.json`, `played`, drafts) of complete
  entries `<appid>-v2-<16 hex>` and of downloads an earlier run left
  (no `entry.json`), and folders of the first layout (`<appid>`,
  `<appid>.part-<n>`, `<appid>.old-<n>`) that hold nothing but the first
  layout's file names and no subfolder. Anything else in a folder stays,
  and keeps the folder; folders of another layout or entry version are
  neither counted nor touched.
- What stays, and counts in `left_bytes`: a download of this run and one
  whose views wait for their end (its views are being written), an app
  whose download runs (the clear holds the downloads' lock and the cache's
  housekeeping lock, so none starts meanwhile and housekeeping and clears
  run one after the other), an entry handed out to a window within the
  last 10 minutes (the `played` mark every answer sets, the rule
  housekeeping keeps too), and a file another program holds open without
  allowing deletes.
- Housekeeping (the cap, stale downloads, the first layout's leftovers)
  deletes the same way, by handle and with the same rules. When `media` or
  `trailers` is a link or junction, nothing is downloaded, answered (no
  trailer), trimmed or cleared there, and the log says so
  (`media.root_link`, `plain_dir.link`).
- A cleared trailer is downloaded again when it is next wanted.

**Installing** (1.1). `game.install` opens the store's own download of a
game that is not installed. For Steam the daemon opens
`steam://install/<appid>` with the system's handler of `steam:` links
(`asobia_platform::opener`): Steam starts if it does not run and shows its
install dialog; Asobia writes nothing. Only a strict app id (digits, no
leading zero) of a Steam copy the daemon knows becomes a link, and the
opener refuses any other scheme. The window calls it only when the user
presses Download; tests use a fake opener and never start Steam.

**No Download** (1.15). `GameSummary.install_block` is set for a game that
is not installed when Download cannot be offered; the window then shows its
button off, says why in a line under it, and never calls `game.install` (a
press elsewhere, on the card or with a key, shows the same line). Today
only Epic games get one:

| Value | When | The window's line (English source; `game.install_*`) |
|---|---|---|
| `later` | an Epic game that is owned and not installed (the new launcher's owned list, `provider-epic.md`), also one whose card stays for its saves with no copy left, and one not installed while Epic is not served this run: Asobia cannot download Epic games yet | "I can't download Epic games yet. I'm learning, it's coming soon." |
| `folder_missing` | an Epic copy whose folder cannot be reached (`unavailable`: a drive that is not plugged in, or a folder moved or deleted; the provider cannot tell which): never a fresh download of a game whose files may be on a drive that is not plugged in | "I can't find this game's folder. If it's on another drive, plug it in." |
| `unfinished` | an Epic copy that is not whole (`incomplete`) | "This game didn't finish downloading. I can't finish it myself yet." |
| `sign_in` | (1.17) an Epic game that is not installed while legendary (the engine of Epic games, `legendary.md`) waits for a signed-in Epic account: Download comes once one is signed in (settings, "Epic accounts") | "Sign in to Epic in the settings, and I'll download this game." |
| `store_missing` | an Epic copy whose files the store said were there (installed, incomplete or unavailable) while Epic is not served this run (its launcher's data gone, or Epic turned off): it can neither start nor be downloaded from here now | "I can't find Epic on this computer right now, so I can't start this game." |
| `start_later` | (1.17) **with `installed: true`**: an install engine of Asobia downloaded the game (legendary) and still has it, but Asobia cannot start it yet (the launch through legendary is not built; the store's own files do not list it). The window keeps Play off, says why under it, and Play pressed anywhere tells the same; `game.launch` would be `launch.not_launchable` | "I downloaded this game, but I can't start it myself yet. That's coming soon." |
| (another value) | a reason of a newer daemon | "I can't download this game from here yet." |

A daemon before 1.15 never sends it: the window keeps Download, and such a
daemon answers `library.not_installable` for an Epic game as before.

**Asobia's own downloads** (1.16, feature `installs`; the rules in
`install.md`). Every store but Steam is downloaded by Asobia itself, through
an install engine (later legendary, then Asobia's own), never through the
store's own launcher (the author, 11.12.2026). A game of such a store that is
not installed (its copy `not_installed`) gets no `install_block` once the
daemon has an engine for its store; `game.install` then answers `{job}`, and
the job's progress comes as `install.changed`. Steam stays as above: its
games are Steam's to download (its DRM needs its client), and the answer is
`{}`. `folder_missing` and `unfinished` keep their block (never a fresh
download over files that may be there). (1.17) The engine of Epic games is
legendary, run as a program of its own (`legendary.md`): a real daemon on
Windows x64 sends `sign_in` for Epic games until an Epic account is signed
in, then nothing (Download). A daemon with Epic off keeps `later`.

**Epic accounts** (1.17, feature `epic_accounts`; the rules in
`legendary.md`). In 1.17 Asobia signed Epic accounts in through legendary's
own sign-in window. From 1.18 (feature `epic_sign_in_ways`) Asobia gets the
sign-in code itself, one of two ways, and hands it to legendary
(`auth --code`): `window` (the default), Asobia's own sign-in window
(`asobia-signin`, one window for any store whose program signs in with a code
from a web page) shows Epic's page and catches the code; `browser`, the
window opens `browser_url` in the system browser and the player pastes the
code Epic shows (or the whole page) with `epic.sign_in_code`. The code passes
through the daemon's memory only: never a log, a file, the window's state or
an error. Tokens never pass through Asobia or the window. Every account is
signed in at once (one legendary folder each).

- `epic.accounts` gives the state: legendary (`tool`: its state, version,
  licence, source and size, for the question before its download and for
  "About"), the accounts (Asobia's key, the display name, signed in or not,
  games owned, games Asobia installed through it) and the last sign-in.
  An account's optional `library_key` is its installation-local `GameAccount.key`
  for `library.hidden_accounts`. The separate `account` still identifies the
  profile for sign-in and sign-out. Older daemons omit `library_key` and the
  window omits the switch. An Epic game with no known owner is hidden only
  when the list of Epic profiles is nonempty and every profile is hidden.
  Switching a profile off leaves its sign-in, downloads and files alone.
- `epic.sign_in {get_tool?, account?}` answers at once (`{}`) and runs on a
  thread. legendary that is not downloaded is `epic.tool_missing` unless
  `get_tool` says the user agreed: the window first shows legendary's name,
  version, licence (`GPL-3.0-or-later`), the link to the source of exactly that
  version and that Epic will see it as its own launcher. The steps come as
  `epic.changed`: `downloading` (with `done_bytes`), `waiting` (the sign-in
  window is open; 1.18: Asobia's) or (1.18, `way: "browser"`) `waiting_code`
  (with `browser_url`: the window opens it when the player presses its
  button, then sends the pasted text with `epic.sign_in_code`; `epic.code_bad`
  keeps the sign-in waiting), `reading`, then `done` (`account`, `already` when that
  account was there), `failed` (`error`: `epic.sign_in_failed`,
  `epic.unreachable`, `epic.tool_bad`, `epic.tool_download_failed`,
  `epic.tool_missing` (legendary went or cannot be read: the window asks
  again), `epic.network_off` (also when the switch turns off on the way),
  `epic.unsupported`, `epic.too_many`, `epic.account_busy`,
  `epic.other_account`, `epic.already_signed_in`, (1.18)
  `epic.window_unavailable`: the window offers the browser way) or
  `cancelled` (`epic.sign_in_cancel`, or the user closed the sign-in window).
  To switch ways the window cancels and starts the other one. After `done` the library changes
  (`library.changed`): Epic games get Download.
- A new sign-in of an account that is listed already: signed in, `done` with
  `already` and nothing changes; signed out (it kept its games), the new
  sign-in moves to that row (`already`). A sign-in again (`account`) is only for
  a row that is signed out (`epic.already_signed_in` at once otherwise); as
  another Epic account than the row's it is `epic.other_account` (the row's
  account: its name, or under another name one that owns every game the row
  installed; a name that cannot be read is `epic.sign_in_failed`, never kept).
- `epic.sign_out {account}`: legendary forgets the account's tokens. An
  account with games Asobia installed through it stays listed, signed out
  (`epic.sign_in {account}` signs it in again), and so does one whose list of
  installed games cannot be read, and every account while a download of an
  Epic game is on its way (paused, held or queued: what legendary needs to go
  on may be in the account's folder); any other goes.
- A run of the engine that changes an account (legendary finds its sign-in
  expired and drops it, a game comes or goes) sends `epic.changed`; when its
  sign-in went, the library changes too (Epic games say `sign_in` again).
- Nothing about an account goes to the daemon's log: only legendary's command
  names, exit codes and times.

- `installs.list` gives the queue: the active jobs and the last few that
  ended (at most 8), in the order they came, with the `state_seq` it was taken
  at. `install.changed` carries the whole job each time.
- `game.update`, `game.repair` and `game.uninstall` go only to the engine that
  installed the game (`GameSummary.installed_by`); a game its store's own
  launcher installed is `install.not_ours`.
- `game.uninstall` takes a copy of the saves first, by the rules of a launch's
  copy before (`pre_snapshot`): the job's `stage` is `saves`, then `work`. A copy
  that fails ends the job failed with its error, and the files stay. The window
  asks the user before it calls it.
- One job runs per disk; the others are `queued`. While any game runs, every
  job is `held` and goes on by itself once no game runs (principle 5). A job the
  user paused (`installs.pause`) stays `paused` until `installs.resume`.
- `game.launch` of a game with an update, a repair or an uninstall on its way
  (in any state: its files may be half done) is `install.game_busy`; of a game
  such a job left unfinished (cancelled, failed), `install.files_unfinished`
  until an update, a repair, an install or an uninstall of it finishes (1.17:
  each `InstallJob` says so in `files_unfinished`, the window's only source
  for "check the files"); any
  other launch holds every job at once. A job that changes a game's files holds
  the game's launch lock while its engine runs, and starts only while no
  program runs from the game's folder (for a game an engine installed, the
  folder the engine keeps).
- `game.install` of a game an engine of Asobia installed and still has is
  `library.not_installable`: never a second download over it.
- Once an uninstall's files began to go (`files_going`), it is neither paused
  nor cancelled (`install.files_going`) nor held for a game, also after a
  restart; a restart goes on deleting, without a new copy of the saves, and a
  daemon that stops waits for it as long as it may.
- Jobs of the last run whose engine is not there this run fail at the start.
- A job that ran when the daemon stopped goes on at its next start, from the
  bytes it had; a paused one stays paused. Cancelling keeps what was downloaded
  for the next try (the engine's own files).
- The window's words for each state and error are in `install.md`, "The
  window".

**Covers.** `GameSummary.cover` is the absolute local path of a picture
for the card (portrait, 2:3): one the store already keeps on disk (Steam's
`appcache/librarycache/<appid>/library_600x900.jpg`), later one of the
daemon's media cache. The daemon prefers the default language and the
normal size. The window shows only an absolute local path, never a URL
(it fetches nothing from the network for a cover, and no `file:` URL can
name a network share in disguise), never a network share, a device path or
a Windows device name (`CON`); anything else, or a picture that does not
load, is no cover, and the window draws one from the title. The daemon
sends a path only after the provider host passed it as a plain file just
then (`LocalHost::stat`: a local drive, no link, junction or other reparse
point on the way); the Steam provider takes picture folders only when they
are real folders, never links (red team H2). Like
`trailer`, this field carries a path on purpose: the window needs it to
load the picture. It never goes into a log or an error.

`GameSummary.header` (1.13) is the store's wide picture (Steam's
`header.jpg`, 460 x 215) under the same rules. The window needs it for
games without a real portrait: for many older games Steam's "portrait" is
this very picture over its own blur, which the window tells by comparing
the two. It draws such a game, and any game without a cover, a card of its
own: the wide picture, the program's icon or the title inside one of ten
patterns (`client/src/card_art/`). Which pattern and colours a game got
the first time is kept in `card-looks.json` in the data folder and never
changes. The file is the window's own; the daemon does not read it.

**The game page's pictures** (1.3, feature `details`). `game.get` is
asked when a game's page opens. `GameDetails.hero` is the wide art the
page lays across its top (Steam's `library_hero.jpg`, 1920 x 620), and
`GameDetails.logo` the game's logo with a transparent background, set over
that art (Steam's `logo.png`). Both follow the rules of covers to the
letter: the absolute local path of a picture the store keeps on disk, the
default language and the normal size first, sent only after the provider
host passed it as a plain file just then; the window turns it into a
`file:` URL with the checks it makes for covers, and anything else, or a
picture that does not load, is none. Without a hero the window draws the
header from the cover or the game's colour; without a logo it writes the
title. A daemon before 1.3 leaves both out (and the real daemon did not
answer `game.get` at all before 1.3), so the window asks only a daemon of
minor 3 or more that names the feature. `snapshot_count` and
`last_snapshot` come from the store's index of the vault; `state` is what
the daemon's launch of the game does now (1.4, see "Launching"), `idle`
before 1.4. Like `cover`, these fields
carry paths on purpose and never go into a log or an error.

**Where the logo stands** (1.14). `GameDetails.logo_position` is where the
store sets the game's logo on its wide art (Steam's `logo_position` from
appinfo, `providers.md` "Store art"), sent only with a logo of that store
(the daemon has it for Steam games; the last Steam scan's, held in memory,
so a page opened before the first scan of a run has none). The window
does not use it since 13.12.2026: its logo always stands in the column at
the bottom left, above Play (Steam's Play is on a bar under the art, the
window's is on the art; a logo in the middle came apart from it). The
field stays for other windows and for later. It reads leniently: a
percent with a fraction is rounded, one that is no number is not said,
and a place that does not read at all is none; it never fails the whole
`game.get`. A daemon before 1.14 leaves the field out.

**Launching** (1.4, feature `launch`). `game.launch` starts a game through the
launch pipeline (`docs/spec/launch.md`: a copy of the saves before, follow the game,
count play time, a copy after) and answers a job at once; the launch runs on its own
thread of the daemon, at most one per game. Before the job starts the daemon refuses
what it can tell at once: a game it does not list (`library.unknown_game`), one it
follows a launch of already (`launch.already_running`), one with no installed copy of a
store it launches (`launch.not_launchable`; the copy and its store come from the
library, the store's provider is looked up by the copy's provider id), one whose saves
nobody knows (`launch.unknown_save_paths`, unless `pre_snapshot` is `"skip"`), and one
whose launch lock another Asobia program holds (`launch.busy`: a restore or a launch from
the command line; the lock file is the one the command line takes,
`locks/launch-<game>.lock` in the data folder). The daemon takes that lock before it
answers and hands it to the launch, so nothing else starts between the answer and the
job. A `pre_snapshot` this daemon does not know is `rpc.invalid_params`, never read as a
weaker demand.

Where the saves are: the game's save rules in the database (`save_config`), else the
command line's games file (`games.json`) in the data folder. Folder placeholders are the
computer's known folders plus the copy's own `<root>` and `<base>` (the store's folder
and the game's). The vault is `vault` in the data folder, or `ASOBIA_VAULT` as for the
command line. No Steam game has save rules yet (they come from Steam's cloud data and
the ludusavi manifest, a later step), so a Steam launch with the default
`pre_snapshot` answers `launch.unknown_save_paths`; the window then asks "launch without
a copy?" and calls again with `"skip"`. A game the user said has no saves
(`game.set_no_saves`) launches the same way without being asked: the daemon treats it
as if nobody knew where its saves were, whatever its rules say, and its launch takes no
copy (see "Hiding and removing games").

The job reports through `job.progress` (`operation: "game.launch"`): `running` when it
starts, then one final event. `done` carries `LaunchResult`; `failed` the pipeline's
error (3001 to 3014 and 3018, the numbers and keys of `asobia_core::launch::LaunchError`;
a provider's "not launchable" and "store not found" as 3015 and 3016; an incomplete copy
with `params.missing` and `params.too_many`; 1.6: a refusal of the store's client as 3018
with `params.reason`, and `params.client_started` with 3011); `cancelled` after
`jobs.cancel`. The game's
state goes with `game.state`: `launching` (checks, the copy before, the store starting
the game, a launcher stub handing over), `running` (also while the game is briefly gone
within the grace period), `exiting` (the game exited; waiting for the files, the copy
after) and `idle` at the end, with the game's play time and last play
(`playtime_s`, `last_played`) and without a session. From 1.6 every state of a launch
(`launching`, `running`, `exiting`) carries `copy`: `false` when the launch takes no
copy of the saves at all (nobody knows where they are and the user said to launch
without one, the user said the game has no saves, or it is played only with others). The window then never says it is copying or has copied: `exiting` is only
the end of the launch (with no save rules the daemon does not wait for files either). A
daemon before 1.6 sends no `copy`; the window then words `exiting` as before.
`game.get` and `library.list` say the same `state`. `jobs.cancel` stops following the game and never ends it: the session
is closed with the time so far, and no copy is taken after it (the game may still run).

```ts
type LaunchResult = {
  session: string,             // the play session (a UUID)
  played_s: u64,               // this session, sleep left out
  playtime_s: u64,             // the game's play time now, as the library shows it
  game_may_still_run: bool,    // the pipeline cannot be sure the game is gone
  after_complete?: bool,       // the copy after the game: missing when none was taken
}
```

While a launch is followed the daemon does not stop for lack of clients: the window
may close while the game runs. A stop asked for meanwhile (tests) cancels the launches
(the games go on) and waits up to 3 s for them to close their sessions.
**Adding games** (1.5, feature `add_games`). The window lets the user add a
game of their own: a program (`.exe`), or a shortcut to one (`.lnk`),
dropped on the window or picked with its Add button (the system's file
dialog, opened by the window itself). It first asks `library.inspect` with
the path the user gave (an absolute local path; the daemon never logs or
echoes it). The daemon reads the file under its host's rules (local drives
only, no link or junction on the way; nothing is started, no link is
followed by the shell): a shortcut by its own parser (MS-SHLLINK: the
local target path, the environment block's target, or the relative path),
a program's resources for the product name or description and the icon
(`asobia-platform`'s `game_file`). It answers `program` with a title to
suggest (the version info's product name or description unless it names
an engine, a launcher or a helper such as an anti-cheat's bootstrapper,
else the first folder up with a name of its own, else the program's
name), the program's file name, the icon (a PNG it keeps in its data
folder, `icons/<hash>.png`, under the rules of covers) and its colour; or
`steam` for a Steam link (`.url` with `steam://rungameid/<id>`, or a
shortcut that starts `steam.exe -applaunch <id>`): Steam's games come
from Steam. `in_library` names the game the file already is: the same
program with the same arguments, the Steam game of a link, or the Steam
game whose installed folder holds the program. Anything else is refused
with an `add.*` error the window words (`params.ext` for an unsupported
file's extension when it is a short plain one). `library.add` reads the
file again, adds the program to the data folder's games file (the command
line's `games.json`, `docs/cli.md`; a `local-<title>` key, the shortcut's
arguments unless `args` is given, its working folder), scans the games
added by hand into the store and answers the game as `library.list` lists
it from then on: provider `manual`, `icon` and `seed_color` from the
program's icon. Like `cover`, `icon` carries a path on purpose and never
goes into a log or an error.

**Hiding and removing games** (1.6, feature `game_actions`). The window's
card menu asks for three things:

- `game.set_hidden` hides a game (`hidden: true`) or brings it back
  (`false`). A hidden game is out of every listing that does not ask for
  it; the library keeps it, with all its data, so bringing it back is only
  the same call again. A listing that passes `include_hidden: true` gets
  the hidden games too, each `GameSummary` with `hidden: true`: the
  window's "show hidden" filter shows them, so the user can find and bring
  back a game they hid. Hiding or bringing back changes the library, so a
  cursor of a listing that spans it expires.
- `game.remove` removes a game added by hand (provider `manual`): its entry
  goes from the data folder's games file, and the library stops listing
  it. The game row is marked hidden as well, so a game whose copies of the
  saves are still in the vault (which keep it in the library) leaves the
  list too. The copies themselves stay: the vault and the Saves page keep
  them, and the game can be added again (a new entry, so a new key). The
  daemon refuses a game of a store with `library.not_manual`: Steam's games
  come from Steam. A game that is not in the games file any more (the file
  changed under the daemon) is still removed as far as the library shows.
- `game.set_no_saves` is the user's word that a game keeps no saves
  (`no_saves: true`), or takes that word back (`false`). The daemon keeps
  the choice in its database, with the game's row: it is a fact about the
  game's saves, not about how it starts, and it must hold for games the
  games file never names (Steam's). While it stands, the game's
  `protection` is `off` in the library, and a launch takes no copy of the
  saves at all and asks nothing (as for a game played only with others,
  see "Launching"): the state events of its launches say `copy: false`.
  Taken back, the game returns to the daemon's own judgement, and the next
  listing says so.

**The library follows Steam** (1.11, feature `live_library`). While the
daemon runs, a game installed, uninstalled or moved in Steam, a changed list
of library folders and an account that signs in show up without a restart:

1. **What is watched, and how.** The daemon asks the Steam provider for a
   change stamp (`LibraryProvider::change_stamp`, `docs/spec/providers.md`,
   "Noticing changes") every 5 s: one number from listings and `stat`s of the
   few files a scan reads, no file contents. The same number as last time
   means nothing is read or scanned. A poll rather than the system's folder
   watch, because the folders are not known in advance (Steam's library
   folders come from `libraryfolders.vdf` and drives come and go), a watch
   needs unsafe OS code of its own, and the poll goes through the host that
   already refuses links.
2. **When it scans.** A stamp that differs from the one the library was last
   scanned at must hold, unchanged, for 10 s (Steam writes files in bursts:
   an install rewrites its manifest again and again), and a scan starts at
   least 30 s after the last one. A change that never holds (a long download)
   is scanned anyway after 120 s, then at most every 30 s. The stamp is taken
   before a scan, so a change during it starts the next wait.
3. **While a game runs** (any launch of the daemon is live, from the first
   copy to the last) nothing is looked at; the daemon asks every 20 s whether
   it still is. The first look after it, if Steam changed meanwhile, scans after
   the usual 10 s wait: one catch-up. A game started outside Asobia is not known
   to the daemon and does not pause the watch (its cost is one poll per 5 s).
   Nothing is watched before the first scan is in.
4. **What a scan does.** The Steam scan and the library's rebuild of the
   start-up. When the games the window gets differ from before, the library
   version moves (open cursors expire as above) and the daemon sends
   `library.changed` once. A scan that changes nothing the window shows (a new
   account without games, a file touched) sends nothing.
5. **Not covered.** A change that keeps a file's size and its change time (to
   the second) is not seen until the next one. The games added by hand are not
   scanned again (the games file is read at start and when a game is added). A
   Steam folder that appears while the daemon runs is found (the stamp of
   "no Steam" differs).

**Paging.** `library.list` answers one page of at most 2000 games.
`limit` asks for fewer: 1 to 2000; more is cut to 2000, and 0 is
`rpc.invalid_params`. `next_cursor` is opaque (the daemon's cursor carries a library version
that starts at a random number every run, so a cursor of an earlier run is
expired, not taken for one of this run): the client passes it back as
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
daemon scans again before restoring; if the files no longer match the plan,
or a folder the game's rules start from is now another one (`<base>` after
the game moved, `<root>`; compared by path and, where the system gives it,
by the folder's identity), it refuses with `saves.plan_changed` and the
window plans again. Whether the game runs is asked of the game's folder as
the daemon resolves it at that moment, not as the last scan stored it. Undo puts
back the `pre_restore` snapshot of the last restore of the game that really
ran (the rules of `docs/cli.md`, "undo"); the window shows its own
confirmation first.

**Steam Cloud's folder** (1.6, decision D27). For a Steam game the daemon
also puts back the files of the game's Steam Cloud folder
(`<root>/userdata/<account>/<appid>/remote`), but only while Steam is
closed: it looks, read-only, before the plan and again right before the
restore, and never closes Steam itself. While Steam runs, the plan lists
those files as `saves.waiting_for_steam` instead of in `changes`, the
restore puts back everything else, and its result says how many waited
(`waiting_for_steam`). The window then asks the user to close Steam and
offers to put the same copy back again; that second restore changes only
the cloud files. Whether Steam runs is part of the plan, so a plan made
while Steam ran and restored after it closed (or the other way round) is
refused with `saves.plan_changed`. Rules in `docs/spec/restore.md`, "Steam
Cloud's folder (D27)", with the risk: Steam Cloud may then ask which
version is newer.

## Events of protocol v1

| Event | Payload |
|---|---|
| `job.progress` | `JobProgress` |
| `library.changed` (1.11, feature `live_library`) | `{}` (only `seq`): the library's games changed without a request, list again |
| `install.changed` (1.16, feature `installs`) | `InstallJob`: a job of Asobia's downloads changed (state, stage, progress at most 4 times a second) |
| `epic.changed` (1.17, feature `epic_accounts`) | `EpicState`: Epic's accounts or the sign-in changed |
| `game.state` | `{game: GameId, state: PlayState, session?: string, since: Time, playtime_s?: u64, last_played?: Time, copy?: bool}` (1.4: `playtime_s` and `last_played` with `idle` after a session; 1.6: `copy` with the states of a launch, see "Launching") |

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
                               //   saves.restore, saves.undo: {undo: SnapshotId,
                               //     waiting_for_steam: u64, partial?: bool}
                               //     waiting_for_steam counts files waiting for Steam to close.
                               //     partial means other files were skipped or the source
                               //     copy was incomplete. Older daemons omit it.
                               //   game.launch: LaunchResult (1.4)
  error?: Error,               // only with "failed": the error object above
}
type InstallJob = {             // 1.16
  job: JobId, game: GameId,
  verb: "install" | "update" | "repair" | "uninstall",
  state: "queued" | "running" | "paused" | "held" | "done" | "failed" | "cancelled",
  stage?: "saves" | "work",    // while it runs: the copy of the saves before an uninstall, then the engine
  done_bytes: u64, total_bytes?: u64,
  rate_bps?: u64, eta_s?: u64, // measured while it runs
  error?: Error,               // only with "failed"
  files_going?: true,          // an uninstall whose files already go: no pause, no cancel
  start_later?: true,          // 1.17: a finished install of a game Asobia cannot start yet (no "have fun")
  files_unfinished?: true,     // 1.17: the game's files may be half done now (install.files_unfinished); a cancelled update or check says "check the files" only with this
}
type EpicState = {              // 1.17
  tool: {state: "unsupported" | "missing" | "downloading" | "ready" | "bad",
         program: "legendary", version: string, license: string, source: string,
         size_bytes: u64},
  accounts: {account: string,  // Asobia's own key, never Epic's id
             name?: string,    // personal: shown, kept nowhere else
             signed_in: bool, games?: u32, installed: u32}[],
  sign_in?: {state: "downloading" | "waiting" | "waiting_code" | "reading" | "done" | "failed" | "cancelled",
             account?: string, already?: true, error?: Error, done_bytes?: u64,
             browser_url?: string},  // 1.18: waiting_code and browser_url (the browser way)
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

- Accounts: a store count once imported stays in the database, so an
  account whose `localconfig.vdf` no longer names an app is still listed
  for that game while the game stays in the library. Owned games never
  played on this computer are not listed (the full license list is a later
  step; `licensecache` is encrypted).
- Download: Steam's install dialog is opened by the daemon, a background
  process; whether Windows lets that dialog come to the front was not
  checked (tests never start Steam).
- Online trailers: a download is not resumed after a restart of the
  daemon (the folder is never served and goes after 5 minutes; the next
  ask downloads anew). A window that opens a view after its 5 s hold
  starts three pieces before the end of what is there (FFmpeg's
  `live_start_index`; Qt cannot set it). When the download falls more
  than about 150 s behind the player, FFmpeg gives up and the window
  opens the view again, which then starts three pieces before the end of
  what is there (not checked by running). The rewrite of a playlist the
  window holds open is retried, not forced: with a very slow disk a view
  can lag a piece behind.
- The network module connects directly, always: it reads no proxy
  variables (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`), because ureq
  honoured them only in part (a SOCKS proxy it cannot speak was skipped,
  and the request went out directly; red team M1). A system-wide VPN is
  the way to hide the address. A proxy setting of Asobia's own, which
  refuses to connect when the proxy is not reachable, comes with the
  network wizard (D11).
- Frame size: a page of 2000 games with 16 accounts each, every name 64
  characters of four UTF-8 bytes, is about 2000 x 16 x (256 + 150) bytes,
  some 13 MB, under the 16 MiB frame limit but not by much. Real libraries
  are far from it (a few accounts per game, short names); a smaller page
  would be the fix.
- The daemon (`crates/asobia-daemon`) answers `library.list`,
  `game.install`, `game.trailer`, `settings.*`, `trailers.cache.*`,
  (1.3) `game.get`, (1.4) `game.launch` and `jobs.cancel`, (1.5)
  `library.inspect` and `library.add`, and (1.6) `saves.overview`,
  `saves.list`, `saves.locations`, `saves.pin`, `saves.restore.plan`,
  `saves.restore`, `saves.undo` and `saves.snapshot`,
  `library.identify`, and the `game_actions` methods `game.set_hidden`,
  `game.remove` and `game.set_no_saves`, and (1.7) `game.sessions`,
  `game.about` and `game.open_folder`, and (1.8) `game.media`, and (1.9)
  `game.trailer`'s `movie` and `game.media`'s `retry`, and (1.10)
  `game.trailer`'s `quality`, and (1.11) the `library.changed` event, and (1.12)
  `game.trailer`'s `from_ms` and `release`, and (1.14) `game.get`'s `logo_position`
  so far; its hello names the features
  `install`, `trailers`, `settings`, `trailer_cache`, `details`, `launch`,
  `add_games`, `saves`, `identify`, `game_actions`, `history`, `about`, `open_folder`, `media`, `movies`, `trailer_quality`, `live_library` and `trailer_switch`. A window calls the 1.1 methods only when the daemon's
  minor is 1 or more and it names the feature, the 1.2 ones only from
  minor 2, the 1.3 ones only from minor 3, the 1.4 ones only from minor 4,
  the 1.5 ones only from minor 5, the 1.6 ones only from minor 6, the 1.7
  ones only from minor 7, the 1.8 ones only from minor 8, the 1.9 ones
  only from minor 9, the 1.10 ones only from minor 10, the 1.11 ones only
  from minor 11, the 1.12 ones only from minor 12.
  `saves.snapshot` too (1.6). The in-process fake daemon of the window
  answers `library.list`, `game.get`, `game.launch`, `jobs.cancel`,
  `library.inspect`, `library.add`, `library.identify`, the 1.6
  `saves.*` methods, the `game_actions` methods and the 1.7 `game.sessions`,
  `game.about` and `game.open_folder` with made-up data (the last one records
  its calls and opens nothing), and the 1.8 `game.media` (made-up screenshots
  for one game, pictures it draws itself, and an error for another), and the
  1.9 movies (one of Lantern Tide's plays the smoke test's growing stream,
  the other is `net.unavailable`).
- Guessing a game added by hand (1.6, `library.identify`, a prototype,
  `crates/asobia-daemon/src/identify.rs`): the ludusavi manifest by the
  names of the program's folders (its install folder) and by the title,
  loosely (letter case, marks and punctuation do not count); only when it
  knows nothing, the Steam store's public search
  (`https://store.steampowered.com/api/storesearch/?term=<title>&l=english&cc=US`,
  no key, at most 256 KiB, 3 at once then one every 2 s), and only an
  answer whose name matches loosely. The store is asked with the title
  alone, never with a folder name or a title equal to the user's profile
  folder name. Nothing is applied by `library.identify` itself.
  PCGamingWiki's own API is not asked. The window asks "Is it
  X?" (the best candidate, up to two others, Yes / No) and sends the
  candidate said yes to as `library.add`'s `guess`; nothing of a guess is
  taken without it. The daemon keeps its `steam_app` and, for a manifest
  guess, its title as the manifest's name (`steam_app`, `known_as` in the
  games file; the game's external ids `steam` and `ludusavi`). The game
  then takes the cover, wide art and logo that Steam's library already
  keeps for that app (the Steam game's copies in the database; nothing is
  downloaded, so an app Steam's library does not have gives no pictures),
  and the manifest's rules for it that need no store (by app id, else by
  name; never Steam Cloud's). A description is not taken: the protocol has
  no field for one yet. A store-only guess with no app id is refused.
- Restores (1.6): once the first scan is in, the daemon settles every
  game's unfinished restore (`Vault::recover_restores_of`, with each
  game's placeholders, under its launch lock), and every saves call of a
  game settles its own first. One that cannot be settled (a journal that
  does not match, a game that runs) stays, and the game is refused
  (`saves.game_busy`) until `asobia vault recover` or `abandon` settles
  it. `saves.list` reads the vault itself (the database's snapshot rows
  are not filled by launches); `state_seq` is always 0. A game the
  library no longer shows but whose copies are in the vault is answered
  by `saves.list`, `saves.locations`, `saves.pin`, the restore methods and
  `saves.snapshot`; putting one back needs its rules as for any game (the
  user's, or the guessed layers by the external ids the database still
  has), otherwise `saves.unknown_paths`. The rules recorded in a copy are
  not used when nothing else knows them. A call that finds the vault held
  by another call of the daemon waits up to 3 s for it.
- Adding games: the games file is read when the daemon starts and after
  its own `library.add`; a game the command line adds meanwhile shows
  after the next start. Games are not removed or renamed from the window
  yet. A shortcut whose target is only a shell item list or an installer's
  "advertised" component is refused (`add.broken_shortcut`); so is a file
  on a OneDrive-synced folder, whose files are reparse points the host
  never opens (`add.not_local`). Old ANSI shortcuts are read in the
  system's code page on Windows only.
- The daemon picks no `seed_color` from a cover yet; the window takes the
  colour from the cover picture itself meanwhile (`client/src/cover_seed.rs`).
  The game page's colours come from the cover too, not from the hero art.
- Launching: a Steam game without rules of the user's gets the guessed
  rules of `save-paths.md` (Steam Cloud and the ludusavi manifest); a game
  neither knows still asks "launch without a copy?". The Steam Cloud setup
  comes with the daemon's first scan (a launch waits up to 5 s for it).
  The daemon closes no open session a dead launch left of another game at
  start (the next launch of that game does), and it does not notice
  launches outside Asobia. A real Steam launch
  was never run by a test (on purpose: tests start no store client).
- Subscriptions to event topics, `core.shutdown`, `ui.requestShow` and the
  rest of the method catalogue of the architecture plan.
- A JSON schema of the types for plugin authors in other languages.
- The other direction, the daemon calling a plugin process over stdio, is
  its own protocol on the same framing and messages: `docs/spec/plugins.md`
  (codes 5001 to 5005 are there). In v1 the daemon never sends requests to
  a client, so a client never answers any.
