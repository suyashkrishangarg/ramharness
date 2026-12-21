<#
.SYNOPSIS
Builds the release binary and packages it for download.

.DESCRIPTION
Builds `ramharness.exe` in release mode. engine/.cargo/config.toml links the C runtime
statically, so it runs on a machine without the Visual C++ runtime, and gives the main thread
an 8 MB stack. Then it writes to `dist/`:
- `ramharness-<version>-windows-x64.zip`, holding the exe, the README, LICENSE, NOTICE and
  setup-deps.ps1;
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
    # No RUSTFLAGS here: it would replace the rustflags in engine/.cargo/config.toml, which
    # already link the C runtime statically and also set the main thread's 8 MB stack.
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
if ($reported.version -ne $version) {
    throw "The binary reports $($reported.version), engine/Cargo.toml says ${version}: rebuild it."
}

# It must not need the Visual C++ runtime DLLs, which a clean Windows does not have.
$bytes = [IO.File]::ReadAllBytes($exe)
$text = [Text.Encoding]::ASCII.GetString($bytes)
foreach ($dll in 'VCRUNTIME140.dll', 'MSVCP140.dll') {
    if ($text.IndexOf($dll, [StringComparison]::OrdinalIgnoreCase) -ge 0) {
        throw "$exe imports $dll; the C runtime must be linked statically (engine/.cargo/config.toml)."
    }
}

$name = "ramharness-$version-windows-x64"
$dist = Join-Path $root 'dist'
$stage = Join-Path $dist $name
if (Test-Path $stage) { Remove-Item -Recurse -Force $stage }
New-Item -ItemType Directory -Force $stage | Out-Null
Copy-Item $exe $stage
Copy-Item (Join-Path $root 'README.md') $stage
Copy-Item (Join-Path $engine 'LICENSE') $stage
Copy-Item (Join-Path $engine 'NOTICE') $stage
# install.ps1 runs it after installing: Node.js, trail and ego lite.
Copy-Item (Join-Path $PSScriptRoot 'setup-deps.ps1') $stage

$zip = Join-Path $dist "$name.zip"
if (Test-Path $zip) { Remove-Item -Force $zip }
Compress-Archive -Path (Join-Path $stage '*') -DestinationPath $zip
Remove-Item -Recurse -Force $stage

$hash = (Get-FileHash -Algorithm SHA256 $zip).Hash.ToLowerInvariant()
Set-Content -Path "$zip.sha256" -Value "$hash  $name.zip" -Encoding ascii -NoNewline

Write-Host "ramharness $($reported.version) packaged:"
Write-Host "  $zip"
Write-Host "  sha256 $hash"
