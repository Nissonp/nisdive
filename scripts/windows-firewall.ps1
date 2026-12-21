# Block outbound traffic from the NisDive policy process.
# Run in an elevated PowerShell after a release build.
# This does not add an allow rule and does not install an updater.
$ErrorActionPreference = "Stop"
$Beside = Join-Path $PSScriptRoot "nisdive-policyd.exe"
$Root = Split-Path -Parent $PSScriptRoot
$Built = Join-Path $Root "target\release\nisdive-policyd.exe"
if (Test-Path $Beside) {
    $Exe = $Beside
} elseif (Test-Path $Built) {
    $Exe = $Built
} else {
    Write-Error "Build the workspace first, or place nisdive-policyd.exe beside this script. Missing $Built"
}

$Name = "NisDive policy process (block outbound)"
Get-NetFirewallRule -DisplayName $Name -ErrorAction SilentlyContinue |
    Remove-NetFirewallRule

New-NetFirewallRule `
    -DisplayName $Name `
    -Direction Outbound `
    -Program $Exe `
    -Action Block `
    -Profile Any | Out-Null

Write-Host "Outbound blocked for $Exe"
