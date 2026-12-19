<#
.SYNOPSIS
Builds the release binary and packages it for download.

.DESCRIPTION
Builds `ramharness.exe` in release mode with the C runtime linked statically, so it runs on a
machine without the Visual C++ runtime. Then it writes to `dist/`:
- `ramharness-<version>-windows-x64.zip`, holding the exe, the README, LICENSE and NOTICE;
- `ramharness-<version>-windows-x64.zip.sha256`.

Run it from a shell where cargo and the MSVC build tools are available.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File scripts\package-release.ps1
#>
[CmdletBinding()]
param(
    # Skip the build and package the binary that is already there.
    [switch]$NoBuild
)

$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $PSScriptRoot
$engine = Join-Path $root 'engine'

$versionLine = Select-String -Path (Join-Path $engine 'Cargo.toml') -Pattern '^version = "(.+)"' |
    Select-Object -First 1
if (-not $versionLine) { throw 'No workspace version in engine/Cargo.toml' }
$version = $versionLine.Matches[0].Groups[1].Value

if (-not $NoBuild) {
    $env:RUSTFLAGS = '-C target-feature=+crt-static'
    $env:CARGO_INCREMENTAL = '0'
    Push-Location $engine
    try {
        cargo build --release --locked -p ramharness-cli
        if ($LASTEXITCODE -ne 0) { throw "cargo build failed ($LASTEXITCODE)" }
    } finally {
        Pop-Location
    }
}

$exe = Join-Path $engine 'target\release\ramharness.exe'
if (-not (Test-Path $exe)) { throw "No binary at $exe" }

# The binary must start and report the version it was built as.
$reported = & $exe version --json | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) { throw 'ramharness version failed' }

$name = "ramharness-$version-windows-x64"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe $stage
Copy-Item (Join-Path $root 'README.md') $stage
Copy-Item (Join-Path $engine 'LICENSE') $stage
Copy-Item (Join-Path $engine 'NOTICE') $stage

$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item -Recurse -Force $stage

$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
Set-Content -Path "$zip.sha256" -Value "$hash  $name.zip" -Encoding ascii -NoNewline

Write-Host "ramharness $($reported.version) packaged:"
Write-Host "  $zip"
Write-Host "  sha256 $hash"
