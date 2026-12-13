# Starts Asobia as it is on the main branch: the window and the daemon built from the newest
# main commit, in a checkout and build folders of their own. Branch work, agents' builds and
# smoke runs never touch them, and an open window never blocks another build.
#
# Usage:  .\client\scripts\run-main.ps1              build when main moved, then start
#         .\client\scripts\run-main.ps1 -Rebuild     build even when nothing changed
#         .\client\scripts\run-main.ps1 -Shortcut    put an "Asobia (main)" icon on the desktop
#         .\client\scripts\run-main.ps1 -BuildOnly   build when main moved, start nothing
#
# Folders, all under the lab folder (ASOBIA_LAB, see env.ps1):
#   main\src           a detached git worktree of main, only for building (local edits there are lost)
#   target\main-app    its build output
#   main\app\<Qt>      the copy that runs: window, daemon and plugins of the last build that worked
# When a build fails, the last copy that worked starts, and the message says which commit it is.
# The copy talks to the real daemon like try.ps1: your Steam library and your own games.
param([switch]$Rebuild, [switch]$Shortcut, [switch]$BuildOnly)
$ErrorActionPreference = 'Stop'

$mainRepo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
if (-not $env:ASOBIA_LAB) { $env:ASOBIA_LAB = [Environment]::GetEnvironmentVariable('ASOBIA_LAB', 'User') }
if (-not $env:ASOBIA_LAB) { throw "ASOBIA_LAB is not set (the lab folder, see client/scripts/env.ps1)" }
$lab = $env:ASOBIA_LAB
$src = Join-Path $lab 'main\src'
$builtMark = Join-Path $lab 'main\built-commit.txt'

function Stop-WithKey([string]$message) {
    Write-Host $message -ForegroundColor Red
    Read-Host 'Press Enter to close'
    exit 1
}

# The checkout: made once, then moved to the newest main on every start.
if (-not (Test-Path (Join-Path $src '.git'))) {
    git -C $mainRepo worktree add --detach $src main
    if ($LASTEXITCODE -ne 0) { Stop-WithKey "Could not make the build checkout of main" }
}
git -C $src checkout --quiet --force --detach main
if ($LASTEXITCODE -ne 0) { Stop-WithKey "Could not move the build checkout to main" }
$commit = (git -C $src rev-parse --short HEAD).Trim()

# Its own build folder; env.ps1 keeps a target folder set beforehand.
$env:ASOBIA_QT_DIR = $null
. (Join-Path $src 'client\scripts\env.ps1') | Out-Null
$qtVersion = Split-Path (Split-Path $env:ASOBIA_QT_DIR -Parent) -Leaf
$env:CARGO_TARGET_DIR = Join-Path $lab "target\main-app\$qtVersion"
$app = Join-Path $lab "main\app\$qtVersion"
$appUi = Join-Path $app 'asobia-ui.exe'
$appDaemon = Join-Path $app 'asobia-daemon.exe'

if ($Shortcut) {
    $desktop = [Environment]::GetFolderPath('Desktop')
    $link = (New-Object -ComObject WScript.Shell).CreateShortcut((Join-Path $desktop 'Asobia (main).lnk'))
    $link.TargetPath = (Get-Command powershell.exe).Source
    $link.Arguments = "-NoProfile -ExecutionPolicy Bypass -File `"$PSCommandPath`""
    $link.WorkingDirectory = $mainRepo
    $link.IconLocation = Join-Path $mainRepo 'assets\logo\asobia.ico'
    $link.Description = 'Asobia from the main branch'
    $link.Save()
    "The icon is on the desktop."
    return
}

$built = if (Test-Path $builtMark) { (Get-Content $builtMark -Raw).Trim() } else { '' }
$failed = $null
if ($Rebuild -or $built -ne $commit -or -not (Test-Path $appUi)) {
    Write-Host "Building Asobia from main ($commit). The first build takes a while, later ones are quicker." -ForegroundColor Cyan
    $release = Join-Path $env:CARGO_TARGET_DIR 'release'
    Push-Location (Join-Path $src 'client')
    try {
        cargo build --release
        if ($LASTEXITCODE -ne 0) { $failed = 'the window' }
        if (-not $failed) {
            cargo build --release -p asobia-daemon -p asobia-plugin-steam -p asobia-plugin-epic -p asobia-signin `
                --manifest-path (Join-Path $src 'Cargo.toml')
            if ($LASTEXITCODE -ne 0) { $failed = 'the daemon' }
        }
    } finally {
        Pop-Location
    }
    if (-not $failed) {
        $running = Get-Process -Name 'asobia-ui', 'asobia-daemon' -ErrorAction SilentlyContinue |
            Where-Object { $_.Path -and $_.Path.StartsWith($app, [StringComparison]::OrdinalIgnoreCase) }
        if ($running) {
            Write-Host "The window or daemon of main is still running: close the window, wait half a minute for the daemon, then start again to get $commit." -ForegroundColor Yellow
        } else {
            New-Item -ItemType Directory -Force -Path $app | Out-Null
            # The sign-in window goes next to the daemon too: it looks for it only there.
            foreach ($exe in 'asobia-ui.exe', 'asobia-daemon.exe', 'asobia-plugin-steam.exe', 'asobia-plugin-epic.exe', 'asobia-signin.exe') {
                Copy-Item (Join-Path $release $exe) (Join-Path $app $exe) -Force
            }
            Set-Content -Path $builtMark -Value $commit -NoNewline
            $built = $commit
        }
    }
}

if ($BuildOnly) {
    if ($failed) { throw "Building $failed of main ($commit) failed" }
    "Main $built is ready in $app"
    return
}
if (-not (Test-Path $appUi)) { Stop-WithKey "Building $failed failed, and there is no earlier build to start." }
if ($failed) {
    Write-Host "Building $failed of main ($commit) failed; starting the last build that worked ($built)." -ForegroundColor Yellow
    Start-Sleep -Seconds 4
}

# The window starts this daemon when none runs yet.
$env:ASOBIA_DAEMON_PROGRAM = $appDaemon
Start-Process -FilePath $appUi -WorkingDirectory $app
