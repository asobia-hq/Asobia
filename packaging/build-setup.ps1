# The CI fixture and the real release use the same wizard and installation tests.
[CmdletBinding(DefaultParameterSetName='Release')]
param(
    [Parameter(Mandatory, ParameterSetName='Release')][string]$Pack,
    [Parameter(Mandatory, ParameterSetName='Test')][switch]$TestOnly
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Build Setup on a GitHub-hosted runner.'
}

if ($PSCmdlet.ParameterSetName -eq 'Test') {
    # The wizard never launches these files. The shortcut and lock tests need
    # a file with the right name. Reinstall must replace the stale manifest.
    $version = '0.0.0'
    $Pack = (New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP 'asobia-setup-test')).FullName
    $bundle = (New-Item -ItemType Directory -Path (Join-Path $Pack 'fixture')).FullName
    Set-Content -LiteralPath (Join-Path $bundle 'asobia-ui.exe') -Value 'Installer test fixture'
    Set-Content -LiteralPath (Join-Path $bundle 'SHA256SUMS') -Value 'Original test manifest'
} else {
    $archives = @(Get-ChildItem -LiteralPath $Pack -File -Filter 'asobia-*-win64.zip')
    if ($archives.Count -ne 1 -or $archives[0].BaseName -notmatch '^asobia-(\d+\.\d+\.\d+)-win64$') {
        throw 'Expected one versioned Windows bundle from this build.'
    }
    $version = $Matches[1]
    $zip = $archives[0].FullName
    $bundle = Join-Path $Pack $archives[0].BaseName
}
$releaseName = (Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\client\release-name.txt') -Raw -Encoding utf8).Trim()
if ($releaseName -notmatch '^\p{L}[\p{L}\p{M}0-9-]*$') { throw 'Invalid release name.' }
$setup = Join-Path $Pack "Asobia-$version-win64-Setup.exe"
if (Test-Path -LiteralPath $setup) { throw 'Unexpected previous installer in output folder.' }

# The hosted Windows image includes Inno Setup. Use its 6.x compiler and translations.
$compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) {
    $compiler = (Get-Command ISCC.exe -CommandType Application -ErrorAction Stop).Source
}
# Let ISCC report the engine version and asobia.iss enforce it.
& $compiler "/O$Pack" "/DAppVersion=$version" "/DReleaseName=$releaseName" "/DBundleDir=$bundle" (Join-Path $PSScriptRoot 'asobia.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }

$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash *$(Split-Path $setup -Leaf)" | Set-Content -LiteralPath "$setup.sha256" -Encoding ascii

& (Join-Path $PSScriptRoot 'test-setup.ps1') -Setup $setup -Bundle $bundle -Version $version -ReleaseName $releaseName
if ($PSCmdlet.ParameterSetName -eq 'Test') { return }

# Only these four files can reach the upload step. Verify the hashes again after the test.
$upload = New-Item -ItemType Directory -Path (Join-Path $env:GITHUB_WORKSPACE 'upload')
foreach ($file in $zip, $setup) {
    $actual = (Get-FileHash -LiteralPath $file -Algorithm SHA256).Hash.ToLowerInvariant()
    if ((Get-Content -LiteralPath "$file.sha256" -Raw).Trim() -cne "$actual *$(Split-Path $file -Leaf)") {
        throw 'Release checksum mismatch.'
    }
    Copy-Item -LiteralPath $file, "$file.sha256" -Destination $upload.FullName
}
Get-ChildItem -LiteralPath $upload.FullName | Format-Table Name, Length
