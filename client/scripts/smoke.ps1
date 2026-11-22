# Headless smoke test of the window: runs the release build with QT_QPA_PLATFORM=offscreen
# (no window on any screen, no focus taken) and ASOBIA_SMOKE=1, which loads qml/Smoke.qml.
# Exit code 0 when every check passed. Build first: cargo build --release.
#
# Usage (from the client folder):
#   .\scripts\smoke.ps1 [-Lang ru|en] [-Fake normal|slow|fail|hostile|big] [-Seconds 180]
#   .\scripts\smoke.ps1 -All          every scenario, in English and Russian
param(
    [string]$Lang = 'en',
    [ValidateSet('normal', 'slow', 'fail', 'hostile', 'big')][string]$Fake = 'normal',
    [int]$Seconds = 180,
    [switch]$All
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "Not built yet: run cargo build --release" }

function Invoke-Smoke([string]$lang, [string]$fake) {
    # A log file of its own per run, so parallel or repeated runs never mix.
    $log = Join-Path $env:TEMP ("asobia-ui-smoke-{0}-{1}-{2}.log" -f $fake, $lang, [guid]::NewGuid().ToString('N'))
    $env:QT_QPA_PLATFORM = 'offscreen'
    $env:ASOBIA_SMOKE = '1'
    $env:ASOBIA_LANG = $lang
    $env:ASOBIA_LOG = $log
    $env:ASOBIA_FAKE = if ($fake -eq 'normal') { '' } else { $fake }
    # Always the fake daemon in this process: the smoke test never starts or meets a real
    # daemon, so it never reads the real Steam.
    $env:ASOBIA_DAEMON = 'fake'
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
    "=== $fake / $lang"
    "--- Qt messages (warnings and errors from QML) ---"
    Get-Content "$log.stderr" -ErrorAction SilentlyContinue |
        Where-Object { $_ -notmatch '^\[ *[0-9.]+ ms\]' -and $_ -notmatch 'QFontDatabase|Qt no longer ships fonts' } |
        Select-Object -First 60
    "--- log ---"
    Get-Content $log -ErrorAction SilentlyContinue
    "exit code: $($p.ExitCode)"
    return $p.ExitCode
}

if ($All) {
    $failed = 0
    foreach ($fake in 'normal', 'slow', 'fail', 'hostile', 'big') {
        foreach ($lang in 'en', 'ru') {
            $out = Invoke-Smoke $lang $fake
            $out | Select-Object -SkipLast 1
            if ($out[-1] -ne 0) { $failed += 1 }
        }
    }
    "scenarios failed: $failed"
    exit $failed
}
$out = Invoke-Smoke $Lang $Fake
$out | Select-Object -SkipLast 1
exit $out[-1]
