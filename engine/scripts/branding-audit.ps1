# Audits user-facing engine surfaces for branding leaks.
#
# Usage: powershell -NoProfile -File engine\scripts\branding-audit.ps1 [-Exe path\to\ramharness.exe]
#
# Fails when `ramharness --version`, `--help`, `exec --help` or `doctor` mentions a
# previous brand. Also prints a residual report of brand tokens in the source
# files that own user-facing strings, which is informational: provider names
# such as "openai" in configuration are legitimate.
param(
    [string]$Exe
)

$ErrorActionPreference = 'Stop'

$engineRoot = Split-Path -Parent $PSScriptRoot
if (-not $Exe) {
    $Exe = Join-Path $engineRoot 'target\debug\ramharness.exe'
}
if (-not (Test-Path -LiteralPath $Exe)) {
    throw "ramharness binary not found at $Exe; run: cargo build -p ramharness-cli"
}

$brandPattern = '(?i)\b(codex|openai)\b'
$failures = New-Object System.Collections.Generic.List[string]

function Invoke-ramharness {
    param([string[]]$Arguments)
    $output = & $Exe @Arguments 2>&1 | Out-String
    if ($LASTEXITCODE -ne 0) {
        throw "ramharness $($Arguments -join ' ') exited with $LASTEXITCODE`n$output"
    }
    return $output
}

$version = (Invoke-ramharness @('--version')).Trim()
$help = Invoke-ramharness @('--help')
$execHelp = Invoke-ramharness @('exec', '--help')
$doctor = Invoke-ramharness @('doctor')

if ($version -notmatch '^ramharness \d+\.\d+\.\d+$') {
    $failures.Add("unexpected --version output: $version")
}

$surfaces = @(
    [pscustomobject]@{ Name = '--version'; Text = $version },
    [pscustomobject]@{ Name = '--help'; Text = $help },
    [pscustomobject]@{ Name = 'exec --help'; Text = $execHelp }
)
foreach ($surface in $surfaces) {
    if ($surface.Text -match $brandPattern) {
        $found = ([regex]::Matches($surface.Text, $brandPattern) | ForEach-Object { $_.Value } | Sort-Object -Unique) -join ', '
        $failures.Add("$($surface.Name) leaks a previous brand: $found")
    }
}

# `doctor` prints resolved paths, which a developer may legitimately point at a
# legacy directory, so only the identity lines are checked.
$doctorIdentity = ($doctor -split "`n" | Where-Object { $_ -notmatch '^\s*(sessions|folder|shell) ' }) -join "`n"
# With no model set up it names the providers a key can be for, OpenAI among them.
if ($doctorIdentity -match '(?i)\bcodex\b') {
    $failures.Add("doctor identity output leaks a previous brand")
}

Write-Host "ramharness:   $version"
Write-Host "sessions: $(($doctor -split "`n" | Where-Object { $_ -match '^\s*sessions ' } | Select-Object -First 1).Trim())"
Write-Host ''

Write-Host 'Residual brand-token report (informational):'
$owners = @(
    'crates\ram-agent\src',
    'crates\ram-checkpoint\src',
    'crates\ram-cli\src',
    'crates\ram-computer\src',
    'crates\ram-context\src',
    'crates\ram-core\src',
    'crates\ram-events\src',
    'crates\ram-mcp\src',
    'crates\ram-policy\src',
    'crates\ram-protocol\src',
    'crates\ram-rag\src',
    'crates\ram-runtime\src',
    'crates\ram-sandbox\src',
    'crates\ram-seams\src',
    'crates\ram-server\src',
    'crates\ram-tools\src',
    'utils\home-dir\src\lib.rs'
)
foreach ($owner in $owners) {
    $path = Join-Path $engineRoot $owner
    if (-not (Test-Path -LiteralPath $path)) {
        continue
    }
    $files = if (Test-Path -LiteralPath $path -PathType Container) {
        Get-ChildItem -LiteralPath $path -Recurse -File -Filter *.rs
    } else {
        Get-Item -LiteralPath $path
    }
    $count = 0
    foreach ($entry in $files) {
        $count += [regex]::Matches([System.IO.File]::ReadAllText($entry.FullName), $brandPattern).Count
    }
    Write-Host ("  {0,-42} {1}" -f $owner, $count)
}
Write-Host ''

if ($failures.Count -gt 0) {
    Write-Host 'FAIL: user-facing branding audit' -ForegroundColor Red
    foreach ($failure in $failures) {
        Write-Host "  - $failure" -ForegroundColor Red
    }
    exit 1
}

Write-Host 'PASS: no previous brand in user-facing engine surfaces'
exit 0
