<#
Builds, packs and signs the Windows client as an MSIX.

  ./build-msix.ps1                       # test-signs with a throw-away certificate generated now (never trusted, never stored)
  ./build-msix.ps1 -PfxPath x.pfx        # signs with the owner's real certificate; the password is read from $env:JARVIS_PFX_PASSWORD
                                         # (-Publisher must equal the certificate subject)

Nothing secret is kept: the test certificate and its random password live in the temp output folder only.
#>
param(
    [string] $Output = (Join-Path ([IO.Path]::GetTempPath()) 'jarvis-msix'),
    [string] $Version = '0.1.0.0',
    [string] $Publisher = 'CN=JARVIS Dev',
    [string] $PfxPath
)
$ErrorActionPreference = 'Stop'
$root = Resolve-Path (Join-Path $PSScriptRoot '..')
$stage = Join-Path $Output 'layout'
if (Test-Path $Output) { Remove-Item $Output -Recurse -Force }
New-Item -ItemType Directory -Force $stage | Out-Null

dotnet publish (Join-Path $root 'src/Jarvis.App/Jarvis.App.csproj') -c Release -p:Platform=x64 -r win-x64 --self-contained -p:RestoreLockedMode=false -o $stage
if ($LASTEXITCODE -ne 0) { throw 'publish failed' }
# A runtime-specific restore rewrites the lock files; put them back so a local run leaves the tree clean.
if (Test-Path (Join-Path $root '../../.git')) { git -C $root checkout -- '*packages.lock.json' 2>$null }

$packages = if ($env:NUGET_PACKAGES) { $env:NUGET_PACKAGES } else { Join-Path $env:USERPROFILE '.nuget/packages' }
$tools = Get-ChildItem (Join-Path $packages 'microsoft.windows.sdk.buildtools/*/bin/*/x64') -Directory -ErrorAction SilentlyContinue | Sort-Object FullName | Select-Object -Last 1
if (-not $tools) { throw 'makeappx/signtool not found: restore src/Jarvis.App first (Microsoft.Windows.SDK.BuildTools).' }
$makeappx = Join-Path $tools.FullName 'makeappx.exe'
$signtool = Join-Path $tools.FullName 'signtool.exe'

# Placeholder-free assets: flat tiles in the brand background, generated here (no binary assets in the repo).
Add-Type -AssemblyName System.Drawing
New-Item -ItemType Directory -Force (Join-Path $stage 'Assets') | Out-Null
foreach ($a in @(@('Square44x44Logo.png', 44), @('Square150x150Logo.png', 150), @('StoreLogo.png', 50))) {
    $bmp = New-Object System.Drawing.Bitmap $a[1], $a[1]
    $g = [System.Drawing.Graphics]::FromImage($bmp)
    $g.Clear([System.Drawing.ColorTranslator]::FromHtml('#0B1220'))
    $pen = New-Object System.Drawing.Pen ([System.Drawing.ColorTranslator]::FromHtml('#E8B84A')), ([Math]::Max(2, $a[1] / 20))
    $m = $a[1] * 0.2
    $g.DrawEllipse($pen, $m, $m, $a[1] - 2 * $m, $a[1] - 2 * $m)
    $g.Dispose(); $bmp.Save((Join-Path $stage "Assets/$($a[0])"), [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}

(Get-Content (Join-Path $PSScriptRoot 'AppxManifest.template.xml') -Raw).
    Replace('@NAME@', 'Jarvis.Windows').Replace('@PUBLISHER@', $Publisher).Replace('@VERSION@', $Version) |
    Set-Content (Join-Path $stage 'AppxManifest.xml') -Encoding utf8

$msix = Join-Path $Output 'Jarvis.msix'
& $makeappx pack /d $stage /p $msix /o
if ($LASTEXITCODE -ne 0) { throw 'makeappx failed' }

if ($PfxPath) {
    $password = $env:JARVIS_PFX_PASSWORD
    $pfx = $PfxPath
} else {
    Write-Host 'No certificate given: test-signing with a throw-away self-signed certificate (not trusted by Windows).'
    $rsa = [Security.Cryptography.RSA]::Create(3072)
    $req = [Security.Cryptography.X509Certificates.CertificateRequest]::new($Publisher, $rsa, [Security.Cryptography.HashAlgorithmName]::SHA256, [Security.Cryptography.RSASignaturePadding]::Pkcs1)
    $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509BasicConstraintsExtension]::new($false, $false, 0, $true))
    $eku = [Security.Cryptography.OidCollection]::new(); [void]$eku.Add([Security.Cryptography.Oid]::new('1.3.6.1.5.5.7.3.3'))
    $req.CertificateExtensions.Add([Security.Cryptography.X509Certificates.X509EnhancedKeyUsageExtension]::new($eku, $true))
    $cert = $req.CreateSelfSigned([DateTimeOffset]::UtcNow.AddMinutes(-5), [DateTimeOffset]::UtcNow.AddDays(30))
    $bytes = New-Object byte[] 18; [Security.Cryptography.RandomNumberGenerator]::Create().GetBytes($bytes)
    $password = [Convert]::ToBase64String($bytes)
    $pfx = Join-Path $Output 'test-signing.pfx'
    [IO.File]::WriteAllBytes($pfx, $cert.Export('Pfx', $password))
}
& $signtool sign /fd SHA256 /f $pfx /p $password $msix
if ($LASTEXITCODE -ne 0) { throw 'signtool sign failed' }
Write-Host "Signed: $msix"
Get-AuthenticodeSignature $msix | Format-List Status, StatusMessage, SignerCertificate
