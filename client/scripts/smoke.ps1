# Headless smoke test of the window: runs the release build with QT_QPA_PLATFORM=offscreen
# (no window on any screen, no focus taken) and ASOBIA_SMOKE=1, which loads qml/Smoke.qml.
# Exit code 0 when every check passed. Build first: cargo build --release.
#
# Usage (from the client folder):
#   .\scripts\smoke.ps1 [normal|slow|fail|hostile|big] [-Lang ru|en] [-Seconds 480]
#   .\scripts\smoke.ps1 -All          every scenario, in English and Russian
#
# The ordinary scenario is followed by a check of the covers on the GPU (qml/SmokeCovers.qml):
# the walk itself renders in software, which draws none; then by the frames the download
# parts draw per state (ASOBIA_PROBE=jobs, qml/SmokeInstallKit.qml), on the GPU too.
param(
    # The scenario comes first: it is what a positional argument names, as above.
    [ValidateSet('normal', 'slow', 'fail', 'hostile', 'big')][string]$Fake = 'normal',
    [string]$Lang = 'en',
    [int]$Seconds = 480,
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
    New-Item -ItemType Directory -Force $dir | Out-Null
    Add-Type -AssemblyName System.Drawing
    foreach ($c in $covers | Where-Object { -not (Test-Path (Join-Path $dir $_.Name)) }) {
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
    New-SmokePictures $dir
    New-SmokeEpicArt $dir
    New-SmokeIcon $dir
    New-SmokeWide $dir
    return $dir
}

# The pictures of the fake Epic game (src/fake_daemon.rs, Willow Pass): a tall cover (3:4, as
# Epic's) and a wide picture (16:9), made here, never store art. Each once per build folder.
function New-SmokeEpicArt([string]$dir) {
    $art = @(
        @{ Name = 'epic-tall.png'; W = 600; H = 800; Top = '#b5483b'; Bottom = '#3a1a1a'; Format = 'Png' },
        @{ Name = 'epic-wide.jpg'; W = 1920; H = 1080; Top = '#5a2a3a'; Bottom = '#c9743b'; Format = 'Jpeg' }
    )
    foreach ($a in $art | Where-Object { -not (Test-Path (Join-Path $dir $_.Name)) }) {
        $bmp = [System.Drawing.Bitmap]::new($a.W, $a.H)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $brush = [System.Drawing.Drawing2D.LinearGradientBrush]::new(
                [System.Drawing.Point]::new(0, 0), [System.Drawing.Point]::new(0, $a.H),
                [System.Drawing.ColorTranslator]::FromHtml($a.Top), [System.Drawing.ColorTranslator]::FromHtml($a.Bottom))
            $g.FillRectangle($brush, 0, 0, $a.W, $a.H)
            $brush.Dispose()
            $sun = [System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml('#ffd88f'))
            $g.FillEllipse($sun, [int]($a.W * 0.62), [int]($a.H * 0.18), [int]($a.H * 0.2), [int]($a.H * 0.2))
            $sun.Dispose()
            $bmp.Save((Join-Path $dir $a.Name), [System.Drawing.Imaging.ImageFormat]::($a.Format))
        } finally {
            $g.Dispose()
            $bmp.Dispose()
        }
    }
}

# The wide picture of one fake game (Saltwind Harbor) and the portrait Steam makes of such a
# picture: it over a ground of its own. The window must not take that for a cover
# (src/card_art/portrait.rs) and draws the game a card. Made once per build folder.
function New-SmokeWide([string]$dir) {
    $widePath = Join-Path $dir 'harbor-wide.png'
    $tallPath = Join-Path $dir 'harbor-made-up.png'
    if ((Test-Path $widePath) -and (Test-Path $tallPath)) { return }
    $hex = { param($c) [System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml($c)) }
    $wide = [System.Drawing.Bitmap]::new(460, 215)
    $tall = [System.Drawing.Bitmap]::new(600, 900)
    $g = [System.Drawing.Graphics]::FromImage($wide)
    $t = [System.Drawing.Graphics]::FromImage($tall)
    try {
        # Sky, sun, sea and a pier.
        $g.FillRectangle((& $hex '#1d5f6e'), 0, 0, 460, 215)
        $g.FillEllipse((& $hex '#ffd88f'), 300, 40, 90, 90)
        $g.FillRectangle((& $hex '#0f3a48'), 0, 130, 460, 85)
        $g.FillRectangle((& $hex '#e8b04a'), 0, 150, 190, 12)
        foreach ($x in 20, 70, 120, 170) { $g.FillRectangle((& $hex '#b5762e'), $x, 162, 8, 53) }
        $t.Clear([System.Drawing.ColorTranslator]::FromHtml('#12303a'))
        $t.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
        # Where Steam puts it: 33 of 150 parts of the width down.
        $t.DrawImage($wide, 0, 132, 600, 280)
        $wide.Save($widePath, [System.Drawing.Imaging.ImageFormat]::Png)
        $tall.Save($tallPath, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $g.Dispose(); $t.Dispose(); $wide.Dispose(); $tall.Dispose()
    }
}

# The program icon the fake daemon's added games get (src/fake_add.rs, `starfall-icon.png`):
# drawn here, a star on an amber rounded tile with a transparent edge, as a program's 256 px
# icon looks. Made once per build folder.
function New-SmokeIcon([string]$dir) {
    $path = Join-Path $dir 'starfall-icon.png'
    if (Test-Path $path) { return }
    $bmp = [System.Drawing.Bitmap]::new(256, 256)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    try {
        $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
        $g.Clear([System.Drawing.Color]::Transparent)
        $tile = [System.Drawing.Drawing2D.GraphicsPath]::new()
        $r = 56
        $tile.AddArc(16, 16, $r, $r, 180, 90); $tile.AddArc(240 - $r, 16, $r, $r, 270, 90)
        $tile.AddArc(240 - $r, 240 - $r, $r, $r, 0, 90); $tile.AddArc(16, 240 - $r, $r, $r, 90, 90)
        $tile.CloseFigure()
        $fill = [System.Drawing.Drawing2D.LinearGradientBrush]::new(
            [System.Drawing.Point]::new(0, 16), [System.Drawing.Point]::new(0, 240),
            [System.Drawing.ColorTranslator]::FromHtml('#f2b544'), [System.Drawing.ColorTranslator]::FromHtml('#d4851f'))
        $g.FillPath($fill, $tile)
        $points = for ($i = 0; $i -lt 10; $i++) {
            $a = -[Math]::PI / 2 + $i * [Math]::PI / 5
            $len = if ($i % 2 -eq 0) { 82 } else { 36 }
            [System.Drawing.PointF]::new(128 + $len * [Math]::Cos($a), 134 + $len * [Math]::Sin($a))
        }
        $star = [System.Drawing.SolidBrush]::new([System.Drawing.ColorTranslator]::FromHtml('#fff6e3'))
        $g.FillPolygon($star, [System.Drawing.PointF[]]$points)
        $fill.Dispose(); $star.Dispose(); $tile.Dispose()
        $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
    } finally {
        $g.Dispose()
        $bmp.Dispose()
    }
}

# The game page's pictures for the fake daemon (src/fake_daemon.rs, `game.get`), made here as
# well, never store art: heroes in Steam's hero size (1920 x 620), a dusk sky with hills and
# a sun or a comet, its busy part on the right (the page fades the left into its colour);
# logos as the game's title in outlined capitals on a transparent background, cut to the
# letters (Steam's logo.png is a transparent PNG too). Each is made once per build folder.
function New-SmokePictures([string]$dir) {
    $heroes = @(
        @{ Name = 'lantern-hero.jpg'; Sky = '#173a4a'; Glow = '#f0a46a'; Sun = '#ffd88f'; Hills = '#2b5d63', '#1a3d44', '#0f262b'; Lights = $true },
        @{ Name = 'comet-hero.jpg'; Sky = '#2a1838'; Glow = '#d0603e'; Sun = '#fff1dc'; Hills = '#6b2f3c', '#46202f', '#26121d'; Comet = $true },
        @{ Name = 'moss-hero.jpg'; Sky = '#c9d6c0'; Glow = '#f3f0dc'; Sun = '#fffbe9'; Hills = '#86a06a', '#5d7a3a', '#33461f' }
    )
    $logos = @(
        @{ Name = 'lantern-logo.png'; Text = "LANTERN`nTIDE"; Fill = '#ffe3a8'; Line = '#3a2412' },
        @{ Name = 'comet-logo.png'; Text = 'PAPER COMET'; Fill = '#fff4e6'; Line = '#5a1a26' },
        @{ Name = 'saltwind-logo.png'; Text = 'SALTWIND HARBOR'; Fill = '#f7d27a'; Line = '#2b2208' },
        # The Epic game's logo, as the daemon gives it from the Epic store page.
        @{ Name = 'willow-logo.png'; Text = 'WILLOW PASS'; Fill = '#f4d9b8'; Line = '#3a1a1a' }
    )
    $color = { param($hex) [System.Drawing.ColorTranslator]::FromHtml($hex) }
    foreach ($h in $heroes | Where-Object { -not (Test-Path (Join-Path $dir $_.Name)) }) {
        $bmp = [System.Drawing.Bitmap]::new(1920, 620)
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
            $sky = [System.Drawing.Drawing2D.LinearGradientBrush]::new(
                [System.Drawing.Point]::new(0, 0), [System.Drawing.Point]::new(0, 620),
                (& $color $h.Sky), (& $color $h.Glow))
            $g.FillRectangle($sky, 0, 0, 1920, 620)
            $sky.Dispose()
            $sun = [System.Drawing.SolidBrush]::new((& $color $h.Sun))
            $g.FillEllipse($sun, 1380, 150, 190, 190)
            if ($h.Comet) {
                $tail = [System.Drawing.Drawing2D.LinearGradientBrush]::new(
                    [System.Drawing.Point]::new(980, 60), [System.Drawing.Point]::new(1380, 250),
                    [System.Drawing.Color]::FromArgb(0, 255, 255, 255), [System.Drawing.Color]::FromArgb(220, 255, 244, 230))
                $g.FillPolygon($tail, [System.Drawing.Point[]]@(
                        [System.Drawing.Point]::new(980, 40), [System.Drawing.Point]::new(1400, 230),
                        [System.Drawing.Point]::new(1380, 262), [System.Drawing.Point]::new(980, 70)))
                $tail.Dispose()
                $g.FillEllipse($sun, 1360, 216, 52, 52)
            }
            $sun.Dispose()
            # Three ranges of hills, the far one first.
            $level = 0
            foreach ($tone in $h.Hills) {
                $base = 330 + 90 * $level
                $points = [System.Collections.Generic.List[System.Drawing.Point]]::new()
                $points.Add([System.Drawing.Point]::new(0, 620))
                for ($x = 0; $x -le 1920; $x += 60) {
                    $y = $base + [int](40 * [Math]::Sin(($x + 400 * $level) / (170 + 40 * $level)) + 22 * [Math]::Sin($x / 61.0))
                    $points.Add([System.Drawing.Point]::new($x, $y))
                }
                $points.Add([System.Drawing.Point]::new(1920, 620))
                $brush = [System.Drawing.SolidBrush]::new((& $color $tone))
                $g.FillPolygon($brush, $points.ToArray())
                $brush.Dispose()
                $level += 1
            }
            if ($h.Lights) {
                # Lanterns along the near shore.
                $glow = [System.Drawing.SolidBrush]::new([System.Drawing.Color]::FromArgb(230, 255, 200, 120))
                foreach ($x in 1060, 1190, 1300, 1460, 1610, 1760) {
                    $g.FillEllipse($glow, $x, 470 + ($x % 37), 18, 18)
                }
                $glow.Dispose()
            }
            $bmp.Save((Join-Path $dir $h.Name), [System.Drawing.Imaging.ImageFormat]::Jpeg)
        } finally {
            $g.Dispose()
            $bmp.Dispose()
        }
    }
    foreach ($l in $logos | Where-Object { -not (Test-Path (Join-Path $dir $_.Name)) }) {
        $path = [System.Drawing.Drawing2D.GraphicsPath]::new()
        $family = [System.Drawing.FontFamily]::new('Georgia')
        $path.AddString($l.Text, $family, [int][System.Drawing.FontStyle]::Bold, 150,
            [System.Drawing.Point]::new(0, 0), [System.Drawing.StringFormat]::GenericTypographic)
        $box = $path.GetBounds()
        $pad = 12
        $bmp = [System.Drawing.Bitmap]::new([int]($box.Width + 2 * $pad), [int]($box.Height + 2 * $pad))
        $g = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $g.SmoothingMode = [System.Drawing.Drawing2D.SmoothingMode]::AntiAlias
            $g.Clear([System.Drawing.Color]::Transparent)
            $g.TranslateTransform($pad - $box.X, $pad - $box.Y)
            $pen = [System.Drawing.Pen]::new((& $color $l.Line), 10)
            $pen.LineJoin = [System.Drawing.Drawing2D.LineJoin]::Round
            $g.DrawPath($pen, $path)
            $fill = [System.Drawing.SolidBrush]::new((& $color $l.Fill))
            $g.FillPath($fill, $path)
            $pen.Dispose()
            $fill.Dispose()
            $bmp.Save((Join-Path $dir $l.Name), [System.Drawing.Imaging.ImageFormat]::Png)
        } finally {
            $g.Dispose()
            $bmp.Dispose()
            $path.Dispose()
            $family.Dispose()
        }
    }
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
    Get-Content "$log.stderr" -Encoding UTF8 -ErrorAction SilentlyContinue |
        Where-Object { $_ -notmatch '^\[ *[0-9.]+ ms\]' -and $_ -notmatch 'QFontDatabase|Qt no longer ships fonts' } |
        Select-Object -First 60
    "--- log ---"
    Get-Content $log -Encoding UTF8 -ErrorAction SilentlyContinue
    # QML's binding loops are warnings only, so the window runs on; the smoke run fails on any
    # (the game page's logo halo filled the author's log with one, 04.12.2026).
    $code = $p.ExitCode
    $loops = @(Get-Content "$log.stderr" -ErrorAction SilentlyContinue | Where-Object { $_ -match 'Binding loop detected' })
    if ($loops.Count -gt 0) {
        "FAIL qml: $($loops.Count) binding loop warning(s), the first: $($loops[0])"
        if ($code -eq 0) { $code = 1 }
    } else {
        "PASS qml: no binding loop warnings"
    }
    "exit code: $code"
    return $code
}

# The covers at every screen scale, drawn by the GPU with no window anywhere, on a 150 % screen
# for the cards' own decode width (qml/SmokeCovers.qml).
function Invoke-CoversCheck {
    $kept = $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND, $env:QT_SCALE_FACTOR
    $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND, $env:QT_SCALE_FACTOR = 'covers', 'rhi', '1.5'
    try {
        Invoke-Smoke 'en' 'normal'
    } finally {
        $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND, $env:QT_SCALE_FACTOR = $kept
    }
}

# The frames the download parts draw while their jobs tick, stand, pause, freeze and hide,
# on the GPU (ASOBIA_PROBE=jobs, qml/SmokeInstallKit.qml).
function Invoke-JobsCheck {
    $kept = $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND
    $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND = 'jobs', 'rhi'
    try {
        Invoke-Smoke 'en' 'normal'
    } finally {
        $env:ASOBIA_PROBE, $env:QT_QUICK_BACKEND = $kept
    }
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
    foreach ($check in 'Invoke-CoversCheck', 'Invoke-JobsCheck') {
        $out = & $check
        $out | Select-Object -SkipLast 1
        if ($out[-1] -ne 0) { $failed += 1 }
    }
    "scenarios failed: $failed"
    exit $failed
}
$out = Invoke-Smoke $Lang $Fake
$out | Select-Object -SkipLast 1
$code = $out[-1]
# Not when this run is itself one probe or bench (ASOBIA_PROBE, ASOBIA_BENCH set outside).
if ($Fake -eq 'normal' -and -not $env:ASOBIA_PROBE -and -not $env:ASOBIA_BENCH) {
    foreach ($check in 'Invoke-CoversCheck', 'Invoke-JobsCheck') {
        $out = & $check
        $out | Select-Object -SkipLast 1
        if ($code -eq 0) { $code = $out[-1] }
    }
}
exit $code
