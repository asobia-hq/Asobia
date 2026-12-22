# Writes the list of Rust crates that end up in the release binaries, with their licenses and
# the license texts shipped in the crates themselves (MIT and BSD texts carry the copyright
# holder, so they must travel with the binary).
#
# Usage: .\packaging\crate-licenses.ps1 -Out <file>
#
# Which crates: what `cargo tree -e normal` reports for the shipped programs on the
# Windows target, so build scripts and dev-only crates are left out. The repository's own
# crates are left out too (their license is the LICENSE-MIT and LICENSE-APACHE shipped next
# to the binaries). Cargo metadata can fetch additional locked crates on a fresh runner.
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
        $tree = & cargo tree --locked --color never -e normal --prefix none --target $Target -f '{p}' @pkgArgs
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

# The Rust bindings and the Microsoft loader have separate licenses. MSVC links the
# loader statically. Review the SDK notice again if the actual library changes.
$bindings = @($crates.Values | Where-Object name -eq 'webview2-com-sys')
if ($bindings.Count -ne 1) { throw 'Expected one WebView2 bindings crate for the sign-in window.' }
$loader = Join-Path (Split-Path $bindings[0].manifest_path -Parent) 'x64\WebView2LoaderStatic.lib'
if ((Get-FileHash -LiteralPath $loader -Algorithm SHA256).Hash -ne
    '89C6B872783B8F6C3CEDBFF618ADB42082D455C615453AE10CFC753F1E8F25D8') {
    throw 'WebView2 loader changed. Check its SDK license and update WebView2-NOTICE.txt.'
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
    if (-not $files) {
        # These crates keep their notices in the upstream repository only.
        $notice = switch -Regex ($key) {
            '^(cxx-qt(-gen|-lib|-macro)? 0\.10\.0|clang-format 0\.3\.0)$' { 'KDAB-NOTICE.txt' }
            '^webview2-com((-sys)? 0\.39\.1|-macros 0\.8\.1)$' { 'WebView2-NOTICE.txt' }
        }
        if ($notice) {
            $rows.Add("    See $notice in this folder.")
        } else {
            $rows.Add('    (the crate ships no license file; the license above is from its manifest)')
            Write-Warning "Review the upstream license notice for $key before distribution."
        }
    }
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
