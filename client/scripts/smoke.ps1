# Headless smoke test of the window: runs the release build with QT_QPA_PLATFORM=offscreen
# (no window on any screen, no focus taken) and ASOBIA_SMOKE=1, which loads qml/Smoke.qml.
# Exit code 0 when every check passed. Build first: cargo build --release.
#
# Usage (from the client folder): .\scripts\smoke.ps1 [-Lang ru|en] [-Seconds 60]
param(
    [string]$Lang = 'en',
    [int]$Seconds = 60
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "Not built yet: run cargo build --release" }

$log = Join-Path $env:TEMP "asobia-ui-smoke.log"
Remove-Item $log, "$log.stderr" -ErrorAction SilentlyContinue
$env:QT_QPA_PLATFORM = 'offscreen'
$env:ASOBIA_SMOKE = '1'
$env:ASOBIA_LANG = $Lang
$env:ASOBIA_LOG = $log
# Qt's own messages (QML warnings included) to stderr even without a console.
$env:QT_FORCE_STDERR_LOGGING = '1'

$p = Start-Process -FilePath $AsobiaUiExe -PassThru -NoNewWindow -RedirectStandardError "$log.stderr"
# Reading the handle now keeps the exit code available after the process ends.
$null = $p.Handle
try {
    $deadline = (Get-Date).AddSeconds($Seconds)
    while (-not $p.HasExited -and (Get-Date) -lt $deadline) { Start-Sleep -Milliseconds 250 }
} finally {
    # Only our own process is ever stopped.
    if (-not $p.HasExited) { Stop-Process -Id $p.Id -Force; "killed after $Seconds s" }
}
"--- Qt messages (warnings and errors from QML) ---"
Get-Content "$log.stderr" -ErrorAction SilentlyContinue |
    Where-Object { $_ -notmatch '^\[ *[0-9.]+ ms\]' } | Select-Object -First 60
"--- log ---"
Get-Content $log -ErrorAction SilentlyContinue
"exit code: $($p.ExitCode)"
exit $p.ExitCode
