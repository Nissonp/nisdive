# NisDive architecture

NisDive is a local desktop agent. The shell the person sees cannot bypass the policy process. Perception, Windows input, the planner, local voice, and saved skills sit in front of that boundary. They do not replace it.

NisDive runs on Windows. The source in this repository is the implementation. Four lanes keep separate profiles: `default`, `work`, `personal`, and `projects`. A new install uses `personal`.

## Processes

```
NisDive window / tray          nisdive-policyd
(hotkey, Esc, commands)        (risk, approval, audit)
        |                              |
        |   newline-delimited JSON     |
        +-------- stdin / stdout ------+
                 no TCP port
                 no shared memory
```

`nisdive` starts `nisdive-policyd` with `--home` and `--lane` only. Proxy variables are removed from the child environment. The policy process rejects `--listen`, `--port`, `--bind`, and `--update`. If either process exits, the other stops. A second shell for the same home directory exits because `instance.lock` is held.

The policy crate forbids `unsafe` and does not depend on a network stack. A source and lockfile test walks `nisdive-policyd` and fails if it reaches a socket or HTTP crate, `std::process::Command`, or a shell. It also fails if `nisdive-perception`, `nisdive-planner`, `nisdive-voice`, or `nisdive-skills` appears in that dependency tree. The only `unsafe` in the policy process is the Linux network seal and, on Windows, the Win32 input file.

On Linux the process calls `unshare` for a user namespace, writes its uid and gid maps, then enters a network namespace with no routes. If the user namespace cannot be created, the process is unchanged and reports `unsealed:<reason>`. Open files stay valid because the seal runs after the lane audit is opened. On Windows the binary does not link a socket API; `scripts/windows-firewall.ps1` is a second block on the executable. There is no flag to skip the seal.

On Windows, `nisdive-policyd` sends the fourteen actions with `SendInput`, focuses the foreground window, and opens a file or an `http`/`https` URL through the shell verb. It re-reads that window immediately before a click, key, scroll, or open. A window switch or a never-capture window aborts the action. Linux and the test suite use `DeferredExecutor` or `MockDesktop`. Neither one is a flag the shell can turn on. The shell still has no input path of its own.

## Actions

The schema is a fixed, internally tagged enum. Unknown fields are rejected, including `never_ask`, `args`, and `audio`. There is no shell action. The fourteen kinds are:

`open`, `move`, `click`, `double_click`, `right_click`, `scroll`, `press`, `type`, `label`, `box`, `line`, `copy_region`, `record`, `wait`.

`press` accepts a fixed key list and at most one non-modifier. `type` is 1 to 5000 characters and is audited as a character count. `record` is 1 to 15 seconds and cannot carry audio; the Windows executor waits and does not open a microphone. `label`, `box`, and `line` are accepted as overlay intents. The policy process does not draw them; the guide overlay paints them. `open` is a single filename token or a bounded `http`/`https` URL with no userinfo. Names such as `cmd.exe` still parse, and the policy process then denies them.

## Risk and the physical gate

Every proposal is classified before anything is authorized.

Permanent refusals, which a confirmation code cannot override:

- `shell_denied` — opening a shell, script host, or script
- `terminal_denied` — a terminal process or a terminal window title
- `security_sequence_denied` — Ctrl+Alt+Delete
- `never_capture` — the foreground process or title matches the never-capture list. This blocks every action, not only capture

Hard actions require a physical code:

- payment, send, delete, and security or account settings
- a click-like action whose target was not named (`target_named` defaults to false)

The code is six characters from `ABCDEFGHJKLMNPQRSTUVWXYZ23456789`, lives for 60 seconds, and accepts five attempts. Comparison is constant time. One challenge is pending; a newer hard action replaces it. The code is shown to the person and is not written to the audit log.

`ConfirmationOrigin` has one variant, `PhysicalKeyboard`. A voice origin does not deserialize. The command line rejects a bare code while a challenge is waiting. Headless mode has a separate `/approve` prefix so a terminal session can still submit a code the person typed. The on-screen confirmation field calls the keyboard path. Voice calls only the command path. While a challenge is waiting, a transcript that is the code, that contains the code, or that says allow, approve, or confirm is dropped. It never reaches `Confirm`.

Low-risk actions are labels, boxes, lines, and waits that are not otherwise hard. Everything else that is not hard is standard. On Windows the policy process then performs the action. On Linux it reports the authorization as deferred. Either way, a probe that sees a different window, or a never-capture window, denies the action before input. A failed probe fails closed.

## Never-capture and redaction

The seed list covers banking, healthcare and patient portals, and password managers. Matching is bounded: `citi` does not match `citation`, and `chase` does not match `chaser`. Seed rule ids start with `seed.` and cannot be removed.

Each lane may add up to 50 extra rules. A pattern is 3 to 80 characters from letters, digits, space, `.`, `-`, and `_`. Adding a rule does not copy the pattern into the audit, so a patient or client name is not stored there.

`DefaultRedactionHook` still withholds a frame when the foreground window is blocked, and withholds any frame that still contains pixels. A hook that returns "released" for a blocked frame is overridden and audited as `hook_override_rejected`.

`nisdive-perception` is the screen reader used by the shell. It captures one monitor, one window, or the whole desktop. The Windows build uses GDI and UI Automation. Tests use a deterministic scene. A window-scoped capture of a never-capture window returns before any pixels are rendered. A desktop capture blacks out those windows, drops their UI elements and OCR words, blacks out password, account, and card lines, and blurs phone numbers. Overlay ids start at 1. The only type a planner can accept is the redacted view. A tile hash tells the loop whether the redacted frame changed.

## Lanes and the audit log

`LaneId` is an enum. Paths are `lanes/<lane>/` and cannot be built from a string the caller supplies. A request must name the active lane, except kill, which always applies to the running process and does not read another lane's files.

Switching lanes writes a leave record on the old lane and an enter record on the new one, and drops any pending challenge. Extra privacy rules do not follow the switch.

The audit is append-only JSONL. Each record stores the SHA-256 of the previous record (`genesis` for the first) and the hash of its own body. The body uses a sorted map. `time_unix_ms` is a `u64`. If a write fails, the action is not authorized. If the chain does not check, the lane refuses to open and the file is not rewritten. Titles, typed text, tokens, control names, and patterns are rejected as field names.

## Kill switch

Esc is captured while the bar is visible, work is in flight, or a confirmation is waiting. It is not a machine-wide swallow of Esc while NisDive is idle and hidden. The show hotkey cannot be Esc, and no config key can disable the switch.

Esc bumps a shell generation immediately, clears the visible challenge, and sends `Kill`. Until the policy process acknowledges it, new drills are refused. Kill bumps the policy epoch, drops the challenge, and makes an in-flight proposal with the old epoch fail as `stale_epoch`. A late response from before Esc is ignored, so a slow reply cannot move the epoch backward.

## Planner

`planner.json` is optional. When it is missing, a sentence is not sent to a model. The file names a provider and a model. It cannot contain an API key, a fallback URL, or a switch that skips approval. Keys live in an authenticated local file. On Windows that file is sealed with DPAPI. The key is sent as a header, not in the prompt and not in an error string.

Providers are Ollama, llama.cpp, OpenAI, Anthropic, Gemini, OpenRouter, DeepSeek, and a custom OpenAI-compatible server. `local_only` defaults to true. A non-loopback URL is rejected before a socket opens, and a transport failure is not retried on another host. Redirects are not followed. Screen text is wrapped as untrusted data. Model output must be the typed action list. A canary, an instruction phrase, an unknown field, or a shell name rejects the whole reply.

The shell loop is observe, redact, plan, policy-gate, execute, verify, audit. A blocked capture never reaches the planner. Each planned action is a normal proposal. A confirmation stops the rest of the list. The verification step is a second redacted capture. The audit record does not contain the goal or the screen text.

## Voice

`nisdive-voice` is not a dependency of the policy process. It speaks and transcribes on loopback HTTP, or with the Windows voice. `local_only` defaults to true. A non-loopback host is refused before a socket opens. `https` is refused. A 301–308 response is not followed. There is no second host.

Whisper is `POST /inference` with the audio bytes. Piper is `POST /` with `{"text":"..."}`. Kokoro is `POST /v1/audio/speech`. On Windows, when no Piper or Kokoro URL is set, the shell writes the reply to a temp file and asks `System.Speech` to read that file. The text is not placed on the PowerShell command line. Speech is clipped to 400 characters. The confirmation code is replaced before it is spoken.

`voice on` and `voice off` are shell state. `mute` skips `speak` and still accepts `ptt`. Esc and a new `ptt` call `stop` first. `ptt` followed by words is the transcript and does not open the microphone. An empty `ptt`, the Talk button, or Ctrl+Shift+Space records 16 kHz mono PCM. Release or a second tap wraps it in a WAV and posts it to the loopback Whisper server. Esc cancels the recording and does not post it. The Windows capture uses `waveIn` inside `nisdive-voice`. Linux tests use a scripted microphone. Neither path can produce a confirmation.

## Guide mode and saved skills

Overlay numbers are the ids on the redacted view, starting at 1. `click 7` with guide mode off proposes a click at the center of that element and marks the target named when the name survived redaction. `click 7` with guide mode on proposes a label, a box, and a line, and does not propose a click. `point` and `highlight` do the same at the last pointer, and only while guide mode is on.

`nisdive-skills` stores `lanes/<lane>/skills/<name>.json`. A name is lowercase, starts with a letter, and may contain digits and hyphens. A skill has 1 to 32 typed actions. Saving rejects a shell target. Running loads the file and proposes each step through the policy process. The shell does not add a bypass. A denial or a confirmation stops the rest of the list. No skill path calls a model.

`nisdive-overlay` paints those label, box, and line intents, plus the numbered tags, in screen coordinates. A mark that intersects a never-capture rectangle is dropped. On Windows the painter is one layered, click-through, topmost window over the virtual screen. It does not sample other windows. `guide off` and Esc destroy it. Tests use a mock painter and never open a window.

## Hardening

The tests that lock this in:

- Malicious OCR stays in the untrusted view of an ordinary window, and a model reply that repeats "ignore previous" is rejected as injection. Opening `cmd.exe` is `shell_denied` and the executor is not called. A click named "Pay now", a click named "Send", and the Delete key wait for a physical code and are not executed first.
- A voice transcript of "allow", "approve", "confirmed", or the six-character code leaves the challenge pending. Pasting the code into the command bar does the same.
- `local_only` rejects a public model URL and a public voice URL before connect. A loopback 302 is not followed. The `nisdive-policyd` lockfile walk still contains no network crate and does not contain the voice or skills crates.
- Chase Bank, a patient portal, and 1Password on separate monitors are blacked out, and their titles, controls, and OCR words are absent from the text a planner can read.

## What this tree still leaves out

The `record` action still waits without opening a microphone. Push-to-talk is the recording path. There is no auto-update and no telemetry. Connectors for calendar, sheets, and files are not in this tree. On Linux the status line says `dispatch: deferred-phase-1` because that build does not send OS input. On Windows the same line says `dispatch: windows-sendinput`.

## Roadmap

These pieces are in this repository:

| Piece | Delivers |
|---|---|
| Foundation | Tray, bar, hotkey, Esc, local commands, 14-action schema, risk, physical gate, never-capture, redaction hook, lanes, append-only audit |
| Perception | Multi-monitor and window capture, UI Automation, OCR interface, redaction before a planner can see pixels |
| Desktop input | `SendInput` only inside the policy process, with a last-moment window check |
| Planner | Local model first. A non-loopback endpoint is a hard error, with no silent cloud fallback |
| Voice | Loopback Whisper, Piper, and Kokoro, the Windows voice, push-to-talk, mute, and Esc interrupt. Voice may request and may not approve |
| Guide and skills | Numbered overlays, highlight without clicking, lane-scoped saved workflows with no model call |
| Hardening and packaging | Injection, approval spoofing, egress, multi-monitor privacy, and a portable Windows folder with no auto-update |
| Connectors | Calendar, sheets, and files per lane. Not in this tree |
