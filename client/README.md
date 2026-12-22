# client: the Asobia window

The window of Asobia: Qt 6 Quick (QML) for everything you see, a thin Rust bridge
([cxx-qt](https://github.com/KDAB/cxx-qt) 0.10) underneath. It holds no game or save logic: it
shows what the daemon tells it and sends commands back over the daemon protocol
(`docs/spec/ipc.md`, crate `crates/asobia-rpc`).

**Status: skeleton on real data.** The window talks to the real daemon
(`crates/asobia-daemon`) over the local channel (a named pipe; `docs/spec/ipc.md`,
"Transport"), and so shows the real Steam library: what Steam has installed and owns, Steam's
own play time, and the covers Steam keeps on disk. When no daemon runs, the window starts
`asobia-daemon` from its own folder in the background and waits for it up to 2 s. The smoke
test and development use a fake daemon in the window's own process (`src/fake_daemon.rs`, over
an in-memory transport running the same protocol code), with made-up games. The look is the
approved prototype `experiments/qt-material-ui`, moved into small modules.

## Layout

```text
client/
  Cargo.toml  build.rs      the app crate (QML module Asobia.App) and its build
  src/
    main.rs                 start-up: Qt, translation, QML engine
    backend.rs              Backend: the QML list model + the door to the daemon (cxx-qt bridge)
    daemon_link.rs          connect (or start the daemon), hello, library.list (plain Rust)
    launch_link.rs          Play: game.launch, and the daemon's events a launch is followed by
    install_link.rs         Asobia's own downloads: the queue's methods and install.changed (plain Rust)
    epic_link.rs            Epic accounts: epic.accounts, sign-in and sign-out, epic.changed (plain Rust)
    fake_daemon.rs          the stand-in daemon with made-up games (smoke test, development)
    fake_add.rs             its library.inspect and library.add: made-up answers by the path's text
    add_game.rs             adding a game of your own: what a drag carries, inspect, add (plain Rust)
    fake_launch.rs          its made-up launches (nothing is ever started)
    fake_install.rs         its queue of downloads: the real queue with the fake engine (nothing is downloaded)
    fake_epic.rs            its Epic accounts: a made-up legendary and sign-in, both ways (no program, window or browser)
    saves_link.rs           the Saves page: the 1.6 saves.* methods it may call, restore ends (plain Rust)
    fake_saves.rs           the fake daemon's copies, places, pins and restores (nothing on disk)
    library_rows.rs         rows of the grid: search, filters, sort, the stores (plain Rust)
    scheme.rs               Material colour schemes from a source colour
    cover_seed.rs           the source colour from a cover picture, on a background thread
    look_cache.rs           the window's copy of its last appearance, for the first frame
    card_art/               the cards drawn for games without a cover (see "Drawn cards")
      mod.rs                which games, the choice of a look, the addresses of cards
      looks.rs              the kept looks (card-looks.json)
      portrait.rs           tells a real portrait cover from Steam's made-up one
      palette.rs, scene.rs  the ten palettes, the ten patterns
      pixels.rs, sprites.rs the pixel pictures and how they are coloured
      path.rs, painter.rs   outlines, and Qt's painter behind them
    live.rs                 the live mode's entry (feature qml-live, scripts/live.ps1)
  cpp/translations.cpp      loads the .qm translation
  cpp/app_support.cpp       window count, window icon, keys, mouse, wheel and pixels for the smoke test
  cpp/cover_pixels.cpp      a cover decoded small (QImageReader) for its colour
  cpp/card_painter.cpp      the image provider of drawn cards and the painting calls for them
  cpp/window_frame.*        WindowFrame: no system title bar, the system's window behaviour kept
  cpp/render_bench.*        RenderBench: offscreen GPU rendering for the smoke test's probes
  cpp/live_reload.cpp       the live mode: QML from the sources, the window made anew on an edit
  asobia-ui.rc              the exe icon (Windows resource)
  qml/
    Main.qml                the window: rail, pane, shared state, colour, game page, settings sheet
    Format.qml              numbers, dates and states in words (singleton)
    Smoke.qml               the headless smoke test
    SmokeSettings.qml       its walk through the settings page
    SmokeOverlay.qml        its walk through the settings sheet and the rail around a game page
    SmokeAddGame.qml        its walk through adding a game of one's own
    SmokeInstalls.qml       its walk through Asobia's own downloads
    SmokeInstallKit.qml     its walk through the kit's download parts, and their gallery (ASOBIA_PROBE=installkit)
    SmokeInstallUi.qml      pictures of the window's download surfaces in every state (ASOBIA_PROBE=installui)
    SmokeDownloads.qml      the downloads' pictures in the window: snackbar, pane, rail (ASOBIA_PROBE=downloads)
    SmokeInstallDialog.qml  pictures of the Download dialog, the waiting states and the Epic card (ASOBIA_PROBE=installdialog)
    SmokeTabs.qml           its walk through the game page's tabs
    VideoBench.qml          the smoke test's scene of clipped videos (probes, bench)
    SmokeCovers.qml         its check of covers at every screen scale, on the GPU (scene: CoverBench.qml)
    pages/Library.qml       the library grid with search, sort and filters
    pages/Game.qml          the game page and its opening out of the cover
    pages/Settings.qml      the settings: sections, search, rows from data (a sheet over the screen)
    parts/SettingsState.qml the settings' values and what each one changes
    parts/SettingsNav.qml   the settings page's list of sections
    parts/SettingsEntry.qml one row of the settings page, made from its data
    parts/EpicAccounts.qml  Epic accounts: the consent (and legendary's facts), the sign-in's steps (Asobia's window or
                            the browser and a pasted code), "Epic connected", sign-out
    parts/EpicCard.qml      the settings' Epic card: Connect Epic, the wait, failures and unsupported platforms
    parts/InstallDialog.qml "Download “X”?": the drives, the folder, the saves, Windows' parts (draft installs.plan)
    parts/DriveCard.qml     one drive of the Download dialog (kit ChoiceCard with the drive's bar)
    parts/GameCard.qml      one card of the grid
    parts/GridScrollBar.qml the grid's scrollbar
    parts/FilterSheet.qml   the library's filters in a modal bottom sheet
    parts/LaunchSheet.qml   Play's questions and failures (launch without a copy, ...), a dialog
    parts/AddGame.qml       a game of your own: drop anywhere (the overlay), the Add button, the dialog
    parts/WindowControls.qml minimise, maximise or restore, close
    parts/GameTabs.qml      the game page's tabs: About, History, Saves (GameAbout, GameHistory, GameSaves)
    parts/GameShots.qml     About's trailers and screenshots: an M3 Expressive multi-browse carousel
    parts/ShotTile.qml      a picture as a tile (the viewer's grid of all)
    parts/MediaViewer.qml   the screenshot and trailer viewer over the window: one large, or all at once
    parts/MediaPictures.qml a game's pictures asked from the daemon by id (game.media), a few at a time
    parts/MovieFollower.qml one of About's trailers followed by id (game.trailer's movie)
    parts/TrailerView.qml   a trailer in the viewer: its still, then the video with sound and controls
    parts/TrailerPlayer.qml its player (Qt Multimedia, loaded only while a trailer plays there)
    parts/SaveCopies.qml    one game's save copies and their actions (the Saves page and the Saves tab)
    parts/CopyList.qml      those copies as rows, with Pin and Put back (asked first)
    parts/SavePlaces.qml    where a game keeps its saves, in words (the Saves page and the Saves tab)
  kit/                      crate asobia-ui-kit: QML module Asobia.Kit, the design system
    qml/Theme.qml           every token: colour roles, corners, motion, type, timing
    qml/Spring.qml          the only way anything moves
    qml/Surface.qml         every pane and container
    qml/PaneLayout.qml      a page's breakpoint, margins and panes (Material 3's layout of May 2026)
    qml/TopBar.qml          a page's top bar: back, title, actions; a surface once content scrolls under it
    qml/ScrollEnd.qml       keeps a list at its end when room comes at its bottom (the snackbar's)
    qml/VideoSurface.qml    muted looping video clipped to a rounded shape (trailers)
    qml/ImageWindow.qml     a picture at a fixed size seen through a rounded window that may morph
    qml/VideoLayer.qml      its player, loaded on demand (the kit's only Qt Multimedia import)
    shaders/roundclip.frag  the clip, compiled with Qt's qsb by kit/build.rs
    qml/Switch.qml          the M3 Expressive switch (icon on the thumb)
    qml/SettingRow.qml      a row of a settings list; SectionHeader.qml, a section's head
    qml/ModalDialog.qml     questions and warnings: a dialog in the middle of the window
    qml/ModalSheet.qml      the bottom sheet (the filters; kept for a phone-sized window)
    qml/Marquee.qml         a line that runs like a ticker when it does not fit (card titles)
    qml/ProgressLine.qml    a download's line (M3 Expressive: fill, gap, track, stop dot); CircularProgress.qml its ring (no dot)
    qml/ProgressMotion.qml  how both move: only toward the daemon's newest number, never on their own
    qml/PlayPill.qml        the game page's Play that becomes the download and then Play again
    qml/ChoiceCard.qml      a card to choose one of several by (the drives of the Download dialog)
    qml/SidePane.qml        a pane from the trailing edge: beside the content when there is room, over it otherwise
                            (its scrim then reaches over the rail too: `scrimLeading`)
    qml/ColourSpring.qml    a colour that blends to its new state on an effects spring (at once while hidden)
    qml/...                 buttons, chips, badge, rail, search bar, snackbar, shapes,
                            the brand mark
    assets/fonts/           Roboto Flex (OFL-1.1), Material Symbols Rounded (Apache-2.0), subset
  assets/trailers/          synthetic trailers for the fake daemon and the smoke test
  i18n/asobia_<lang>.ts     translations (strings are qsTrId ids): en, ru, zh_CN, es, pt_BR, de, fr, ja, ko
  scripts/                  env.ps1, smoke.ps1, check-binary.ps1, update-translations.ps1,
                            make-trailers.ps1, frame-probe.ps1 (the Alt+Tab check)
```

Two QML modules on purpose: `Asobia.Kit` knows nothing about games, and an edit in the app's
QML does not rebuild the kit (spike S1 measured 3 minutes per QML edit in the one-module
prototype).

This folder is **not** part of the root Cargo workspace (it needs Qt to build); it has its own
small workspace (the app and the kit) with its own `Cargo.lock`.

## Building

Needs Windows with the MSVC build tools, Rust from `rust-toolchain.toml` and Qt 6.12 for
`msvc2022_64` with the modules `qtmultimedia` (trailers, at run time) and `qtshadertools` (its
`qsb` compiles the kit's shader at build time). The project's Qt
lives under `%LOCALAPPDATA%\asobia-lab\tools\Qt\<version>\msvc2022_64` (installed with
aqtinstall, see the agent notes); any other Qt kit works through `ASOBIA_QT_DIR`.

```powershell
cd client
. .\scripts\env.ps1          # QMAKE, Qt in PATH, CARGO_TARGET_DIR outside the repo
cargo build --release
.\scripts\smoke.ps1          # headless check, exit code 0 = passed (fake daemon)
.\scripts\try.ps1            # the real window from a copy, with the daemon: your Steam library
.\scripts\live.ps1           # the same, and QML edits show in it at once ("Changing the look live")
& $AsobiaUiExe               # the real window from the build (needs the daemon next to it)
```

To use Asobia as it is on `main`, apart from any branch work, run `scripts/run-main.ps1` (from
anywhere; `-Shortcut` puts an "Asobia (main)" icon on the desktop that runs it). It builds the
newest `main` commit in a checkout and build folders of its own under the lab folder, keeps a
copy of the last build that worked and starts it with its own daemon. Only one daemon runs at
a time: while a `try.ps1` daemon is still up, the main window finds the channel taken until
that daemon stops (30 s after its last window).

`env.ps1` changes only the current PowerShell session. Builds go to
`%LOCALAPPDATA%\asobia-lab\target\client\<Qt version>`, one folder per Qt version (cxx-qt
caches code generated for one Qt); a `CARGO_TARGET_DIR` set before keeps its value. The first
build takes about ten minutes.

`env.ps1` also keeps the builder's folders out of the binary: `RUSTFLAGS` remaps the Rust
paths (`--remap-path-prefix`), `CXXFLAGS` gives every C++ build (cxx-qt-lib's too)
`QT_NO_DEBUG`, `NDEBUG` and `/d1trimfile:` for the profile and repository folders, and the
build scripts add the same for our own C++. Check any binary before it leaves the computer:

```powershell
.\scripts\check-binary.ps1           # the release asobia-ui.exe and asobia-daemon.exe; 0 = clean
```

Tests of the plain-Rust parts: `cargo test --release` (same environment; it builds the Qt
parts too). The protocol itself is tested in the root workspace (`cargo test -p asobia-rpc`),
the channel in `asobia-platform`, the daemon in `asobia-daemon`. One client test starts the
real daemon on a channel of its own (never yours) with an empty Steam folder; it needs the
daemon built and is run by hand:

```powershell
cargo build --release -p asobia-daemon --manifest-path ..\Cargo.toml
$env:ASOBIA_TEST_DAEMON = $AsobiaDaemonExe
cargo test --release -- --ignored starts_the_real_daemon
```

### The daemon

`scripts/try.ps1` builds `asobia-daemon` from the root workspace into the same target folder,
so it sits next to `asobia-ui.exe` (`$AsobiaDaemonExe`), and copies both. The window finds the
daemon on the channel of the user (or `ASOBIA_CHANNEL`); when nobody answers, it starts the
daemon next to itself. Before it sends anything it checks that the server is that program
(`ASOBIA_DAEMON_PROGRAM` names another one for development), run by the same user, on Windows
at medium integrity or above; anything else is refused, and when the name is held by someone
else the window looks for the alternative channel the daemon records in its data folder
(`daemon-channel`) or says "the channel is taken". The daemon takes the channel, opens `asobia.db` in the Asobia data
folder (`ASOBIA_DATA_DIR`), scans Steam read-only (Steam is never started; `ASOBIA_STEAM_DIR`
picks the Steam folder), and stops by itself 30 s after its last window closed. Its log is
`logs\daemon.log` in the data folder (no paths, no titles). `ASOBIA_DAEMON=fake` gives the
window the fake daemon instead; the smoke test always uses it (`ASOBIA_SMOKE` and `ASOBIA_FAKE`
imply it, `ASOBIA_DAEMON=real` overrides that for a look at a real library). Covers: the
daemon sends the path of the picture Steam keeps on disk, the window shows it as a `file:`
URL and accepts nothing else (no URLs, no network shares, no device names); a game without one
gets a drawn card ("Drawn cards").

Settings by environment: `ASOBIA_LANG=<code>` (a language of the list under "Translations", or
`pseudo`; default: the system language; also what the language setting's "System" means), `ASOBIA_THEME=light|dark` (what the theme setting's
"System" means; default: the system's), `ASOBIA_WINDOW=1280x800`, `ASOBIA_LOG=<file>` (log lines also go there),
`ASOBIA_FRAME=system` (the system title bar instead of the window's own, Windows),
`ASOBIA_WINDOW_AWAY=1` (the window far off-screen, cloaked and never activated: the frame
probe's, "Window frame"),
`ASOBIA_FEATHER=1` (the Feather mode: no trailers; not a setting before release),
`ASOBIA_FAKE_TRAILERS=<folder>` (where the fake daemon's trailers are; `env.ps1` points it at
`assets/trailers`).

### Play

Play (on a card, on the game page, Ctrl+Enter, Continue in the rail) asks the daemon to launch
the game (`game.launch`, protocol 1.4, feature `launch`; `docs/spec/ipc.md`, "Launching"). The
daemon makes a copy of the saves first, has the game's store start it (Steam:
`steam.exe -silent steam://rungameid/<id>`), follows it, and makes a copy after it. The window
follows the daemon's events on a thread of its own (`launch_link.rs`, once per connection):
the button says Starting…, Playing, Saving a copy…, then Play again, and the card's and the
page's play time move on with the session. What the daemon cannot do at once opens
`parts/LaunchSheet.qml`, a dialog in the middle of the window (kit `ModalDialog`; on a desktop
questions never come up from the bottom): a game whose saves nobody knows asks "Launch without a copy?" (Launch
calls again with `pre_snapshot: "skip"`), a copy that would miss files says how many and asks
(`"allow_incomplete"`), anything else is said in words, with Try again when trying again can
help. Nothing in the window ends a game. No Steam game has save rules yet, so every Steam game
asks the first question for now. A daemon before 1.4 gets the old "can't launch from here yet".

A launch without a copy never says it makes one: the daemon's states carry `copy: false`
(protocol 1.6), and the window then words the end "Finishing…" instead of "Saving a copy…"
(the backend turns that `exiting` into the window's own `finishing`) and leaves "I'll make the
copy next time" out of a lost game. The store's refusals have words of their own
(`launch.store_refused.<reason>`: the account signed in to the store does not have the game,
not installed, other), as has a game the store said it started but that never showed up in its
folder. The sheet is one for every game: a failure of another launch that ends while it asks
about the game just pressed waits and comes when it closes, never in its place.

A game that is not installed has Download in Play's place; it asks the daemon to open the
store's own download (`game.install`, Steam only). When the listing says why there is none
(`install_block`, protocol 1.15: `later` for an Epic game the player owns, `folder_missing`,
`unfinished`, `store_missing`; `docs/spec/ipc.md`, "No Download"), the page's button is off, a line under it
says why ("I can't download Epic games yet. I'm learning, it's coming soon."), and a press on
the card or a key shows the same line in the snackbar without asking the daemon
(`Backend.installBlockOf`, `Format.installBlockText`). The smoke test opens the fake daemon's
owned Epic game (Zephyr Vale) and checks all three (`-page-no-download` with a shot), that
neither a press nor Enter on the page asks the fake daemon (`Backend.smokeInstallCalls`), and
that the page follows the library's row, not the copy of the game it opened with.

### Downloads

A store Asobia downloads itself (protocol 1.16, feature `installs`; every store but Steam,
through an install engine of the daemon; `docs/spec/install.md`) gets Download as a job of the
daemon's queue: `game.install` answers the job, and its news come as `install.changed` on the
events thread (`install_link.rs`, `Jobs`: the backend lists the queue at each load and when
events were dropped, applies only the newest listing it asked for and only news newer than it,
and tries a listing that fails twice more before it lets the news through over what it knew).
`Backend.installJobs` is the queue as one JSON array, `Main.qml` reads it into `installJobs`,
`activeJobs` and `jobOf(id)`. The card says what happens under its title and shows a line on its
cover (kit `ProgressLine`, with its pause above it in a ring); the game page's Play becomes the
job itself (kit `PlayPill`), with a pause (or resume) and a stop beside it (their buttons wait,
off, until the job's state moves). Download of a game Asobia downloads itself asks "Download
“X”?" first (`parts/InstallDialog.qml`) when the daemon can plan; a failure keeps its one fix
(`Format.jobFix`, `Main.retryJob`) on the card, the page, the pane's row and the snackbar alike. The rail's Downloads
(kit `NavRail`, `jobs*`) stands above the theme and the settings while a job is on its way or an
end is not seen yet: a ring of the progress of all jobs by bytes, a count from two jobs on, "!"
for a failure not seen, `download_done` when all is done and not seen. It, Ctrl+J and Play of a
game with a job on its way open the downloads pane (`parts/Downloads.qml` on kit `SidePane`): it
pushes the content aside when the page keeps its primary minimum beside it (the grid reflows on
the pane's slide, the window buttons stay in the window's corner over it) and comes over the
content with a scrim on a narrower window (modal: Tab stays inside, a press beside it closes
it). Its head: close, "Downloads", how far all of it is and Pause all (or Resume all). A row per
job: the small cover, what happens, its line, the sizes and speed, pause (or resume) and a menu
(Stop, Open the game's page); a press opens the game's page; Up and Down move between rows,
Space pauses, Enter opens the game, the menu key opens the menu. Rows belong to jobs, not
places, so the focus stays on its job. "Done" lists the jobs that ended (the daemon keeps the
last few): done with Play when available, a failure in the error colour with the action (Try
again; Sign in again, which opens the settings; Turn on, which turns downloads from stores on
and tries again; a deletion's page) and Dismiss, a stopped one quietly; "Clear finished" takes
away all but the failures. Nothing at all: "Nothing downloading". Esc closes it and gives the
focus back. An uninstall whose files already go has no pause and its Stop is off, with why.
Play of a game with an update, a check or a deletion on its way says why it waits, wherever it
is pressed (`Main.play`).

The end of a job is said once in the snackbar. A success hides by itself. When the job says
`start_later`, it explains that Asobia cannot start this download yet, and neither the pane
nor the snackbar offers Play. A failure stays with its action and a close button until it is
answered or closed; several ends at once are one summary with "Show me" (the pane). What ends
while the window is away (minimised, hidden, behind another window) or before it opened (the
first listing of a run) is told once it is back: one end in its own words, more as "While you
were away: 2 done, 1 didn't work". The window keeps what was seen, dismissed and already told
(`Main.jobsUnseen`, `jobsCleared`, `jobsKnown`) in `window-jobs.json` in the Asobia data folder
(`src/jobs_cache.rs`; with the fake daemon only when `ASOBIA_JOBS_CACHE` names a file), so a
window started again while the daemon runs on (closed to the tray, unloaded for a game) tells
no end twice: done is seen once the pane opens, its snackbar was shown while the window was
there, or the game's page opens; a failure stays until Try again or Dismiss; a job the player
stopped is seen at once. A job that only waits for the player (the games' switch off, the disk
full midway) stands with the jobs on their way in the pane and makes the rail's ring wait; it
is never a red "!". The card menu of a game Asobia
installed (`GameSummary.installed_by`, `Backend.installedByOf`) has "Check files" and "Delete
from disk"; the deletion asks first and says what happens to the saves (a copy first; what can
be copied when some can't; none when nobody knows where they are or the game keeps none; after a
copy that did not work, the next deletion offers to go without one). With a daemon that plans (the draft
`installs.plan` and `installs.start`, feature `install_plan`; only the fake daemon so far),
Download asks "Download “X”?" first (`parts/InstallDialog.qml`, `parts/DriveCard.qml`): what it
downloads and takes on the disk, every drive as a card (one or two side by side, three and more
one under another; a drive without room is greyed out, says how much more it needs and cannot
be chosen), the folder from the drive's root with Change (the daemon's own folder dialog; a
folder it refuses says why under it), the saves, Windows' parts, "Already on your disk? Find
the game's folder" (the window's Add a game) and Download, or "Download next" while another
game downloads. Enter on the chosen drive downloads. Without the feature Download queues at
once, as before. "Download games" (`installs.download`, Trailers and network) is the games' own
network switch: a job that ended `install.network_off` reads as waiting ("Waiting: game
downloads are off", fix "Turn on"), and once the switch is kept on again the window starts
those downloads again (`Main.resumeWaitingDownloads`). `Format.jobState`, `jobWaitsForFix` and
`jobFix` give every surface the word, the waiting colour and the one fix of a failed job
(`Main.fixJob` does it); the fake engine's jobs fail at their start while the switch is off. The fake
daemon downloads its Epic game Zinnia Falls with the fake engine in about four seconds
(`ASOBIA_FAKE_INSTALL_TICK_MS`, 100 by default, times 40 steps); its "Check files" fails as a
store that does not answer, so the failure's words show. The smoke test walks all of it
(`qml/SmokeInstalls.qml`). A real daemon downloads Epic games through legendary once an Epic
account is signed in (protocol 1.17, `docs/spec/legendary.md`); before that an Epic game that
is not installed says why it has no Download ("Sign in to Epic in the settings, and I'll
download this game", `install_block: sign_in`).

### Epic accounts

The settings' Library section starts Epic with its card, "Epic games without the Epic launcher"
(`parts/EpicCard.qml`): Connect Epic while no account is there, the wait for the sign-in
(with Cancel) and "Couldn't sign in" (Try again). Once connected the card gives way to
one row per account, including accounts that need to sign in again. Steam and Epic
have separate headings. Both have a library switch at the right edge. Sign out
is a separate red icon that asks for confirmation and has its own Tab stop.
When an Epic profile disappears, its account filter is removed from the current
selection, any open draft and the hidden account keys. A signed-out profile
that still has installed games keeps its row and its visibility setting.
Connect, Add and a game's Connect Epic (`Main.qml` `connectEpic`; the game's
Download asks its question once connected) always ask first: "Connect Epic?", Epic's sign-in
page in a window of Asobia's, the password never seen, only the sign-in kept, and "How it works",
which opens About, "Other people's programs" (legendary, its licence and source). Once there
is an account, "Epic accounts" lists (protocol 1.17, feature `epic_accounts`;
`docs/spec/legendary.md`) each account with its games and how many are installed, Sign out
(asked first), Sign in for one whose sign-in went, and "Add an Epic account". `epic_link.rs`
reads `epic.accounts` at each load and follows `epic.changed` on the events thread;
`Backend.epicState` is the whole state as one JSON object (a name cleaned, at most 64
characters; the source link passed on only when it is legendary's own on GitHub). The dialogs
are `parts/EpicAccounts.qml`, hosted by the shell: before legendary is downloaded, the consent
also says what legendary is (its version, its licence `GPL-3.0-or-later`, the source of exactly
that version, that Epic sees it as its own launcher), and only "Open Epic sign-in" sends
`epic.sign_in {get_tool}`; from the card the dialog closes there and the card waits; then the dialog follows the daemon's steps (downloading legendary,
waiting while Asobia's own sign-in window is open, reading the account) and ends with "Epic
connected": the account's letter on a circle that grows in on a spring, its name, its games
and how many are installed. Cancel (or Esc) cancels the sign-in; a failure says why in words,
with Try again. "About" names legendary with its licence and source.

The sign-in window is Asobia's (the daemon's helper, named after no store: later stores whose
program signs in with a code from a web page use it too), never Epic's or legendary's. A daemon
with protocol 1.18 (feature `epic_sign_in_ways`, `Backend.canEpicWays`) also signs in through
the system browser:

| Where | What the player sees |
|---|---|
| the window waits (dialog or card) | "Sign in with the browser": the window way is cancelled and the browser way starts, in the dialog |
| the browser way (`waiting_code`) | 1) "Open the sign-in page" (the daemon's `browser_url`, opened only when it is an `https:` address), 2) "After you sign in, Epic shows a page with a code...", the field "Code from Epic" and Sign in (or Enter) |
| a paste without the code (`epic.code_bad`) | said under the field in the error colour; the sign-in keeps waiting |
| the window cannot open (`epic.window_unavailable`) | "Sign in through the browser?": why, and the browser way at once (also when the card waited) |
| the window ended without a code (`epic.sign_in_failed`) | the failure's words, Try again, and "Sign in with the browser" |
| the browser way waits and the dialog went (the window came back, say) | the card's "Paste the code" opens the field again for the same sign-in |

The pasted text is a secret for a few minutes: it lives only in the field, goes to the daemon
on Sign in (`Backend.epicSignInCode`, `epic.sign_in_code`) and the field is cleared at once,
its undo history too (Ctrl+Z cannot bring it back); it is never kept in a property, never logged, and `epic_link.rs` wipes its own copy once sent
(text over 4 KiB is refused there, unsent). The fake daemon's
legendary (`fake_epic.rs`) "downloads" and "signs in" in a few steps
(`ASOBIA_FAKE_EPIC_STEP_MS`, 400 by default); its browser way "opens"
`https://example.invalid/sign-in` and takes only its own made-up code (alone, in a `code=`
address or in a JSON page), and `Backend.smokeEpicWindow(false)` (smoke test only) makes its
window unavailable; the `fail` mode fails the first sign-in, the
`hostile` mode has an account with a 5000-character name full of markup. The smoke test walks
it at the start of the settings walk (`qml/SmokeSettings.qml`; both ways, a bad paste, the
window unavailable, the keyboard's path and the names; the page button's opener is replaced
there, so no browser opens). `ASOBIA_PROBE=settingswalk` runs only the settings walk.
### Adding a game of your own

A program (`.exe`) or its shortcut (`.lnk`) dropped anywhere on the window, or picked with the
library's Add game button (`parts/AddGame.qml`, `src/add_game.rs`). While a file is dragged
over the window an overlay says what will happen, judged by the file's name alone: "Let go, and
I'll add the game" for a program, a shortcut or a `.url`, a calm refusal for anything else or
for several files. The drop (or the pick) goes to the daemon (`library.inspect`, protocol 1.5,
`docs/spec/ipc.md`, "Adding games"), and a dialog shows the card it will be (a drawn card
with the program's icon, the very one it then gets), the suggested title in a field with the focus,
the program's name, and Add / Cancel; a file that is already in the library (the same program,
a Steam game's own) offers Open instead, a Steam link says Steam's games come by themselves.
For a program the dialog also asks "Is it “X”?" (`library.identify`, protocol 1.6, feature
`identify`): the daemon's best guess with what a yes brings (its title, its pictures from Steam,
where it keeps its saves), up to two other guesses to pick from, Yes / No. Nothing of a guess
is taken without the Yes; then the title field takes its title and Add sends the guess along
(`library.add`'s `guess`), so the daemon keeps what the game is. No keeps the dialog as it was.
Add (`library.add`) puts the new card into the grid as one inserted row, makes it the current
card and scrolls to it. Refusals come in words, with what to do instead. The file dialog is
the system's (`asobia-platform`'s `file_picker`: `GetOpenFileNameW`, the system's modern
dialog, on a thread of its own, owned by the window; no Qt module for dialogs). A daemon
without the feature `add_games` hides the button and takes no drops. The kit's `Icon` draws
"add" itself: the font's subset has no such glyph yet. It draws the card menu's icons too (an
eye, a floppy disk, a bin; `kit/qml/DrawnGlyphs.qml`, made by `kit/tools/drawn_icons.py`) until
the subset is made again with them.

### Saves

The rail's Saves (`pages/Saves.qml`, `src/saves_link.rs`, protocol 1.6, feature `saves`):
every game with copies, newest first, with its cover standing up (its two tones and first
letter without one), how many copies and how big the newest is. Laid out as Material 3's
list-detail (kit `PaneLayout` with `fixedFirst`): the games are a fixed pane on the leading side
(360 or 412 px), the chosen game's detail the flexible pane beside it, each scrolling on its
own; a game is always chosen (the first at first), marked in the list (Up and Down choose
another), and its name heads the detail, level with the first game, with the detail's section
heads a step quieter. When the detail would be narrower than `Theme.panePrimaryMin` (a window
under about 1150 px, or the rail open), the page is one column instead, and a game opens in
place (one at a time). Either way the game shows where its saves are, each place in words ("Documents ›
My Games › ...") with who said so ("from Steam Cloud", "from the ludusavi list", "set by
you"; the ludusavi list names PCGamingWiki and its licence), and its copies: when and why
(before playing, after playing, before putting a copy back...), files and size, Pin, and Put
back. Put back asks inside the copy's row first with what would change
(`saves.restore.plan`), whether the copy is incomplete, how many files fall outside the
current save locations and what is left to Steam Cloud. A plan with no changes and warnings
does not imply a match. Partial results are flagged after restore or undo.
Confirming runs the restore as a job, and
"Undo the last put back" is there afterwards. Esc closes the question. A Steam game's cloud
files are put back only while Steam is closed (decision D27): when Steam is open the question
says so, the rest is put back, and the page asks "Close Steam so I can put back the saves
from its cloud." with Try again (the same copy's question again). "Make a copy now"
(`saves.snapshot`) copies the saves as they are and says so, or that nothing changed since
the last copy. Games no longer in the library are listed too, and their copies can be put back
when their rules are known. The page asks the daemon through one invokable,
`savesRequest(tag, method, params)`, answered by `savesAnswer`; only the methods in
`saves_link::METHODS` go out. The page uses only icons the font's subset has. A daemon
without the feature shows a calm empty page. The smoke test walks it (`qml/SmokeSaves.qml`).

### The game page's tabs

Under the hero, beside the ledger (`parts/GameTabs.qml`, protocol 1.7): **About** (the store's
text through `requestAbout`: description, genres, who made and published it, when it came
out, minimum and recommended requirements, all plain text, asked in the window's language),
**History** (`requestHistory`, up to 1000 sessions: a calendar of 12 weeks, 6 months or a year
chosen with chips over it, a cell a day tinted by the time played, a tooltip per day, a
click or Enter on a played day scrolls the list to it; the launches, the total and the longest
within that period on tiles above; the sessions by day, thirty at a time; the period is kept
while the window runs; on an extra-large window the tiles and the calendar stand on the left
and the sessions on the right, and while the page scrolls through the sessions the left
column sticks under the top bar, as the ledger beside History does at any width, each up to
the end of its column, so the list never stands alone as a strip in an empty screen) and
**Saves** (the game's copies with the
Saves page's own pieces, `parts/SaveCopies.qml` and `parts/CopyList.qml`, so Put back asks
first here too). A store's game opens on About, any other on History, until the player picks
a tab: that choice is kept for every game while the window runs. Each tab asks the daemon
only when it is first shown for a game, and an answer for another game is ignored. The tabs
exist only while the page shows (an asynchronous Loader), so a closed page costs
nothing on a resize. The page scrolls when the tabs need more room (the hero goes up with
them): the wheel glides on a spring from the page's own mouse area, so the header still drags
the window, and a scrolled page is clipped to its round corners. While the hero is there, the
art keeps the top of the page (only the back button floats over it), and what scrolls fades out
under the back button and the window's buttons; once the hero has gone (just before the tabs
or the ledger reach the top), a top bar comes in on a spring (kit `TopBar`: a surface a step
off the window's frame, `surfaceContainerLow`, the game's name and its own Play), so nothing
passes under those buttons and Play stays at hand. A control the keyboard moves to scrolls into view under the
bar. Nothing known, nothing played
or a failure is said calmly, with Try again where it helps. The smoke test walks the tabs
(`qml/SmokeTabs.qml`); `ASOBIA_PROBE=tabs` takes GPU pictures of them (`-tabs-about-dark`,
`-tabs-history-light`, `-tabs-calendar-dark`, `-tabs-media-dark`, `-viewer-dark`, ... see
`qml/Smoke.qml`), and `ASOBIA_PROBE=tabswalk` runs only the tabs' walk.

About is one column on every width (the author, 04.12.2026): the description, the genres, the
facts (the ledger beside them), then the store's trailers and screenshots as an M3 Expressive
multi-browse carousel (protocol 1.8), then the requirements. The top of the carousel (its
heading and at least 60 px of its pictures) shows on the first screen from 800 px of window up
(the author, 05.12.2026: with the carousel below the fold the page looked finished): the
description shows three lines until "Show more" (two on a page under 850 px), the genres' chips
stand on one line with the makers and the release (a wrapped line 16 px under the one above),
the blocks are 24 px apart, the hero leaves `Theme.heroBelowRoom` (500 px) of the page under it
and its logo is at most a third of it (the hero stays 300 px at least, so a 960 x 600 window
still scrolls to the carousel). The smoke test measures it at 1280 x 800, 1600 x 900 and 1920 x
1080, with a long description and without one. The carousel stands below the words and the
ledger, across the whole content (the tab's pane and the ledger's), and its ribbon runs on to
the page's right edge, where the last small item is cut in half, so it reads as going on (M3
lets media take another margin than text). A heading row: "Screenshots and trailers", "3 of
12", previous and next. Keylines: one large item (`Theme.carouselLarge` of the ribbon, 16:9, as
tall as `Theme.carouselHeightShare` of the page allows), one medium, small ones; the items
morph between them as the position moves (width, corners 16 to 28 on the large one), the
picture inside keeps the large size and is seen through the item (kit `ImageWindow`, a shader
window on the decoded picture: no layer, no Shape resized per frame), with a little parallax,
and a veil dims the items away from the large one. On the way to the last item the keylines
turn around (M3's end keylines): the last one large against the content's right edge, the
medium one and whole small ones before it, so the end has no hole. A spring drives the
position; with less motion it jumps and nothing moves inside the items. It pages by previous
and next, a drag with a throw, a sideways or tilted wheel, Shift with the wheel, a touchpad's
swipe, and the arrows while the ribbon holds the keyboard; a wheel up or down over it always
scrolls the page. A click on the large item opens the viewer there, on another one brings it to
the large slot. Only the items in view and one beyond either side are made (a Loader each); an
item asks the daemon for its thumbnail when it is made, and the large one for the full picture
(`game.media`, never a URL: the daemon answers with a local file). A click opens the viewer
over the window: the picture large (the thumbnail at once, the full picture when it arrives,
asked only for the picture shown and its neighbours), arrows, keys, the wheel and a swipe to
move, a strip of small pictures, "All at once" for a grid of all. While the viewer pages, the
carousel follows it unseen, so on closing the picture flies back into the large slot. Esc goes
back from a picture of the grid to the grid, then closes; the keyboard goes back to the ribbon.
Closed, the viewer keeps nothing (a Loader), and the page's trailer stops while it covers the
page.

The store's trailers come first in the carousel (protocol 1.9, `game.trailer` with `movie`),
each with its still and a play badge. Once the ribbon rests with one in the large slot for
`Theme.trailerDelay` and stands on screen, its trailer plays there, muted, but only while
trailers play by themselves (`trailers.play`, no less motion) and the viewer is closed; the
ribbon moving stops it. Opened, it plays in the viewer with its sound, shown plainly (square corners:
`Theme.viewerVideoCorner`), with play and pause (also Space), a seek bar and the sound; only
the item shown plays, anything else lets its player go. It plays even with `trailers.play` off
(the user asked for it); with `trailers.download` off one not downloaded yet says so. A trailer
takes the whole window but a thin margin; while it plays and the pointer rests, its controls,
the arrows, the top row, the strip and the window's own buttons fade out and the pointer hides
over it (any move, wheel turn, press or key brings them back; paused or with the keyboard in
them they stay). They go calmly and come back quicker (one spring, `contentRise` going and
`effectsSlow` coming), the bar and the strip sliding down and the top row up by
`Theme.viewerChromeSlide` as they fade; with less motion they only fade, quickly. One still downloading plays from a growing file: its length is the daemon's
(`length_ms`), and once it is downloaded the player moves over to the whole file where it was. The top row (close, "All at once") is the window buttons' family,
on their line. The
viewer also pages by dragging the picture with the left button, by a sideways or tilted wheel,
and the mouse's back button is Esc there. The trailer's quality (protocol 1.10, feature
`trailer_quality`): it starts in the setting's (`trailers.quality`, 720p by default) or the one
picked in the viewer before; a button beside the sound says the quality the file really has
("720p", maybe lower than asked), and its menu (1080p, 720p, 480p) asks the daemon for another
(`game.trailer`'s `quality`) while the trailer plays on; one that cannot be had says so and
changes nothing. Moving over to another file (the whole one, another quality) is done as a
video site does it (`parts/TrailerView.qml`): the video that plays is left alone; a second
player opens the new file silently and out of sight, at a place a little ahead of the trailer
(`Theme.trailerSwitchLead` for a whole file), stops on that frame, and takes over in one frame
when the trailer gets there; the old player goes. A quality still downloading (protocol 1.12,
feature `trailer_switch`) is asked for from `Theme.trailerSwitchAhead` ahead (`from_ms`): the
daemon fetches that part first and hands out a growing file that starts there (`start_ms`), so
the switch takes seconds, not the whole download; a small hint over the video says "Switching
to 1080p…" meanwhile. A new file that comes too late is asked for again further on (twice as
far, three times at most, then the whole file is waited for). The quality given up is let go
(`release`), so quick switches leave no download running but the last. A daemon before 1.12
switches once the whole file is there. Two decoders live only for those moments, only in the
viewer. Setting a player's place while its file still loads is forgotten by Qt 6.12.1's FFmpeg
(it started at 0: the author's "it does not go on from the same place"); a place is set only
once the file is loaded (`parts/TrailerPlayer.qml`). The smoke test checks each move: the old
video plays on untouched until the new one stands at its place, the new one takes over within
`Theme.trailerSwitchBehind` of where the trailer was, and after quick switches no fake download
runs. The smoke test and the probes are muted (`ASOBIA_SMOKE`), and check it.

### The smoke test

`scripts/smoke.ps1` runs the window with `QT_QPA_PLATFORM=offscreen` (Qt renders in memory; no
window appears, nothing takes focus) and `ASOBIA_SMOKE=1`, which loads `qml/Smoke.qml`. It
checks that the backend answered over the protocol, the grid has a card per game, fonts and
translations loaded, titles are plain text, the window took the start game's colours, the
window's resize background follows a theme change, games without a cover wear a drawn card, the
arrow, Home, End and Tab keys work, a filter and its reset work (and the Filters button's
badge counts it), and the game page opens and closes. Then a synthetic mouse (`Backend.smokePointer`, real mouse events sent to the window)
walks over a card: on the cover, onto the play button, along its edges, straight from outside
onto it; frame by frame the card must stay lit and the button hovered without flipping back
and forth, and a click on Play must play without opening the page. Play through the fake
daemon (`src/fake_launch.rs`, which starts nothing; the ordinary library only): a game whose
saves are unknown asks "Launch without a copy?" with Launch and Cancel and starts nothing
before the answer, Launch goes on (starting, then the game runs), and after the session the
card says Play again with 25 minutes more, and that launch without a copy ends with
Finishing…, never Saving a copy…; a copy that would miss files says how many and asks, and Esc
closes the question; a failure of one game's launch that ends while the sheet asks about
another waits until the sheet closes and then comes with its own game; on the game page the button says Starting…, then Playing,
then Play again, with the time played (`-launch-*` screenshots). The window's colour next
(see "Colour" below): a cover's colour is not worked out before it is wanted; the pointer
resting on a card whose cover is still being read changes the colours once, straight to the
cover's; a JPEG and a PNG cover (made by `smoke.ps1` in the build folder, `ASOBIA_FAKE_COVERS`)
give their main colour; the grid scrolled under a still pointer (frame by frame, and a flick)
changes nothing, also once it stops; a sweep across cards changes nothing on the way and once
after the pointer rests, to that game's; closing the game page over another card changes
nothing (`tint:` lines log the changes per second, `scheme:` lines the cost of each cover).
Trailers next (see
"Trailers" below): a lit card loads nothing before `Theme.trailerDelay`, then plays (first frame,
faded in, no audio output, the cover still under it), and destroys its player when it goes
dark; the Feather mode and reduced motion play nothing; 80 play and stop cycles to warm up and
50 more leave no player, no threads and no growing memory behind (`ASOBIA_TRAILER_CYCLES`
measures more); the game page plays the trailer under its scrim, the scrim's bottom stays the
colour under it in pixels, and Back destroys the player (the `big` scenario skips these: its
first screen has no game with a trailer). Last come the window
buttons: they are there with names, answer the hit test (maximise, the drag areas of the top
bar and of the rail, the controls and the rail's buttons), morph on hover (close in the error
colour) and maximise and restore the window. At the end: the grid starts below the top bar; at
960, 1100, 1280 and 1920 px (and at 600 px, where the sort and Filters buttons must wrap) the
first row of cards starts below those buttons; at the window's minimum height, with the rail
collapsed and expanded, no two parts of the rail overlap and the gap above its bottom buttons
still drags the window, and below that height (a maximised window on a small screen) its
destinations scroll instead and the keyboard's focus brings each into view; the filter sheet, driven by the keyboard, opens
from the Filters button with the focus inside, has a store option for every store in the
library, counts the games of its draft live (the backend's own count), applies nothing before
Show, keeps Tab and Shift+Tab inside, applies on Show, the badge then counts the filters,
Clear all clears only the draft, Esc and a click on the scrim close it without applying, and
the focus goes back to the Filters button; scrolled, a card's cover shows under the bar (a pixel read from the rendered window,
`Backend.smokePixel`), the search bar stays opaque over it, the bar still drags the window
there and the card does not light up through the bar; the wheel and the scrollbar (synthetic
wheel events, `Backend.smokeWheel`, and a held-button drag, `smokePointer` kind 3): a notch
glides `wheelStep` px with no flick of Qt's, four quick notches add up, a touchpad's pixels
move the grid 1:1 at once, Ctrl+wheel is left to Qt, the thumb shows while gliding and on the
strip (wider there), follows a drag 1:1 and reaches the grid's end, a press on the track pages
towards it, and the strip lies right of the cards (the fail scenario: no scrollbar while
nothing scrolls);
a sort change moves the rows
(no model reset; the big library is reset instead and must take at most 300 ms), every card in
view starts its flight from where it was and lands in the new order, and the current card keeps
its game and the focus where it was (on the card, or on the sort buttons), with every frame of
the change in the log (`sort frame` lines); the scrim of the game page ends in the colour under
it; on the way to the game page and back the card's cover or the page's window is on screen
at every frame, the window never reaches past the pane and its corners stay concentric with
the pane's, the window lands on the card's slot and the cover is back on that frame (a card
scrolled away gets a fading window instead); then the game page itself with every effect on
and no trailer (the ordinary library only): the pressed cover sinks first, the window starts
on the cover's rectangle, its spring swings past by less than 1 %, the hero art eases in from
its zoom, the library recedes and blurs during the motion only (no blur once covered, none at
rest), the window casts a shadow while it flies, the logo, the actions and the ledger rise in
that order, the page at rest is drawn without the window's texture, the hero and the logo
from `game.get` load, the logo stands above Play whatever place the store gives it, the art stands still at rest with the page's top-left corner rounded over it, Play is the 56 px pill, the ledger lists the accounts
and the snapshots, the art ends in exactly the page's colour; on Back the content is gone
before the window has shrunk much and the window lands on the cover; a game with only a
cover, one with nothing (the game's colours) and one that is not installed (Download, the
title in words) get their stand-ins; with less motion the page only fades, at the pane's
size, and the library neither recedes nor blurs; and in a live resize (80 frames) the cards
follow the window every frame (a card's shown width is the width the row has room for), the grid
is laid out again at most once per `Theme.layoutStep`, a new column count makes the cards glide
and scale on springs, and at rest the layout fits the width exactly; then ten random drags (seeded by `ASOBIA_SMOKE_SEED`, or
the clock; the seed is logged) stop at random widths and moments, and at rest the grid must
show the layout computed fresh for the final width: the page's layout, the columns GridView
really lays out and every card's slot (one `settle:` line per drag in the log). The settings
page comes last (`qml/SmokeSettings.qml`): it opens from the rail's settings button (a real
click; a click on the page reaches nothing under it), has its five sections; the search
filters the rows, marks the match and says when nothing matches; a switch toggles by a click,
reaches the daemon and is still set when the settings are read again; the theme (light, then
the system's), the colour source and the language (live, and back) apply; the keyboard moves
through the list of sections and Tab and Space toggle a switch; the trailer cache shows its
size, Clear asks inside its row, Esc keeps and Delete clears; the narrow layout is one column;
Esc and the rail leave the page; twenty openings leave memory flat and the open page draws no
frame while it rests. Just before it, `qml/SmokeOverlay.qml` checks the settings as a sheet
over the screen: over the library (the grid's scroll kept, the focus back on its card), over
an open game page (the page stays open on its tab and scroll, no flight, the focus back on
Play), Esc closing a dialog of the settings first, then the settings, then the page; Saves
from an open game page (no flight, the hidden page takes no click and no Tab, the window
rests), the settings over Saves, Library bringing the same page back and Library again going
back to the grid with the flight; less motion (no slide), 960x600 (the sheet takes the whole
pane) and 2560x1440 (beside the page, a click on the scrim closes it); `ASOBIA_PROBE=overlay`
takes its pictures instead. Before that, adding a game of one's own
(`qml/SmokeAddGame.qml`, the ordinary library only): no real drag can be made headless, so it
calls what the window's DropArea calls; the overlay for a program, a text file and two files,
refusals in words, the sheet with the suggested title focused, Add (one inserted row, no reset,
the current card with its icon), the same file again (Open opens its page), a Steam link, a
shortcut, Esc and Cancel, Play on the new game (it asks to launch without a copy, plays and says
Play again); the Add button with no file picked opens nothing (the smoke test never
opens the dialog: `ASOBIA_SMOKE_PICK` names the file it would pick).
`ASOBIA_SMOKE_ADD_SHOTS=<folder>` saves its pictures there (the overlay, the refusal, the sheet
and the new card in both themes). The settings page in the scenarios (`fail`: the defaults and the calm note, a change that applies but is
not kept; `hostile`: values of the wrong types read as the defaults). Every check prints
`PASS` or `FAIL`.

`-Fake` runs it against a fake daemon that misbehaves (`ASOBIA_FAKE`, see
`src/fake_daemon.rs`): `slow` (filters chosen while loading must apply), `fail` (the error is
shown in words with Try again, which must work), `hostile` (markup, control characters, a
5000-character title, a duplicate id, an unknown provider, trailers the window must not play)
and `big` (`ASOBIA_FAKE_GAMES` games, default 30000, over many pages, played ones each with a
playtime of their own). `-All` runs every scenario in English and Russian.
`ASOBIA_SMOKE_SHOT=<file.png>` also saves screenshots of the library, the game page and the
window buttons at rest and hovered, the library at each checked width, the rail at each checked height, the filter sheet open
and applied, the scrolled grid under the top bar, a lit card and the game page with a trailer,
the game page's opening (`-motion-1` to `-4`), the page in both themes (`-page-dark`,
`-page-light`), its stand-ins (`-page-fallback-cover`, `-page-fallback-colour`,
`-page-not-installed`) and the crossfade with less motion (`-less-motion-*`), every eighth
frame of the live resize, and the settings page (`-settings`, `-search`,
`-light`, `-confirm`, `-narrow`, `-about`). `smoke.ps1` gives a run 360 s (`-Seconds`).

The smoke test renders in software, which draws shapes and text its own way. `ASOBIA_PROBE=shapes`
with `QT_QUICK_BACKEND=rhi` (and `ASOBIA_SMOKE=1`, `QT_QPA_PLATFORM=offscreen`) instead keeps the
window hidden and saves one picture of the kit's morph shapes (`<ASOBIA_SMOKE_SHOT>-shapes.png`,
in device pixels) as the GPU draws them: a hidden window is rendered offscreen by the real
graphics API (`Backend.smokeGrab`). `QT_SCALE_FACTOR=1.25` and `1.5` check other scales. This
is how the seam in the morph shapes was found and checked (`kit/qml/MorphShape.qml`).

`ASOBIA_PROBE=accounts` with `scripts/smoke.ps1 normal -Lang ru` runs the account
section of the settings walk. It uses the fake daemon and a fake Epic sign-in.
Set `ASOBIA_WINDOW=960x600` for the narrow layout, `QT_QUICK_BACKEND=rhi`
for GPU rendering and `ASOBIA_SMOKE_SHOT` to a PNG path for the connected,
hidden and sign-out states. The `hostile` scenario adds a second, expired profile.

The software renderer draws no shaders either: there the hero art, the growing window's
rounded corners, the logo's shadow and the library's blur are missing from the pictures (the
kit's `RoundClip` and `ClipWindow` fall back to plain rectangular clips, so the checks still
hold). `ASOBIA_PROBE=page` (same environment as `shapes`) keeps the window hidden, opens the
game pages of the fake library and saves them as the GPU draws them (`-motion-1` to `-4`,
`-page-dark`, `-page-light`, `-page-fallback-cover`, `-page-fallback-colour`,
`-page-logo-no-hero`, `-page-not-installed`, `-less-motion-1`, `-2`, `-open`). A second grab
of the hidden window can come out without the Shapes (the buttons, the brand mark), so
`ASOBIA_PROBE_ONLY=<name>` takes only that one picture and ends the run: one run per picture
to keep. Set `ASOBIA_FAKE_COVERS` to the folder `smoke.ps1` makes (`smoke-covers-v1` in the
build folder) for the heroes and logos.

`ASOBIA_PROBE=layout` saves every page at `ASOBIA_WINDOW`'s size, at the top and scrolled
(`-layout-library`, `-layout-saves`, `-layout-settings`, `-layout-game-about`, ... see
`qml/Smoke.qml`). On the offscreen platform the window is "shown" there and grabbed with
`grabToImage`; a pause after each picture keeps the next step (a scroll, a tab) out of it.
`ASOBIA_PROBE_HIDDEN=1` keeps that window hidden instead, so with `QT_QUICK_BACKEND=rhi` each
picture is the graphics API's (`Backend.smokeGrab`) at the exact size whatever the monitor:
one picture per run (`ASOBIA_PROBE_ONLY`), as for `page`. Pictures of a hidden window are
taken without its animations running, so a viewer or a dialog that opens with a motion is
caught at its start: take those with the visible window.

`ASOBIA_PROBE=installdialog` (`qml/SmokeInstallDialog.qml`, offscreen, the real window shown
there) saves into `ASOBIA_GALLERY_DIR`: the Download dialog with one, two, three, four and five
drives (dark and light, 1280x800; two and three also at 600x800, two at 1920x1080), with no
drive that has room, a folder of Windows refused, "Download next", two accounts and saves found
later, and the loading indicator while the room is checked; "Trailers and network" with
"Download games"; every waiting or failed state of a job on a downloads-panel row and on Play,
with its word, its reason and its fix (`Format.jobState`, `jobFix`); the Epic card in each
state and the consent. The plans are made up there; the fake daemon's own plan is walked in
`qml/SmokeInstalls.qml`.

`ASOBIA_PROBE=installkit` is the gallery of the kit's download parts (`qml/SmokeInstallKit.qml`):
in a window of its own (offscreen, never on a screen) it lays out every part in every state
(lines and rings in the theme tone, on dark art and on the game page's light island at several
widths, Play in each mode on the same three, drive cards in groups of 1, 2, 3 and 5, the rail
with Downloads collapsed and expanded at 600, 1080 and 1440 px, the side pane at 960, 1280 and
1920 px, the danger button, the snackbar's action, the menu's note), on the dark and the light
theme, and saves each with `grabToImage` into
`ASOBIA_GALLERY_DIR`, one PNG per scene (`lines-dark.png`, `rail-collapsed-600.png`, ...).
With less motion on, so each part stands at its state. `ASOBIA_SMOKE_ONLY=installkit` runs only
their walk (states, motion and keyboard paths), which the ordinary walk runs after the
downloads' walk.

`ASOBIA_PROBE=installui` takes pictures of the window's own download surfaces
(`qml/SmokeInstallUi.qml`) against the fake daemon: the backend puts made-up jobs in place
(`Backend.smokeSetJobs`, smoke test only), so cards stand downloading, paused, failed, held and
of an unknown size at once (lit by the keyboard: the quick button turns pause, resume or Try
again inside its ring), a done line holding and gone, the "On disk" chip, the game page's
PlayPill in each mode with pause and stop beside it (and the top bar's copy), the page's menu
with Check files and Delete off while a job is on, and the deletion's question; dark and light,
at `ASOBIA_WINDOW`'s size, one PNG per scene into `ASOBIA_GALLERY_DIR`. On the offscreen
platform all in one run (software: no hero art); with `ASOBIA_PROBE_HIDDEN=1` and
`QT_QUICK_BACKEND=rhi` one picture per run (`ASOBIA_PROBE_ONLY`), as the GPU draws it.
`ASOBIA_PROBE=downloads` takes the downloads' pictures in the window itself
(`qml/SmokeDownloads.qml`; the window is shown on the offscreen platform, never on a screen):
the snackbar at a job's end (done, a failure, the summary after the window was minimised), the
downloads pane at 960x600 (over the content), 1280x800 and 1920x1080 (pushing), nothing at all,
a row's menu, the snackbar beside the pane, an unknown size and a signed-out account, the grid
reflowing as the pane comes in, and the rail's Downloads collapsed and expanded at 960x600,
1920x1080 and 2560x1440 (busy, a failure, all done, gone), on the dark and the light theme,
saved into `ASOBIA_GALLERY_DIR` in `snackbar/`, `pane/` and `rail/` (the folders must exist).
The queue is made up (`Main.jobsStandIn`) on the fake daemon's games. Run it with
`QT_QUICK_BACKEND=rhi`: the software renderer draws no covers.

`ASOBIA_PROBE=jobs` counts the frames the download parts draw (`qml/SmokeInstallKit.qml`): two
lines, two rings and two Plays (a known size and an unknown one) in the gallery's window, with
motion on, and a fake daemon that ticks every 1.5 s. Frames are counted in each state: active
(new numbers: frames, but none later than 1.1 s after a tick), standing (the same numbers: none),
paused (waiting, ticks still bumped: none), frozen (one still frame per tick, no spring), the
window hidden (none) and minimised (no spring; the offscreen platform still draws a minimised
window, so one still frame per tick). It logs `jobs probe <state>: frames N, ticks N, late N,
moving N` and fails on more. `smoke.ps1` runs it on the GPU (`QT_QUICK_BACKEND=rhi`) after the
ordinary scenario; the software renderer draws a ring's new arc in two frames, which the probe
allows there. It is built on the gallery, not on the window's own surfaces.

`ASOBIA_PROBE=video` and `ASOBIA_PROBE=videobench` (same environment) check clipped video on the
GPU. The software renderer draws no video, and a grab of a hidden window makes a new graphics
device every time, so these render `qml/VideoBench.qml` (four card-sized videos: at rest, lit,
with a springing corner, scaling) through `RenderBench` (`cpp/render_bench.*`): a
`QQuickRenderControl` with one Direct3D 11 device for the whole run, no window anywhere.
`video` plays the flat magenta clip `assets/trailers/probe.mp4` at 100, 125 and 150 % and counts
pixels with any magenta tint more than a device pixel outside each rounded rectangle (the kit's
way must leave none) and saves `<ASOBIA_SMOKE_SHOT>-video-<way>-<scale>.png`; `videobench`
logs the CPU and GPU time per frame and how often a still scene asks to be redrawn, for each
way of clipping (`video bench ...` lines and `-bench-<way>.png`).

`ASOBIA_PROBE=covers` (same environment) checks that covers are whole and sharp at every screen
scale (`qml/SmokeCovers.qml`): `RenderBench` renders a cover file in the kit's `RoundedImage` at
100, 125, 150 and 200 %, and the cover's disc must be in its place to the pixel. `smoke.ps1
normal` runs it after the walk, which renders in software and draws no covers at all.

`ASOBIA_BENCH=resize` replaces the walk with a scripted window drag (6 px per frame: 1600 to
1100, to 1900, to 1500 px) and logs a `bench frame` line per frame (time since the last frame,
width, card width, columns). With `QT_LOGGING_RULES=qt.scenegraph.time.renderloop=true` Qt adds
its polish, sync and render times of the same frames. The offscreen platform renders in
software: render times are higher than on a GPU, the JavaScript and layout work is the same.

`ASOBIA_BENCH=sort` (with the big library: `ASOBIA_FAKE=big`) changes the sort again and again,
with the keyboard on a card and with the mouse, and logs `bench sort <sort> <keyboard|mouse> <ms>`
per change: what a change costs the person waiting. `ASOBIA_BENCH=parts` makes 100 of each part
of a card (the cover, the play button, the ripple...) and logs `bench parts <part> <ms each>`
(the figures include compiling the part's text, so read them against `nothing`): where a card's
cost is. Cards are made again on every sort change (a reset), so what a card costs to make is
what the change costs.

### Translations

Strings in QML are `qsTrId("area.name")` with the English text in a `//%` comment above it.
`scripts/update-translations.ps1` (Qt's `lupdate`) adds new ids to `i18n/*.ts`; translate them
there. `build.rs` compiles the `.ts` files with Qt's `lrelease` into the exe. Both tools only
run at build time.

**Languages.** The first wave (decision of 22.11.2026): English (`en`, the source), Russian
(`ru`), Simplified Chinese (`zh_CN`), Spanish (`es`, one text for Spain and Latin America:
"tú", no regional words), Brazilian Portuguese (`pt_BR`), German (`de`), French (`fr`),
Japanese (`ja`) and Korean (`ko`). The codes are Qt locale names, and the same ones the
language setting stores (`ui.language`, the daemon's allowlist in
`crates/asobia-rpc/src/methods/settings.rs`, `LANGUAGES` in `src/main.rs` and `build.rs`, the
list in `qml/pages/Settings.qml`). A system language without a file of its own is found by its
language (Portuguese outside Brazil reads `pt_BR`, Chinese outside Traditional reads `zh_CN`);
else English. English is always installed under the chosen language, so a string that a file
has not got yet shows in English, never as its id. The window's voice (informal "you": du,
tu, tú, você, 你, and polite-friendly です/ます and 해요 forms) is in `AGENTS.md`.

**Everything but English and Russian is a machine-made draft that needs review by a native
speaker.** Each such file says so in a comment at its top. Fonts for Chinese, Japanese and
Korean are not embedded: Qt falls back to the system's.

**Dates, numbers, plurals.** Month and day names, times and numbers come from the locale
(`Qt.locale()`, set with the language), plural forms from `%n` messages (the `.ts` file's
`language` gives Qt the rule: one form for zh, ja and ko, two for de, es, fr, pt_BR, three for
ru). The little that a locale cannot give, a date without a year in the language's order
("6. Juni", "6 de junio", "6月6日") and a date joined with a time, is a translated pattern in
Qt's date format (`format.pattern.*` ids, `qml/Format.qml`).

**Pseudo-language.** `build.rs` makes `pseudo` from the English file: every word accented,
a third longer, bracketed (`[Ĥéļļö ŵöŕļð ~~~]`), never offered in the window. The smoke test
with `ASOBIA_LANG=pseudo` (`scripts/smoke.ps1 -Lang pseudo`) reads the texts of the window at
each picture it takes (`qml/TextAudit.qml`) and fails on a text without brackets (a hard-coded
string; the fake daemon's games and store text are named in `qml/Smoke.qml` as data), a text
that spills or is cut, and reports a text that elides (`I18N ...` lines in the log). A new
string only needs its English words: the id, `//%` comment and (for en) a line in
`i18n/asobia_en.ts`.

## Changing the look live

Everything you see is QML (`qml/` for the window's pages and parts, `kit/qml/` for the design
system). To work on it, start the window in the live mode and keep it open beside your editor:

```powershell
cd client
.\scripts\live.ps1           # your Steam library (read-only, the daemon of try.ps1)
.\scripts\live.ps1 -Fake     # the made-up games of the smoke test, no daemon
```

Save a `.qml` file and the window shows the change about a second later. It is made anew from
the sources, at the same place and size, on the same page (the library at the same scroll, the
open game's page, or the settings), and without taking the focus from your editor. A file
with an error leaves the window as it was; the error, with its file and line, comes in the
terminal of the script, along with a line for each reload.

What needs a restart of the script (it rebuilds, a minute or so):

- a new `.qml` file: add it to the list in `build.rs` (`kit/build.rs` for the kit) first;
- Rust (`src/`), C++ (`cpp/`) or a shader (`kit/shaders/`);
- new strings: until the translations are rebuilt, a new `qsTrId` shows as its id
  (`scripts/update-translations.ps1`, then the restart).

How it works: the script builds the window with the cargo feature `qml-live` into its own
folder (`asobia-lab\target\live`). The usual build, the smoke test, CI and every build that
leaves the computer never have it. The QML modules normally come from the exe's resources;
in the live mode `cpp/live_reload.cpp` lays them out in `asobia-lab\live\qml` in the same
shape, with the QML files copied from the sources, and loads the window from there. It looks at
the sources four times a second, compiles the changed QML in a scratch engine first, and only
then replaces the window (`Main.qml`'s `liveState` and `liveRestore` carry the page over). The
Rust and C++ types, shaders, fonts and translations still come from the exe.

QML from disk runs without the ahead-of-time compilation of the real build: it looks the same,
but measure speed only with the smoke test. And the live window is a look, not a check: before
a change goes in, run `scripts/smoke.ps1` as usual.

## Keyboard

| Where | Key | Does |
|---|---|---|
| anywhere | Tab, Shift+Tab | moves the focus; turns on focus rings (a mouse move or press turns them off) |
| anywhere | Ctrl+F (Cmd+F on macOS) | goes to the search (leaves the game page first) |
| anywhere | Ctrl+T | light or dark theme |
| anywhere | Esc | closes the filter sheet or the game page, or clears the search |
| anywhere | Alt+Space | the window menu (move, size, minimise, maximise, close) |
| anywhere | Alt+F4, Win+arrows | the system's: close, snap, maximise, minimise |
| window buttons | Enter, Space | minimise, maximise or restore, close |
| library grid | arrows | moves the current card |
| library grid | Home, End, PageUp, PageDown | first card, last card, a screen up or down |
| library grid | Enter | opens the game page |
| library grid | Ctrl+Enter | plays the current game (the card's quick-play button) |
| library grid | typing | starts a search |
| library grid | Menu, Shift+F10 | opens the card's menu at its corner (a right click opens it at the pointer) |
| card's menu | Up, Down, Home, End | moves between its items |
| card's menu | Enter, Space | does the item |
| card's menu | Esc | closes it (the focus goes back to the card) |
| sort buttons | Left, Right | another sort |
| Filters button | Enter, Space | opens the filter sheet |
| filter sheet | Tab, Shift+Tab | moves between its controls only |
| filter sheet | Space, Enter | turns an option on or off; on Show, applies and closes |
| filter sheet | Esc | closes without applying (the focus goes back to the Filters button) |
| game page | Enter | plays |
| game page: tabs | Left, Right, Home, End | another tab (Tab then goes into it) |
| game page | Esc | closes Put back's question in the Saves tab, else the page |
| rail | Library (with a game page open on Saves) | the same game page again, as it was |
| rail | Library (on a game page) | back to the grid, the page lands in its card |
| settings | Ctrl+F | goes to the settings' search |
| settings | Esc | closes the cache's confirmation, else clears the search, else closes the settings (the focus goes back where it was) |
| settings | Tab, Shift+Tab | moves between the settings, the rail and the window buttons (never under the sheet) |
| settings: list of sections | Up, Down, Home, End | goes to that section (the page scrolls there) |
| settings: a switch row | Space, Enter | turns it on or off |
| settings: a choice | Left, Right | the other choice |

## Settings

The rail's settings button opens the settings (`qml/pages/Settings.qml`) as a sheet that
slides in from the right over whatever is shown: the library, an open game page, Saves. What
is under it stays as it was (scroll, tab, the open page) and the rail's destination does not
change. Esc, the button again, a click on the scrim beside the sheet or a destination of the
rail close it, and the focus goes back where it was. The sheet is as wide as the page's wide
layout (the list of sections and the rows at their reading width) when what stays in view
beside it is at least a fixed pane (`Theme.paneFixedLarge`), otherwise it takes the whole pane;
with less motion it only fades. Every setting is on one page that
scrolls, in sections (Appearance, Library, Trailers and network, Saves, About); on a wide
pane a list of sections on the left jumps to one and follows the one in view (its indicator
slides and stretches on springs), on a narrow pane (under 1080 px) the list goes and the page
is one column. The search on top filters the rows: every word typed must be in a row's
title, its line of text, its search words (English and Russian) or its section; the match is
marked in the title.

The settings are data: `sections` in `Settings.qml` lists each row's kind (a switch, a choice,
a store account, the trailer cache, words only, a licence), the setting it shows, its words
and its search words. The rows are the kit's `SettingRow` (with `Switch` and `ButtonGroup`)
under `SectionHeader`s, so the look changes in the kit, not here.

The daemon owns the values (`settings.get`, `settings.set`, protocol 1.2, `docs/spec/ipc.md`,
"Settings"). `parts/SettingsState.qml` holds them in the window and applies each change at
once; nothing waits for the daemon. Until the daemon answers, and without one, the window uses
the defaults from the protocol's allowlist (`Backend.settingDefaults`), and the page says so
calmly; changes then last until the window closes.

- **The first frame.** The daemon's answer comes a moment after the window opens (seconds,
  when the daemon has to start). So the window keeps its own copy of the appearance (theme,
  colour source, less motion, language) in `window-look.json` in the Asobia data folder
  (`src/look_cache.rs`; with the fake daemon only when `ASOBIA_LOOK_CACHE` names a file) and
  opens in it: the language is installed from it before QML loads, the rest applies before the
  first frame. The daemon stays the owner; its values replace the copy when they arrive.
- **Order.** Changes go to the daemon one after another in the order they were made (one
  worker thread in the backend). A change still on its way wins over daemon values that arrive
  meanwhile, so a Ctrl+T before the first load is not undone by it.
- **Refused.** A change the daemon refuses is taken back on screen to its last value, with
  the reason in the snackbar. A reload that fails keeps what the window shows.

What each one does:

| Setting | In the window |
|---|---|
| Theme: System, Light, Dark | `Theme.setDark`; System follows the system's light or dark live (`Qt.styleHints.colorScheme`, or `ASOBIA_THEME`). The rail's theme button and Ctrl+T set it too. |
| Window colour: Game cover, Asobia | the brand scheme always, or the game's colours as before |
| Less motion | `Theme.reducedMotion` on top of the system's own setting (no shape morphs, no trailers) |
| Language: System and the nine languages of "Translations", each in its own words | live, without a restart: the new translation replaces the old and the QML engine evaluates every `qsTrId` again (`QQmlEngine::retranslate`, `cpp/translations.cpp`) |
| Games that are not installed | the library hides them (`Backend.setLibraryBase`) |
| An account's switch | A shared game stays while any known owner is visible. An Epic game with no known owner stays unless at least one Epic profile is listed and all are off. Switching a profile off leaves it signed in. |
| Trailers | `Theme.trailersOn` (`Theme.videoAllowed`) |
| Trailer sound | shown as "later" and disabled: trailers have no audio output yet |
| Pictures and trailers from stores | the daemon's network switch (`trailers.download`): off, nothing is downloaded from any store: `game.trailer`, `game.media` and the covers, icons, logos and heroes stores publish at an address (`store_media.rs`, `docs/spec/store-media.md`) ask the network for nothing; what is already downloaded still shows |
| Trailer quality: 480p, 720p, 1080p | the daemon's (protocol 1.10): the tallest picture it takes for the cards, the game page and the previews, and where the viewer starts; shown only by a daemon that has it |
| Trailer cache | its size (`trailers.cache.get`) and Clear (`trailers.cache.clear`), behind a confirmation inside the row; a trailer played in the last 10 minutes and a running download stay |

Not yet: a second window learns a change at its next start (no `settings.changed` event); on the
very first start (no copy yet) the first frames use the defaults; the full licence texts of
About come with the release package.

## Window frame

On Windows the window has no system title bar: minimise, maximise and close are drawn in the
window (`kit/qml/WindowButton.qml`, `qml/parts/WindowControls.qml`), and the system still
does everything a title bar does. `ASOBIA_FRAME=system` brings the system title bar back.

The choice, compared in November 2026 (Qt 6.12.0):

| Way | Keeps | Costs |
|---|---|---|
| a. [QWindowKit](https://github.com/stdware/qwindowkit) 1.5.0 (Apache-2.0) | everything, on Windows, macOS and Linux | a C++ library built with CMake from build.rs, about 2400 lines for Windows alone, Qt private APIs, a window procedure hook |
| **b. our own native event filter** | everything on Windows (see below) | about 400 lines of C++ with comments (`cpp/window_frame.*`), public Qt and Win32 APIs only |
| c. `Qt.FramelessWindowHint` + `startSystemMove`/`startSystemResize` | moving, resizing, Aero Snap by dragging | the shadow, rounded corners, Snap Layouts, double-click to maximise, the minimise and maximise animations |
| d. Qt's own `Qt.ExpandedClientAreaHint` (6.9+) | the shadow, rounded corners | Snap Layouts only while the button is pressed, its own button layout, a child title bar window over the content |

**b** keeps the most for the least code. How it works (`cpp/window_frame.cpp`, the same
approach as Windows Terminal and Microsoft's "Support snap layouts" guide):

- The window keeps its normal style, so Windows still does Aero Snap, Win+arrows, Alt+Space
  (Qt shows the system menu), Alt+F4, the shadow, the Windows 11 rounded corners
  (`DWMWA_WINDOW_CORNER_PREFERENCE` is also asked for) and the animations.
- `WM_NCCALCSIZE` takes away only the title bar; the invisible resize borders on the left,
  right and bottom stay the system's. A maximised window keeps its content off the screen
  edges and leaves 2 px for a taskbar that hides itself. Qt reads the frame from the result of
  this message, so its geometry stays right.
- `WM_NCHITTEST` answers: the system's borders, then the top resize strip, then `HTMAXBUTTON`
  over our maximise button (that is what shows Snap Layouts), `HTCAPTION` over the empty
  background of the drag areas (dragging, double-click to maximise, right-click menu) and the
  app everywhere else. Anything in a drag area that takes the keyboard focus, mouse buttons
  or has a tap, drag, pinch or wheel handler stays the app's. The drag areas are the strip
  above the content pane and its top bar (the library's, or the game page's header), and the
  navigation rail (its empty parts, as in the Zen browser; its buttons stay the app's). The
  library's top bar is an item over the grid, so the bar's empty parts drag the window also
  where cards have scrolled in under it. A double-click maximises or restores only along the
  top (`WindowFrame.doubleClickAreas`); on the rail it does nothing (`WM_NCLBUTTONDBLCLK` is
  dropped there): Windows places a window it restores or unsnaps as if the point under the
  pointer were in a title bar at its top, and a double-click low on the rail threw the window
  down past the screen's edge. After a drag, a resize or a restore (`WM_EXITSIZEMOVE`,
  `WM_SIZE`) the window keeps its top band on a screen (a restored window all of it, where it
  fits), asks Qt for a frame at its final size and logs the sizes the system, Qt and the
  compositor have for it (`window:` lines; for the Alt+Tab picture, see the notes below).
- `WM_ERASEBKGND` (also with the system frame): a live resize uncovers strips of the window
  before Qt draws them. Qt answers this message without painting, so Windows showed them white;
  they are painted in `WindowFrame.background`, bound to the window's colour (it follows the
  theme and the game tints). A fallback now, not the fix: before Qt starts, the app asks for
  the swapchain without the flip model (`QT_D3D_NO_FLIP=1`, set in `src/main.rs` unless the
  user set the variable), which takes a new window size at once instead of 1-3 frames later -
  that cut the resize steps that lagged from 77 % to 12 % (measured, 165 Hz), so the brush is
  rarely needed. The system's own frame parts are asked to be dark
  (`DWMWA_USE_IMMERSIVE_DARK_MODE`) while that colour is dark. `WM_NCCALCSIZE` keeps the
  system's answer for what stays valid of the old client area; the strips it uncovers get this
  background too.
- Over `HTMAXBUTTON` the pointer belongs to the system, so the button's hover and press come
  from `WM_NCMOUSEMOVE`, `WM_NCMOUSELEAVE` and `WM_NCLBUTTONDOWN`/`UP` instead of Qt.

The code lives in the client, not in `asobia-platform`: it works on Qt's own window and
messages. On Linux and macOS the system frame stays for now (`WindowFrame.custom` is false and
the buttons are hidden): it is what the desktop expects, and nothing there could be checked
yet. Not checked by the smoke test (it runs offscreen): the resize strips' colour, real
dragging (from the top bar and the rail) and snapping, Snap
Layouts, the shadow, the corners, Win+arrows, Alt+Space, DPI changes, several monitors, a
self-hiding taskbar, Windows 10 (its 1 px top border may be missing there). Snap Layouts
zones narrower than the window's minimum width (960 px) cannot hold it; Microsoft suggests a
minimum of at most 500.

The Alt+Tab picture: on 27.11.2026 the author saw it squeezed into the window's size before a
resize. Measured on 06.12.2026 with the frame probe (below): the sizes the compositor has for
the window were always right (`DWMWA_EXTENDED_FRAME_BOUNDS`, a thumbnail's source size, the
client area inside them with the 1 px border), but a picture of the window registered *before*
a size change, as the shell keeps them for Alt+Tab and the taskbar, went on drawing the new
content into the box of the old size: after a maximise (our frame only) and after a return
from the taskbar at another size (the system frame too), until something else changed. A
freshly registered picture was right. So after every new size at rest (`WM_SIZE` outside a
drag, the end of a drag) the window sets its own title again, unchanged, 150 ms later
(`refreshPicture` in `cpp/window_frame.cpp`): that tells the compositor and the shell that the
window changed, and the kept pictures take the new shape (measured; a redraw of the frame,
`SWP_FRAMECHANGED`, a move or `DwmFlush` did not). The real Alt+Tab view has not been looked
at since: the probe may not take the screen.

**The frame probe** (`scripts/frame-probe.ps1`, the Rust example
`crates/asobia-platform/examples/window_probe.rs`) checks this without the screen: it starts the
window with `ASOBIA_WINDOW_AWAY=1` (far off-screen, cloaked with `DWMWA_CLOAK`, shown without
activation, so nothing shows and nothing takes the focus) and the fake daemon, changes its size
and state from outside without activating it (smaller, to the taskbar and back at another
size, maximised and back, wider), and after each step checks the sizes above and compares a
picture registered before the step with a fresh one (`PrintWindow` of a hidden host window that
shows both). Exit code 0 when all passed; `-Pictures <folder>` saves the pictures,
`-SystemFrame` checks the system frame. `ASOBIA_PICTURE_DELAY=100000` turns the title refresh
off: the probe then fails on the return from the taskbar and on the maximise. Limits: the
maximise is the system's underneath (the `WS_MAXIMIZE` style and the maximised rectangle), as a
real one would activate the window; the window runs with the flip-model swapchain there
(`QT_D3D_NO_FLIP=0`), because the legacy one draws nothing into a cloaked or off-screen window
(the bug itself is not the swapchain's: a plain GDI window with our `WM_NCCALCSIZE` shows it
too); a cloaked window may still get a taskbar button while the probe runs.

Two opt-in environment flags watch and tune a real drag (`cpp/window_frame.cpp`):
`ASOBIA_RESIZE_TRACE=1` writes one line per presented frame to the log while the system's
modal move/size loop runs (the milliseconds since the previous line, the window's size in
device pixels), and `ASOBIA_SYNC_RESIZE=1` makes every size step render and present its frame
before the window procedure returns - one mouse step, one presented frame. The second pumps
events inside the window procedure, which Qt does not expect everywhere: it stays off until a
real machine has measured what it buys, with the trace.

`Theme.reducedMotion` comes from the system ("Animation effects" off on Windows): the window
buttons then keep their colour changes and drop the shape morph.

## The icon

`assets/logo/build-ico.py` renders `assets/logo/asobia-icon.svg` (made by `generate.py`) into
`assets/logo/icon/asobia-<size>.png` and `assets/logo/asobia.ico` with
[resvg](https://github.com/linebender/resvg) (`cargo install resvg`; Apache-2.0 OR MIT). The
results are committed, so a build needs neither. `build.rs` embeds the `.ico` into the exe
(`asobia-ui.rc`, through the `embed-resource` crate, MIT) and the PNGs into the window icon.
At 16 to 24 px the spiral turns into a pink blot; a simpler small variant would go into
`asobia-icon-small.svg` (made by `generate.py`), which `build-ico.py` already picks up for
those sizes. None exists until the author picks one.

## Drawn cards

A game without a real portrait cover gets a card drawn by the window (`src/card_art/`): no
picture at all, or Steam's made-up portrait, which for many older games is the store's wide
picture over its own blur (`portrait.rs` holds the two against each other; 1.13's `header`
carries the wide one). In the cover's place the card has the wide picture, always whole and
straight; or the program's icon on a plate; or a paper label with just the title. Around it
stands one of ten patterns in one of ten palettes mixed by hand; the palette is the one nearest
to the picture's colours.

**One game, one look.** The pattern, the palette and the dice for the details are picked when
the card is drawn for the first time and kept in `card-looks.json` in the Asobia data folder
(with the fake daemon only when `ASOBIA_CARD_LOOKS` names a file). New pictures, other patterns
or a rebuilt database change nothing. Without the file a store's game gets the same pattern
again: it is worked out from the game's id, and a pattern added later takes only its own share of
games. A game added by hand gets its look from its program file, as the dialog showed it. Two
windows share the file: it is read again before each choice, and a look already in it wins.
Never rename a pattern's or a palette's code, and never reorder `sprites::ITEMS`: both are part
of what players already have.

The rows are dressed on the thread that reads the library, so no card changes after it is
shown. A card is then a picture like any other: `image://asobia-card/<key>` in the cover's role,
drawn by Qt's painter on Qt's picture loading thread and kept by its pixmap cache. Nothing is
drawn per frame. Measured 11.12.2026 on a library of 128 games: the first start compared 124
covers in 218 ms on four threads, every later one took 17 ms (the answers are kept with the
files' sizes and times). The library waits for this at most 1.5 s; the rest is compared with the
next listing.

## Colour

The window wears the Material scheme of a game (`scheme.rs`, blended on a spring in
`kit/qml/Theme.qml`): the last game played at start, the game whose page is open, and the
game of the card the pointer (or the keyboard) rests on.

Where the source colour comes from: the daemon's `seed_color` when it sends one; otherwise the
cover, the Material way (`cover_seed.rs`): Qt decodes the picture at most 128 px wide and high
(`cpp/cover_pixels.cpp`, `QImageReader` with a scaled size, so a JPEG decodes straight at a
fraction of its size), `material-colors` quantizes it to 128 colours (`QuantizerCelebi`) and
scores them for a theme (`Score`); a cover with no colour that suits a theme (grey, black and
white) gives its best colour unfiltered instead of Material's Google blue. A game with a drawn
card wears its palette's main colour; one whose cover gave nothing wears a colour of its own hue
(from its id). The cover is read lazily, the first time its scheme is wanted, on one
background thread (newest request first, at most 8 waiting), and cached per game id with the
cover it came from; `Backend.requestScheme` answers "" meanwhile and `schemeReady` follows, and
the window keeps the colours it has until then (no flash of the hue). Bounds: only a `file:`
URL that `library_rows::cover_url` makes from an absolute local path (checked again before
the file is opened: no URL, no network share, no device name), at most 16 MB read by Rust,
the format decided from the content (PNG, JPEG, BMP, GIF; never SVG; WebP is on the reader's
list, but the window's Qt has no WebP plugin, so a WebP cover gives no colour), at most 40
million pixels by the picture's header before anything is decoded; a broken picture gives no
colour. Measured 22.11.2026 (smoke test on a busy machine, 600 x 900 covers, sampled at 85 x
128 px): reading and decoding a JPEG about 1 ms (it decodes at an eighth of its size), a PNG 3
to 8 ms; quantizing and scoring 1 to 2.5 ms; so 2 to 9 ms of the background thread per cover,
once.

When the window re-tints (`qml/Main.qml`, "dynamic colour"): only once the pointer has rested
on a lit card for `Theme.tintDwell` (350 ms); every pointer move beyond `Theme.tintSlop` and
every movement of the grid starts the wait again. A card that lit up under a still pointer
(the grid scrolled, filtered, sorted or laid out again under it, or the game page closed over
it) waits for the pointer to move. The
keyboard's current card re-tints after the same rest. Opening a game page tints at once.
Before 22.11.2026 the window re-tinted 140 ms after a card lit up, whatever lit it, to a
colour hashed from the game id: the smoke test counted 3 changes a second sweeping across a
row, 1.7 a second scrolling under a still pointer, one after every flick and one when the
game page closed, each to an unrelated colour.

## Trailers

A game's trailer plays without sound in two places: over the cover of a card that has been lit
(hovered or the keyboard's current card) for `Theme.trailerDelay` (500 ms), and behind the game
page's title once the page covers the pane. Both use the kit's `VideoSurface`
(`kit/qml/VideoSurface.qml`): the cover or the hero colour stays underneath as the poster; the
video fades in on its first decoded frame, so no black, half-loaded or sharp-edged frame ever
shows; when it is no longer wanted it fades out and its player (`VideoLayer.qml`) is destroyed,
which frees the demuxer, the decoder and the textures. Qt Multimedia and FFmpeg load only on
the first trailer. There is no audio output anywhere. The Feather mode and the system's reduced
motion (`Theme.videoAllowed`) turn video off entirely: nothing loads.

Where trailers come from: the daemon, always as the absolute local path of a file in its
media cache (`docs/spec/ipc.md`, "Trailers"). `library_rows.rs` keeps only such paths
(`trailer_url`, the same checks as covers, unit-tested: no URL of any scheme, no `file:` URL,
no network share, device path or device name) and turns them into `file:` URLs itself. The
window opens no network connection: `main.rs` limits Qt's FFmpeg to the one protocol `file`
(`QT_FFMPEG_PROTOCOL_WHITELIST`), also for the files a playlist names. It sets the variable
through Qt's `qputenv` (`cpp/app_support.cpp`), in the C runtime's environment that Qt reads,
before Qt starts, and reads it back there (a unit test does the same). Until 22.11.2026 it used
Rust's `std::env::set_var`, which changes only the process block: Qt never saw it, and a
parent's value would have won (red team, 22.11.2026; FFmpeg's own default for a local file,
`file,crypto,data`, opens no network either). The same way it pins `QT_MEDIA_BACKEND=ffmpeg`,
the backend that honours the list. (Until 22.11.2026 the window also streamed
Steam's https trailers itself; the red team showed that Qt's FFmpeg checks no certificate and
that a playlist could pull local files and network shares, so all downloading moved to the
daemon's network module.)

Real Steam trailers come from the daemon (`game.trailer`, protocol 1.1): when the game page
opens for a game whose listing has no trailer, and only while video plays at all (not in the
Feather mode or with reduced motion), the window asks (`Backend.requestTrailer`, which follows
the answers in `daemon_link::follow_trailer` and tells the page each change through
`trailerState`). While the daemon starts the download the answer is `pending` (asked again
every 250 ms) and the page shows the kit's `LoadingIndicator` on the hero, with the download's
progress once the daemon knows it. Once a few seconds are there, the daemon hands out local
playlists of the pieces so far, which Qt's FFmpeg plays as a live stream while the rest
downloads (waiting for each piece); the window keeps asking every second, with `playing`, until
the trailer is complete, and an error or "none" (the download failed) quietly puts the hero's
colour back, as does a player that cannot open the file. Qt does not loop a stream that was
live when it opened, so `VideoLayer.qml` starts it again when it ends, later each time it ends
at once, and gives up after three such ends; a whole file loops by itself. Closing the page or
turning video off stops the following (`Backend.stopTrailers`); when 150 s pass without an end
the page gets "stalled", which hides the indicator. How it was measured, and why the daemon
hands each answer a playlist of its own: `docs/spec/ipc.md`, "Online trailers". Measured
22.11.2026 on one home connection against a Steam trailer of 49 MB: the first frame came 2.5
to 4.9 s after the first ask, where before (the whole download first) it came after 22.5 to
87 s; a trailer played before comes from the cache at once. Every opening asks the daemon
again (cheap: it reads its cache, and the answer marks the trailer played, so the cache keeps
what a window plays); the daemon remembers failures for 10 minutes. The fake daemon gives four games the synthetic clips of
`assets/trailers` in their listing and one more (Saltwind Harbor) through `game.trailer`: a
download that grows (`src/fake_stream.rs`: the pieces of `assets/trailers/stream`, one of each
track every 0.4 s, playlists written as the daemon writes them), so the smoke test sees the
indicator, a first frame before the download is complete, and the end;
`ASOBIA_FAKE_ONLINE_TRAILER=<path>` puts another local file there (a trailer a real daemon
downloaded) to watch it play. `scripts/make-trailers.ps1` makes the clips from FFmpeg's own
test patterns (H.264 High in MP4, 640 x 360, 30 fps, 3 to 4 s, no audio, 5 to 200 KB; the same
ffmpeg build makes the same bytes) and the stream (8 s in 1 s pieces of fragmented MP4, the
video and a silent AAC track apart, as Steam cuts its trailers; 43 KB).

### Clipping a playing video, compared (18.11.2026, Qt 6.12.0)

A `VideoOutput` draws a rectangle; nothing in Qt Quick clips it to rounded corners directly.
Every antialiased way renders the video into a texture first (a layer) and draws that texture
clipped. Compared with `ASOBIA_PROBE=video` and `videobench` on Direct3D 11 (RTX 3070 Ti),
four 220 x 330 videos (`qml/VideoBench.qml`):

| Way | Edge error, mean / max (100, 125, 150 %) | Video outside the shape | GPU ms per frame (4 videos) | A springing corner costs |
|---|---|---|---|---|
| **a. shader**: the layer drawn by `shaders/roundclip.frag` (distance field, `fwidth` antialiasing) | 0.004 / 0.13 | none | 0.03 | a uniform |
| b. `MultiEffect` with `maskEnabled` and a rounded `Rectangle` as `maskSource` | 0.03 to 0.04 / 0.5 to 0.73 | none | 0.04 to 0.06 | re-rendering the mask layer |
| c. a `Shape` (curve renderer) with the layer as `fillItem` | 0.004 / 0.18 to 0.36 | none | 0.02 to 0.03 | a new tessellation on the CPU |
| d. no clip (reference) | 0.07 / 1 | 144 to 951 px | 0.02 | |
| e. the prototype's corner caps (shapes in the background colour over the corners) | not measured: the author saw its hard straight edges | the edges | | |

Edge error: how far each pixel within two device pixels of the edge is from its exact coverage
(16 x 16 supersampling), 0 to 1. CPU time per frame was 0.5 to 0.8 ms for every way, within
the noise of a shared machine; the GPU differences are a few hundredths of a millisecond. So
cost does not decide; the edge and the behaviour do:

- **Chosen: a, the shader.** As clean as the curve renderer, a corner that springs or differs
  per corner (the hero's top corners) is only a uniform, and it stays clean while a card scales
  by 2 %. Its quad reaches 2 units past the video: a quad the size of the video got no
  fragments for pixels whose centres lie just outside it, and an edge at a fraction of a pixel
  came out hard (half a pixel's coverage off; the first version of the shader measured like b).
- b has exactly that hard edge (`MultiEffect` draws a quad the size of its source) and renders
  the mask again whenever the corner changes.
- c is as clean, but tessellates the outline again on every frame the corner springs, and an
  image-filled `Shape` is the thing that leaked when its size changed (see the rules below).
- The prototype's caps cost nothing but leave the straight edges hard and need the exact colour
  behind the video; the author rejected them.
- Not possible from QML in Qt 6.12: a clip without a layer. Qt Quick clips to rectangles only
  (or binary stencil shapes, without antialiasing), and `VideoOutput` is no texture provider.

**Known cost of any layer:** a still scene with a playing video asks to be drawn twice per video
frame (480 requests a second for four 30 fps videos against 240 without a layer): Qt redraws the
layer one frame after the video frame arrived. On a 165 Hz screen a 30 fps trailer so makes
about 60 window frames a second instead of 30, each about half a millisecond of CPU here. The
prototype measured the same with its first, layered version. Only one or two trailers play at a
time. Minimising the window or starting a game releases all preview players immediately.
The window stays loaded. The session check covers every game in the daemon's listing, even
outside the current filter, until the last session returns to idle. The full viewer pauses
at its current position and waits for Play, so sound cannot resume on its own.

The software renderer (the plain smoke test) draws no video at all; its checks cover timing,
the player's life and the scrim around the video, and the GPU probes cover what the clip looks
like.

## Rules for the QML

The QML rules of the agent notes apply; the short version:

- Qt 6 syntax only; no Qt Quick Controls; modules only from the allowlist below.
- No colours, corner radii, durations or font sizes as literals in screens: they are tokens in
  `Theme` (`kit/qml/Theme.qml`). Colour roles are named `content*`, not `on*`.
- Motion only through `Spring` (no `NumberAnimation`, `SpringAnimation`, `Behavior`).
- Containers are `Surface`s.
- Every interactive element has an accessible role and name, and a keyboard path.
- Every string through `qsTrId`; the kit takes its texts as properties from the app.
- **No image-filled `Shape`.** One whose size changes every frame leaks several MB per open in
  Qt 6.11.3 and still in 6.12.0 (spike S1), and `fillItem` lays a picture from a file out too
  small at any screen scale but 100 % (until 11.12.2026 covers filled only the top left two
  thirds of their frame at 150 %). A picture with round corners is the kit's `RoundedImage`
  (`kit/shaders/windowclip.frag`); ask for a file at the screen's pixels (`decodeWidth`). A
  card's cover is laid out once at the widest card size and scaled to the card
  (`parts/GameCard.qml`). The game page's opening
  (`pages/Game.qml`) uses no Shape for anything that grows: the page keeps its full size and is
  seen through a window (`kit/qml/ClipWindow.qml`, a texture and a shader only while it moves),
  and the cover in the window is a plain `Image`. The hero art is clipped by
  `kit/qml/RoundClip.qml` (a texture and the trailers' shader), so it can ease in from a zoom
  under the page's corners. At rest it stands still: no slow zoom while the trailer loads.
- **The grid lays out in steps** (`pages/Library.qml`): the column count and a card width on a
  4 px step come from the page width. A new layout is taken at once when it comes alone
  (maximise, snap, the rail growing) and at most once per `Theme.layoutStep` while the width
  keeps changing; the cards fly to their new places and change size on springs (FLIP: laid out
  at once, then scaled and moved from where they were), as after a filter change. Relaying out
  the grid every frame made the resize jerky; holding the old layout until the width rested
  (before 18.11.2026) felt laggy. GridView counts its columns itself and only when its width or
  cell width changes, so its width comes from the layout (the columns and half a cell more),
  never from the page: a right margin that made up for the live width (before 18.11.2026)
  left the grid a column short at rest now and then.
- **A new sort moves the rows** (`src/backend.rs`, `library_rows::sort_moves`): the rows of the
  longest run already in the new order stay, every other row moves once, in blocks where they
  stand together; the cards in view fly to their new places like after a filter change, the
  ones that come into view rise in. More than `MAX_SORT_MOVES` (2000) moves are a reset with the
  entrance wave instead: past that, the moves cost more than the reset (measurements next to
  the constant), and a big library in a scattered new order (30000 games, about as many moves
  at some 35 us each) would stall the window for about a second.
- **Text is drawn with distance fields** (`Theme.textRenderType`, set by `M3Text`): Roboto Flex
  has overlapping contours, which curve rendering draws with thin seams at fractional scales
  (the striped game title) and native rendering with hinting breaks apart at display sizes.
- **Morph shapes are drawn by the geometry renderer in a 4x multisampled layer**
  (`kit/qml/MorphShape.qml`), not by the curve renderer: on these outlines the curve renderer
  leaves single dark pixels and short hairline stripes inside the fill, next to the concave
  turns (the seam in the save badge, 18.11.2026; `ASOBIA_PROBE=shapes` above).
- **Video only through `VideoSurface`**, never a bare `MediaPlayer` or `VideoOutput` in a
  screen: it keeps the sound off, the Feather mode, the fade on the first frame, the clip and
  the player's end. Keep its size steady while it plays (move and scale it instead).
- **The game page's window never overshoots the pane** (`g` in `pages/Game.qml`): the pane
  clips it as a rectangle, so a window past the pane lost its rounded corners at the pane's
  edges. The spring (`openGrow`, damping 0.85) swings past by 0.6 %; the window eases into the
  pane instead from 80 % on.
- **The game page draws only what has data.** No "where you stopped", screenshots, about,
  add-ons, achievements or theme card until the daemon has them; one tab of content is no tab
  bar. The header's stand-ins: no hero, the cover blurred into a field of its colours, or the
  game's colours; no logo, the title in words.
- **The logo always stands above Play**, in its slot of the column at the bottom left
  (`logoSlot` in `pages/Game.qml`), sized by its area within the page's limits. The store's
  place for it (`game.get`'s `logo_position`, protocol 1.14; Steam's from appinfo) is not used:
  Steam's Play is on a bar under the art, ours is on the art, and a logo in the middle came
  apart from it and covered the art (the author, 13.12.2026; it followed the store from
  12.12.2026). The smoke test checks Lantern Tide's logo, and Paper Comet's and Saltwind
  Harbor's, whose stores (the fake daemon) give other places.
- **Effects cost nothing at rest.** The library's blur (a `MultiEffect` layer) and the
  window's texture exist only while the page grows or shrinks; at rest nothing on the page
  moves except the trailer.
- **The wheel scrolls the grid by a fixed step on a spring** (`pages/Library.qml`, "the
  wheel"). Qt's Flickable turns each notch into a flick: the first notch of a turn moves 72 px
  (3 lines of 24 px, a quarter of a row of cards), every further one a flick as fast as the
  notch over the time since the last one, so a notch moved anything from a few pixels to a
  screen, and the small steps of touchpads and high-resolution wheels came out as jerks. A
  `WheelHandler` without modifiers takes the wheel instead: a notch is the system's lines per
  notch times `Theme.wheelLine` (3 x 40 = 120 px by default; "one screen at a time" pages),
  added to the target of the critically damped `scroll` spring (close to the target in about
  170 ms, never past a bound), so quick notches add up; pixels from a precision touchpad
  (`pixelDelta`) move the grid 1:1 at once. Ctrl and other modifiers stay Qt's (free for a
  later zoom). **The scrollbar** (`parts/GridScrollBar.qml`) is a 16 px strip in the page's
  side margin below the top bar: the thumb (at least 40 px) shows while the grid scrolls and
  while the pointer is on the strip, fades and widens (4 to 8 px) on springs, follows a drag
  1:1 and pages towards a press on the track; it is not there when everything fits. Its
  position maps the header and both margins like the rest of the content.
- **The library's header is measured, never assumed**: its height comes from its laid-out
  controls, so when they wrap the cards move down with them.
- Text that comes from the daemon is plain text, always (`M3Text` sets
  `textFormat: Text.PlainText`): rich text would render markup and fetch `<img>` URLs.

Accepted exceptions to the rules:

- `LoadingIndicator` turns on a `FrameAnimation` (a constant rotation, not a spring); it
  advances by the real frame time like `Spring` and stops with the indicator.
- Flickable physics (`flickDeceleration`, `maximumFlickVelocity`) are Qt's own scrolling,
  not an animation of ours. They drive drags and flicks of the grid only: the wheel is ours
  (below).
- A sort change jumps to the top without motion (`scrollToTop()` in `pages/Library.qml`), or,
  with the focus on a card, to that card: a glide through games of the old order would show
  nothing of the new one. The cards fly instead.
- Layout sizes in pixels (paddings, the card width range) stay in the screens; colours,
  corners, durations, font sizes and weights are tokens.

## Licenses

- This code: `MIT OR Apache-2.0`, like the rest of Asobia.
- **Qt is used under LGPL-3.0, linked dynamically only** (the Qt DLLs next to the exe, so a user
  can swap in their own Qt build). Allowed Qt modules: Core, Gui, Qml, Quick (with Shapes and
  Effects), Multimedia (trailers, decision D8), later Svg. The window imports only `QtQuick`,
  `QtQuick.Window`, `QtQuick.Shapes`, `QtQuick.Effects` and `QtMultimedia` (in
  `kit/qml/VideoLayer.qml` and the smoke test's `qml/VideoBench.qml` only). Modules available
  only under the GPL (Quick 3D, Graphs, Charts, Virtual Keyboard, Lottie and others) must never
  be imported. The exe links none of Qt Multimedia: QML loads it at the first trailer.
- Qt's build tools (`qmake`, `moc`, `qmlcachegen`, `rcc`, `lrelease`, `lupdate`, `qsb`) run
  during the build and are not shipped (`qsb`, from qtshadertools, is GPL with the Qt exception
  for its output, like the others).
- **What video adds to a release** (all dynamic libraries, loaded at run time; checked on the
  Qt 6.12.0 `msvc2022_64` kit, 18.11.2026):

  | File | What | License |
  |---|---|---|
  | `Qt6Multimedia.dll`, `Qt6MultimediaQuick.dll` | Qt Multimedia | LGPL-3.0 (Qt) |
  | `Qt6Network.dll` | needed by Qt6Multimedia.dll | LGPL-3.0 (Qt) |
  | `qml/QtMultimedia/` (`quickmultimediaplugin.dll`, `qmldir`, `plugins.qmltypes`, `Video.qml`) | the QML import | LGPL-3.0 (Qt) |
  | `plugins/multimedia/ffmpegmediaplugin.dll` | Qt's FFmpeg backend | LGPL-3.0 (Qt) |
  | `avcodec-63.dll`, `avformat-63.dll`, `avutil-61.dll`, `swresample-7.dll`, `swscale-10.dll` | FFmpeg 9.0.1 as Qt builds it | LGPL-2.1-or-later |

  The FFmpeg DLLs say so themselves (`libavcodec license: LGPL version 2.1 or later`), and their
  configuration has no `--enable-gpl` or `--enable-nonfree` (`--enable-shared --disable-static`,
  `--disable-programs`, `--enable-network`; the full line is in `avcodec-63.dll`). The
  `windowsmediaplugin.dll` backend is not needed. Linked dynamically, so a user can replace each
  DLL. FFmpeg also uses system DLLs (Media Foundation, D3D11, DXVA2, Schannel for HTTPS) and
  loads `nvml.dll` from the NVIDIA driver when present; none of them ship.

  The `licenses/` folder of a release must then also carry: the LGPL-2.1 text and FFmpeg's
  notice (which FFmpeg, its exact configuration line, where its sources are: the
  `n9.0.1` tag, or the archive Qt built it from, kept as long as we ship the build); Qt
  Multimedia and Qt Network under the same LGPL-3.0 and Qt source offer as the rest of Qt; and
  any third-party notices Qt Multimedia lists for its FFmpeg plugin (Qt's "Licenses used in Qt
  Multimedia" page of 6.12). `packaging/qt-allowlist.txt` (not made yet) must list the files
  above and nothing else of Qt Multimedia. No packaging is set up yet.
- The synthetic trailers in `assets/trailers` are ours (made from FFmpeg's test patterns by
  `scripts/make-trailers.ps1`, `MIT OR Apache-2.0` like this code). The ffmpeg used to make them
  is a build tool and is not shipped; no third-party trailer is in the repository.
- cxx-qt, cxx-qt-lib, cxx-qt-build, material-colors, unicode-normalization, serde_json:
  `MIT OR Apache-2.0`. embed-resource (build only, Windows): `MIT`. Through `asobia-platform`
  (program icons as PNG): png (`MIT OR Apache-2.0`) with crc32fast, fdeflate, flate2 and
  miniz_oxide (`MIT OR Apache-2.0`, miniz_oxide also `Zlib`).
- resvg renders the icon PNGs when `assets/logo/build-ico.py` runs (`Apache-2.0 OR MIT`); it
  is not part of the build.
- `kit/qml/Shapes.qml` holds shape data ported from AndroidX Compose Material3
  (`MaterialShapes.kt`, Copyright 2024 The Android Open Source Project): that file is under
  **Apache-2.0 only**, marked with an SPDX header and the upstream notice.
- Fonts: Roboto Flex under the SIL Open Font License 1.1, Material Symbols Rounded under
  Apache-2.0. Both are subset (see `kit/assets/fonts/NOTICE.txt`); the license texts and the
  notice are in `kit/assets/fonts/` and must ship with the window.
- A release bundle (`windeployqt`, the allowlist of Qt DLLs, the LGPL package with the Qt
  sources link) is not set up yet.

## Not yet

- A CI job for `client/` (it needs Qt in CI).
- `cargo deny` and `cargo xtask check-deps` over `client/` (they cover the root workspace
  only; the client's dependencies are listed with their licenses in `Cargo.toml`).
- Live events beyond launches (job progress of saves), the bridge split of the client plan,
  covers and trailers from the daemon's own media cache (with the network).
- Play: a real Steam launch from the window was never run by a test (on purpose: the smoke
  test uses the fake daemon, which starts nothing). No way to stop following a game from the
  window yet (`jobs.cancel` is in the protocol).
- FFmpeg prints a file's details (with its path) to the window's stderr when a trailer opens;
  nothing of ours logs it, but a daemon that keeps the window's stderr must filter it.
- Trailers that skip a publisher's logo intro (the prototype started 4 s in); the daemon can
  cut that when it caches a trailer.
