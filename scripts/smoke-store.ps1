<#
.SYNOPSIS
Installs the Store package on a throwaway Windows machine and checks that it works.

.DESCRIPTION
Signs a copy with a certificate made for this run, trusts that certificate for the machine and
installs the package: only for CI, so it refuses to run anywhere else.
#>
$ErrorActionPreference = 'Stop'
if (-not $env:CI) { throw 'This changes what the machine trusts; it runs in CI only.' }
$root = Split-Path -Parent $PSScriptRoot
$package = Get-ChildItem (Join-Path $root 'dist\*-store-x64.msix') | Select-Object -First 1
$pictures = Join-Path $root 'dist\smoke'
New-Item -ItemType Directory -Force $pictures | Out-Null

$cert = New-SelfSignedCertificate -Type Custom -Subject 'CN=ramharness test' -KeyUsage DigitalSignature `
    -CertStoreLocation Cert:\CurrentUser\My -TextExtension '2.5.29.37={text}1.3.6.1.5.5.7.3.3', '2.5.29.19={text}'
$public = Join-Path $env:RUNNER_TEMP 'test.cer'
Export-Certificate -Cert $cert -FilePath $public | Out-Null
Import-Certificate -FilePath $public -CertStoreLocation Cert:\LocalMachine\TrustedPeople | Out-Null
$signtool = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\10.*\x64\signtool.exe" | Sort-Object FullName | Select-Object -Last 1
$signed = Join-Path $env:RUNNER_TEMP 'test.msix'
Copy-Item $package.FullName $signed
& $signtool.FullName sign /fd SHA256 /sha1 $cert.Thumbprint $signed
if ($LASTEXITCODE -ne 0) { throw 'signing failed' }

Add-AppxPackage -Path $signed
$app = Get-AppxPackage ramharness.test
Write-Host "installed in $($app.InstallLocation)"

# The terminal command, through its alias.
$alias = Join-Path $env:LOCALAPPDATA 'Microsoft\WindowsApps\ramharness.exe'
& $alias version
if ($LASTEXITCODE -ne 0) { throw 'ramharness did not start' }
& $alias doctor
if ($LASTEXITCODE -ne 0) { throw 'ramharness doctor failed' }

# The app, as the Start menu opens it.
Start-Process "shell:AppsFolder\$($app.PackageFamilyName)!App"
Start-Sleep -Seconds 15
$running = Get-Process ramharness-desktop -ErrorAction SilentlyContinue
if (-not $running) { throw 'The app is not running.' }
Write-Host "the app runs from $($running.Path) with the window '$($running.MainWindowTitle)'"
Add-Type -AssemblyName System.Windows.Forms, System.Drawing
$screen = [Windows.Forms.Screen]::PrimaryScreen.Bounds
$bitmap = New-Object Drawing.Bitmap $screen.Width, $screen.Height
[Drawing.Graphics]::FromImage($bitmap).CopyFromScreen($screen.Location, [Drawing.Point]::Empty, $screen.Size)
$bitmap.Save((Join-Path $pictures 'store.png'))
Stop-Process -Id $running.Id
