# Builds dist\FilePorter-windows-store.msix from the release binary, for
# uploading to the Microsoft Store (Microsoft signs it; no certificate needed).
# Run from the fileporter-backend folder after `tauri build` on Windows.
param(
  [string]$IdentityName  = $(if ($env:MSIX_IDENTITY_NAME) { $env:MSIX_IDENTITY_NAME } else { "FilePorter.FilePorter" }),
  [string]$Publisher     = $(if ($env:MSIX_PUBLISHER) { $env:MSIX_PUBLISHER } else { "CN=FilePorter" }),
  [string]$PublisherName = $(if ($env:MSIX_PUBLISHER_NAME) { $env:MSIX_PUBLISHER_NAME } else { "FilePorter" })
)
$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

$conf    = Get-Content src-tauri\tauri.conf.json -Raw | ConvertFrom-Json
$version = "$($conf.version).0"
$layout  = Join-Path $env:RUNNER_TEMP "msix-layout"
if (-not $env:RUNNER_TEMP) { $layout = Join-Path $env:TEMP "msix-layout" }
Remove-Item -Recurse -Force $layout -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Path "$layout\Assets" | Out-Null

$exe = @("target\release\FilePorter.exe", "target\release\fileporter.exe") | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $exe) { throw "Release binary not found in target\release" }
Copy-Item $exe "$layout\FilePorter.exe"

# Store tiles from the app icon, centred on a transparent canvas.
$src = [System.Drawing.Image]::FromFile((Resolve-Path "src-tauri\icons\icon.png"))
function Tile([string]$name, [int]$w, [int]$h, [double]$scale) {
  $bmp = New-Object System.Drawing.Bitmap $w, $h
  $g = [System.Drawing.Graphics]::FromImage($bmp)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::HighQualityBicubic
  $g.Clear([System.Drawing.Color]::Transparent)
  $s = [int]([Math]::Min($w, $h) * $scale)
  $g.DrawImage($src, [int](($w - $s) / 2), [int](($h - $s) / 2), $s, $s)
  $g.Dispose(); $bmp.Save("$layout\Assets\$name", [System.Drawing.Imaging.ImageFormat]::Png); $bmp.Dispose()
}
Tile "Square44x44Logo.png" 44 44 1.0
Tile "Square150x150Logo.png" 150 150 0.66
Tile "Wide310x150Logo.png" 310 150 0.66
Tile "StoreLogo.png" 50 50 1.0
$src.Dispose()

(Get-Content scripts\msix\AppxManifest.xml -Raw).
  Replace("@IDENTITY_NAME@", $IdentityName).Replace("@PUBLISHER@", [Security.SecurityElement]::Escape($Publisher)).
  Replace("@PUBLISHER_NAME@", [Security.SecurityElement]::Escape($PublisherName)).Replace("@VERSION@", $version) |
  Set-Content -Encoding UTF8 "$layout\AppxManifest.xml"

$makeappx = Get-ChildItem "${env:ProgramFiles(x86)}\Windows Kits\10\bin\*\x64\makeappx.exe" | Sort-Object FullName -Descending | Select-Object -First 1
if (-not $makeappx) { throw "makeappx.exe (Windows SDK) not found" }
New-Item -ItemType Directory -Force -Path dist | Out-Null
& $makeappx.FullName pack /d $layout /p dist\FilePorter-windows-store.msix /o
if ($LASTEXITCODE -ne 0) { throw "makeappx failed with code $LASTEXITCODE" }
Write-Host "Built dist\FilePorter-windows-store.msix ($IdentityName, $Publisher, $version)"
