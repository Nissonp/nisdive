# NisDive speech-to-text bridge.
# NisDive POSTs the raw WAV bytes (Content-Type: application/octet-stream) to
# http://127.0.0.1:8080/inference and reads JSON {"text": "..."}.
# whisper.cpp's whisper-server.exe expects a multipart upload, so this bridge
# listens on 8080, wraps the WAV as multipart, forwards it to whisper-server on
# 127.0.0.1:8081, and returns the JSON with a Content-Length (no chunking).
import array
import io
import json
import os
import sys
import time
import wave
import urllib.request
import uuid
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

LISTEN = ("127.0.0.1", 8080)
BACKEND = "http://127.0.0.1:8081/inference"
MAX_BODY = 20 * 1024 * 1024

BRIDGE_LOG = os.path.join(os.path.dirname(os.path.abspath(__file__)), "bridge.log")


def wav_stats(wav):
    try:
        with wave.open(io.BytesIO(wav)) as wf:
            ch, width, rate, n = wf.getnchannels(), wf.getsampwidth(), wf.getframerate(), wf.getnframes()
            frames = wf.readframes(n)
        rms = 0
        if width == 2 and frames:
            samples = array.array("h")
            samples.frombytes(frames[: len(frames) - (len(frames) % 2)])
            if sys.byteorder != "little":
                samples.byteswap()
            if samples:
                rms = int((sum(x * x for x in samples) / len(samples)) ** 0.5)
        return "secs=%.2f rate=%d ch=%d bits=%d rms=%d" % (n / float(rate or 1), rate, ch, width * 8, rms)
    except Exception as err:
        return "unreadable wav (%s) bytes=%d" % (err, len(wav))


def blog(msg):
    try:
        with open(BRIDGE_LOG, "a", encoding="utf-8") as fh:
            fh.write("%s %s\n" % (time.strftime("%Y-%m-%d %H:%M:%S"), msg))
    except Exception:
        pass



def forward(wav: bytes) -> bytes:
    boundary = "nisdive" + uuid.uuid4().hex
    parts = []
    parts.append(
        ("--%s\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\n"
         "Content-Type: audio/wav\r\n\r\n" % boundary).encode() + wav + b"\r\n"
    )
    for name, value in (("response_format", "json"), ("language", "en"), ("no_timestamps", "true")):
        parts.append(
            ("--%s\r\nContent-Disposition: form-data; name=\"%s\"\r\n\r\n%s\r\n" % (boundary, name, value)).encode()
        )
    parts.append(("--%s--\r\n" % boundary).encode())
    body = b"".join(parts)
    req = urllib.request.Request(
        BACKEND,
        data=body,
        method="POST",
        headers={"Content-Type": "multipart/form-data; boundary=" + boundary},
    )
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(req, timeout=60) as resp:
        raw = resp.read()
    try:
        value = json.loads(raw.decode("utf-8", "replace"))
        text = value.get("text", "")
    except Exception:
        text = raw.decode("utf-8", "replace")
    return json.dumps({"text": (text or "").strip()}).encode("utf-8")


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):
        if sys.stderr is None:  # pythonw.exe has no stderr
            return
        try:
            sys.stderr.write("%s %s\n" % (self.log_date_time_string(), fmt % args))
        except Exception:
            pass

    def send_json(self, code, payload: bytes):
        self.send_response(code)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(payload)))
        self.send_header("Connection", "close")
        self.end_headers()
        self.wfile.write(payload)

    def do_GET(self):
        self.send_json(200, b'{"status":"ok"}')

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
            out = forward(wav)
            try:
                text = json.loads(out.decode("utf-8")).get("text", "")
            except Exception:
                text = "?"
            blog("POST bytes=%d %s -> text=%r (%.2fs)" % (len(wav), wav_stats(wav), text, time.time() - started))
            self.send_json(200, out)
        except Exception as err:
            blog("POST bytes=%d %s -> ERROR %s" % (len(wav), wav_stats(wav), err))
            self.send_json(502, json.dumps({"text": "", "error": str(err)}).encode())


if __name__ == "__main__":
    ThreadingHTTPServer(LISTEN, Handler).serve_forever()
