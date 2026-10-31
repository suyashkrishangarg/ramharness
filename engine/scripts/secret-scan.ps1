# Scans tracked git files for credential and secret leaks.
#
# Usage: powershell -NoProfile -File engine\scripts\secret-scan.ps1
#
# Ground Rule: Never read, print, copy or log secret keys.
# Reports file and line number only, never secret text.

$ErrorActionPreference = 'Stop'

# 1. Verify no live .env or .env.local files are tracked (.env.example is allowed)
$trackedEnv = git ls-files | Where-Object { $_ -match '(^|[\\/])\.env(\.local|\.production|\.development|\.secret)?$' }
if ($trackedEnv) {
    Write-Host "FAIL: Live .env secret file tracked in repository:" -ForegroundColor Red
    foreach ($f in $trackedEnv) {
        Write-Host "  - $f" -ForegroundColor Red
    }
    exit 1
}

# 2. Search for live NVIDIA API key patterns (excluding dummy test fixtures)
$matches = git grep -E -n -I -i "nvapi-[a-z0-9_\-]{20,}" | Where-Object {
    $_ -notmatch "SUPER-SECRET-TEST-KEY" -and $_ -notmatch "nvapi-placeholder"
}

if ($matches) {
    Write-Host "FAIL: Potential live API key pattern found:" -ForegroundColor Red
    foreach ($m in $matches) {
        $parts = $m -split ':'
        $fileLine = "$($parts[0]):$($parts[1])"
        Write-Host "  - $fileLine" -ForegroundColor Red
    }
    exit 1
}

Write-Host "PASS: zero secrets detected in tracked repository files"
exit 0
