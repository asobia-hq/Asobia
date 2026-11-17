# Checks that a built binary carries no trace of the machine it was built on: the user's
# profile folder (it holds the user name) and absolute paths to drives (build folders,
# headers). Run it on every binary before it leaves this computer.
#
# Usage: .\scripts\check-binary.ps1 [-Path <exe or dll>]     default: the release asobia-ui.exe
# Exit code 0 when clean; otherwise the hits are listed (with the profile folder shown as
# <profile>) and the exit code is 1.
param([string]$Path)
$ErrorActionPreference = 'Stop'
if (-not $Path) {
    . (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
    $Path = $AsobiaUiExe
}
if (-not (Test-Path $Path)) { throw "No such file: $Path" }
$bytes = [IO.File]::ReadAllBytes($Path)
# Read the bytes twice: as 8-bit text (char per byte) and as UTF-16 (Windows wide strings).
$texts = @{
    'ascii'  = [Text.Encoding]::GetEncoding(28591).GetString($bytes)
    'utf-16' = [Text.Encoding]::Unicode.GetString($bytes)
}
$profileDir = $env:USERPROFILE
$needles = @($profileDir, $profileDir.Replace('\', '/'), (Split-Path $profileDir -Leaf))
# An absolute path to a drive: a letter, a colon, a separator and a name.
$drivePath = [regex]'(?i)\b[a-z]:[\\/][a-z0-9_. -]{2,}[\\/][^\x00-\x1f"<>|]{2,}'
$hits = New-Object System.Collections.Generic.List[string]
foreach ($kind in $texts.Keys) {
    $text = $texts[$kind]
    foreach ($needle in $needles) {
        if ($needle -and $text.IndexOf($needle, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
            $hits.Add("$kind`: the profile folder or user name")
        }
    }
    foreach ($m in $drivePath.Matches($text) | Select-Object -First 20) {
        $shown = $m.Value
        if ($profileDir) { $shown = $shown.Replace($profileDir, '<profile>') }
        $hits.Add("$kind`: $($shown.Substring(0, [Math]::Min(120, $shown.Length)))")
    }
}
if ($hits.Count -eq 0) {
    "clean: $(Split-Path $Path -Leaf) ($($bytes.Length) bytes)"
    exit 0
}
"NOT clean: $(Split-Path $Path -Leaf)"
$hits | Sort-Object -Unique
exit 1
