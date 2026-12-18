param([string]$Tag)

$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$version = (Get-Content "$root/src-tauri/tauri.conf.json" -Raw | ConvertFrom-Json).version
if ($Tag -and $Tag -cne "v$version") { throw "Expected tag v$version" }
$release = "$root/src-tauri/target/release"
$setup = "$release/bundle/nsis/DiskSage_${version}_x64-setup.exe"
$out = "$root/dist/release"
New-Item -ItemType Directory -Force -Path $out | Out-Null
$files = @(
    Copy-Item -LiteralPath $setup -Destination "$out/DiskSage-Setup-x64.exe" -PassThru
    Copy-Item -LiteralPath "$release/disksage.exe" -Destination "$out/DiskSage-x64.exe" -PassThru
)
$files | ForEach-Object {
    $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $_.FullName).Hash.ToLowerInvariant()
    "$hash  $($_.Name)"
} | Set-Content -Encoding ascii "$out/SHA256SUMS.txt"
