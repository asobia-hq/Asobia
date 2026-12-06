# Refreshes i18n/asobia_<lang>.ts from the qsTrId calls in the QML (Qt's lupdate, a build
# tool). New ids appear as unfinished entries; translate them in the .ts files (by hand or with
# Qt Linguist). The source text of an id is its //% comment in the QML.
#
# Usage (from the client folder): .\scripts\update-translations.ps1
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'env.ps1') | Out-Null
$lupdate = Join-Path $env:ASOBIA_QT_DIR 'bin\lupdate.exe'
$client = Split-Path $PSScriptRoot -Parent
Push-Location $client
try {
    # The same list as LANGUAGES in build.rs.
    foreach ($lang in 'en', 'ru', 'zh_CN', 'es', 'pt_BR', 'de', 'fr', 'ja', 'ko') {
        # -no-obsolete: ids gone from the QML leave the .ts files too.
        & $lupdate -silent -no-obsolete -locations none -target-language $lang qml kit\qml -ts "i18n\asobia_$lang.ts"
        if ($LASTEXITCODE -ne 0) { throw "lupdate failed for $lang" }
    }
} finally {
    Pop-Location
}
