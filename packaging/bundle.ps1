# Builds the release folder (and, with -Zip, the archive) from already built programs:
#   asobia-ui.exe (the window), asobia-daemon.exe, asobia-plugin-steam.exe and
#   asobia-plugin-epic.exe (the Steam and Epic providers in their own process,
#   docs/spec/plugins.md), asobia-signin.exe (the sign-in window the daemon starts,
#   docs/spec/sign-in-window.md), asobia.exe (the command line).
#
# What it does, in order, and stops at the first problem:
#   1. copies the programs and runs windeployqt (Qt DLLs and plugins, the QML modules the
#      window imports) from the Qt that client/scripts/env.ps1 picks;
#   2. checks EVERY file against packaging/qt-allowlist.txt: a file nobody listed fails the
#      build, so a Qt module that is GPL-only (or any new one) cannot slip in unnoticed;
#   3. checks that the FFmpeg shipped with Qt Multimedia was configured as LGPL (no GPL or
#      nonfree switch) and keeps its configure line for the licenses folder;
#   4. writes licenses/ (LGPL and GPL texts, "uses Qt" notice with the exact source tag, the
#      FFmpeg notice, font licenses, the Rust crates list) and our own LICENSE-MIT and
#      LICENSE-APACHE next to the programs;
#   5. writes SHA256SUMS for every file and runs client/scripts/check-binary.ps1 on our
#      programs (no user name or build folder inside).
#
# Usage (from the repository root, after building; see docs/packaging.md):
#   .\packaging\bundle.ps1 [-Out <folder>] [-Zip]
#   .\packaging\bundle.ps1 -UiExe <..\asobia-ui.exe> -DaemonExe <..> -SteamPluginExe <..> -EpicPluginExe <..> -SignInExe <..> -CliExe <..>
# By default the six programs are looked up next to the window's exe (the folder
# client/scripts/env.ps1 builds into), and the result goes to <ASOBIA_LAB>\pack\<name>.
#
# A bundle made on a developer's PC is for looking at, never for handing out: releases come
# from CI. The script is the same.
param(
    [string]$UiExe,
    [string]$DaemonExe,
    [string]$SteamPluginExe,
    [string]$EpicPluginExe,
    [string]$SignInExe,
    [string]$CliExe,
    [string]$Out,
    [switch]$Zip
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent
$here = $PSScriptRoot

# env.ps1 picks the Qt (ASOBIA_QT_DIR), the lab folder and the default exe locations. It is
# dot-sourced from the client folder because it sets session variables only.
. (Join-Path $repo 'client\scripts\env.ps1') | Out-Null
if (-not $UiExe) { $UiExe = $AsobiaUiExe }
$binDir = Split-Path $UiExe -Parent
if (-not $DaemonExe) { $DaemonExe = Join-Path $binDir 'asobia-daemon.exe' }
# The daemon looks for its Steam plugin next to itself (without it, Steam runs inside the daemon).
if (-not $SteamPluginExe) { $SteamPluginExe = Join-Path $binDir 'asobia-plugin-steam.exe' }
# The same for its Epic plugin (without it, Epic runs inside the daemon).
if (-not $EpicPluginExe) { $EpicPluginExe = Join-Path $binDir 'asobia-plugin-epic.exe' }
# The daemon looks for its sign-in window next to itself (without it, only the browser way).
if (-not $SignInExe) { $SignInExe = Join-Path $binDir 'asobia-signin.exe' }
if (-not $CliExe) { $CliExe = Join-Path $binDir 'asobia.exe' }
foreach ($exe in $UiExe, $DaemonExe, $SteamPluginExe, $EpicPluginExe, $SignInExe, $CliExe) {
    if (-not (Test-Path $exe)) { throw "Not built: $exe (see docs/packaging.md)" }
}

$qtBin = Join-Path $env:ASOBIA_QT_DIR 'bin'
$qtVersion = (& (Join-Path $qtBin 'qmake.exe') -query QT_VERSION).Trim()
if ($LASTEXITCODE -ne 0 -or $qtVersion -notmatch '^\d+\.\d+\.\d+$' -or
    ($env:QT_VERSION -and $qtVersion -ne $env:QT_VERSION)) {
    throw 'Unexpected Qt kit version. Check ASOBIA_QT_DIR and QT_VERSION.'
}
$version = ((Get-Content (Join-Path $repo 'client\Cargo.toml')) |
    Where-Object { $_ -match '^version\s*=\s*"([^"]+)"' } | Select-Object -First 1) -replace '^version\s*=\s*"([^"]+)".*', '$1'
$name = "asobia-$version-win64"
if (-not $Out) {
    if (-not $env:ASOBIA_LAB) { throw 'Pass -Out <folder>: ASOBIA_LAB is not set, and the bundle must not land in the profile' }
    $Out = Join-Path $env:ASOBIA_LAB "pack\$name"
}
$Out = [IO.Path]::GetFullPath($Out)
if ($Out.StartsWith($repo, [StringComparison]::OrdinalIgnoreCase)) { throw "-Out must be outside the repository: $Out" }

# UTF-8 without the byte order mark that Windows PowerShell 5.1 adds with -Encoding UTF8.
function Write-Text([string]$Path, [string]$Text) {
    [IO.File]::WriteAllText($Path, $Text.Replace("`r`n", "`n"), (New-Object Text.UTF8Encoding $false))
}
function Step([string]$text) { Write-Host "== $text" }
function Fail([string]$text) { Write-Host "FAILED: $text" -ForegroundColor Red; exit 1 }

# ---- 1. programs and Qt --------------------------------------------------------------------
Step "bundle $name (Qt $qtVersion) -> $Out"
if (Test-Path $Out) { Remove-Item $Out -Recurse -Force }
New-Item $Out -ItemType Directory | Out-Null
Copy-Item $UiExe, $DaemonExe, $SteamPluginExe, $EpicPluginExe, $SignInExe, $CliExe $Out

# The window's QML is compiled into the exe, so windeployqt cannot find its imports by looking
# at the binary: it scans the QML sources instead. Choices (each keeps the bundle to what the
# window uses; the allow list is what makes them binding):
#   --no-translations           the window's own translations are inside the exe
#   --no-opengl-sw              no software OpenGL (Mesa); the window draws through Direct3D 11
#   --no-system-d3d-compiler    nor dxcompiler: shaders are compiled at build time (qsb)
#   --no-compiler-runtime       the C++ runtime is added below, as plain DLLs
#   --skip-plugin-types ...     QML debugger plugins (a debug port in a release) and touch input
#   --exclude-plugins ...       Qt Multimedia's deprecated Windows backend (the window pins
#                               FFmpeg, src/main.rs), the Direct2D platform plugin, and the TLS
#                               backend without certificates
$deploy = @(
    '--release', '--no-translations', '--no-opengl-sw', '--no-system-d3d-compiler',
    '--no-system-dxc-compiler', '--no-compiler-runtime',
    '--skip-plugin-types', 'qmltooling,generic',
    '--exclude-plugins', 'windowsmediaplugin,qdirect2d,qcertonlybackend',
    '--qmldir', (Join-Path $repo 'client\qml'),
    '--qmldir', (Join-Path $repo 'client\kit\qml'),
    '--dir', $Out,
    (Join-Path $Out 'asobia-ui.exe')
)
Step 'windeployqt'
& (Join-Path $qtBin 'windeployqt.exe') @deploy | Out-Null
if ($LASTEXITCODE -ne 0) { Fail "windeployqt exited with $LASTEXITCODE" }

# The Microsoft C++ runtime, app-local (the programs and Qt are built with MSVC). Taken from
# the Visual Studio installation on the build machine.
$crt = 'vcruntime140.dll', 'vcruntime140_1.dll', 'msvcp140.dll', 'msvcp140_1.dll', 'msvcp140_2.dll', 'concrt140.dll'
$vsRoots = @(
    ${env:VCToolsRedistDir},
    (Get-ChildItem "${env:ProgramFiles(x86)}\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*" -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d' } | Sort-Object { [version]$_.Name } | Select-Object -Last 1 -ExpandProperty FullName),
    (Get-ChildItem "${env:ProgramFiles}\Microsoft Visual Studio\*\*\VC\Redist\MSVC\*" -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d' } | Sort-Object { [version]$_.Name } | Select-Object -Last 1 -ExpandProperty FullName)
) | Where-Object { $_ -and (Test-Path $_) }
$crtDir = $vsRoots | ForEach-Object { Get-ChildItem (Join-Path $_ 'x64\Microsoft.VC*.CRT') -Directory -ErrorAction SilentlyContinue } |
    Select-Object -First 1
if (-not $crtDir) { Fail 'The Visual C++ runtime DLLs were not found (Visual Studio Build Tools, VC\Redist)' }
foreach ($dll in $crt) {
    $src = Join-Path $crtDir.FullName $dll
    if (-not (Test-Path -LiteralPath $src -PathType Leaf)) { Fail "Missing Visual C++ runtime file: $dll" }
    Copy-Item -LiteralPath $src -Destination $Out
}

# ---- 2. the allow list ---------------------------------------------------------------------
# Run now (fail fast, before anything is written) and again at the very end, so the folder that
# is zipped is exactly what the list allows, our own additions included.
$patterns = Get-Content (Join-Path $here 'qt-allowlist.txt') |
    ForEach-Object { ($_ -replace '#.*$', '').Trim() } | Where-Object { $_ }
function Test-AllowList([switch]$Final) {
    $used = @{}
    $stray = New-Object System.Collections.Generic.List[string]
    foreach ($f in (Get-ChildItem $Out -Recurse -File)) {
        $rel = $f.FullName.Substring($Out.Length).TrimStart('\', '/').Replace('\', '/')
        $hit = $patterns | Where-Object { $rel -like $_ } | Select-Object -First 1
        if ($hit) { $used[$hit] = $true } else { $stray.Add($rel) }
    }
    if ($stray.Count -gt 0) {
        Write-Host 'Files that are not on packaging/qt-allowlist.txt:' -ForegroundColor Red
        $stray | Sort-Object | ForEach-Object { Write-Host "  $_" }
        Fail 'Check the license of each module before adding it to the list (docs/packaging.md).'
    }
    $unused = $patterns | Where-Object { -not $used[$_] }
    if ($Final -and $unused) { Write-Host "note: allow list entries that matched nothing: $($unused -join ', ')" }
}
Step 'allow list'
Test-AllowList

# Qt must come as DLLs next to the exe (LGPL: the user can replace them), never linked in.
# A Qt DLL missing for the window means it was linked statically somewhere.
if (-not (Test-Path (Join-Path $Out 'Qt6Core.dll'))) { Fail 'Qt6Core.dll is not next to the programs (static Qt?)' }

# ---- 3. FFmpeg -----------------------------------------------------------------------------
Step 'FFmpeg configuration'
foreach ($lib in 'avcodec', 'avformat', 'avutil', 'swresample', 'swscale') {
    $files = @(Get-ChildItem -LiteralPath $Out -File -Filter "$lib-*.dll")
    if ($files.Count -ne 1) { Fail "Expected one FFmpeg library matching $lib-*.dll" }
    if ($lib -eq 'avcodec') { $avcodec = $files[0] }
}
$bytes = [IO.File]::ReadAllBytes($avcodec.FullName)
$latin = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
# libavcodec keeps its configure line as one string ("--prefix=... --enable-shared ...").
$m = [regex]::Match($latin, '--prefix=[ -~]{20,4000}')
if (-not $m.Success) { Fail 'The FFmpeg configure line was not found in avcodec' }
$ffConfigure = $m.Value.Trim()
if ($ffConfigure -match '--enable-(gpl|nonfree)') { Fail "FFmpeg was built with $($Matches[0]): not LGPL, cannot be shipped" }
if ($ffConfigure -notmatch '--enable-shared') { Fail 'FFmpeg is not a shared build: LGPL asks for replaceable libraries' }
$ffVersion = [regex]::Match($latin, 'FFmpeg version (\d+\.\d+(?:\.\d+)?)(?=[\x00 ])').Groups[1].Value
$mediaSbom = Join-Path $env:ASOBIA_QT_DIR "sbom\qtmultimedia-$qtVersion.spdx.json"
$ffmpeg = @((Get-Content -LiteralPath $mediaSbom -Raw -Encoding utf8 | ConvertFrom-Json).packages |
    Where-Object name -eq 'FFmpeg')
if (-not $ffVersion -or $ffmpeg.Count -ne 1 -or $ffmpeg[0].versionInfo -ne $ffVersion -or
    $ffmpeg[0].downloadLocation -ne "https://ffmpeg.org/releases/ffmpeg-$ffVersion.tar.gz") {
    Fail 'Cannot match the FFmpeg binary to the Qt Multimedia source record.'
}

# ---- 4. licenses ---------------------------------------------------------------------------
Step 'licenses'
$lic = Join-Path $Out 'licenses'
New-Item $lic -ItemType Directory | Out-Null
Copy-Item (Join-Path $repo 'LICENSE-MIT'), (Join-Path $repo 'LICENSE-APACHE') $Out
foreach ($text in 'LGPL-2.1.txt', 'LGPL-3.0.txt', 'GPL-3.0.txt', 'FFmpeg-LICENSES.txt',
        'KDAB-NOTICE.txt', 'Qt-THIRD-PARTY.txt', 'WebView2-NOTICE.txt', 'WebView2-SDK-NOTICE.txt') {
    Copy-Item -LiteralPath (Join-Path $here "licenses\$text") -Destination $lic
}
$fonts = Join-Path $repo 'client\kit\assets\fonts'
Copy-Item (Join-Path $fonts 'RobotoFlex-OFL.txt') (Join-Path $lic 'Roboto-Flex-OFL-1.1.txt')
Copy-Item (Join-Path $fonts 'MaterialSymbols-LICENSE.txt') (Join-Path $lic 'Material-Symbols-Apache-2.0.txt')
Copy-Item (Join-Path $fonts 'NOTICE.txt') (Join-Path $lic 'fonts-NOTICE.txt')

$qtMinor = ($qtVersion -split '\.')[0..1] -join '.'
$qtTag = "v$qtVersion"
$qtSources = "https://download.qt.io/official_releases/qt/$qtMinor/$qtVersion/single/qt-everywhere-src-$qtVersion.tar.xz"
$qtNotice = @"
Qt $qtVersion
============

Asobia (MIT OR Apache-2.0) uses the Qt toolkit, version $qtVersion, under the GNU Lesser General
Public License version 3 (LGPL-3.0, licenses/LGPL-3.0.txt, which refers to the GPL-3.0 text
in licenses/GPL-3.0.txt). The Qt libraries are the *.dll files and the plugin folders next to
asobia-ui.exe. Qt is linked dynamically and nothing of it is modified: you may replace these
DLLs with your own build of the same Qt version and the window will use them.

Qt modules in this package: Core, Gui, Qml, Quick (with Shapes and Effects), Multimedia (its
FFmpeg backend), ShaderTools-built shaders, Svg (image format plugin), Network (needed by
Multimedia) and the Qt platform, style and image-format plugins listed in
packaging/qt-allowlist.txt of the source repository. Modules that are GPL-only are not used.

Qt source code, the exact version used:
  tag $qtTag of https://code.qt.io/cgit/qt/qt5.git/
  $qtSources

How to replace Qt: install the same Qt version (aqtinstall, or the Qt installer; modules
qtmultimedia and qtshadertools), build or fetch your Qt $qtVersion for MSVC x64, and copy its
bin\Qt6*.dll, plugins\ and qml\ over the files next to asobia-ui.exe. docs/packaging.md in the
repository describes how this package is made.

See Qt-THIRD-PARTY.txt for attribution and license texts for libraries used by Qt.
Qt is a trademark of The Qt Company Ltd. Asobia is not affiliated with it.
"@
Write-Text (Join-Path $lic 'Qt-NOTICE.txt') $qtNotice

$ffNotice = @"
FFmpeg
======

FFmpeg $ffVersion, $($ffmpeg[0].copyrightText)
Qt Multimedia plays trailers with the FFmpeg shared libraries supplied by Qt $qtVersion.
You can replace avcodec, avformat, avutil, swresample and swscale next to asobia-ui.exe
with compatible DLLs of your own. See licenses/LGPL-2.1.txt (LGPL 2.1 or later).
Qt lists the following licenses for FFmpeg and its components:
$($ffmpeg[0].licenseConcluded)
See licenses/FFmpeg-LICENSES.txt for the additional notices and license texts.
https://doc.qt.io/qt-$qtMinor/qtmultimedia-attribution-ffmpeg.html

FFmpeg upstream source code: $($ffmpeg[0].downloadLocation)
Project page: https://ffmpeg.org/

The configuration line of the shipped libraries (read from avcodec at the time this package
was made):

$ffConfigure

FFmpeg is a trademark of Fabrice Bellard, originator of the FFmpeg project.
"@
Write-Text (Join-Path $lic 'FFmpeg-NOTICE.txt') $ffNotice

# What Qt itself says it contains (third-party code inside its libraries, with licenses): the
# SBOM files Qt installs, for the modules that are shipped.
$sbomOut = Join-Path $lic 'qt-sbom'
New-Item $sbomOut -ItemType Directory | Out-Null
foreach ($module in 'qtbase', 'qtdeclarative', 'qtmultimedia', 'qtshadertools', 'qtsvg') {
    $sbom = Join-Path $env:ASOBIA_QT_DIR "sbom\$module-$qtVersion.spdx.json"
    Copy-Item -LiteralPath $sbom -Destination $sbomOut
}

& (Join-Path $here 'crate-licenses.ps1') -Out (Join-Path $lic 'rust-crates.txt')
if ($LASTEXITCODE -ne 0) { Fail 'crate-licenses.ps1 failed' }

@"
Licenses in this package
========================

LICENSE-MIT, LICENSE-APACHE     Asobia itself: MIT OR Apache-2.0 (pick either one).
licenses\Qt-NOTICE.txt          Qt $qtVersion (LGPL-3.0), where its source is, how to replace it.
licenses\Qt-THIRD-PARTY.txt     Credits and license texts for third-party components in Qt.
licenses\FFmpeg-NOTICE.txt      FFmpeg (LGPL), its configuration line.
licenses\FFmpeg-LICENSES.txt    Additional licenses from Qt Multimedia.
licenses\LGPL-2.1.txt           GNU Lesser General Public License 2.1.
licenses\WebView2-NOTICE.txt    Microsoft WebView2 Loader in the sign-in window.
licenses\WebView2-SDK-NOTICE.txt  Third-party notices from the complete Microsoft SDK.
licenses\KDAB-NOTICE.txt        MIT notices for CXX-Qt and clang-format.
licenses\LGPL-3.0.txt           GNU Lesser General Public License 3.
licenses\GPL-3.0.txt            GNU General Public License 3 (the LGPL builds on it).
licenses\qt-sbom\               What Qt says is inside its libraries (SPDX, JSON).
licenses\rust-crates.txt        Rust libraries compiled into the programs, with their licenses.
licenses\Roboto-Flex-OFL-1.1.txt, Material-Symbols-Apache-2.0.txt, fonts-NOTICE.txt
                                The two fonts inside asobia-ui.exe.
SHA256SUMS                      Checksums of every file here (sha256sum --check SHA256SUMS).
"@ | ForEach-Object { Write-Text (Join-Path $lic 'README.txt') $_ }

# ---- 5. checksums and the anonymity check --------------------------------------------------
Step 'checksums'
$sums = foreach ($f in (Get-ChildItem $Out -Recurse -File | Sort-Object FullName)) {
    $rel = $f.FullName.Substring($Out.Length).TrimStart('\', '/').Replace('\', '/')
    '{0} *{1}' -f (Get-FileHash $f.FullName -Algorithm SHA256).Hash.ToLower(), $rel
}
# LF endings so `sha256sum --check` reads the file on any system.
[IO.File]::WriteAllText((Join-Path $Out 'SHA256SUMS'), (($sums -join "`n") + "`n"), (New-Object Text.UTF8Encoding $false))

Step 'allow list, final'
Test-AllowList -Final

Step 'check-binary (our programs)'
$dirty = $false
foreach ($exe in 'asobia-ui.exe', 'asobia-daemon.exe', 'asobia-plugin-steam.exe', 'asobia-plugin-epic.exe', 'asobia-signin.exe', 'asobia.exe') {
    & (Join-Path $repo 'client\scripts\check-binary.ps1') -Path (Join-Path $Out $exe)
    if ($LASTEXITCODE -ne 0) { $dirty = $true }
}
# Qt and FFmpeg carry their makers' build paths (not ours), so they only get the user-name
# check: the profile folder of whoever builds this must not be inside anything shipped.
$needles = @($env:USERPROFILE, $env:USERPROFILE.Replace('\', '/'), (Split-Path $env:USERPROFILE -Leaf)) | Where-Object { $_ }
foreach ($f in (Get-ChildItem $Out -Recurse -File -Include *.dll, *.exe)) {
    $text = [Text.Encoding]::GetEncoding(28591).GetString([IO.File]::ReadAllBytes($f.FullName))
    $textW = [Text.Encoding]::Unicode.GetString([IO.File]::ReadAllBytes($f.FullName))
    foreach ($n in $needles) {
        if ($text.IndexOf($n, [StringComparison]::OrdinalIgnoreCase) -ge 0 -or
            $textW.IndexOf($n, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            Write-Host "the profile folder or user name is inside $($f.Name)" -ForegroundColor Red
            $dirty = $true
            break
        }
    }
}
if ($dirty) { Fail 'A program carries a trace of the machine it was built on (see above)' }

if ($Zip) {
    Step 'zip'
    $archive = "$Out.zip"
    if (Test-Path $archive) { Remove-Item $archive }
    Compress-Archive -Path $Out -DestinationPath $archive -CompressionLevel Optimal
    $zipHash = (Get-FileHash $archive -Algorithm SHA256).Hash.ToLower()
    "$zipHash *$(Split-Path $archive -Leaf)" | Set-Content "$archive.sha256" -Encoding ASCII
    "archive: $archive ($([math]::Round((Get-Item $archive).Length / 1MB, 1)) MiB)"
}

$all = Get-ChildItem $Out -Recurse -File
"OK: $($all.Count) files, $([math]::Round(($all | Measure-Object Length -Sum).Sum / 1MB, 1)) MiB -> $Out"
