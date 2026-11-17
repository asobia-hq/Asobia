# Session-only environment for building and running the Asobia window.
# Nothing is persisted: no PATH, registry or user variables are changed.
#
# Usage (from the client folder):
#   . .\scripts\env.ps1                                  newest installed Qt 6.12.x
#   $env:ASOBIA_QT_DIR = '<Qt>\6.12.0\msvc2022_64'; . .\scripts\env.ps1
#
# Qt is looked up under %LOCALAPPDATA%\asobia-lab\tools\Qt (where aqtinstall put it) unless
# ASOBIA_QT_DIR points at a Qt kit folder (the one that holds bin\qmake.exe).
$lab = Join-Path $env:LOCALAPPDATA 'asobia-lab'
if (-not $env:ASOBIA_QT_DIR) {
    $qtRoot = Join-Path $lab 'tools\Qt'
    $newest = Get-ChildItem $qtRoot -Directory -Filter '6.12.*' -ErrorAction SilentlyContinue |
        Sort-Object { [version]$_.Name } | Select-Object -Last 1
    if (-not $newest) { throw "No Qt 6.12.x under $qtRoot; set ASOBIA_QT_DIR" }
    $env:ASOBIA_QT_DIR = Join-Path $newest.FullName 'msvc2022_64'
}
# cxx-qt-build finds Qt through qmake (QMAKE wins over PATH); build.rs finds lrelease next to it.
$env:QMAKE = Join-Path $env:ASOBIA_QT_DIR 'bin\qmake.exe'
$qtVersion = Split-Path (Split-Path $env:ASOBIA_QT_DIR -Parent) -Leaf
# Build output stays outside the repository, one folder per Qt version: cxx-qt-build caches
# code generated for one Qt and must not mix versions. A target folder set beforehand wins.
if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $lab "target\client\$qtVersion" }
# Keep the builder's folders out of the Rust code of the binary (panic locations, file!()).
# The C++ side does the same in build.rs; scripts/check-binary.ps1 checks both.
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$env:RUSTFLAGS = "--remap-path-prefix=$cargoHome=cargo --remap-path-prefix=$repo=asobia --remap-path-prefix=$env:USERPROFILE=home"
# The same for C++ compiled by dependencies' build scripts (cxx-qt-lib), which our build.rs
# flags do not reach: release defines and /d1trimfile for both slash spellings.
$trims = foreach ($p in $env:USERPROFILE, $repo) { "/d1trimfile:$p\"; "/d1trimfile:$($p.Replace('\', '/'))/" }
$env:CXXFLAGS = "/DQT_NO_DEBUG /DNDEBUG " + ($trims -join ' ')
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '3' }
# Qt DLLs and plugins (offscreen included) for running the exe straight from the target folder.
$qtBin = Join-Path $env:ASOBIA_QT_DIR 'bin'
if (-not ($env:PATH -split ';' -contains $qtBin)) { $env:PATH = "$qtBin;$env:PATH" }
$global:AsobiaUiExe = Join-Path $env:CARGO_TARGET_DIR 'release\asobia-ui.exe'
"Qt $qtVersion, target $env:CARGO_TARGET_DIR"
