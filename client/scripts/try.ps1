# Runs a copy of the latest client build, so an open window never locks the exe that the next
# `cargo build` wants to overwrite. The copy talks to the real daemon: it shows your Steam
# library and your own games. Only your press starts something: Play starts the game (a Steam
# game through Steam), Download opens Steam's install dialog.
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

. (Join-Path $PSScriptRoot 'daemon-copy.ps1')

$tryExe = Join-Path $TryDir 'asobia-ui.exe'
Update-Copy $AsobiaUiExe $tryExe "The window copy is in use (a window is open); starting the copy you already have."
& $tryExe
