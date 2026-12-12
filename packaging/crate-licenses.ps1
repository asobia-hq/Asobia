# Writes the list of Rust crates that end up in the release binaries, with their licenses and
# the license texts shipped in the crates themselves (MIT and BSD texts carry the copyright
# holder, so they must travel with the binary).
#
# Usage: .\packaging\crate-licenses.ps1 -Out <file>
#
# Which crates: what `cargo tree -e normal` reports for the shipped programs on the
# Windows target, so build scripts and dev-only crates are left out. The repository's own
# crates are left out too (their license is the LICENSE-MIT and LICENSE-APACHE shipped next
# to the binaries). Only the cargo command line and the crates' own files are read: no
# network (the crates are already in the local registry after a build) and nothing to install.
param(
    [Parameter(Mandatory)][string]$Out,
    [string]$Target = 'x86_64-pc-windows-msvc'
)
$ErrorActionPreference = 'Stop'
$repo = Split-Path $PSScriptRoot -Parent

# The programs and the workspace each one belongs to: the window has a workspace of its own.
$groups = @(
    @{ Dir = $repo; Packages = @('asobia-daemon', 'asobia-plugin-steam', 'asobia-plugin-epic', 'asobia-signin', 'asobia-cli') },
    @{ Dir = (Join-Path $repo 'client'); Packages = @('asobia-ui') }
)

# name -> version -> package record from `cargo metadata`
$crates = @{}
foreach ($g in $groups) {
    Push-Location $g.Dir
    try {
        $pkgArgs = $g.Packages | ForEach-Object { '-p'; $_ }
        $tree = & cargo tree --locked -e normal --prefix none --target $Target -f '{p}' @pkgArgs
        if ($LASTEXITCODE -ne 0) { throw "cargo tree failed in $($g.Dir)" }
        $metadata = (& cargo metadata --locked --format-version 1 --filter-platform $Target) -join "`n" |
            ConvertFrom-Json
        if ($LASTEXITCODE -ne 0) { throw "cargo metadata failed in $($g.Dir)" }
    } finally { Pop-Location }
    $byKey = @{}
    foreach ($p in $metadata.packages) { $byKey["$($p.name) $($p.version)"] = $p }
    foreach ($line in $tree) {
        # "name v1.2.3", "name v1.2.3 (path)", "name v1.2.3 (*)" ...
        if ($line -notmatch '^(\S+) v(\S+)') { continue }
        $pkg = $byKey["$($Matches[1]) $($Matches[2])"]
        if (-not $pkg) { throw "cargo tree lists $line, but cargo metadata does not know it" }
        if (-not $pkg.source) { continue }  # a path crate of this repository
        $crates["$($pkg.name) $($pkg.version)"] = $pkg
    }
}

$textNames = [regex]'(?i)^(licen[cs]e|copying|unlicense|notice)'
# hash of a license text -> @{ Text; Crates }
$texts = [ordered]@{}
$rows = New-Object System.Collections.Generic.List[string]
foreach ($key in ($crates.Keys | Sort-Object)) {
    $pkg = $crates[$key]
    $dir = Split-Path $pkg.manifest_path -Parent
    $license = if ($pkg.license) { $pkg.license } else { "see $($pkg.license_file)" }
    $rows.Add("$($pkg.name) $($pkg.version): $license")
    $files = Get-ChildItem $dir -File -ErrorAction SilentlyContinue |
        Where-Object { $textNames.IsMatch($_.Name) } | Sort-Object Name
    foreach ($f in $files) {
        $text = (Get-Content $f.FullName -Raw -Encoding UTF8).Trim() -replace "`r`n", "`n"
        $hash = [BitConverter]::ToString(
            [Security.Cryptography.SHA256]::Create().ComputeHash([Text.Encoding]::UTF8.GetBytes($text)))
        if (-not $texts.Contains($hash)) { $texts[$hash] = @{ Text = $text; Crates = @() } }
        $texts[$hash].Crates += "$($pkg.name) $($pkg.version)"
    }
    if (-not $files) { $rows.Add('    (the crate ships no license file; the license above is from its manifest)') }
}

$sb = New-Object System.Text.StringBuilder
[void]$sb.AppendLine('Rust crates in the Asobia programs')
[void]$sb.AppendLine('===================================')
[void]$sb.AppendLine('')
[void]$sb.AppendLine("$($crates.Count) crates, each with the license it declares. Where a crate is offered under")
[void]$sb.AppendLine('several licenses (OR), any one of them applies. Full texts follow the list.')
[void]$sb.AppendLine('')
foreach ($r in $rows) { [void]$sb.AppendLine($r) }
$n = 0
foreach ($entry in $texts.Values) {
    $n += 1
    [void]$sb.AppendLine('')
    [void]$sb.AppendLine('-------------------------------------------------------------------------------')
    [void]$sb.AppendLine("Text $n, shipped by: $(($entry.Crates | Sort-Object -Unique) -join ', ')")
    [void]$sb.AppendLine('-------------------------------------------------------------------------------')
    [void]$sb.AppendLine($entry.Text)
}
[IO.File]::WriteAllText($Out, $sb.ToString(), (New-Object Text.UTF8Encoding $false))
"crate licenses: $($crates.Count) crates, $n distinct texts -> $Out"
