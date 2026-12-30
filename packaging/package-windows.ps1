param(
    [Parameter(Mandatory = $true)][string]$Version,
    [Parameter(Mandatory = $true)][string]$Target,
    [Parameter(Mandatory = $true)][string]$ArchSuffix,
    [Parameter(Mandatory = $true)][string]$ArchAllowed
)

$ErrorActionPreference = 'Stop'

$root = (Get-Location).Path
$iscc = Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'
if (-not (Test-Path $iscc)) { $iscc = Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe' }

$sourceExe = Join-Path $root "target\$Target\release\pi-rs-gui.exe"
$sourceIcon = Join-Path $root 'icons\icon.ico'
$outputDir = Join-Path $root 'dist'
$iss = Join-Path $root 'packaging\windows.iss'

& $iscc "/DAppVersion=$Version" "/DSourceExe=$sourceExe" "/DSourceIcon=$sourceIcon" "/DOutputDir=$outputDir" "/DArchSuffix=$ArchSuffix" "/DArchAllowed=$ArchAllowed" "/DArchInstall=$ArchAllowed" $iss
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }
Get-ChildItem $outputDir
