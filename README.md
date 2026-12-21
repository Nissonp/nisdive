# NisDive

NisDive is a local Windows desktop agent. The shell is a tray icon, a floating command bar, a global hotkey, and an Esc kill switch. Screen reading, redaction, planning, local voice, guide mode, saved skills, and desktop input sit behind that shell. The policy process still decides every action. There is no updater.

The program name is **NisDive**. The package and the config directory are `nisdive`. Anyone can build it from this repository and run it on a Windows PC.

## What you can do

The bar starts visible. **Ctrl+Space** hides and shows it. **Ctrl+Shift+Space** holds the microphone. **Esc** stops recording, speech, and the guide overlay whenever the bar is visible, a command is running, the microphone is on, or a confirmation is waiting. Closing the window hides NisDive to the tray. **Quit** in the tray asks the policy process to stop, then exits. There is no setting that turns the kill switch off, and Esc cannot be chosen as the show hotkey.

Typed commands, with no model call:

| Command | Effect |
|---|---|
| `help` | List commands |
| `status` | Lane, kill switch, policy epoch, audit length, network seal |
| `lane` | Show the active lane |
| `lane work` | Switch lane. Also `default`, `personal`, `projects` |
| `privacy` | Show the never-capture list |
| `privacy add process NAME` | Add a lane-local process rule |
| `privacy add title TEXT` | Add a lane-local window-title rule |
| `privacy remove ID` | Remove a lane-local rule. Seeded rules stay |
| `scroll up` / `scroll down` | Scroll at the last pointer, with no model |
| `back` / `forward` | Alt+Left or Alt+Right |
| `copy` / `paste` | Ctrl+C or Ctrl+V |
| `switch window` | Alt+Tab |
| `screenshot` | Copy the current screen region |
| `key status` | List saved model-key names, never the keys |
| `voice on` / `voice off` | Turn local voice on or off. Voice cannot approve |
| `mute` / `unmute` | Stop or resume spoken replies |
| `guide on` / `guide off` | Highlight instead of clicking |
| `click 7` | Click overlay 7, or highlight it while guide mode is on |
| `point` / `highlight` | Label, box, and line at the pointer while guide mode is on |
| `skill list` | List saved skills for the active lane |
| `skill record pause` then `skill store` | Remember the next local actions, then save them |
| `skill save pause {json}` | Save an actions list. No model is called |
| `skill run pause` | Replay that skill through the policy process |
| `ptt` | Toggle the microphone. A second `ptt` sends the recording to local Whisper |
| `ptt scroll up` | Use these words as the voice transcript. They cannot approve |
| `hotkey ctrl+alt+space` | Change the show chord |
| `audit` | Check the hash chain for this lane |
| `stop` | Kill switch |
| `quit` | Kill switch, then exit |
| `drill pay` and the other drills | Exercise a gate |

A sentence is sent to a model only when `planner.json` is present. Local-only mode is the default and refuses every non-loopback endpoint. NisDive does not accept an API key on the command line. `key set` is refused and the secret is not echoed.

Drills: `pay`, `send`, `delete`, `shell`, `capture`, `click`, `terminal`, `settings`.

A payment, send, delete, settings change, or unnamed click asks for a physical code. The code is shown in the confirmation field (and, in headless mode, on a `confirmation-code:` line). Type it there with the keyboard. The command line will not take it. Voice will not take it, including the words "allow" and "approve" and a spoken copy of the code. There is no "never ask" switch. A shell, a terminal, Ctrl+Alt+Delete, and a never-capture window are refused even if a code is typed.

## Voice

Voice starts off. `voice on`, then hold **Ctrl+Shift+Space** or press **Talk** in the bar. NisDive records 16 kHz mono audio from the PC microphone and, on release or a second tap, posts that WAV to the loopback Whisper server. `ptt` with no words is the same toggle. `ptt scroll up` skips the microphone and uses those words. Either path is still a command: it cannot type or satisfy a confirmation code. `mute` skips spoken replies. Esc stops the recording and any speech immediately, and it does not send the audio.

NisDive always records from the **current Windows default microphone** (the waveIn `WAVE_MAPPER`). Plug in or connect a headset and make it the default input, and the next recording uses it; nothing is pinned to one device and NisDive does not need a restart. Replies play on the current default output.

Near-silent clips never reach Whisper. NisDive measures each clip in 20 ms frames and drops it when there is no real speech (the floor is 300 RMS on the 16-bit scale; `silence_floor` in `voice.json` changes it). The Whisper bridge applies the same gate, raises quiet speech before transcription, and drops the filler phrases Whisper invents on noise ("Thank you.", "[BLANK_AUDIO]").

### Hands-free

Press **Hands-Free** in the window, or type or say `handsfree on`. NisDive then listens continuously: it waits for you to start talking, waits for a natural pause (about 1.1 s, so a breath mid-sentence does not cut you off; `end_silence_ms` in `voice.json` changes it), transcribes locally, answers or acts, speaks the reply, and listens again. The microphone is closed while NisDive speaks and for 350 ms afterwards, so it never hears itself. `handsfree off`, the button, `stop`, or Esc turns it off. Ctrl+Shift+Space still works; while hands-free is on it takes the microphone for one push-to-talk utterance. A confirmation code still has to be typed.

### What NisDive says

With a planner configured, a sentence is either conversation or a desktop task. "Hey, what's up?" gets a short spoken answer and no desktop action. "Open Notepad", "open calculator", "open chrome", or "open youtube.com" opens the app or site through the policy-checked `open` action (shells, terminals, and script files are refused). Common app and site names are recognized locally without calling the model. Spoken output is only the reply or a short confirmation such as "Opening Notepad."; the window log keeps the full observation, plan, policy decision, and audit lines.

Spoken replies use the Windows voice (`System.Speech`) when `voice.json` is absent. On Windows the default speech-to-text address is `http://127.0.0.1:8080`. To name it yourself, create `%APPDATA%\nisdive\voice.json`:

```json
{
  "v": 1,
  "stt_url": "http://127.0.0.1:8080",
  "tts": "kokoro",
  "tts_url": "http://127.0.0.1:8082",
  "tts_voice": "af_heart",
  "local_only": true
}
```

Start whisper.cpp on that address. NisDive posts the WAV to `/inference` and reads `text`. `tts` may be `windows`, `piper`, `kokoro`, or `mock`. Piper posts `{"text":"..."}` to `tts_url`. Kokoro posts `{"input":"...","voice":"af_heart"}` to `/v1/audio/speech` on `tts_url` (`tts_voice` picks the voice). `scripts/windows/kokoro-tts-server.py` serves that endpoint with `kokoro-onnx` (Python 3.12 venv in `tts\kokoro\venv`, model files `kokoro-v1.0.onnx` and `voices-v1.0.bin` in `tts\kokoro`), warms the model up at start, and falls back to the Piper server script beside it if Kokoro cannot load. Both URLs must be `http://` on `127.0.0.1`, `localhost`, or `::1`. A public host, an `https` URL, a redirect, and a fallback key are refused. The spoken reply never includes the confirmation code.

## Saved skills and guide mode

A skill is a JSON list of the fourteen typed actions, stored at `lanes/<lane>/skills/<name>.json`. `skill run` sends each step to `nisdive-policyd`. It does not call a model. A hard step stops the run and waits for the confirmation field. Later steps are not sent. A shell name is rejected when the skill is saved.

`guide on` shows numbered tags for the redacted UI tree and turns `click 7` and `point` into a label, a box, and a line. On Windows those marks are painted in a click-through window that stays above other apps (`WS_EX_LAYERED`, `WS_EX_TRANSPARENT`, `WS_EX_TOPMOST`, `WS_EX_NOACTIVATE`). The window does not read pixels from other programs. Marks that would cover a banking, healthcare, or password-manager window are left out. `guide off` and Esc hide the overlay. With guide mode off, `click 7` is a real click and the numbers are shown for that selection. Overlay numbers start at 1.

## Where files live

Windows: `%APPDATA%\nisdive`  
If `APPDATA` is unset: `%USERPROFILE%\AppData\Roaming\nisdive`

Linux and macOS, for tests: `$XDG_CONFIG_HOME/nisdive` or `~/.config/nisdive`

```
nisdive/
  config.json
  planner.json          optional; omitted means no model is called
  voice.json            optional; omitted means the Windows voice and no Whisper server
  keystore.key          local test keystore, or keys.dpapi on Windows
  keys.bin
  instance.lock
  lanes/
    personal/audit.jsonl
    personal/profile.json
    personal/skills/pause.json
    default/...
    work/...
    projects/...
```

`config.json` stores the version, the show hotkey, and the active lane. A starter file is `config.template.json`. Copy it to `%APPDATA%\nisdive\config.json` if you want to set the hotkey or lane before the first launch. Keys that would disable approval, disable the kill switch, allow a shell, turn on updates, or enable telemetry are rejected.

Each lane has its own audit log and its own extra never-capture rules. The seeded banking, healthcare, and password-manager rules are in every lane and cannot be removed. A fresh install starts in the `personal` lane. The audit is append-only JSONL with a SHA-256 chain. Window titles, typed text, confirmation codes, and privacy patterns are not written there.

## Build on Windows

1. Install [Visual Studio Build Tools](https://visualstudio.microsoft.com/visual-cpp-build-tools/) and select **Desktop development with C++**.
2. Install [rustup](https://rustup.rs/) and the stable MSVC toolchain:

   ```powershell
   rustup default stable-x86_64-pc-windows-msvc
   ```

   Use current stable Cargo. The NisDive crates are edition 2021. The lockfile also contains platform crates whose manifests use Cargo's edition 2024 support, so Cargo 1.83 cannot parse the full tree.

3. From this repository:

   ```powershell
   cargo test --workspace --locked
   cargo build --release --workspace --locked
   ```

   Both binaries are required. `cargo build -p nisdive-shell` alone does not produce `nisdive-policyd.exe`, and the shell will not start without it beside `nisdive.exe`.

4. Run `target\release\nisdive.exe`.

   Ctrl+Space shows the bar. Esc is the kill switch. The tray tooltip and the window title are **NisDive**.

5. Optional, in an elevated PowerShell, after the release build:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\windows-firewall.ps1
   ```

   That adds an outbound block rule for `nisdive-policyd.exe`. The policy process also has no socket API in its dependency tree. The script does not install an updater.

`scripts\build-windows.ps1` runs the test and release build above.

6. Package a folder you can copy to another PC:

   ```powershell
   powershell -ExecutionPolicy Bypass -File .\scripts\package-windows.ps1
   ```

   That writes `dist\nisdive\` with `nisdive.exe`, `nisdive-policyd.exe`, `windows-firewall.ps1`, `config.template.json`, and `QUICKSTART.txt`. Copy that folder. Run `dist\nisdive\nisdive.exe`. The firewall script in the folder blocks outbound traffic for the policy process that sits beside it.

There is no auto-update. NisDive does not check a server for a newer build. The package script does not download a runtime.

## Try the gates without the window

From a terminal, after `cargo build --workspace --locked`:

```powershell
target\release\nisdive.exe --headless
```

Then type `status`, `drill pay`, and `/approve` followed by the printed code. `/approve` exists so a terminal can submit the physical code. The on-screen command line cannot.

On Linux the same check is `scripts/phase1-smoke.sh`.

## Layout

```
crates/nisdive-schema       typed actions, lanes, protocol
crates/nisdive-policy       risk, approval, never-capture, audit, mock desktop
crates/nisdive-policyd      the policy process (stdio only, Win32 input on Windows)
crates/nisdive-perception   capture, UI tree, OCR interface, redaction
crates/nisdive-planner      model planner, local-only egress, encrypted keys
crates/nisdive-voice        microphone, loopback Whisper, Piper, Kokoro, and the Windows voice
crates/nisdive-overlay      click-through guide window; tests use a mock painter
crates/nisdive-skills       lane-scoped saved workflows, with no model call
crates/nisdive-shell-core   command parsing and kill-switch state
crates/nisdive-shell        tray, command bar, hotkey  (binary name: nisdive)
```

See [ARCHITECTURE.md](ARCHITECTURE.md) for the process boundary and the rest of the roadmap.

## This build does not

- open a microphone for the `record` action (push-to-talk is the only recording path)
- draw guide marks on top of a never-capture window
- follow a model or voice redirect, or silently fall back from a local engine to a cloud engine
- let a voice transcript submit a confirmation code
- update itself
- listen on a port
