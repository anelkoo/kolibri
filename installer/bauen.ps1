# Builds dist\Kolibri-Setup-<version>.exe. Needs Rust and Inno Setup 6.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$iscc = "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" | Where-Object { Test-Path $_ } | Select-Object -First 1
if (!$iscc) { throw 'Inno Setup 6 fehlt: winget install JRSoftware.InnoSetup' }
Push-Location $root
try {
    cargo build --release
    if ($LASTEXITCODE) { throw 'cargo build failed' }
    $meta = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    & $iscc /Qp "/DVersion=$($meta.packages[0].version)" "/DExe=$($meta.target_directory)\release\kolibri.exe" installer\kolibri.iss
    if ($LASTEXITCODE) { throw 'ISCC failed' }
} finally { Pop-Location }
