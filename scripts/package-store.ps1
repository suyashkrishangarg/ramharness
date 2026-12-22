<#
.SYNOPSIS
Builds the Microsoft Store package (.msix) from an engine and a desktop app that are already built.

.DESCRIPTION
The Store signs the package itself, for free, so people who install from it see no SmartScreen
warning and Smart App Control lets the app run (docs/release.md). The package holds the desktop
app and the engine, and puts `ramharness` in the terminal.

-Identity, -Publisher and -PublisherName are the values Partner Center shows for the app under
Product management > Product identity. They are not secret. Without them the package gets test
values: it can be tried on a machine that trusts a test certificate, but not submitted.

Needs the Windows SDK (makeappx.exe).

.EXAMPLE
.\scripts\package-store.ps1 -Identity 12345Name.ramharness -Publisher 'CN=0A1B...' -PublisherName 'Name'
#>
[CmdletBinding()]
param(
    [string]$Identity = 'ramharness.test',
    [string]$Publisher = 'CN=ramharness test',
    [string]$PublisherName = 'ramharness',
    [string]$DisplayName = 'ramharness'
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$tauri = Join-Path $root 'desktop\src-tauri'
$version = (Get-Content -Raw (Join-Path $tauri 'tauri.conf.json') | ConvertFrom-Json).version

$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\makeappx.exe" -ErrorAction SilentlyContinue |
    Sort-Object FullName | Select-Object -Last 1
if (-not $makeappx) { throw 'makeappx.exe was not found: install the Windows SDK.' }

$stage = Join-Path $root 'dist\store'
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force (Join-Path $stage 'icons') | Out-Null
foreach ($file in (Join-Path $tauri 'target\release\ramharness-desktop.exe'), (Join-Path $root 'engine\target\release\ramharness.exe')) {
    if (-not (Test-Path $file)) { throw "Build it first: $file" }
    Copy-Item $file $stage
}
foreach ($icon in 'StoreLogo', 'Square150x150Logo', 'Square44x44Logo') {
    Copy-Item (Join-Path $tauri "icons\$icon.png") (Join-Path $stage 'icons')
}
foreach ($file in 'LICENSE', 'NOTICE') { Copy-Item (Join-Path $root "engine\$file") $stage }

$manifest = Get-Content -Raw (Join-Path $root 'desktop\store\AppxManifest.xml')
$values = @{
    IDENTITY = $Identity; PUBLISHER = $Publisher; PUBLISHER_NAME = $PublisherName
    DISPLAY_NAME = $DisplayName; VERSION = $version
}
foreach ($name in $values.Keys) {
    $manifest = $manifest.Replace("{$name}", [Security.SecurityElement]::Escape($values[$name]))
}
[IO.File]::WriteAllText((Join-Path $stage 'AppxManifest.xml'), $manifest, (New-Object Text.UTF8Encoding $false))

$out = Join-Path $root "dist\ramharness-$version-store-x64.msix"
& $makeappx.FullName pack /o /h SHA256 /d $stage /p $out | Select-Object -Last 3
if ($LASTEXITCODE -ne 0) { throw "makeappx failed ($LASTEXITCODE)" }
Write-Host "$out ($([math]::Round((Get-Item $out).Length / 1MB, 1)) MB), identity $Identity"
