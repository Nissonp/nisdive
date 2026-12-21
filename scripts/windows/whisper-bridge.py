# NisDive speech-to-text bridge.
# NisDive POSTs raw WAV bytes (Content-Type: application/octet-stream) to
# http://127.0.0.1:8080/inference and reads JSON {"text": "..."}.
# whisper.cpp's whisper-server.exe expects a multipart upload, so this bridge
# listens on 8080, wraps the WAV as multipart, forwards it to whisper-server on
# 127.0.0.1:8081, and returns the JSON with a Content-Length (no chunking).
#
# Silence gate: Whisper invents short phrases ("Thank you.", "Hey, what's up?")
# when it is given near-silence. The bridge measures the clip in 20 ms frames
# and returns {"text": ""} without calling Whisper when there is no real
# speech in it. Quiet speech is gain-normalized before transcription, and
# known filler phrases on low-confidence segments are dropped.
import array
import io
import json
import math
import os
import sys
import time
import uuid
import wave
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LISTEN = ("127.0.0.1", 8080)
BACKEND = "http://127.0.0.1:8081/inference"
MAX_BODY = 20 * 1024 * 1024
FLOOR = float(os.environ.get("NISDIVE_SILENCE_FLOOR", "300"))
NO_SPEECH = 0.6
FILLERS = {
    "you", "thank you", "thanks", "thanks for watching", "thank you for watching",
    "thank you so much for watching", "please subscribe", "bye", "uh", "um", "hmm",
    "blank audio", "silence", "music",
}

BRIDGE_LOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bridge.log")


def blog(msg):
    try:
        with open(BRIDGE_LOG, "a", encoding="utf-8") as fh:
            fh.write("%s %s\n" % (time.strftime("%Y-%m-%d %H:%M:%S"), msg))
    except Exception:
        pass


def read_wav(wav):
    with wave.open(io.BytesIO(wav)) as wf:
        params = wf.getparams()
        frames = wf.readframes(params.nframes)
    samples = array.array("h")
    if params.sampwidth == 2:
        samples.frombytes(frames[: len(frames) - (len(frames) % 2)])
        if sys.byteorder != "little":
            samples.byteswap()
        if params.nchannels > 1:
            samples = array.array("h", samples[:: params.nchannels])
    return params, samples


def level(samples, rate):
    """Frame RMS stats over 20 ms frames: overall, noise (p20), loud (p90), voiced ms."""
    step = max(1, rate // 50)
    frames = []
    for start in range(0, len(samples), step):
        chunk = samples[start:start + step]
        if not chunk:
            continue
        if hasattr(math, "sumprod"):
            energy = math.sumprod(chunk, chunk)
        else:
            energy = sum(x * x for x in chunk)
        frames.append(math.sqrt(energy / len(chunk)))
    if not frames:
        return {"overall": 0, "noise": 0, "loud": 0, "voiced_ms": 0, "secs": 0.0}
    ordered = sorted(frames)
    pick = lambda q: ordered[int(round((len(ordered) - 1) * q))]
    total = sum(f * f for f in frames) / len(frames)
    return {
        "overall": int(math.sqrt(total)),
        "noise": int(pick(0.2)),
        "loud": int(pick(0.9)),
        "voiced_ms": 20 * sum(1 for f in frames if f >= FLOOR),
        "secs": round(len(samples) / float(rate or 1), 2),
    }


def has_speech(stats):
    loud, noise = stats["loud"], stats["noise"]
    return (
        stats["voiced_ms"] >= 160
        and loud >= FLOOR
        and (loud >= 2.0 * noise or loud >= 4.0 * FLOOR)
    )


def normalize(params, samples):
    """Raise quiet speech so its peak is about -3 dBFS (at most 8x). Returns a mono 16-bit WAV."""
    peak = max((abs(x) for x in samples), default=0)
    gain = 1.0
    if 0 < peak < 16000:
        gain = min(8.0, 23000.0 / peak)
    if gain > 1.01:
        samples = array.array("h", (max(-32768, min(32767, int(x * gain))) for x in samples))
    out = io.BytesIO()
    with wave.open(out, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(params.framerate)
        data = samples
        if sys.byteorder != "little":
            data = array.array("h", samples)
            data.byteswap()
        wf.writeframes(data.tobytes())
    return out.getvalue(), gain


def folded(text):
    keep = "".join(ch for ch in text.lower() if ch.isalnum() or ch.isspace())
    return " ".join(keep.split())


def forward(wav, fmt):
    boundary = "nisdive" + uuid.uuid4().hex
    parts = [
        ("--%s\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n"
         "Content-Type: audio/wav\r\n\r\n" % boundary).encode() + wav + b"\r\n"
    ]
    fields = (("response_format", fmt), ("language", "en"), ("temperature", "0.0"))
    for name, value in fields:
        parts.append(
            ("--%s\r\nContent-Disposition: form-data; name=\"%s\"\r\n\r\n%s\r\n" % (boundary, name, value)).encode()
        )
    parts.append(("--%s--\r\n" % boundary).encode())
    req = urllib.request.Request(
        BACKEND,
        data=b"".join(parts),
        method="POST",
        headers={"Content-Type": "multipart/form-data; boundary=" + boundary},
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=60) as resp:
        return json.loads(resp.read().decode("utf-8", "replace"))


def transcribe(wav):
    """Returns (text, note)."""
    try:
        params, samples = read_wav(wav)
    except Exception as err:
        return "", "unreadable wav (%s)" % err
    stats = level(samples, params.framerate)
    note = "secs=%.2f rms=%d noise=%d loud=%d voiced_ms=%d" % (
        stats["secs"], stats["overall"], stats["noise"], stats["loud"], stats["voiced_ms"])
    if not has_speech(stats):
        return "", note + " gate=silence"
    clip, gain = normalize(params, samples)
    note += " gain=%.1f" % gain
    try:
        value = forward(clip, "verbose_json")
    except Exception:
        value = forward(clip, "json")
    text = (value.get("text") or "").strip()
    segments = value.get("segments") or []
    probs = [s.get("no_speech_prob") for s in segments if isinstance(s, dict) and s.get("no_speech_prob") is not None]
    if probs and min(probs) > NO_SPEECH:
        return "", note + " gate=no_speech(%.2f) heard=%r" % (min(probs), text)
    if text.startswith("[") or text.startswith("(") or folded(text) in FILLERS:
        return "", note + " gate=filler heard=%r" % text
    return text, note


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        return

    def send_json(self, code, payload):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self.send_json(200, json.dumps({"status": "ok", "silence_floor": FLOOR}).encode())

    def do_POST(self):
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        if length <= 0 or length > MAX_BODY:
            self.send_json(400, b'{"text":"","error":"missing audio"}')
            return
        wav = b""
        while len(wav) < length:
            chunk = self.rfile.read(length - len(wav))
            if not chunk:
                break
            wav += chunk
        started = time.time()
        try:
            text, note = transcribe(wav)
            blog("POST bytes=%d %s -> text=%r (%.2fs)" % (len(wav), note, text, time.time() - started))
            self.send_json(200, json.dumps({"text": text}).encode("utf-8"))
        except Exception as err:
            blog("POST bytes=%d -> ERROR %s" % (len(wav), err))
            self.send_json(502, json.dumps({"text": "", "error": str(err)}).encode())


if __name__ == "__main__":
    ThreadingHTTPServer(LISTEN, Handler).serve_forever()
