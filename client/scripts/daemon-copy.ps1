# Builds asobia-daemon, its plugins (asobia-plugin-steam, asobia-plugin-epic; docs/spec/plugins.md) and
# its sign-in window (asobia-signin; docs/spec/sign-in-window.md) from the root workspace into the build folder ($env:CARGO_TARGET_DIR, next to asobia-ui.exe) and
# refreshes their copies in asobia-lab\try\<Qt version>, the daemon the
# try and live windows share (scripts/try.ps1, scripts/live.ps1). Dot-sourced by them after
# env.ps1; sets $TryDir and $TryDaemonExe and defines Update-Copy.
$repo = Split-Path (Split-Path $PSScriptRoot -Parent) -Parent
cargo build --release -p asobia-daemon -p asobia-plugin-steam -p asobia-plugin-epic -p asobia-signin --manifest-path (Join-Path $repo 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw "The daemon did not build" }

$qtVersion = Split-Path (Split-Path $env:ASOBIA_QT_DIR -Parent) -Leaf
$TryDir = Join-Path (Split-Path (Split-Path $env:CARGO_TARGET_DIR -Parent) -Parent) "try\$qtVersion"
New-Item -ItemType Directory -Force -Path $TryDir | Out-Null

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

$TryDaemonExe = Join-Path $TryDir 'asobia-daemon.exe'
Update-Copy $AsobiaDaemonExe $TryDaemonExe `
    "The daemon copy is in use (a daemon is still running); it is replaced on a later start, once it stopped."
# Next to the daemon, where it looks for it.
Update-Copy $AsobiaSteamPluginExe (Join-Path $TryDir 'asobia-plugin-steam.exe') `
    "The Steam plugin copy is in use (a daemon is still running); it is replaced on a later start, once it stopped."
Update-Copy $AsobiaEpicPluginExe (Join-Path $TryDir 'asobia-plugin-epic.exe') `
    "The Epic plugin copy is in use (a daemon is still running); it is replaced on a later start, once it stopped."
Update-Copy $AsobiaSignInExe (Join-Path $TryDir 'asobia-signin.exe') `
    "The sign-in window copy is in use (a sign-in is still open); it is replaced on a later start, once it closed."
