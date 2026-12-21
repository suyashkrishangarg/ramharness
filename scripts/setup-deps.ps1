<#
.SYNOPSIS
Installs the tools ramharness works with on Windows: Node.js, trail and the ego lite browser.
.DESCRIPTION
The desktop installer runs this after it installs ramharness, and so does install.ps1. Each step
is skipped when its tool is already there, and a step that fails is written to the log and does
not stop the others or the install:

1. Node.js LTS, through winget, when `npm` is not on PATH. trail needs it.
2. trail (`npm install -g @trailhq/trail-code`), the code and learnings index that ramharness's
   skills use. It installs per user, without administrator rights.
3. ego lite (https://github.com/citrolabs/ego-lite), the browser the `browser` tool drives
   (ADR 0054). ego lite's own install script downloads its installer from cdn.ego.app, checks
   that it is signed by CITRO LABS PTE. LIMITED, and runs it; Windows asks for administrator
   approval once.

The log is %LOCALAPPDATA%\ramharness\setup-deps.log.
.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File setup-deps.ps1
#>
[CmdletBinding()]
param(
    [switch]$SkipNode,
    [switch]$SkipTrail,
    [switch]$SkipEgoLite,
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

# Where ego lite puts ego-browser.exe: <Application>\<version>\ego-browser.exe, per user or per machine.
function Find-EgoBrowser {
    if (Test-Command 'ego-browser') { return (Get-Command 'ego-browser').Source }
    $active = Join-Path $env:USERPROFILE '.local\share\ego\active_version_dir\ego-browser.exe'
    if (Test-Path $active) { return $active }
    $roots = @(
        (Join-Path $env:LOCALAPPDATA 'Citro Labs\ego lite\Application'),
        (Join-Path $env:ProgramFiles 'Citro Labs\ego lite\Application'),
        (Join-Path ${env:ProgramFiles(x86)} 'Citro Labs\ego lite\Application')
    ) | Where-Object { $_ -and (Test-Path $_) }
    foreach ($root in $roots) {
        $found = Get-ChildItem $root -Filter 'ego-browser.exe' -Recurse -Depth 2 -ErrorAction SilentlyContinue |
            Sort-Object LastWriteTime -Descending | Select-Object -First 1
        if ($found) { return $found.FullName }
    }
    return $null
}

function Invoke-Step([string]$Name, [scriptblock]$Body) {
    try {
        & $Body
    } catch {
        Write-Log "$Name failed: $($_.Exception.Message). ramharness works without it; run setup-deps.ps1 again later."
    }
}

Write-Log 'ramharness: setting up Node.js, trail and ego lite.'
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

if (-not $SkipEgoLite) {
    Invoke-Step 'ego lite' {
        $existing = Find-EgoBrowser
        if ($existing) {
            Write-Log "ego lite: found ($existing)."
            return
        }
        Write-Log 'ego lite: downloading its install script from github.com/citrolabs/ego-lite...'
        $work = Join-Path ([IO.Path]::GetTempPath()) ("ramharness-ego-" + [Guid]::NewGuid())
        New-Item -ItemType Directory -Force $work | Out-Null
        try {
            $script = Join-Path $work 'install.ps1'
            Invoke-WebRequest -UseBasicParsing -Uri 'https://raw.githubusercontent.com/citrolabs/ego-lite/main/skills/ego-browser/scripts/install.ps1' -OutFile $script
            Write-Log 'ego lite: running its installer (Windows asks for administrator approval)...'
            $process = Start-Process powershell.exe -PassThru -WindowStyle Hidden -ArgumentList @(
                '-NoProfile', '-ExecutionPolicy', 'Bypass', '-File', "`"$script`"")
            if (-not $process.WaitForExit(15 * 60 * 1000)) {
                throw 'its installer did not finish within 15 minutes'
            }
            if ($process.ExitCode -ne 0) { throw "its installer exited with $($process.ExitCode)" }
        } finally {
            Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
        }
        Update-Path
        $installed = Find-EgoBrowser
        if (-not $installed) { throw 'the installer finished but ego-browser.exe was not found' }
        Write-Log "ego lite: installed ($installed)."
    }
}

Write-Log 'ramharness: setup finished.'
exit 0
