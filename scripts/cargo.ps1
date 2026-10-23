<#
.SYNOPSIS
Runs cargo with the MSVC environment loaded.
#>
param(
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$CargoArgs
)
$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'load-env.ps1')

$vcvars = 'C:\Program Files (x86)\Microsoft Visual Studio\2022\BuildTools\VC\Auxiliary\Build\vcvars64.bat'
if (Test-Path -LiteralPath $vcvars) {
    $line = '"' + $vcvars + '" >nul && set'
    $output = & cmd.exe /d /c $line
    foreach ($entry in $output) {
        $i = $entry.IndexOf('=')
        if ($i -gt 0) {
            [Environment]::SetEnvironmentVariable($entry.Substring(0, $i), $entry.Substring($i + 1), 'Process')
        }
    }
}

$cargoExe = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
& $cargoExe @CargoArgs
exit $LASTEXITCODE
