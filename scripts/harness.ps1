# Build and run the C0.6 Harness Lab.
# Usage: powershell -NoProfile -File scripts\harness.ps1 <run|run-all|report|gateway> [options]
# Examples:
#   scripts\harness.ps1 run --harness ramharness --task 0001
#   scripts\harness.ps1 run-all --harness codex
#   scripts\harness.ps1 report
#
# The wrapper loads .env.local when NVIDIA_API_KEY is not already set. NIM is a
# development backend; this script never prints the key.
$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
$manifest = Join-Path $repoRoot 'harness\ram-harness\Cargo.toml'
$exe = Join-Path $repoRoot 'harness\ram-harness\target\debug\ram-harness.exe'
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path -LiteralPath $cargo)) {
    $cargo = 'cargo'
}

if (-not $env:NVIDIA_API_KEY) {
    . (Join-Path $PSScriptRoot 'load-env.ps1')
}

& $cargo build --manifest-path $manifest
if ($LASTEXITCODE -ne 0) {
    exit $LASTEXITCODE
}

Push-Location $repoRoot
try {
    & $exe @args
    $code = $LASTEXITCODE
}
finally {
    Pop-Location
}

exit $code
