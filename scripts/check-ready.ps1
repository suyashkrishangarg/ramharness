# Readiness check for Phase 0. Does not start development.
$ErrorActionPreference = 'SilentlyContinue'
$root = Split-Path -Parent $PSScriptRoot
Set-Location $root

function Check($name, $ok, $detail) {
    [pscustomobject]@{ Check = $name; Status = $(if ($ok) { 'PASS' } else { 'FAIL' }); Detail = $detail }
}

$vs = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools'
$vcvars = Join-Path $vs 'VC\Auxiliary\Build\vcvars64.bat'
$link = Join-Path $vs 'VC\Tools\MSVC\14.44.35207\bin\Hostx64\x64\link.exe'
$sdk = 'C:\Program Files (x86)\Windows Kits\10\Lib\10.0.26100.0'
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
$envFile = Join-Path $root '.env.local'

. (Join-Path $PSScriptRoot 'load-env.ps1')

$rows = @()
$rows += Check 'Visual Studio BuildTools' (Test-Path -LiteralPath $vs) $vs
$rows += Check 'vcvars64.bat' (Test-Path -LiteralPath $vcvars) $vcvars
$rows += Check 'MSVC link.exe' (Test-Path -LiteralPath $link) $link
$rows += Check 'Windows 11 SDK 26100' (Test-Path -LiteralPath $sdk) $sdk
$rows += Check 'Rust cargo' (Test-Path -LiteralPath $cargo) $cargo
$rows += Check 'NIM key loaded' (($env:NVIDIA_API_KEY.Length -gt 0)) ('length ' + $env:NVIDIA_API_KEY.Length)
$rows += Check '.env.local ignored' ((& git check-ignore .env.local) -eq '.env.local') 'git check-ignore'
$rows += Check 'Git commit' ((& git rev-parse HEAD).Length -gt 0) (& git rev-parse --short HEAD)
$rows += Check 'GitHub remote' ((& git remote get-url origin).Length -gt 0) (& git remote get-url origin)
$rows += Check 'Codex checkout' (Test-Path -LiteralPath (Join-Path $root 'vendor\codex\.git')) (& git -C (Join-Path $root 'vendor\codex') rev-parse --short HEAD)

$rows | Format-Table -AutoSize | Out-String -Width 160
$failed = @($rows | Where-Object { $_.Status -eq 'FAIL' }).Count
"Failures: $failed"
exit $failed
