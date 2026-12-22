<#
.SYNOPSIS
Installs the tools ramharness works with on Windows: Node.js and trail.
.DESCRIPTION
The desktop installer runs this after it installs ramharness, and so does install.ps1. Each step
is skipped when its tool is already there, and a step that fails is written to the log and does
not stop the others or the install:

1. Node.js LTS, through winget, when `npm` is not on PATH. trail needs it.
2. trail (`npm install -g @trailhq/trail-code`), the code and learnings index that ramharness's
   skills use. It installs per user, without administrator rights.

The log is %LOCALAPPDATA%\ramharness\setup-deps.log.
.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File setup-deps.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipNode,
    [switch]$SkipTrail,
    [string]$LogPath = (Join-Path $env:LOCALAPPDATA 'ramharness\setup-deps.log')
)
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

New-Item -ItemType Directory -Force (Split-Path $LogPath) | Out-Null
function Write-Log([string]$Message) {
    $line = "$(Get-Date -Format s)  $Message"
    Add-Content -Path $LogPath -Value $line -Encoding utf8
    Write-Host $Message
}

# A program installed a moment ago is on the registry PATH, not yet on this process's.
function Update-Path {
    $machine = [Environment]::GetEnvironmentVariable('Path', 'Machine')
    $user = [Environment]::GetEnvironmentVariable('Path', 'User')
    $env:Path = (@($machine, $user) | Where-Object { $_ }) -join ';'
}
function Test-Command([string]$Name) { [bool](Get-Command $Name -ErrorAction SilentlyContinue) }

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    try {
        & $Body
    } catch {
        Write-Log "$Name failed: $($_.Exception.Message). ramharness works without it; run setup-deps.ps1 again later."
    }
}

Write-Log 'ramharness: setting up Node.js and trail.'
Update-Path

if (-not $SkipNode) {
    Invoke-Step 'Node.js' {
        if (Test-Command 'npm') {
            Write-Log "Node.js: found ($((& node --version) 2>$null))."
            return
        }
        if (-not (Test-Command 'winget')) {
            throw 'npm is not installed and winget is not available. Install Node.js LTS from https://nodejs.org'
        }
        Write-Log 'Node.js: installing the LTS release with winget...'
        & winget install --exact --id OpenJS.NodeJS.LTS --silent --accept-package-agreements --accept-source-agreements --disable-interactivity | Out-Null
        Update-Path
        if (-not (Test-Command 'npm')) { throw "winget finished with exit code $LASTEXITCODE but npm is still not on PATH" }
        Write-Log "Node.js: installed ($((& node --version) 2>$null))."
    }
}

if (-not $SkipTrail) {
    Invoke-Step 'trail' {
        if (Test-Command 'trail') {
            Write-Log 'trail: found.'
            return
        }
        if (-not (Test-Command 'npm')) { throw 'npm is not available, so trail cannot be installed' }
        Write-Log 'trail: installing @trailhq/trail-code with npm...'
        & npm install -g @trailhq/trail-code --no-fund --no-audit 2>&1 | ForEach-Object { Add-Content -Path $LogPath -Value "  $_" -Encoding utf8 }
        if ($LASTEXITCODE -ne 0) { throw "npm install exited with $LASTEXITCODE" }
        Update-Path
        Write-Log 'trail: installed. Run `trail init` in a project to index it.'
    }
}

Write-Log 'ramharness: setup finished.'
exit 0
