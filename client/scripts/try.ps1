# Runs a copy of the latest client build, so an open window never locks the exe that the next
# `cargo build` wants to overwrite. The copy talks to the real daemon: it shows your Steam
# library (read-only; Steam is never started).
#
# Usage (from the client folder):  .\scripts\try.ps1
#
# The copy lives next to the build folders, in asobia-lab\try\<Qt version>, with a fresh
# asobia-daemon.exe next to it (built here from the workspace at the repository root, into the
# same target folder as the window). Each start refreshes both from the newest build; a copy
# that is still running (a window, or a daemon that has not stopped yet) is reused as it is and
# a note says so. The window starts the daemon itself when none runs; the daemon stops on its
# own 30 s after the last window closed.
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "No build yet: run cargo build --release first" }

$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
cargo build --release -p asobia-daemon --manifest-path (Join-Path $repo 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "The daemon did not build" }

$qtVersion = Split-Path (Split-Path $env:ASOBIA_QT_DIR -Parent) -Leaf
$tryDir = Join-Path (Split-Path (Split-Path $env:CARGO_TARGET_DIR -Parent) -Parent) "try\$qtVersion"
New-Item -ItemType Directory -Force -Path $tryDir | Out-Null

# Copies $from over $to when it is newer; a copy in use is left as it is, with a note.
function Update-Copy([string]$from, [string]$to, [string]$inUse) {
    $newer = -not (Test-Path $to) -or
        ((Get-Item $from).LastWriteTimeUtc -gt (Get-Item $to).LastWriteTimeUtc)
    if ($newer) {
        try {
            Copy-Item $from $to -Force -ErrorAction Stop
        } catch {
            $inUse
        }
    }
}

$tryExe = Join-Path $tryDir 'asobia-ui.exe'
Update-Copy $AsobiaUiExe $tryExe "The window copy is in use (a window is open); starting the copy you already have."
Update-Copy $AsobiaDaemonExe (Join-Path $tryDir 'asobia-daemon.exe') `
    "The daemon copy is in use (a daemon is still running); it is replaced on a later start, once it stopped."
& $tryExe
