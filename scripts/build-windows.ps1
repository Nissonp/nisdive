# Build NisDive on Windows. Run from anywhere.
# Requires rustup stable (MSVC) and the Desktop C++ build tools.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
Set-Location $Root

cargo test --workspace --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

cargo build --release --workspace --locked
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

$Shell = Join-Path $Root "target\release\nisdive.exe"
$Policy = Join-Path $Root "target\release\nisdive-policyd.exe"
Write-Host "NisDive: $Shell"
Write-Host "Policy:  $Policy"
Write-Host "Run nisdive.exe. Ctrl+Space shows the bar. Esc is the kill switch."
