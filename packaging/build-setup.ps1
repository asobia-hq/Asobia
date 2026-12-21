# Build only on the release runner, from the exact folder checked by bundle.ps1.
param([Parameter(Mandatory)][string]$Pack)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted') {
    throw 'Build Setup in the release workflow on a GitHub-hosted runner.'
}

$archives = @(Get-ChildItem -LiteralPath $Pack -File -Filter 'asobia-*-win64.zip')
if ($archives.Count -ne 1 -or $archives[0].BaseName -notmatch '^asobia-(\d+\.\d+\.\d+)-win64$') {
    throw 'Expected one versioned Windows bundle from this build.'
}
$version = $Matches[1]
$releaseName = (Get-Content -LiteralPath (Join-Path $PSScriptRoot '..\client\release-name.txt') -Raw -Encoding utf8).Trim()
if ($releaseName -notmatch '^\p{L}[\p{L}\p{M}0-9-]*$') { throw 'Invalid release name.' }
$zip = $archives[0].FullName
$bundle = Join-Path $Pack $archives[0].BaseName
$setup = Join-Path $Pack "Asobia-$version-win64-Setup.exe"
if (Test-Path -LiteralPath $setup) { throw 'Unexpected previous installer in output folder.' }

# The hosted Windows image includes Inno Setup. Use its 6.x compiler and translations.
$compiler = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path -LiteralPath $compiler -PathType Leaf)) {
    $compiler = (Get-Command ISCC.exe -CommandType Application -ErrorAction Stop).Source
}
$compilerVersion = (Get-Item -LiteralPath $compiler).VersionInfo
if ($compilerVersion.FileMajorPart -ne 6) { throw 'Expected Inno Setup 6.' }
Write-Host "Inno Setup $($compilerVersion.FileVersion)"
& $compiler '/Qp' "/O$Pack" "/DAppVersion=$version" "/DReleaseName=$releaseName" "/DBundleDir=$bundle" (Join-Path $PSScriptRoot 'asobia.iss')
if ($LASTEXITCODE -ne 0) { throw "ISCC exited with $LASTEXITCODE" }

$hash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash.ToLowerInvariant()
"$hash *$(Split-Path $setup -Leaf)" | Set-Content -LiteralPath "$setup.sha256" -Encoding ascii

& (Join-Path $PSScriptRoot 'test-setup.ps1') -Setup $setup -Bundle $bundle -Version $version -ReleaseName $releaseName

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
