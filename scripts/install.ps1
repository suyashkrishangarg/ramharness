<#
.SYNOPSIS
Installs ramharness on Windows from a GitHub release.

.DESCRIPTION
Downloads the release zip for Windows x64, checks its SHA-256, puts ramharness.exe in
-InstallDir and adds that folder to your user PATH. It needs no administrator rights.
Then it runs setup-deps.ps1 from the zip, which installs Node.js (when npm is missing), trail and
the ego lite browser; ego lite's installer asks for administrator approval once. -NoDependencies
skips that.

The default folder is the one the desktop installer uses, %LOCALAPPDATA%\ramharness, so a
machine has one ramharness whichever way it was installed.

The download goes through the GitHub CLI (`gh`) when it is installed and signed in, which also
works while the repository is private. Otherwise it uses GitHub's API, with the token in
GITHUB_TOKEN when that is set.

.EXAMPLE
powershell -NoProfile -ExecutionPolicy Bypass -File install.ps1

.EXAMPLE
# A given version, to another folder, without touching PATH.
.\install.ps1 -Version v0.1.0 -InstallDir C:\tools\ramharness -NoPath
#>
[CmdletBinding()]
param(
    # A release tag such as v0.1.0; the latest release when absent.
    [string]$Version = '',
    [string]$InstallDir = (Join-Path $env:LOCALAPPDATA 'ramharness'),
    [string]$Repo = 'suyashkrishangarg/ramharness',
    # Do not add InstallDir to the user PATH.
    [switch]$NoPath,
    # Do not install Node.js, trail and ego lite (setup-deps.ps1).
    [switch]$NoDependencies
)

$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'

if (-not [Environment]::Is64BitOperatingSystem) {
    throw 'ramharness needs 64-bit Windows.'
}

$work = Join-Path ([IO.Path]::GetTempPath()) ("ramharness-install-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Force $work | Out-Null

function Test-Gh {
    if (-not (Get-Command gh -ErrorAction SilentlyContinue)) { return $false }
    & gh auth status *> $null
    return $LASTEXITCODE -eq 0
}

try {
    if (Test-Gh) {
        Write-Host "Downloading through the GitHub CLI..."
        $tagArgs = @()
        if ($Version) { $tagArgs = @($Version) }
        & gh release download @tagArgs --repo $Repo --pattern '*windows-x64.zip*' --dir $work
        if ($LASTEXITCODE -ne 0) { throw "gh release download failed ($LASTEXITCODE)" }
    } else {
        $headers = @{ 'User-Agent' = 'ramharness-installer'; 'Accept' = 'application/vnd.github+json' }
        if ($env:GITHUB_TOKEN) { $headers['Authorization'] = "Bearer $env:GITHUB_TOKEN" }
        $api = "https://api.github.com/repos/$Repo/releases/" + $(if ($Version) { "tags/$Version" } else { 'latest' })
        try {
            $release = Invoke-RestMethod -Uri $api -Headers $headers
        } catch {
            throw "No release found at $api. If the repository is private, sign in with 'gh auth login' or set GITHUB_TOKEN. ($($_.Exception.Message))"
        }
        $assets = @($release.assets | Where-Object { $_.name -like '*windows-x64.zip*' })
        if ($assets.Count -eq 0) { throw "Release $($release.tag_name) has no Windows x64 download." }
        $headers['Accept'] = 'application/octet-stream'
        foreach ($asset in $assets) {
            Write-Host "Downloading $($asset.name)..."
            Invoke-WebRequest -Uri $asset.url -Headers $headers -OutFile (Join-Path $work $asset.name)
        }
    }

    $zip = Get-ChildItem $work -Filter '*windows-x64.zip' | Select-Object -First 1
    $sum = Get-ChildItem $work -Filter '*windows-x64.zip.sha256' | Select-Object -First 1
    if (-not $zip) { throw 'The download has no zip.' }
    if (-not $sum) { throw 'The download has no checksum; refusing to install an unchecked file.' }
    $expected = ((Get-Content $sum.FullName -Raw).Trim() -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 $zip.FullName).Hash.ToLowerInvariant()
    if ($expected -ne $actual) { throw "Checksum mismatch: expected $expected, got $actual." }
    Write-Host "Checksum OK."

    $unpacked = Join-Path $work 'unpacked'
    Expand-Archive -Path $zip.FullName -DestinationPath $unpacked
    New-Item -ItemType Directory -Force $InstallDir | Out-Null
    Copy-Item (Join-Path $unpacked '*') $InstallDir -Force
    $exe = Join-Path $InstallDir 'ramharness.exe'

    if (-not $NoPath) {
        $userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
        $entries = @($userPath -split ';' | Where-Object { $_ })
        if ($entries -notcontains $InstallDir) {
            [Environment]::SetEnvironmentVariable('Path', (($entries + $InstallDir) -join ';'), 'User')
            Write-Host "Added $InstallDir to your user PATH. Open a new terminal to use it."
        }
    }

    $reported = & $exe version --json | ConvertFrom-Json
    $deps = Join-Path $InstallDir 'setup-deps.ps1'
    if (-not $NoDependencies -and (Test-Path $deps)) {
        Write-Host ""
        & powershell.exe -NoProfile -ExecutionPolicy Bypass -File $deps
    }
    Write-Host ""
    Write-Host "ramharness $($reported.version) is installed at $exe"
    Write-Host "Next: set a provider key (for example GEMINI_API_KEY) and run 'ramharness chat --provider gemini'."
    Write-Host "Check the setup with 'ramharness doctor'."
} finally {
    Remove-Item -Recurse -Force $work -ErrorAction SilentlyContinue
}
