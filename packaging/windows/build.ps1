# Builds FreeRealmsRevival-x64.msi and FreeRealmsRevival-Setup-x64.exe from a finished osfr-launcher.exe.
#   packaging/windows/build.ps1 -Launcher <osfr-launcher.exe> -Version 0.4.0 -Out <folder>
# -Wix: wix.exe or wix.dll of WiX 6.0.2. -WixUi: WixToolset.UI.wixext.dll of the same version; left out,
# the extension added with "wix extension add" is used. -Iscc: ISCC.exe of Inno Setup 6.7.4.
param(
    [Parameter(Mandatory)][string]$Launcher,
    [Parameter(Mandatory)][string]$Version,
    [Parameter(Mandatory)][string]$Out,
    [string]$Wix = 'wix',
    [string]$WixUi = 'WixToolset.UI.wixext',
    [string]$Iscc = "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe"
)
$ErrorActionPreference = 'Stop'
$here = $PSScriptRoot
$repo = (Resolve-Path "$here\..\..").Path
$Launcher = (Resolve-Path $Launcher).Path
$Out = (New-Item -ItemType Directory -Force $Out).FullName

# Windows Installer knows only number.number.number: "v0.4.0-beta.1" installs as 0.4.0.
if ($Version -notmatch '^v?(\d{1,3}\.\d{1,3}\.\d{1,5})(-[0-9A-Za-z.-]+)?$') { throw "bad version: $Version" }
$number = $Matches[1]

$work = Join-Path $Out 'work'
New-Item -ItemType Directory -Force $work | Out-Null

function ConvertTo-Rtf([string]$Source, [string]$Target, [string]$Font, [int]$Size) {
    $text = [IO.File]::ReadAllText($Source)
    if ($text -match '[^\x00-\x7f]') { throw "$Source must be plain ASCII" }
    $text = $text -replace '([\\{}])', '\$1' -replace "\r?\n", "\par`r`n"
    [IO.File]::WriteAllText($Target, "{\rtf1\ansi\deff0{\fonttbl{\f0 $Font;}}\f0\fs$Size`r`n$text}", [Text.Encoding]::ASCII)
}
ConvertTo-Rtf "$here\notice.txt" "$work\notice.rtf" 'Tahoma' 17
ConvertTo-Rtf "$repo\LICENSE" "$work\license.rtf" 'Consolas' 14

$msi = Join-Path $Out 'FreeRealmsRevival-x64.msi'
$arguments = @(
    'build', "$here\launcher.wxs", '-arch', 'x64', '-ext', $WixUi, '-pdbtype', 'none',
    '-intermediatefolder', "$work\wix", '-o', $msi,
    '-d', "Version=$number", '-d', "Launcher=$Launcher", '-d', "Repo=$repo", '-d', "Rtf=$work",
    '-d', "Art=$here\art", '-d', "IconDir=$repo\packaging\icon"
)
if ($Wix -like '*.dll') { & dotnet $Wix @arguments } else { & $Wix @arguments }
if ($LASTEXITCODE) { throw "wix failed ($LASTEXITCODE)" }

# The setup program must recognise its own package when it is already installed.
$installer = New-Object -ComObject WindowsInstaller.Installer
$database = $installer.OpenDatabase($msi, 0)
$view = $database.OpenView("SELECT ``Value`` FROM ``Property`` WHERE ``Property`` = 'ProductCode'")
$view.Execute()
$productCode = $view.Fetch().StringData(1)
$view.Close()
foreach ($object in $view, $database, $installer) { [void][Runtime.InteropServices.Marshal]::FinalReleaseComObject($object) }
if ($productCode -notmatch '^\{[0-9A-F-]{36}\}$') { throw "no product code in $msi" }

& $Iscc /Qp "/DVersion=$number" "/DMsi=$msi" "/DProductCode=$productCode" "/DOut=$Out" "$here\setup.iss"
if ($LASTEXITCODE) { throw "Inno Setup failed ($LASTEXITCODE)" }

Remove-Item -Recurse -Force $work
Get-ChildItem $Out -File | Select-Object Name, Length
