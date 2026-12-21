# NisDive local neural text-to-speech server (Piper).
#
# NisDive, with "tts": "piper" and "tts_url": "http://127.0.0.1:8082" in voice.json,
# POSTs {"text": "..."} to http://127.0.0.1:8082/ and expects WAV bytes back.
# With "tts": "kokoro" it POSTs {"model":"kokoro","input":"...","voice":"af_heart"}
# to /v1/audio/speech; this server answers that path too, using the same Piper voice.
# The reply is a 16-bit PCM WAV with Content-Length and Connection: close.
import io
import json
import os
import subprocess
import sys
import tempfile
import threading
import time
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
PIPER = os.path.join(HERE, "piper", "piper.exe")
MODEL = os.path.join(HERE, "en_US-lessac-high.onnx")
LOG = os.path.join(HERE, "tts.log")
LISTEN = ("127.0.0.1", 8082)
MAX_BODY = 64 * 1024
CREATE_NO_WINDOW = 0x08000000
LOCK = threading.Lock()


def log(msg):
    try:
        with open(LOG, "a", encoding="utf-8") as fh:
            fh.write("%s %s\n" % (time.strftime("%Y-%m-%d %H:%M:%S"), msg))
    except Exception:
        pass


def clean_wav(wav):
    """Return a canonical WAV containing only fmt and data, with correct sizes."""
    if wav[:4] != b"RIFF" or wav[8:12] != b"WAVE":
        raise RuntimeError("not a RIFF WAV")
    pos = 12
    fmt = None
    data = None
    while pos + 8 <= len(wav):
        cid = wav[pos:pos + 4]
        size = int.from_bytes(wav[pos + 4:pos + 8], "little")
        if cid == b"fmt ":
            fmt = wav[pos + 8:pos + 8 + size]
        elif cid == b"data":
            end = pos + 8 + size
            data = wav[pos + 8:] if size == 0 or end > len(wav) else wav[pos + 8:end]
            break
        pos += 8 + size + (size % 2)
    if fmt is None or data is None:
        raise RuntimeError("WAV missing fmt or data")
    channels = int.from_bytes(fmt[2:4], "little")
    rate = int.from_bytes(fmt[4:8], "little")
    width = int.from_bytes(fmt[14:16], "little") // 8
    data = data[: len(data) - (len(data) % (width * channels))]
    out = io.BytesIO()
    with wave.open(out, "wb") as wf:
        wf.setnchannels(channels)
        wf.setsampwidth(width)
        wf.setframerate(rate)
        wf.writeframes(data)
    return out.getvalue()


def synthesize(text):
    started = time.time()
    # Piper must write a real file. On Windows, WAV sent through piper's stdout is
    # corrupted by text-mode CRLF translation (0x0A becomes 0x0D 0x0A), which
    # shifts the 16-bit samples and turns the speech into loud static.
    fd, out_path = tempfile.mkstemp(suffix=".wav", dir=HERE)
    os.close(fd)
    with LOCK:
        proc = subprocess.run(
            [PIPER, "--model", MODEL, "--output_file", out_path],
            input=(text.strip().replace("\r", " ").replace("\n", " ") + "\n").encode("utf-8"),
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
            creationflags=CREATE_NO_WINDOW if os.name == "nt" else 0,
            timeout=30,
        )
    try:
        with open(out_path, "rb") as fh:
            wav = fh.read()
    finally:
        try:
            os.remove(out_path)
        except OSError:
            pass
    if proc.returncode == 0 and wav[:4] == b"RIFF":
        wav = clean_wav(wav)
    if proc.returncode != 0 or wav[:4] != b"RIFF":
        raise RuntimeError("piper failed rc=%s bytes=%d" % (proc.returncode, len(wav)))
    log("synth chars=%d bytes=%d secs=%.2f" % (len(text), len(wav), time.time() - started))
    return wav


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        return

    def send_bytes(self, code, payload, ctype):
        self.send_response(code)
        self.send_header("Content-Type", ctype)
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self.send_bytes(200, b'{"status":"ok","engine":"piper","voice":"en_US-lessac-high"}', "application/json")

    def do_POST(self):
        path = self.path.split("?", 1)[0]
        if path not in ("/", "/v1/audio/speech"):
            self.send_bytes(404, b'{"error":"not found"}', "application/json")
            return
        try:
            length = int(self.headers.get("Content-Length", "0"))
        except ValueError:
            length = 0
        if length <= 0 or length > MAX_BODY:
            self.send_bytes(400, b'{"error":"missing text"}', "application/json")
            return
        raw = b""
        while len(raw) < length:
            chunk = self.rfile.read(length - len(raw))
            if not chunk:
                break
            raw += chunk
        try:
            data = json.loads(raw.decode("utf-8", "replace"))
            text = data.get("text") or data.get("input") or ""
        except Exception:
            text = raw.decode("utf-8", "replace")
        if not str(text).strip():
            self.send_bytes(400, b'{"error":"missing text"}', "application/json")
            return
        try:
            wav = synthesize(str(text))
        except Exception as err:
            log("error %s" % err)
            self.send_bytes(500, b'{"error":"synthesis failed"}', "application/json")
            return
        self.send_bytes(200, wav, "audio/wav")


if __name__ == "__main__":
    log("tts server starting on 127.0.0.1:8082")
    ThreadingHTTPServer(LISTEN, Handler).serve_forever()
