# Processes: when a game runs and when it has exited

How Asobia tells that a game is running and that it has exited. The core
needs this to take the save snapshot before a launch and after the exit,
to count play time, and for the guard that notices games started outside
Asobia (a Steam shortcut) and snapshots their saves after they exit.

Code: `crates/asobia-platform`, module `processes`. All OS calls live
there. The types may move to `asobia-api` once the core uses them.

## The pieces

| Piece | What it answers | How |
|---|---|---|
| `ProcessPoller` | Which processes run now: pid, parent pid, exe name, image path, start time | Windows: bare pid list each poll, Toolhelp list when it changed, `OpenProcess` with the least access for new pids only. Linux: `/proc` |
| `InstallDirMatcher` | Which of them belong to a game, by install folder | Lexical match of the image path, part by part |
| `TrackedTree` | Whether a process we started, or anything it started, still runs | Windows: Job Object. Linux: process group |
| `ExitDetector` | Running, exiting or exited | A grace period over the poll answers |

## Words

- **Running.** At least one matching process exists. "Matching" means:
  for a game we started, any process of its `TrackedTree`; for a game
  started by someone else, any process whose image lies inside one of the
  game's install folders (`InstallDirMatcher`).
- **Exited.** No matching process for the whole grace period. The default
  is 4 s (`ExitDetector::DEFAULT_GRACE`); the core may choose 3 to 5 s.
  Exited is final for the session: a later sighting starts a new session.
- **Not seen yet.** No matching process has appeared yet. This is not an
  exit. The core decides how long to wait (a store client may show an
  update or a dialog first).
- A process is named by **pid and start time** together. A pid alone can
  be reused by the OS.
- **A failed poll is not an absence.** When listing processes or asking
  the job fails, the core skips that poll instead of feeding "nothing
  runs" to the `ExitDetector`. Otherwise one failed call would end the
  session and trigger the "after" snapshot while the game still writes.

## Rules of the folder match

- The image path is compared as the OS reports it. Links are never
  followed, not on the image and not on the folder.
- The comparison is part by part: `C:\Fallout` does not match
  `C:\Fallout 2\Fallout2.exe`, and the folder itself is not a program in
  it.
- Windows: letters compare without case (letter by letter, like NTFS),
  `\` and `/` both separate, `\\?\` prefixes are ignored. Linux: exact
  bytes, only `/` separates.
- A folder that is not absolute, or is the root of a drive, matches
  nothing.
- Exe names on the caller's exclude list never count (crash reporters,
  redistributable installers). The list belongs to the core.

## Limits and what the core should do

### Processes whose image path cannot be read

The OS refuses to tell the image path (and the start time) of processes of
other users, of the system and of elevated processes. On the measured PC
this was about a third of all processes, almost all of them services (see
spike S6). Their exe name is still known.

- A game running elevated (the user set "run as administrator", or an
  anti-cheat demands it) shows up only by exe name.
- `InstallDirMatcher::or_by_name_when_hidden` takes the exe names found in
  the install folder. Such a process matches with `MatchedBy::ExeNameOnly`.
- The core should treat a name-only match as "probably running": good
  enough to keep a session open and to wait before the "after" snapshot,
  not good enough for the guard to start a session on its own when two
  games in the library share an exe name.

### Launcher stubs that exit fast

Many games start through a small launcher that starts the real game and
exits within seconds.

- For a game we start, `TrackedTree` follows the whole tree: on Windows
  the Job Object holds every process the stub starts, so the stub exiting
  changes nothing. `root_exited()` tells the core that it happened.
- If the stub hands over to another program that is not its child (asks a
  store client or a service to start the game), the tree empties. If that
  happens within seconds of the start, the core should switch to the
  install-folder match, as planned in the architecture (8.3).
- On Linux, a child that calls `setsid` leaves the process group. Same
  fallback.

### Games that restart themselves

Some games restart after changing settings or after an update. The grace
period covers a restart that takes less than it. A slower restart ends the
session and starts a new one; that costs an extra snapshot, not data.

### Steam, Proton and Wine

- With Steam the game process is started by Steam, not by us, so only the
  install-folder match works. This is the v0.1 path.
- On Linux under Proton or Wine the image is the Wine loader, not the game
  exe. The install-folder match does not see such games yet; matching the
  command line is future work.

### Pid reuse

The poller reads details only for processes it has not seen. A process
counts as "seen" when pid, parent pid and exe name match the last full
list (on Linux also the start time). While the bare pid list does not
change, the poller answers from memory.

- If a game exits and the OS gives its pid to a new process before the
  next poll, the pid list may look unchanged. The next full list, at most
  15 s later, sees the new exe name. Worst case: the exit is seen up to
  15 s late, and so is the "after" snapshot.
- If the new process even has the same exe name and parent, the old start
  time stays. Very rare, and the answer "something from this folder runs"
  is still right for as long as that process runs.

## Ownership: what Asobia may and may not do

- Closing Asobia, dropping a `TrackedTree` or Asobia crashing never ends
  the game. The Job Object is created without
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; the Linux process group gets no
  signal.
- The job sets no limits, priorities or affinity. It only counts. Touching
  a running game risks its anti-cheat.
- On Windows the first process is created suspended, put into the job and
  only then resumed, so it cannot start a child that escapes the job. If
  it cannot be put into a job, it is ended before it ran and `spawn`
  fails; the core can start it plainly and use the folder match.
- If the daemon itself runs inside a job that kills its processes when
  closed (some terminals and IDEs do this), the game inherits that outer
  job too. The daemon is started detached by the client, so this should
  not happen in normal use; it is not handled.
- Asobia ends only processes it started, and only on the user's request.

## Cost and polling

The poller pays three prices, from cheap to dear:

1. The bare pid list (`EnumProcesses`, about 0.03 to 0.1 ms on the
   measured PC). Taken on every poll.
2. The full list with parents and exe names (Toolhelp, about 10 ms on the
   measured PC; it walks every thread of the system). Taken only when the
   pid list changed, and at least every 15 s
   (`FULL_LIST_AT_LEAST_EVERY`), so a reused pid is noticed.
3. Opening a process for its image path and start time. Only for
   processes not seen before.

Polling every 2 s while a game runs and every 5 s while the guard waits
stays well under one percent of one core even on a busy PC (numbers in
spike S6). A `TrackedTree` answer costs one call
(`QueryInformationJobObject`) and needs no process list at all on
Windows.

A possible later saving, not built: hold handles to the found game
processes and wait on them, listing again only when they all exit.

## Not covered here

- Waiting until save files stop changing after the exit: the save engine
  does that.
- Play time, sleep and hibernation: the session code in the core
  (architecture 8.4). `ExitDetector` has no clock of its own; it uses the
  instants the caller passes.
