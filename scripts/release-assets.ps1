<#
.SYNOPSIS
Builds every file a ramharness release carries, into dist/release/.

.DESCRIPTION
The same steps run in the `release` workflow and on a developer machine:

1. The engine and CLI zip, with scripts/package-release.ps1.
2. The desktop installer (Tauri, NSIS), which bundles that engine and puts it on PATH.
3. The VS Code extension.
4. SHA256SUMS.txt over all of them.

With TAURI_SIGNING_PRIVATE_KEY (and TAURI_SIGNING_PRIVATE_KEY_PASSWORD) set, step 2 also signs the
installer for the in-app updater and writes latest.json, which the desktop app reads from
releases/latest/download/latest.json (ADR 0055). Without the key the installer is built unsigned
for updates and latest.json is left out, unless -RequireUpdater makes that an error.

The installer is written twice: under its versioned name and as `ramharness-setup-x64.exe`, so
releases/latest/download/ramharness-setup-x64.exe always fetches the newest one.

The engine, desktop and VS Code extension versions must match; with -Tag, so must the tag.
Needs cargo with the MSVC build tools, Node 20+ and npm.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\release-assets.ps1 -Tag v0.3.0

.EXAMPLE
# Package an engine that is already built.
.\scripts\release-assets.ps1 -NoBuild
#>
[CmdletBinding()]
param(
    # The release tag, such as v0.3.0. Checked against the versions when given.
    [string]$Tag = '',
    # Do not build the engine; package the one in engine/target/release.
    [switch]$NoBuild,
    # Fail when the updater signing key is missing (the release workflow sets this).
    [switch]$RequireUpdater
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot

function Read-JsonVersion([string]$Path) {
    (Get-Content -Raw $Path | ConvertFrom-Json).version
}

function Invoke-Step([string]$What, [scriptblock]$Run) {
    Write-Host "== $What"
    & $Run
    if ($LASTEXITCODE -ne 0) { throw "$What failed ($LASTEXITCODE)" }
}

# 0. One version everywhere.
$engineLine = Select-String -Path (Join-Path $root 'engine\Cargo.toml') -Pattern '^version = "(.+)"' |
    Select-Object -First 1
$version = $engineLine.Matches[0].Groups[1].Value
$versions = [ordered]@{
    'engine/Cargo.toml'                    = $version
    'desktop/src-tauri/tauri.conf.json'    = Read-JsonVersion (Join-Path $root 'desktop\src-tauri\tauri.conf.json')
    'desktop/package.json'                 = Read-JsonVersion (Join-Path $root 'desktop\package.json')
    'ide/vscode/package.json'              = Read-JsonVersion (Join-Path $root 'ide\vscode\package.json')
}
$wrong = @($versions.GetEnumerator() | Where-Object { $_.Value -ne $version })
if ($wrong.Count -gt 0) {
    $list = ($versions.GetEnumerator() | ForEach-Object { "  $($_.Key): $($_.Value)" }) -join "`n"
    throw "Versions differ; set them all to one version:`n$list"
}
if ($Tag -and $Tag -ne "v$version") {
    throw "Tag $Tag does not match version $version (expected v$version)."
}
Write-Host "ramharness $version"

$out = Join-Path $root 'dist\release'
if (Test-Path $out) { Remove-Item -Recurse -Force $out }
New-Item -ItemType Directory -Force $out | Out-Null

# 1. Engine and CLI zip.
$package = Join-Path $PSScriptRoot 'package-release.ps1'
if ($NoBuild) {
    Invoke-Step 'CLI zip' { & $package -NoBuild }
} else {
    Invoke-Step 'Engine build and CLI zip' { & $package }
}
$zip = Join-Path $root "dist\ramharness-$version-windows-x64.zip"
Copy-Item $zip, "$zip.sha256" $out
Copy-Item (Join-Path $PSScriptRoot 'install.ps1') $out

# 2. Desktop installer. `tauri build` runs scripts/prepare-engine.mjs --release first, which
# copies engine/target/release/ramharness.exe in as the bundled engine.
$desktop = Join-Path $root 'desktop'
Push-Location $desktop
try {
    Invoke-Step 'Desktop dependencies' { npm ci --no-audit --no-fund }
    Invoke-Step 'Desktop tests' { npm test }
    $signed = [bool]$env:TAURI_SIGNING_PRIVATE_KEY
    if ($signed) {
        Invoke-Step 'Desktop installer (signed for the updater)' { npm run installer }
    } elseif ($RequireUpdater) {
        throw 'TAURI_SIGNING_PRIVATE_KEY is not set: the release would ship without an update for the desktop app (see docs/release.md).'
    } else {
        Write-Warning 'TAURI_SIGNING_PRIVATE_KEY is not set: building the installer without updater artifacts.'
        $noUpdater = Join-Path ([IO.Path]::GetTempPath()) 'ramharness-no-updater.json'
        Set-Content -Path $noUpdater -Value '{"bundle":{"createUpdaterArtifacts":false}}' -Encoding ascii
        Invoke-Step 'Desktop installer' { npm run installer -- --config $noUpdater }
    }
} finally {
    Pop-Location
}
$setupName = "ramharness_${version}_x64-setup.exe"
$setup = Join-Path $desktop "src-tauri\target\release\bundle\nsis\$setupName"
if (-not (Test-Path $setup)) { throw "No installer at $setup" }
Copy-Item $setup $out
Copy-Item $setup (Join-Path $out 'ramharness-setup-x64.exe')

# The updater's manifest. It points at the versioned installer of this tag, with the
# installer's minisign signature inline.
if ($signed) {
    $sig = "$setup.sig"
    if (-not (Test-Path $sig)) { throw "No updater signature at $sig" }
    Copy-Item $sig $out
    $repo = if ($env:GITHUB_REPOSITORY) { $env:GITHUB_REPOSITORY } else { 'suyashkrishangarg/ramharness' }
    $releaseTag = if ($Tag) { $Tag } else { "v$version" }
    $manifest = [ordered]@{
        version   = $version
        notes     = "ramharness $releaseTag. What changed: https://github.com/$repo/releases/tag/$releaseTag"
        pub_date  = (Get-Date).ToUniversalTime().ToString("yyyy-MM-ddTHH:mm:ssZ")
        platforms = [ordered]@{
            'windows-x86_64' = [ordered]@{
                signature = (Get-Content -Raw $sig).Trim()
                url       = "https://github.com/$repo/releases/download/$releaseTag/$setupName"
            }
        }
    }
    $json = $manifest | ConvertTo-Json -Depth 5
    [IO.File]::WriteAllText((Join-Path $out 'latest.json'), $json + "`n", (New-Object Text.UTF8Encoding $false))
}

# 3. VS Code extension.
$vscode = Join-Path $root 'ide\vscode'
Push-Location $vscode
try {
    Invoke-Step 'Extension dependencies' { npm ci --no-audit --no-fund }
    Invoke-Step 'Extension tests' { npm test }
    Invoke-Step 'Extension package' {
        npx --yes @vscode/vsce package --no-dependencies --out (Join-Path $out "ramharness-$version.vsix")
    }
} finally {
    Pop-Location
}

# 4. Checksums, in the `sha256sum` format (`sha256sum -c SHA256SUMS.txt` checks them).
$sums = Get-ChildItem $out -File | Where-Object { $_.Name -notlike '*.sha256' } | Sort-Object Name |
    ForEach-Object { "$((Get-FileHash -Algorithm SHA256 $_.FullName).Hash.ToLowerInvariant())  $($_.Name)" }
Set-Content -Path (Join-Path $out 'SHA256SUMS.txt') -Value (($sums -join "`n") + "`n") -Encoding ascii -NoNewline

Write-Host "Release files in $out"
Get-ChildItem $out | ForEach-Object { Write-Host ("  {0,-45} {1,8:N1} MB" -f $_.Name, ($_.Length / 1MB)) }
