# client: the Asobia window

The window of Asobia: Qt 6 Quick (QML) for everything you see, a thin Rust bridge
([cxx-qt](https://github.com/KDAB/cxx-qt) 0.10) underneath. It holds no game or save logic: it
shows what the daemon tells it and sends commands back over the daemon protocol
(`docs/spec/ipc.md`, crate `crates/asobia-rpc`).

**Status: skeleton.** There is no daemon yet, so the window starts a fake one in its own
process (`src/fake_daemon.rs`) and talks to it over the real protocol through an in-memory
transport. The fake knows a few made-up games and nothing else. The look is the approved
prototype `experiments/qt-material-ui`, moved into small modules.

## Layout

```text
client/
  Cargo.toml  build.rs      the app crate (QML module Asobia.App) and its build
  src/
    main.rs                 start-up: Qt, translation, QML engine
    backend.rs              Backend: the QML list model + the door to the daemon (cxx-qt bridge)
    daemon_link.rs          connect, hello, library.list (plain Rust, background thread)
    fake_daemon.rs          the stand-in daemon with made-up games
    library_rows.rs         rows of the grid: search, filter chips, sort (plain Rust)
    scheme.rs               Material colour schemes from a source colour
  cpp/translations.cpp      loads the .qm translation
  qml/
    Main.qml                the window: rail, pane, shared state, colour, game page
    Format.qml              numbers, dates and states in words (singleton)
    Smoke.qml               the headless smoke test
    pages/Library.qml       the library grid with search, sort and filters
    pages/Game.qml          the game page and the flying cover
    parts/GameCard.qml      one card of the grid
    parts/FallbackCover.qml generated cover for games without art
  kit/                      crate asobia-ui-kit: QML module Asobia.Kit, the design system
    qml/Theme.qml           every token: colour roles, corners, motion, type, timing
    qml/Spring.qml          the only way anything moves
    qml/Surface.qml         every pane and container
    qml/...                 buttons, chips, rail, search bar, snackbar, shapes
    assets/fonts/           Roboto Flex (OFL-1.1), Material Symbols Rounded (Apache-2.0)
  i18n/asobia_{en,ru}.ts    translations (strings are qsTrId ids)
  scripts/                  env.ps1, smoke.ps1, update-translations.ps1
```

Two QML modules on purpose: `Asobia.Kit` knows nothing about games, and an edit in the app's
QML does not rebuild the kit (spike S1 measured 3 minutes per QML edit in the one-module
prototype).

This folder is **not** part of the root Cargo workspace (it needs Qt to build); it has its own
small workspace (the app and the kit) with its own `Cargo.lock`.

## Building

Needs Windows with the MSVC build tools, Rust from `rust-toolchain.toml` and Qt 6.12 for
`msvc2022_64` (the base modules are enough; Qt Multimedia is not used yet). The project's Qt
lives under `%LOCALAPPDATA%\asobia-lab\tools\Qt\<version>\msvc2022_64` (installed with
aqtinstall, see the agent notes); any other Qt kit works through `ASOBIA_QT_DIR`.

```powershell
cd client
. .\scripts\env.ps1          # QMAKE, Qt in PATH, CARGO_TARGET_DIR outside the repo
cargo build --release
.\scripts\smoke.ps1          # headless check, exit code 0 = passed
& $AsobiaUiExe               # the real window
```

`env.ps1` changes only the current PowerShell session. Builds go to
`%LOCALAPPDATA%\asobia-lab\target\client\<Qt version>`, one folder per Qt version (cxx-qt
caches code generated for one Qt). The first build takes several minutes.

Tests of the plain-Rust parts: `cargo test --release` (same environment; it builds the Qt
parts too). The protocol itself is tested in the root workspace (`cargo test -p asobia-rpc`).

Settings by environment: `ASOBIA_LANG=ru|en` (default: the system language),
`ASOBIA_THEME=light`, `ASOBIA_WINDOW=1280x800`, `ASOBIA_LOG=<file>` (log lines also go there).

### The smoke test

`scripts/smoke.ps1` runs the window with `QT_QPA_PLATFORM=offscreen` (Qt renders in memory; no
window appears, nothing takes focus) and `ASOBIA_SMOKE=1`, which loads `qml/Smoke.qml`. It
checks that the backend answered over the protocol, the grid has a card per game, fonts and
translations loaded, the window took the start game's colours, a filter and its reset work,
and the game page opens and closes. Every check prints `PASS` or `FAIL`.

### Translations

Strings in QML are `qsTrId("area.name")` with the English text in a `//%` comment above it.
`scripts/update-translations.ps1` (Qt's `lupdate`) adds new ids to `i18n/*.ts`; translate them
there. `build.rs` compiles the `.ts` files with Qt's `lrelease` into the exe. Both tools only
run at build time.

## Rules for the QML

The QML rules of the agent notes apply; the short version:

- Qt 6 syntax only; no Qt Quick Controls; modules only from the allowlist below.
- No colours, corner radii, durations or font sizes as literals in screens: they are tokens in
  `Theme` (`kit/qml/Theme.qml`). Colour roles are named `content*`, not `on*`.
- Motion only through `Spring` (no `NumberAnimation`, `SpringAnimation`, `Behavior`).
- Containers are `Surface`s.
- Every interactive element has an accessible role and name, and a keyboard path.
- Every string through `qsTrId`; the kit takes its texts as properties from the app.
- **The flying cover keeps a constant size** and only moves and scales (`pages/Game.qml`).
  Resizing an image-filled `Shape` every frame leaks several MB per open in Qt 6.11.3 and
  still in 6.12.0 (spike S1). The same goes for any animated image-filled `Shape`.

## Licenses

- This code: `MIT OR Apache-2.0`, like the rest of Asobia.
- **Qt is used under LGPL-3.0, linked dynamically only** (the Qt DLLs next to the exe, so a user
  can swap in their own Qt build). Allowed Qt modules: Core, Gui, Qml, Quick (with Shapes and
  Effects), later Multimedia and Svg. The window imports only `QtQuick`, `QtQuick.Window`,
  `QtQuick.Shapes` and `QtQuick.Effects`. Modules available only under the GPL (Quick 3D,
  Graphs, Charts, Virtual Keyboard, Lottie and others) must never be imported.
- Qt's build tools (`qmake`, `moc`, `qmlcachegen`, `rcc`, `lrelease`, `lupdate`) run during the
  build and are not shipped.
- cxx-qt, cxx-qt-lib, cxx-qt-build: `MIT OR Apache-2.0`; material-colors: `MIT OR Apache-2.0`.
- Fonts: Roboto Flex under the SIL Open Font License 1.1, Material Symbols Rounded under
  Apache-2.0; their license texts are in `kit/assets/fonts/` and must ship with the window.
- A release bundle (`windeployqt`, the allowlist of Qt DLLs, the LGPL package with the Qt
  sources link) is not set up yet.
