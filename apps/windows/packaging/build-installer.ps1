<#
Builds the Windows setup wizard (JARVIS-<version>-windows-x64-setup.exe) with Inno Setup.

  ./build-installer.ps1 -Version 0.8.12
  ./build-installer.ps1 -Version 0.8.12 -PfxPath x.pfx      # also Authenticode-signs the installer; password from $env:JARVIS_PFX_PASSWORD

Needs: .NET SDK from global.json and Inno Setup 6 (free: choco install innosetup). Nothing secret is stored.
The icon and the wizard images are generated here, so the repository holds no binary assets.
#>
param(
    [string] $Output = (Join-Path ([IO.Path]::GetTempPath()) 'jarvis-installer'),
    [string] $Version = '0.1.0',
    [string] $PfxPath
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$publish = Join-Path $Output 'publish'
$assets = Join-Path $Output 'assets'
if (Test-Path $Output) { Remove-Item $Output -Recurse -Force }
New-Item -ItemType Directory -Force $publish, $assets | Out-Null

# --- brand artwork: gold ring on the dark background, same look as the MSIX tiles ---------------------------------------
Add-Type -AssemblyName System.Drawing
function New-Ring([int] $size) {
    $bmp = New-Object System.Drawing.Bitmap $size, $size, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.Color]::Transparent)
    $g.FillEllipse((New-Object System.Drawing.SolidBrush ([System.Drawing.ColorTranslator]::FromHtml('#0B1220'))), 0, 0, $size - 1, $size - 1)
    $w = [Math]::Max(1.5, $size / 12.0)
    $pen = New-Object System.Drawing.Pen ([System.Drawing.ColorTranslator]::FromHtml('#E8B84A')), $w
    $m = $size * 0.22
    $g.DrawEllipse($pen, $m, $m, $size - 2 * $m, $size - 2 * $m)
    $g.Dispose()
    return $bmp
}
function Save-Ico([string] $path, [int[]] $sizes) {
    $pngs = foreach ($s in $sizes) { $b = New-Ring $s; $ms = New-Object IO.MemoryStream; $b.Save($ms, [System.Drawing.Imaging.ImageFormat]::Png); $b.Dispose(); ,$ms.ToArray() }
    $fs = [IO.File]::Create($path); $w = New-Object IO.BinaryWriter $fs
    $w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$sizes.Count)
    $offset = 6 + 16 * $sizes.Count
    for ($i = 0; $i -lt $sizes.Count; $i++) {
        $s = $sizes[$i]; $dim = if ($s -ge 256) { 0 } else { $s }
        $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
        $w.Write([uint16]1); $w.Write([uint16]32); $w.Write([uint32]$pngs[$i].Length); $w.Write([uint32]$offset)
        $offset += $pngs[$i].Length
    }
    foreach ($p in $pngs) { $w.Write($p) }
    $w.Dispose(); $fs.Dispose()
}
function Save-Wizard([string] $path, [int] $w, [int] $h, [int] $ring) {
    $bmp = New-Object System.Drawing.Bitmap $w, $h
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.SmoothingMode = 'AntiAlias'
    $g.Clear([System.Drawing.ColorTranslator]::FromHtml('#0B1220'))
    $pen = New-Object System.Drawing.Pen ([System.Drawing.ColorTranslator]::FromHtml('#E8B84A')), ([Math]::Max(2, $ring / 14.0))
    $g.DrawEllipse($pen, ($w - $ring) / 2, ($h - $ring) / 2, $ring, $ring)
    $g.Dispose(); $bmp.Save($path, [System.Drawing.Imaging.ImageFormat]::Bmp); $bmp.Dispose()
}
$ico = Join-Path $assets 'jarvis.ico'
Save-Ico $ico @(16, 24, 32, 48, 64, 256)
Save-Wizard (Join-Path $assets 'wizard-side.bmp') 164 314 110
Save-Wizard (Join-Path $assets 'wizard-small.bmp') 55 55 36

# --- the app ------------------------------------------------------------------------------------------------------------
dotnet publish (Join-Path $root 'src/Jarvis.App/Jarvis.App.csproj') -c Release -p:Platform=x64 -r win-x64 --self-contained `
    -p:RestoreLockedMode=false "-p:ApplicationIcon=$ico" -o $publish
if ($LASTEXITCODE -ne 0) { throw 'publish failed' }
if (Test-Path (Join-Path $root '../../.git')) { git -C $root checkout -- '*packages.lock.json' 2>$null }
if (-not (Test-Path (Join-Path $publish 'Jarvis.App.exe'))) { throw 'Jarvis.App.exe missing from the publish output' }

# --- the setup wizard ---------------------------------------------------------------------------------------------------
$iscc = @("$env:ProgramFiles\Inno Setup 6\ISCC.exe", "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe") | Where-Object { $_ -and (Test-Path $_) } | Select-Object -First 1
if (-not $iscc) { throw 'Inno Setup 6 not found (choco install innosetup).' }
$name = "JARVIS-$Version-windows-x64-setup"
& $iscc "/DAppVersion=$Version" "/DSourceDir=$publish" "/DAssetsDir=$assets" "/DOutputDir=$Output" "/DOutputName=$name" (Join-Path $PSScriptRoot 'installer/JARVIS.iss')
if ($LASTEXITCODE -ne 0) { throw 'ISCC failed' }
$setup = Join-Path $Output "$name.exe"

if ($PfxPath) {
    $packages = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $env:USERPROFILE '.nuget/packages' }
    $tools = Get-ChildItem (Join-Path $packages 'microsoft.windows.sdk.buildtools/*/bin/*/x64') -Directory -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
    if (-not $tools) { throw 'signtool not found: restore src/Jarvis.App first.' }
    & (Join-Path $tools.FullName 'signtool.exe') sign /fd SHA256 /f $PfxPath /p $env:JARVIS_PFX_PASSWORD $setup
    if ($LASTEXITCODE -ne 0) { throw 'signtool sign failed' }
} else {
    Write-Host 'Installer is not Authenticode-signed (no certificate given): Windows SmartScreen will warn.'
}
Write-Host "Built: $setup"
Get-Item $setup | Format-List Name, Length
