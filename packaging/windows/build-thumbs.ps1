<#
.SYNOPSIS
  Build maewpdf_thumbs.dll, File Explorer's thumbnails of PDF files, beside the app's binaries.

.DESCRIPTION
  Built on its own, without craft-fonts (CRAFT_FONTS_DIR): the library would otherwise carry a
  second copy of tens of megabytes of fonts. A separate target folder keeps that difference from
  rebuilding the app each time. The C runtime is linked statically, as in the app.
#>
param([string] $Target = 'x86_64-pc-windows-msvc')
$ErrorActionPreference = 'Stop'
$Root = (Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$TargetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $Root 'target' }
$Work = Join-Path $TargetDir 'thumbs'
$Flags = 'CARGO_TARGET_' + ($Target.ToUpper() -replace '-', '_') + '_RUSTFLAGS'
$Kept = @{}
foreach ($name in 'CRAFT_FONTS_DIR', 'CRAFT_FONTS_REQUIRED', $Flags) { $Kept[$name] = [Environment]::GetEnvironmentVariable($name) }
Push-Location $Root
try {
  [Environment]::SetEnvironmentVariable('CRAFT_FONTS_DIR', $null)
  [Environment]::SetEnvironmentVariable('CRAFT_FONTS_REQUIRED', $null)
  [Environment]::SetEnvironmentVariable($Flags, '-C target-feature=+crt-static')
  cargo build --release --locked -p pdfcraft-thumbs --target $Target --target-dir $Work
  if ($LASTEXITCODE -ne 0) { throw "cargo build of maewpdf_thumbs.dll failed ($LASTEXITCODE)" }
} finally {
  Pop-Location
  foreach ($name in $Kept.Keys) { [Environment]::SetEnvironmentVariable($name, $Kept[$name]) }
}
$Bin = Join-Path $TargetDir "$Target\release"
New-Item -ItemType Directory -Force -Path $Bin | Out-Null
Copy-Item -Force (Join-Path $Work "$Target\release\maewpdf_thumbs.dll") $Bin
