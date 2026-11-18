# Runs a copy of the latest client build, so an open window never locks the exe that the next
# `cargo build` wants to overwrite.
#
# Usage (from the client folder):  .\scripts\try.ps1
#
# The copy lives next to the build folders, in asobia-lab\try\<Qt version>. Each start refreshes it
# from the newest build; if the copy is still running (another window is open), the running copy
# is reused as it is and a note says so.
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "No build yet: run cargo build --release first" }

$qtVersion = Split-Path (Split-Path $env:ASOBIA_QT_DIR -Parent) -Leaf
$tryDir = Join-Path (Split-Path (Split-Path $env:CARGO_TARGET_DIR -Parent) -Parent) "try\$qtVersion"
New-Item -ItemType Directory -Force -Path $tryDir | Out-Null
$tryExe = Join-Path $tryDir 'asobia-ui.exe'

$newer = -not (Test-Path $tryExe) -or
    ((Get-Item $AsobiaUiExe).LastWriteTimeUtc -gt (Get-Item $tryExe).LastWriteTimeUtc)
if ($newer) {
    try {
        Copy-Item $AsobiaUiExe $tryExe -Force -ErrorAction Stop
    } catch {
        "The copy is in use (a window is open); starting the copy you already have."
    }
}
& $tryExe
