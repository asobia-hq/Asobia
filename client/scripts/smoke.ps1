# Headless smoke test of the window: runs the release build with QT_QPA_PLATFORM=offscreen
# (no window on any screen, no focus taken) and ASOBIA_SMOKE=1, which loads qml/Smoke.qml.
# Exit code 0 when every check passed. Build first: cargo build --release.
#
# Usage (from the client folder):
#   .\scripts\smoke.ps1 [-Lang ru|en] [-Fake normal|slow|fail|hostile|big] [-Seconds 240]
#   .\scripts\smoke.ps1 -All          every scenario, in English and Russian
param(
    [string]$Lang = 'en',
    [ValidateSet('normal', 'slow', 'fail', 'hostile', 'big')][string]$Fake = 'normal',
    [int]$Seconds = 240,
    [switch]$All
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
if (-not (Test-Path $AsobiaUiExe)) { throw "Not built yet: run cargo build --release" }

# Covers for the fake daemon (ASOBIA_FAKE_COVERS, see src/fake_daemon.rs): pictures made here,
# in the build folder, never real store art. Quiet Orbit gets a JPEG that is mostly orange,
# Clockwork Garden a PNG that is mostly green, each with a band of another colour; the smoke
# test checks that the window takes its colours from them (qml/Smoke.qml, "tint", keep the
# colours the same in both). Made once per build folder.
function New-SmokeCovers {
    $dir = Join-Path $env:CARGO_TARGET_DIR 'smoke-covers-v1'
    $covers = @(
        @{ Name = 'orbit.jpg'; Main = '#e0622a'; Band = '#1a2440'; Format = 'Jpeg' },
        @{ Name = 'garden.png'; Main = '#3f8f3a'; Band = '#f2ead8'; Format = 'Png' }
    )
    if (($covers | Where-Object { -not (Test-Path (Join-Path $dir $_.Name)) }).Count -eq 0) { return $dir }
    New-Item -ItemType Directory -Force $dir | Out-Null
    Add-Type -AssemblyName System.Drawing
    foreach ($c in $covers) {
        # Steam's portrait cover size.
        $bmp = [System.Drawing.Bitmap]::new(600, 900)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.Clear([System.Drawing.ColorTranslator]::FromHtml($c.Main))
            $band = [System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml($c.Band))
            $g.FillRectangle($band, 0, 640, 600, 260)
            $g.FillEllipse($band, 380, 90, 140, 140)
            $band.Dispose()
            $bmp.Save((Join-Path $dir $c.Name), [System.Drawing.Imaging.ImageFormat]::($c.Format))
        } finally {
            $g.Dispose()
            $bmp.Dispose()
        }
    }
    return $dir
}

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
    $env:ASOBIA_FAKE_COVERS = $covers
    # The fake daemon's growing online trailer (src/fake_stream.rs) is written here, in the
    # build folder; each run writes it anew.
    $env:ASOBIA_FAKE_STREAM = Join-Path $env:CARGO_TARGET_DIR 'smoke-stream'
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

$covers = New-SmokeCovers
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
