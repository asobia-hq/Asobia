# The live mode for working on the look: the window with your Steam library (read-only, the
# same daemon as try.ps1), and an edit to any QML file of the window shows in it about a
# second later, without a rebuild. See client/README.md, "Changing the look live".
#
# Usage (from the client folder):
#   .\scripts\live.ps1           your library
#   .\scripts\live.ps1 -Fake     the made-up games of the smoke test, no daemon
#
# Builds the window with the feature qml-live into its own folder (asobia-lab\target\live), so
# the usual build, the smoke test and try.ps1 never get it. Messages of the live mode (what
# reloaded, QML errors with file and line) come in this terminal. A new QML file, Rust, C++,
# shaders or new strings need a restart of this script (it rebuilds).
param([switch]$Fake)
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null

$names = 'CARGO_TARGET_DIR', 'ASOBIA_QML_LIVE', 'ASOBIA_QML_LIVE_MIRROR', 'ASOBIA_DAEMON', 'ASOBIA_DAEMON_PROGRAM'
$saved = @{}
foreach ($name in $names) { $saved[$name] = [Environment]::GetEnvironmentVariable($name) }
try {
    if (-not $Fake) {
        # Built into the usual folder (next to its window), run from the try copy.
        . (Join-Path $PSScriptRoot 'daemon-copy.ps1')
        $env:ASOBIA_DAEMON_PROGRAM = $TryDaemonExe
    } else {
        $env:ASOBIA_DAEMON = 'fake'
    }
    $env:CARGO_TARGET_DIR = Join-Path $lab "target\live\$qtVersion"
    cargo build --release --features qml-live
    if ($LASTEXITCODE -ne 0) { throw "The live window did not build" }
    $env:ASOBIA_QML_LIVE = Split-Path $PSScriptRoot -Parent
    $env:ASOBIA_QML_LIVE_MIRROR = Join-Path $lab 'live\qml'
    & (Join-Path $env:CARGO_TARGET_DIR 'release\asobia-ui.exe')
} finally {
    foreach ($name in $names) { [Environment]::SetEnvironmentVariable($name, $saved[$name]) }
}
