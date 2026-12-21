# Build a portable NisDive folder. No download and no updater.
# Run scripts\build-windows.ps1 first, from anywhere.
$ErrorActionPreference = "Stop"
$Root = Split-Path -Parent $PSScriptRoot
$Release = Join-Path $Root "target\release"
$Shell = Join-Path $Release "nisdive.exe"
$Policy = Join-Path $Release "nisdive-policyd.exe"
if (-not (Test-Path $Shell)) {
    Write-Error "Missing $Shell. Run scripts\build-windows.ps1 first."
}
if (-not (Test-Path $Policy)) {
    Write-Error "Missing $Policy. Run scripts\build-windows.ps1 first."
}

$Dist = Join-Path $Root "dist\nisdive"
if (Test-Path $Dist) {
    Remove-Item -Recurse -Force $Dist
}
New-Item -ItemType Directory -Path $Dist | Out-Null
Copy-Item $Shell (Join-Path $Dist "nisdive.exe")
Copy-Item $Policy (Join-Path $Dist "nisdive-policyd.exe")
Copy-Item (Join-Path $PSScriptRoot "windows-firewall.ps1") (Join-Path $Dist "windows-firewall.ps1")
Copy-Item (Join-Path $Root "config.template.json") (Join-Path $Dist "config.template.json")

@'
NisDive quick start
===================

This folder is a local copy. It does not check for updates and it does not
download anything.

1. Optional. Copy config.template.json to %APPDATA%\nisdive\config.json.
   If you skip this, NisDive creates the default config on first launch.
2. Run nisdive.exe. Both nisdive.exe and nisdive-policyd.exe must stay in
   this folder.
3. Ctrl+Space shows the bar. Esc stops speech and every in-flight action.
4. Optional, in an elevated PowerShell, from this folder:

   powershell -ExecutionPolicy Bypass -File .\windows-firewall.ps1

   That blocks outbound traffic from nisdive-policyd.exe. It does not add
   an allow rule.

Voice
-----
Voice is off until you type: voice on
Spoken replies use the Windows voice unless voice.json names Piper or Kokoro.
Mute with: mute
Start again with: unmute
Push-to-talk: hold Ctrl+Shift+Space, press Talk, or type ptt.
Release or type ptt again. NisDive records 16 kHz mono audio and posts
the WAV to Whisper on 127.0.0.1. Esc stops the microphone and does not send it.
ptt followed by words skips the microphone. Voice cannot type a confirmation code.

The default speech-to-text address is http://127.0.0.1:8080. To name it,
put this in %APPDATA%\nisdive\voice.json:

{
  "v": 1,
  "stt_url": "http://127.0.0.1:8080",
  "tts": "windows",
  "local_only": true
}

Piper or Kokoro use "tts": "piper" or "tts": "kokoro" and a tts_url on
127.0.0.1. A public address is refused.

Saved skills
------------
skill list
skill save pause {"actions":[{"kind":"wait","millis":10}]}
skill run pause

A skill is replayed through the policy process. It does not call a model.
A payment, send, or delete step stops for the confirmation field.

Guide
-----
guide on
click 7

Guide mode shows numbered tags and a label, box, and line in a click-through
window above other apps. It does not click, and it skips never-capture windows.
Esc or guide off hides it. guide off returns numbered clicks to real clicks.
'@ | Set-Content -Encoding utf8 (Join-Path $Dist "QUICKSTART.txt")

Write-Host "Portable NisDive: $Dist"
Write-Host "No auto-update. Run dist\nisdive\nisdive.exe"
