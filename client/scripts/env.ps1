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
# code generated for one Qt and must not mix versions.
$env:CARGO_TARGET_DIR = Join-Path $lab "target\client\$qtVersion"
if (-not $env:CARGO_BUILD_JOBS) { $env:CARGO_BUILD_JOBS = '3' }
# Qt DLLs and plugins (offscreen included) for running the exe straight from the target folder.
$qtBin = Join-Path $env:ASOBIA_QT_DIR 'bin'
if (-not ($env:PATH -split ';' -contains $qtBin)) { $env:PATH = "$qtBin;$env:PATH" }
$global:AsobiaUiExe = Join-Path $env:CARGO_TARGET_DIR 'release\asobia-ui.exe'
"Qt $qtVersion, target $env:CARGO_TARGET_DIR"
