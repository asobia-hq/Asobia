# The Alt+Tab check of the window's frame (Windows): builds the frame probe from the root
# workspace (crates/asobia-platform/examples/window_probe.rs) and runs it on the release window.
# The window starts far off-screen, cloaked and never activated, with the fake daemon: nothing
# shows on the screen and nothing takes the focus. The probe changes the window's size and
# state from outside (smaller, to the taskbar and back at another size, maximised and back,
# wider) and checks that the compositor's bounds hold the client area and that a picture of the
# window registered before each step (as Alt+Tab and the taskbar keep them) is not squeezed
# into the old size. Exit code 0 when every check passed. Build first: cargo build --release.
#
# Usage (from the client folder):
#   .\scripts\frame-probe.ps1 [-Pictures <folder>] [-SystemFrame]
param(
    # Where to save each step's two pictures (kept and fresh) as PNG files.
    [string]$Pictures,
    # Check the system frame (ASOBIA_FRAME=system) instead of the window's own.
    [switch]$SystemFrame
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "Not built yet: run cargo build --release" }
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
cargo build --release -p asobia-platform --example window_probe --manifest-path (Join-Path $repo 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "The frame probe did not build" }
$probe = Join-Path $env:CARGO_TARGET_DIR 'release\examples\window_probe.exe'
$frame = $env:ASOBIA_FRAME
try {
    if ($SystemFrame) { $env:ASOBIA_FRAME = 'system' }
    $probeArgs = @($AsobiaUiExe)
    if ($Pictures) { $probeArgs += $Pictures }
    & $probe @probeArgs
    $code = $LASTEXITCODE
} finally {
    $env:ASOBIA_FRAME = $frame
}
exit $code
