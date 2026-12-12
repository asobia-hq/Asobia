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
| `ProcessPoller` | Which processes run now: pid, parent pid, exe name, image path, start time, session | Windows: bare pid list each poll, Toolhelp list when it changed, `OpenProcess` with the least access for new pids only. Linux: `/proc` |
| `InstallDirMatcher` | Which of them belong to a game, by install folder | Lexical match of the image path, part by part |
| `TrackedTree` | Which processes we started, or anything they started, still run | Windows: Job Object. Linux: process group |
| `ExitDetector` | Running, exiting or exited | A grace period over the poll answers |
| `ToolProcess` | An outside tool Asobia runs as a program of its own (legendary, `legendary.md`): its two outputs, its exit code, kill | Windows: created inside its own Job Object (ends with the daemon, a process and memory limit per command, no console), its environment changed (names without case). Linux: process group, no limits yet |

## Words

- **Game process.** A process whose image lies inside one of the game's
  install folders and whose exe name is not on the exclude list
  (`InstallDirMatcher`), or a hidden process matched by name (below).
- **Running.** For a game started by someone else: at least one game
  process is alive. For a game we started
  (`TrackedTree::live_count_for_session`): the tree holds a process whose
  exe name is not on the exclude list, **or** a game process runs
  anywhere.
  - Being in the tree is enough, because a stub in the folder may start
    the real game from elsewhere (`javaw`, `dotnet`, DOSBox, Wine).
  - What outlives games is kept out by the exclude list, which belongs to
    the core: store clients (`steam.exe`, started by
    `SteamAPI_RestartAppIfNecessary`), crash handlers, redistributable
    installers, tray helpers.
  - A tree process that started after the last poll counts too. Ending a
    session late is harmless; ending it early is not.
- **Exited.** Not running for the whole grace period. The default is
  4 s (`ExitDetector::DEFAULT_GRACE`); the core may choose 3 to 5 s.
  Exited is final for the session: a later sighting starts a new session.
- **Not seen yet.** No game process has appeared yet. This is not an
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
  followed, not on the image and not on the folder. When Windows starts a
  game through a junction, it reports the target path; pass the folder in
  both forms if the library may name it through a link. 8.3 short names
  are not handled and not tested.
- The comparison is part by part: `C:\Fallout` does not match
  `C:\Fallout 2\Fallout2.exe`, and the folder itself is not a program in
  it.
- Windows: `\` and `/` both separate; `\\?\C:\x`, `\\.\C:\x` and `C:\x`
  are the same folder, and so are `\\?\UNC\server\share\x` and
  `\\server\share\x`. Letters compare without case, letter by letter.
  This is close to NTFS but not its exact table: a few letters NTFS keeps
  apart compare equal here (dotless `ı` and `I`, long `ſ` and `S`). The
  match can only get wider by this, never miss a game. Linux: exact bytes,
  only `/` separates.
- A folder that is not absolute (`Games\x`, `C:Games\x`), or is the root
  of a drive or share, matches nothing.
- Exe names on the caller's exclude list never count (crash reporters,
  redistributable installers). The list belongs to the core.

## Limits and what the core should do

### Processes whose image path cannot be read

Windows refuses to tell the image path and the start time of processes
of other users, of the system and of elevated processes. On the measured
PC this was about 40 % of all processes, almost all of them services (see
spike S6). Their exe name and session are still known.

- A game running elevated (the user set "run as administrator", or an
  anti-cheat demands it) shows up only by exe name.
- `InstallDirMatcher::or_by_name_when_hidden` takes the exe names found in
  the install folder. A hidden process matches with
  `MatchedBy::ExeNameOnly` only if it runs in the user's own session
  (Windows: the login session; Linux: the user id). A service or another
  user running a program of the same name never matches.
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
  store client or a service to start the game), the tree empties and only
  the folder match keeps the session alive. That part of the rule covers
  it as long as the game runs from its folder; a game started elsewhere
  by someone else is not seen.
- A child may leave the job on purpose (`CREATE_BREAKAWAY_FROM_JOB`, used
  by some updaters and launchers): the job allows it, so such programs do
  not fail. That child is no longer in the tree; the folder match still
  sees it.
- On Linux, a child that calls `setsid` leaves the process group. Same
  fallback.
- On Linux, a start script that `exec`s the game keeps its pid. The
  poller notices the new program file at the next full list.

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

### What to start: `LaunchSpec`

`TrackedTree::spawn` takes a `LaunchSpec`, plain data, so nothing the
core sets is lost on the way:

- `program`, `current_dir`;
- `args`: a list (quoted for the OS as needed) or, on Windows only, a raw
  command line passed exactly as written (store clients often hand over
  arguments that do not follow the quoting rules). A raw command line on
  Linux fails with `ProcessError::RawCommandLineIsWindowsOnly`;
- `env`: Asobia's own environment with changes, or exactly the listed
  variables (Windows programs need at least `SystemRoot`).

### Programs that ask for administrator rights

A program whose manifest demands administrator rights cannot be started
by a tracked start: it fails with `ProcessError::NeedsElevation`. The core
may offer a plain start with elevation instead and follow the game by its
install folder (where its path will be hidden, so by name).

### Pid reuse and exited processes

The poller reads details only for processes it has not seen. A process
counts as "seen" when pid, parent pid and exe name match the last full
list (on Linux also the start time and the program file). While the bare
pid list does not change, the poller answers from memory.

- If a game exits and the OS gives its pid to a new process before the
  next poll, the pid list may look unchanged. The next full list, at most
  15 s later, sees the new exe name. Worst case: the exit is seen up to
  15 s late, and so is the "after" snapshot.
- If the new process even has the same exe name and parent, the old start
  time stays. Very rare, and the answer "something from this folder runs"
  is still right for as long as that process runs.
- An exited process that its parent has not reaped yet (a Linux zombie)
  counts as gone at once, in the bare list too.
- A process whose details could not be read is read again at each full
  list: it may have refused only while it was starting.

### Waiting for an exit instead of the next poll

`processes::wait_for_exit(&[(pid, start time)], most)` waits up to `most`
for one of the listed processes to end and says whether one did. On
Windows it opens each pid with `SYNCHRONIZE` (and
`PROCESS_QUERY_LIMITED_INFORMATION`, to read its start time) and calls
`WaitForMultipleObjects` (at most 64 handles); a pid whose start time is no
longer the one the poll saw was reused and is not waited for, and a process
that cannot be opened is not either (it is still seen by the next poll). On
Linux it only sleeps for now (`pidfd_open` would do).

It is a hint for when to poll again, never an answer: the launch's tracker
(`asobia-launch-host`) waits on the processes its last look counted and
then looks at once, so an exit is seen when it happens rather than up to a
poll later; what runs is still decided by the poll. After an early wake the
next look waits at least 0.5 s from the last one (`MIN_LOOK_GAP`), so a
game whose helpers come and go does not make Asobia list processes all the
time.

## Ownership: what Asobia may and may not do

- Closing Asobia, dropping a `TrackedTree` or Asobia crashing never ends
  the game through the tree. The Job Object is created without
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; the Linux process group gets no
  signal.
- The job has one limit, `JOB_OBJECT_LIMIT_BREAKAWAY_OK`, and sets no
  priorities or affinity. It only counts. Touching a running game risks
  its anti-cheat.
- On Windows the first process is created suspended, put into the job and
  only then resumed, so it cannot start a child that escapes the job. The
  resume must find the thread suspended exactly once. If the process
  cannot be put into the job or resumed, it is ended before it ran and
  `spawn` fails; the core can start it plainly and use the folder match.
- The game's standard input, output and error are closed (connected to
  nothing): a game must not hold the daemon's pipes. Capturing a game's
  output, if ever needed, will be a separate call.
- **The job Asobia runs in.** Some terminals, IDEs and app containers run
  their programs in a job that kills them all when it closes; a game
  started from there would inherit it and die with Asobia.
  `processes::outer_job_kills_games()` answers before any launch, so the
  core can warn first. At each tracked start Asobia looks at its own job:
  - not in a job, or a job that does not kill on close (the Program
    Compatibility Assistant puts programs in such a harmless job): the
    game stays in it, nothing to do;
  - kills on close, but lets children out silently: nothing to do;
  - kills on close and allows breakaway: the game is started with
    `CREATE_BREAKAWAY_FROM_JOB` and leaves it (if a job further up
    refuses, the start is retried without it, and the game is reported
    as at risk);
  - kills on close and forbids breakaway: the game is started anyway and
    `TrackedTree::outer_job_kills_game()` says so. Asobia does not try to
    escape such a job.
  The daemon is normally started detached by the client, outside such
  jobs. Only the nearest job can be asked; a job further up that kills on
  close is not seen.
- Asobia ends only processes it started, and only on the user's request.

## Cost and polling

The poller pays these prices, from cheap to dear:

1. The bare pid list (`EnumProcesses`, about 0.03 to 0.1 ms on the
   measured PC). Taken on every poll.
2. The full list with parents and exe names (Toolhelp, about 10 ms on the
   measured PC; it walks every thread of the system). Taken only when the
   pid list changed against the last full list, and at least every 15 s
   (`FULL_LIST_AT_LEAST_EVERY`), so a reused pid is noticed.
3. Opening a process for its image path, start time and session. Only for
   processes not seen before, and again for those that could not be read.
4. The session of hidden processes (`WTSEnumerateProcessesW`, about 5 ms).
   Only when a new hidden process appears. If that call fails, it is not
   tried again for a minute (`SESSIONS_RETRY_AFTER`), the poller reports
   it once (`ProcessPoller::take_sessions_failure`, for the core's log),
   and meanwhile hidden processes have no session, so **name-only matches
   are off**.

On Linux there is no cheap pid list: to leave out zombies, every poll
reads `/proc/<pid>/stat` of every process, and the full list also reads
each program link. Measured in WSL with 307 processes: **about 4.2 ms per
poll** (median; 0.1 ms with 7 processes), 11 ms for a full snapshot, and
polling every 2 s cost about 0.3 % of one core.

Polling every 2 s while a game runs and every 5 s while the guard waits
stays well under one percent of one core even on a busy PC (numbers in
spike S6). On Windows the tree's pid list
costs one call (`QueryInformationJobObject`); the session rule also needs
a poll for the exe names.

A possible later saving, not built: hold handles to the found game
processes and wait on them, listing again only when they all exit.

## Not covered here

- Waiting until save files stop changing after the exit: the save engine
  does that.
- Play time, sleep and hibernation: the session code in the core
  (architecture 8.4). `ExitDetector` has no clock of its own; it uses the
  instants the caller passes.
