# Build and run the C0.5 MXC ProcessContainer probe.
# Usage: powershell -NoProfile -File scripts\mxc-probe.ps1 [-Keep]
param(
    [switch]$Keep
)

$ErrorActionPreference = 'Continue'
$root = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $root 'probes\mxc-probe\Cargo.toml'
$exe = Join-Path $root 'probes\mxc-probe\target\release\mxc-probe.exe'
$outRelative = 'probes\mxc-probe\evidence\c05-mxc-probe.json'
$out = Join-Path $root $outRelative
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path -LiteralPath $cargo)) {
    $cargo = 'cargo'
}

& $cargo build --release --manifest-path $manifest
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

$probeArgs = @('--out', $outRelative)
if ($Keep) {
    $probeArgs += '--keep'
}

Push-Location $root
try {
    & $exe @probeArgs
    $code = $LASTEXITCODE
}
finally {
    Pop-Location
}

Write-Host "Report: $out"
exit $code
