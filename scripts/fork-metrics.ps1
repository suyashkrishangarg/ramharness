# Collect reproducible size, coupling and dependency evidence for the C0.7 fork gate.
# Usage: powershell -NoProfile -File scripts\fork-metrics.ps1 [-Out docs\fork-gate\metrics.json]
param(
    [string]$ForkRoot,
    [string]$Out = 'docs\fork-gate\metrics.json'
)

$ErrorActionPreference = 'Stop'

$repoRoot = Split-Path -Parent $PSScriptRoot
if (-not $ForkRoot) {
    $ForkRoot = Join-Path $repoRoot 'vendor\codex'
}
$ForkRoot = [System.IO.Path]::GetFullPath($ForkRoot)
$rsRoot = Join-Path $ForkRoot 'codex-rs'
$manifest = Join-Path $rsRoot 'Cargo.toml'
if (-not (Test-Path -LiteralPath $manifest)) {
    throw "fork workspace not found: $manifest"
}
if (-not [System.IO.Path]::IsPathRooted($Out)) {
    $Out = Join-Path $repoRoot $Out
}
$outDir = Split-Path -Parent $Out
if (-not (Test-Path -LiteralPath $outDir)) {
    New-Item -ItemType Directory -Force -Path $outDir | Out-Null
}

$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
if (-not (Test-Path -LiteralPath $cargo)) {
    $cargo = 'cargo'
}

function Get-Loc {
    param([string]$Path)
    return [System.IO.File]::ReadAllLines($Path).Count
}

function Test-ProductionFile {
    param([System.IO.FileInfo]$File)
    return ($File.Name -notmatch '_tests?\.rs$') -and
        ($File.FullName -notmatch '\\tests\\') -and
        ($File.Name -ne 'test_support.rs')
}

$commit = (& git -C $ForkRoot rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0) {
    throw "could not read the fork commit"
}
$dirty = (& git -C $ForkRoot status --porcelain | Measure-Object -Line).Lines

Write-Host 'Reading cargo metadata...'
$metadata = (& $cargo metadata --no-deps --offline --format-version 1 --manifest-path $manifest) | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) {
    throw "cargo metadata failed"
}

$allFiles = Get-ChildItem -Path $rsRoot -Recurse -Filter *.rs -File |
    Where-Object { $_.FullName -notmatch '\\target\\|\\codex-rs\\vendor\\' }
$prodFiles = $allFiles | Where-Object { Test-ProductionFile $_ }

Write-Host "Counting $($allFiles.Count) Rust files..."
$allLoc = 0
$prodLoc = 0
$locByFile = @{}
foreach ($file in $allFiles) {
    $lines = Get-Loc $file.FullName
    $locByFile[$file.FullName] = $lines
    $allLoc += $lines
    if (Test-ProductionFile $file) {
        $prodLoc += $lines
    }
}

$crates = foreach ($package in $metadata.packages) {
    $dir = (Split-Path -Parent $package.manifest_path).TrimEnd('\') + '\'
    $files = $allFiles | Where-Object { $_.FullName.StartsWith($dir, [System.StringComparison]::OrdinalIgnoreCase) }
    $crateAll = 0
    $crateProd = 0
    foreach ($file in $files) {
        $crateAll += $locByFile[$file.FullName]
        if (Test-ProductionFile $file) {
            $crateProd += $locByFile[$file.FullName]
        }
    }
    [pscustomobject]@{
        name = $package.name
        files = @($files).Count
        loc = $crateAll
        prodLoc = $crateProd
    }
}
$crates = $crates | Sort-Object loc -Descending

$names = @($metadata.packages | ForEach-Object { $_.name })
$edges = foreach ($package in $metadata.packages) {
    foreach ($dependency in $package.dependencies) {
        if (($names -contains $dependency.name) -and ($dependency.name -ne $package.name)) {
            [pscustomobject]@{ from = $package.name; to = $dependency.name }
        }
    }
}

$coreEdges = @($edges | Where-Object { $_.from -eq 'codex-core' })
$coreDependents = @($edges | Where-Object { $_.to -eq 'codex-core' })

Write-Host 'Counting coupling markers in core/src...'
$coreFiles = Get-ChildItem -Path (Join-Path $rsRoot 'core\src') -Recurse -Filter *.rs -File
$patterns = [ordered]@{
    'openai'        = '(?i)openai'
    'ResponseItem'  = 'ResponseItem'
    'chatgpt'       = '(?i)chatgpt'
    'openai_models' = 'openai_models'
    'ReasoningEffort' = 'ReasoningEffort'
    'ModelPreset'   = 'ModelPreset'
    'ModelsManager' = 'ModelsManager'
    'AskForApproval' = 'AskForApproval'
    'ExtensionRegistry' = 'ExtensionRegistry'
}
$coupling = foreach ($entry in $patterns.GetEnumerator()) {
    $regex = [regex]::new($entry.Value)
    $matches = 0
    $files = 0
    foreach ($file in $coreFiles) {
        $count = $regex.Matches([System.IO.File]::ReadAllText($file.FullName)).Count
        if ($count -gt 0) {
            $files++
            $matches += $count
        }
    }
    [pscustomobject]@{ marker = $entry.Key; matches = $matches; files = $files }
}

$result = [pscustomobject]@{
    schema = 'ramharness.fork-gate.metrics.v1'
    generatedAtUtc = [DateTime]::UtcNow.ToString('o')
    forkCommit = $commit
    forkDirtyLines = $dirty
    workspace = [pscustomobject]@{
        packages = @($metadata.packages).Count
        crates = @($crates).Count
        rustFiles = @($allFiles).Count
        rustLoc = $allLoc
        prodFiles = @($prodFiles).Count
        prodLoc = $prodLoc
        internalEdges = @($edges).Count
        coreDirectDependencies = $coreEdges.Count
        cratesDependingOnCore = $coreDependents.Count
    }
    topCrates = @($crates | Select-Object -First 15)
    coreDirectDependencies = @($coreEdges | ForEach-Object { $_.to } | Sort-Object)
    cratesDependingOnCore = @($coreDependents | ForEach-Object { $_.from } | Sort-Object)
    coupling = @($coupling)
}

$json = $result | ConvertTo-Json -Depth 6
[System.IO.File]::WriteAllText($Out, $json + "`n", [System.Text.UTF8Encoding]::new($false))

Write-Host ''
Write-Host "Fork commit:         $commit"
Write-Host "Workspace packages:  $($result.workspace.packages)"
Write-Host "Rust files/LOC:      $($result.workspace.rustFiles) / $($result.workspace.rustLoc)"
Write-Host "Production files/LOC:$($result.workspace.prodFiles) / $($result.workspace.prodLoc)"
Write-Host "Internal edges:      $($result.workspace.internalEdges)"
Write-Host "core deps/dependents:$($result.workspace.coreDirectDependencies) / $($result.workspace.cratesDependingOnCore)"
Write-Host "Metrics:             $Out"
