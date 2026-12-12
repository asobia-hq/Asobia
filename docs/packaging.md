# Packaging the Windows release

This page explains what is in the release folder (and the zip made from it), why each part is
there, and how to rebuild it. The scripts live in `packaging/`.

## What is in the bundle

```
asobia-<version>-win64/
  asobia-ui.exe          the window (Qt Quick, Rust through cxx-qt)
  asobia-daemon.exe      the background program that holds the library, saves and launches
  asobia-plugin-steam.exe  the Steam provider in its own process, started by the daemon
                         (docs/spec/plugins.md); without it Steam runs inside the daemon
  asobia-plugin-epic.exe   the Epic provider in its own process, started by the daemon when
                         Epic's data folder is there; without it Epic runs inside the daemon
  asobia-signin.exe      the sign-in window (WebView2) the daemon starts for a store's sign-in
                         (docs/spec/sign-in-window.md); without it only the browser way works
  asobia.exe             the command line
  Qt6*.dll               Qt libraries, next to the exe
  avcodec/avformat/avutil/swresample/swscale-*.dll   FFmpeg, shipped by Qt Multimedia
  vcruntime140*.dll, msvcp140*.dll, concrt140.dll    Microsoft C++ runtime, app-local
  platforms/ imageformats/ iconengines/ multimedia/ networkinformation/ tls/   Qt plugins
  qml/                   the QML modules the window imports (QtQuick, Shapes, Effects,
                         Window, QtQml models, QtMultimedia)
  LICENSE-MIT, LICENSE-APACHE
  licenses/              see below
  SHA256SUMS             checksum of every file in the folder
```

The window's own QML, translations, fonts and icons are compiled into `asobia-ui.exe`.

## Why it looks like this: the LGPL

Asobia is `MIT OR Apache-2.0`. Qt is used under the LGPL-3.0, which allows that on three
conditions the bundle is built to meet:

1. **Qt stays replaceable.** Qt is only linked dynamically, as DLLs next to the exe. The
   script fails if `Qt6Core.dll` is not there.
2. **The license texts and the notice travel with the program.** `licenses/` holds the LGPL-3.0
   and GPL-3.0 texts, a "this program uses Qt X.Y.Z" notice with the exact source tag and
   archive address, and the replacement recipe (`licenses/Qt-NOTICE.txt`).
3. **The source of the Qt version is available.** The notice links the official source
   archive of that exact version. A copy of it is to be published next to the release (see
   "Not done yet").

Only Qt modules under the LGPL may be used. Some Qt modules are GPL-only (Quick 3D, Charts,
Graphs, Virtual Keyboard, Canvas Painter, Lottie, Quick Timeline, the Wayland compositor, the
QmlCompiler library), and one of them in the bundle would turn the window into a GPL
program. New GPL-only modules appear almost every Qt release, so a black list would go stale
unnoticed. Instead `packaging/qt-allowlist.txt` lists every file that may be in the bundle,
and `bundle.ps1` fails when any file is missing from that list. Adding a line needs a look at
the license of the module in the Qt sources.

### FFmpeg

Trailers are played by Qt Multimedia through its FFmpeg backend. Qt ships the FFmpeg
libraries built as LGPL. `bundle.ps1` reads the configure line out of `avcodec-*.dll` and
fails if it contains `--enable-gpl` or `--enable-nonfree` or is not a shared build, then
writes the line into `licenses/FFmpeg-NOTICE.txt` (the LGPL asks for it).
Qt's deprecated Windows media backend is left out; the window pins FFmpeg anyway.

### The `licenses/` folder

| File | What |
| --- | --- |
| `Qt-NOTICE.txt` | Qt version, source tag and archive, how to replace the DLLs |
| `FFmpeg-NOTICE.txt` | FFmpeg license, its configure line |
| `LGPL-3.0.txt`, `GPL-3.0.txt` | the license texts (kept in `packaging/licenses/`) |
| `qt-sbom/*.spdx.json` | what Qt says is inside its libraries (third-party code and its licenses) |
| `rust-crates.txt` | every Rust crate compiled in, its license, and the license texts shipped by the crates |
| font licenses | Roboto Flex (OFL-1.1), Material Symbols (Apache-2.0) |

`rust-crates.txt` is made by `packaging/crate-licenses.ps1` from `cargo tree` and
`cargo metadata` (build-only and test-only crates are left out); no extra tool is needed.

## Rebuilding

The release is built by CI (`.github/workflows/release.yml`) and only from there: a C++
program built by MSVC keeps absolute paths of the build machine inside it (`Q_ASSERT` and
friends), which `--remap-path-prefix` does not reach. `client/scripts/env.ps1` sets the
remapping for Rust and the `/d1trimfile` flags for C++; `bundle.ps1` then runs
`client/scripts/check-binary.ps1` on the four programs and looks for the build user's
name inside every DLL.

To try the same steps on a PC (the result is for looking at, not for handing out):

```powershell
# Qt 6.12.1 for MSVC with qtmultimedia and qtshadertools, as client/scripts/env.ps1 expects
cd client
. .\scripts\env.ps1                      # Qt, path remapping, target folder
cargo build --release --locked           # the window
cd ..
cargo build --release --locked -p asobia-daemon -p asobia-plugin-steam -p asobia-plugin-epic -p asobia-signin -p asobia-cli   # same target folder
.\packaging\bundle.ps1 -Zip              # folder and zip under <ASOBIA_LAB>\pack
```

Qt is installed without a Qt account by aqtinstall (pinned to 3.3.0). That version builds a
wrong repository path for Qt 6.8 and newer on Windows, so `packaging/aqt_patched.py` runs it
with a small fix; drop the file when aqtinstall fixes the path.

## Not done yet

- Signing (minisign) and build attestation: placeholders in the workflow.
- The Qt source archive as a release of its own (`qt-sources-<version>`), which the notice
  should point to. For now the notice links the official download.
- An installer, and the "About" screen with the same notices (v0.1 plan, M3).
- The CI job has never run on GitHub.
