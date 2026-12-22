# Only for the disposable, clean Windows user in the release job.
param(
    [Parameter(Mandatory)][string]$Setup,
    [Parameter(Mandatory)][string]$Bundle,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$ReleaseName
)
$ErrorActionPreference = 'Stop'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or -not [Environment]::Is64BitProcess) {
    throw 'The installer test requires a fresh GitHub-hosted Windows x64 runner.'
}

$local = [Environment]::GetFolderPath('LocalApplicationData')
$app = Join-Path $local 'Programs\Asobia'
$data = Join-Path $local 'Asobia'
$start = Join-Path ([Environment]::GetFolderPath('Programs')) 'Asobia.lnk'
$desktop = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'Asobia.lnk'
$key = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\Asobia.Desktop_is1'
foreach ($path in $app, $data, $start, $desktop, $key) {
    if (Test-Path -LiteralPath $path) { throw 'Refusing to test in a used profile.' }
}

function Invoke-SetupCheck([string]$Program, [string[]]$Options, [int]$Expected = 0) {
    $arguments = @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART') + $Options
    $process = Start-Process -FilePath $Program -ArgumentList $arguments -WindowStyle Hidden -Wait -PassThru
    if ($process.ExitCode -ne $Expected) {
        throw "Setup test at line $($MyInvocation.ScriptLineNumber) exited with $($process.ExitCode), expected $Expected."
    }
}

function Assert-UserFiles {
    # Include empty directories. Compare bytes so a change of encoding also fails.
    if (@(Get-ChildItem -LiteralPath $data -Recurse -Force).Count -ne 3 -or
        (Get-FileHash -LiteralPath $saved).Hash -ne $saveHash -or
        (Get-FileHash -LiteralPath $settings).Hash -ne $settingsHash) {
        throw 'Setup or uninstall changed the data folder.'
    }
}

function Assert-Installed([bool]$ExpectDesktop) {
    Assert-UserFiles
    $runtime = Get-ChildItem -LiteralPath $app -File -Recurse -Force |
        Where-Object { $_.Name -match '^(?:(?:msvcp|msvcr|vcruntime|concrt)\d.*\.dll|vc[_-]?redist.*\.(?:exe|msi)|.*\.msm)$' }
    if ($runtime) { throw 'Setup installed a private copy of the Microsoft runtime.' }
    $registration = Get-ItemProperty -LiteralPath $key
    if ($registration.DisplayName -cne "Asobia $ReleaseName $Version" -or
        $registration.DisplayVersion -ne $Version -or $registration.InstallLocation.TrimEnd('\') -ne $app) {
        throw 'Incorrect per-user uninstall registration.'
    }
    $shell = New-Object -ComObject WScript.Shell
    if ((Test-Path -LiteralPath $desktop) -ne $ExpectDesktop) { throw 'Desktop shortcut option ignored.' }
    $links = @($start)
    if ($ExpectDesktop) { $links += $desktop }
    foreach ($link in $links) {
        if ($shell.CreateShortcut($link).TargetPath -ne (Join-Path $app 'asobia-ui.exe')) {
            throw 'Missing shortcut or wrong executable.'
        }
    }
    # Compare every file (including the notices and SHA256SUMS) with the checked ZIP input.
    foreach ($file in Get-ChildItem -LiteralPath $Bundle -File -Recurse -Force) {
        $copy = Join-Path $app ([IO.Path]::GetRelativePath($Bundle, $file.FullName))
        if ((Get-FileHash -LiteralPath $copy).Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
            throw "Installed file differs from the bundle: $($file.Name)"
        }
    }
}

$token = [guid]::NewGuid().ToString()
$saved = Join-Path $data 'vault\example.save'
$settings = Join-Path $data 'games.json'
New-Item -ItemType Directory -Path (Split-Path $saved -Parent) -Force | Out-Null
Set-Content -LiteralPath $saved -Value $token -NoNewline
Set-Content -LiteralPath $settings -Value '{}' -NoNewline
$saveHash = (Get-FileHash -LiteralPath $saved).Hash
$settingsHash = (Get-FileHash -LiteralPath $settings).Hash

# Exit 7 means PrepareToInstall refused this destination. A compiler or startup failure
# is not a successful negative test.
Invoke-SetupCheck $Setup @("/DIR=""$data""") 7
Assert-UserFiles
$inf = Join-Path $env:RUNNER_TEMP 'asobia-test-dir.inf'
Set-Content -LiteralPath $inf -Encoding Unicode -Value '[Setup]', "Dir=$data"
Invoke-SetupCheck $Setup @("/LOADINF=""$inf""") 7
Assert-UserFiles

# Test the fixed destination itself as a junction, before any installation exists.
New-Item -ItemType Directory -Path (Split-Path $app -Parent) -Force | Out-Null
New-Item -ItemType Junction -Path $app -Target $data | Out-Null
Invoke-SetupCheck $Setup @('/LANG=en') 7
Assert-UserFiles
[IO.Directory]::Delete($app, $false)

New-Item -ItemType Directory -Path $app -Force | Out-Null
$foreign = Join-Path $app 'unrelated.txt'
Set-Content -LiteralPath $foreign -Value $token -NoNewline
Invoke-SetupCheck $Setup @('/LANG=en') 7
if ((Get-Content -LiteralPath $foreign -Raw) -cne $token) { throw 'Overwrote a foreign file.' }
Remove-Item -LiteralPath $foreign

Invoke-SetupCheck $Setup @('/LANG=en', '/TASKS=""')
Assert-Installed $false

# Reinstall must reject a redirected destination even when the previous
# installation is already registered for this user.
Invoke-SetupCheck $Setup @("/DIR=""$data""") 7
Assert-Installed $false

# A read-only sharing lock models a running program. No real process needs to be stopped.
$lock = [IO.File]::OpenRead((Join-Path $app 'asobia-ui.exe'))
try {
    Invoke-SetupCheck $Setup @('/LANG=en') 7
} finally {
    $lock.Dispose()
}
Assert-Installed $false

# A redirect inside a previous installation must block reinstallation.
$junction = Join-Path $app 'test-redirect'
New-Item -ItemType Junction -Path $junction -Target $data | Out-Null
Invoke-SetupCheck $Setup @('/LANG=ru') 7
Assert-UserFiles
[IO.Directory]::Delete($junction, $false)

# Replace a stale bundled file, but leave unrelated files alone.
Set-Content -LiteralPath (Join-Path $app 'SHA256SUMS') -Value 'stale'
Set-Content -LiteralPath $foreign -Value $token -NoNewline
Invoke-SetupCheck $Setup @('/LANG=ru', '/TASKS=desktopicon')
Assert-Installed $true
$uninstallers = @(Get-ChildItem -LiteralPath $app -File -Filter 'unins*.exe')
if ($uninstallers.Count -ne 1) { throw 'Expected a single uninstaller after reinstall.' }
Invoke-SetupCheck $uninstallers[0].FullName @()
Assert-UserFiles
foreach ($path in $key, $start, $desktop) {
    if (Test-Path -LiteralPath $path) { throw 'Uninstall left a registration or shortcut.' }
}
$remaining = @(Get-ChildItem -LiteralPath $app -Recurse -File -Force)
if ($remaining.Count -ne 1 -or (Get-Content -LiteralPath $foreign -Raw) -cne $token) {
    throw 'Uninstall left installed files or removed a foreign file.'
}
Write-Host 'Setup, reinstall, uninstall and data preservation passed.'
