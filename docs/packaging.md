# Packaging the Windows release

The Windows job makes a ZIP and a per-user installer from one checked release
folder. The scripts live in `packaging/`.

## Windows Setup

Run the release workflow manually or push a `v*` or `toji` tag. The workflow
uploads an `asobia-win64` artifact for 14 days. It does not publish a release.
The artifact contains `Asobia-<version>-win64-Setup.exe`, `asobia-<version>-win64.zip`
and one SHA-256 file for each. The version comes from the client manifest.
The installer and the About section in Settings share the name in
`client/release-name.txt`. The numeric version stays separate for Cargo and IPC.
Checksums detect corruption. The packages are currently unsigned.

Both packages require Windows x64 with the system-wide Microsoft Visual C++ v14
Redistributable (x64), version `14.44.35211.0` or later. Setup checks the
installed version and gives the user Microsoft's download link if the runtime
is missing or outdated. The user installs or updates it separately and reruns
Setup. For the ZIP, the user installs the runtime before starting
`asobia-ui.exe`. Microsoft's separate installer may ask for administrator
approval with either package. [Download the x64 runtime from Microsoft](https://aka.ms/vc14/vc_redist.x64.exe)

The GitHub-hosted Windows runner uses Inno Setup 6.3 or later in the 6.x series
to compile `asobia.iss`. The script checks the Inno Setup compiler's own version.
The English and Russian wizard installs for the current user without elevation.
Programs live in `%LOCALAPPDATA%\Programs\Asobia`. The Start menu shortcut
opens `asobia-ui.exe`. The desktop shortcut is optional. Existing shortcuts
are left in place. Close Asobia and let downloads finish before running Setup
again to replace the bundled files. There is no automatic updater.

Remove Asobia through Windows Settings, under Apps. The uninstaller only
removes installed files and shortcuts. The library, settings and copies of
saves under `%LOCALAPPDATA%\Asobia` stay on disk. Setup rejects another
destination, an occupied folder on first install, and directory junctions
in the application tree.

The CI job `setup` tests the wizard with two small test files on its own
runner. That job has no upload step. The release job repeats the tests
with the actual application before uploading either package.

`test-setup.ps1` exercises both languages in a fresh runner
profile. It tries to redirect Setup into test data with `/DIR`, `/LOADINF`,
and junctions at the destination and inside it. It also checks a locked
program, file hashes against the bundle, shortcut targets, reinstall and
uninstall. The test checks the bytes of the settings and save files and
looks for unexpected files and directories. It never opens the launcher
or connects to a game store.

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
  README.txt             first steps and the official Microsoft runtime link
  Qt6*.dll               Qt libraries, next to the exe
  avcodec/avformat/avutil/swresample/swscale-*.dll   FFmpeg, shipped by Qt Multimedia
  platforms/ imageformats/ iconengines/ multimedia/ networkinformation/ tls/   Qt plugins
  qml/                   the QML modules the window imports (QtQuick, Shapes, Effects,
                         Window, QtQml models, QtMultimedia)
  LICENSE-MIT, LICENSE-APACHE
  licenses/              see below
  SHA256SUMS             checksum of every file in the folder
```

The window's own QML, translations, fonts and icons are compiled into `asobia-ui.exe`.
The bundled Qt libraries and the WebView2 loader linked into `asobia-signin.exe`
are separate from the system Visual C++ runtime.

## Why it looks like this: the LGPL

Asobia is `MIT OR Apache-2.0`. The package uses Qt under LGPL-3.0.
These are the packaging checks and the source distribution work still required.

1. **Qt stays replaceable.** Qt is only linked dynamically, as DLLs next to the exe. The
   script fails if `Qt6Core.dll` is not there.
2. **The license texts and the notice travel with the program.** `licenses/` holds the LGPL-3.0
   and GPL-3.0 texts, a "this program uses Qt X.Y.Z" notice with the exact source tag and
   archive address, and the replacement recipe (`licenses/Qt-NOTICE.txt`).
3. **Source distribution needs a separate check.** The notice links the
   [upstream archive](https://download.qt.io/official_releases/qt/6.12/6.12.1/single/)
   for the exact version. This workflow does not distribute source archives.

Only Qt modules under the LGPL may be used. Some Qt modules are GPL-only (Quick 3D, Charts,
Graphs, Virtual Keyboard, Canvas Painter, Lottie, Quick Timeline, the Wayland compositor, the
QmlCompiler library). The file `packaging/qt-allowlist.txt` lists permitted files.
The build fails on an unlisted file. Before adding an entry, check the license
of the module in the corresponding Qt source tag.

### FFmpeg

Qt Multimedia plays trailers through [FFmpeg](https://doc.qt.io/qt-6.12/qtmultimedia-attribution-ffmpeg.html).
The script requires all five FFmpeg DLLs and checks the version string in
`avcodec-*.dll` against Qt Multimedia's SPDX inventory. It requires
`--enable-shared` and rejects `--enable-gpl` and `--enable-nonfree`.
The notice includes the configuration and the upstream source URL reported by Qt.
The additional notices come from `src/3rdparty/ffmpeg` and `LICENSES` in the
[Qt Multimedia source archive](https://download.qt.io/official_releases/qt/6.12/6.12.1/submodules/qtmultimedia-everywhere-src-6.12.1.tar.xz).
For this build, the [Windows build recipe](https://code.qt.io/cgit/qt/qt5.git/tree/coin/provisioning/common/windows/install-ffmpeg-common.ps1?h=v6.12.1)
uses [FFmpeg 9.0.2](https://ffmpeg.org/releases/ffmpeg-9.0.2.tar.gz).
Check these notices and the recipe again when updating Qt.

### WebView2

The MSVC build of `asobia-signin.exe` links Microsoft's WebView2 loader
statically through `webview2-com-sys`. The crate's Rust license is separate
from the [loader SDK license](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47/License).
The [bindings generator for crate 0.39.1](https://github.com/wravery/webview2-rs/blob/edc2caf886175ccaebe86078c9cfe1ae2a187328/crates/update-bindings/src/main.rs#L79)
selects SDK 1.0.3800.47, matching the accompanying x64 loader DLL.
The x64 static library matches `build/native/x64/WebView2LoaderStatic.lib`
from the [NuGet SDK](https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47)
byte for byte. The script checks its SHA-256. The package also carries the
SDK's full third-party notices, which cover more than the static loader.
The [WebView2 Runtime](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/distribution)
is a separate system dependency. Setup neither bundles nor installs it.

### The `licenses/` folder

| File | What |
| --- | --- |
| `Qt-NOTICE.txt` | Qt version, source tag and archive, how to replace the DLLs |
| `Qt-THIRD-PARTY.txt` | Credits and license texts from the Qt sources for the Windows modules and their dependencies |
| `FFmpeg-NOTICE.txt` | FFmpeg version, source, licenses and configuration |
| `FFmpeg-LICENSES.txt` | Additional FFmpeg attributions and license texts supplied by Qt |
| `WebView2-NOTICE.txt` | Microsoft loader copyright, conditions and disclaimer, plus the MIT license of the Rust bindings |
| `WebView2-SDK-NOTICE.txt` | Third-party notices from the complete Microsoft SDK |
| `KDAB-NOTICE.txt` | MIT notices for CXX-Qt and clang-format from their upstream repositories |
| `LGPL-2.1.txt`, `LGPL-3.0.txt`, `GPL-3.0.txt` | the license texts (kept in `packaging/licenses/`) |
| `qt-sbom/*.spdx.json` | what Qt says is inside its libraries (third-party code and its licenses) |
| `rust-crates.txt` | every Rust crate compiled in, its license, and the license texts shipped by the crates |
| font licenses | Roboto Flex (OFL-1.1), Material Symbols (Apache-2.0) |

`rust-crates.txt` is made by `packaging/crate-licenses.ps1` from `cargo tree` and
`cargo metadata` (build-only and test-only crates are left out); no extra tool is needed.

When updating Qt, match the deployed DLLs to the files in the kit's SPDX
documents. Start with the packages that contain those files, follow their
`DEPENDS_ON` relationships and include the private FFmpeg implementation
target. Check each attribution against its `qt_attribution.json` in the
matching source archive. Keep the referenced license files and copyright
statements in `Qt-THIRD-PARTY.txt`. The FFmpeg entries also refer to the
separate FFmpeg and LGPL texts.

## Rebuilding

The release is built by CI (`.github/workflows/release.yml`) and only from there: a C++
program built by MSVC keeps absolute paths of the build machine inside it (`Q_ASSERT` and
friends), which `--remap-path-prefix` does not reach. `client/scripts/env.ps1` sets the
remapping for Rust and the `/d1trimfile` flags for C++; `bundle.ps1` then runs
`client/scripts/check-binary.ps1` on the six programs and looks for the build user's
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

- Signing and build attestation.
- Before distribution, provide the corresponding sources and build materials
  for the shipped Qt and FFmpeg binaries. Check Qt's patches and third-party
  notices, including the additional licenses in FFmpeg's SPDX record.
- Review redistribution of the statically linked WebView2 loader.
- When dependency versions change, check the packaging warnings for crates
  missing license files and update the corresponding upstream notices.
- The "About" screen with the same notices (v0.1 plan, M3).
