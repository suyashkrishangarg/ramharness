<#
.SYNOPSIS
Installs the built Windows installer on a throwaway machine and checks what it leaves.

.DESCRIPTION
Checks that both programs carry their product details, that the command runs, and that the app opens
and stays open; saves a picture of the screen in dist\smoke. It installs for the current user, so it
refuses to run outside CI. /UPDATE leaves out Node.js, trail and ego lite.
#>
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This installs ramharness on the machine; it runs in CI only.' }
$root = Split-Path -Parent $PSScriptRoot
$setup = Get-ChildItem (Join-Path $root 'desktop\src-tauri\target\release\bundle\nsis\*-setup.exe') | Select-Object -First 1
$pictures = Join-Path $root 'dist\smoke'
New-Item -ItemType Directory -Force $pictures | Out-Null

$install = Start-Process $setup.FullName -ArgumentList '/S', '/UPDATE' -Wait -PassThru
if ($install.ExitCode -ne 0) { throw "The installer ended with $($install.ExitCode)" }
$dir = Join-Path $env:LOCALAPPDATA 'ramharness'
foreach ($name in 'ramharness.exe', 'ramharness-desktop.exe') {
    $details = (Get-Item (Join-Path $dir $name)).VersionInfo
    Write-Host "$name | $($details.ProductName) $($details.ProductVersion) | $($details.CompanyName)"
    if ($details.ProductName -ne 'ramharness' -or -not $details.ProductVersion) { throw "$name has no product details" }
}
& (Join-Path $dir 'ramharness.exe') doctor
if ($LASTEXITCODE -ne 0) { throw 'ramharness doctor failed' }

$app = Start-Process (Join-Path $dir 'ramharness-desktop.exe') -PassThru
Start-Sleep -Seconds 15
if ($app.HasExited) { throw "The app ended with $($app.ExitCode)" }
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$bitmap = New-Object Drawing.Bitmap $screen.Width, $screen.Height
[Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
$bitmap.Save((Join-Path $pictures 'windows.png'))
Stop-Process -Id $app.Id
