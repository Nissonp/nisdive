# NisDive local neural text-to-speech server (Kokoro).
#
# Serves the OpenAI-style endpoint NisDive uses with "tts": "kokoro":
#   POST http://127.0.0.1:8082/v1/audio/speech  {"input": "...", "voice": "af_heart"}
# and the Piper-style  POST /  {"text": "..."}  so either voice.json setting works.
# Replies are 16-bit mono PCM WAV with Content-Length and Connection: close.
#
# The port opens at once; the model loads and warms up in the background, so
# the first real reply is fast. If Kokoro cannot load, replies come from the
# Piper voice beside this file (piper-tts-server.py) instead.
import importlib.util
import io
import json
import os
import threading
import time
import wave
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HERE = os.path.dirname(os.path.abspath(__file__))
KOKORO_DIR = os.path.join(HERE, "kokoro")
MODEL = os.path.join(KOKORO_DIR, "kokoro-v1.0.onnx")
VOICES = os.path.join(KOKORO_DIR, "voices-v1.0.bin")
LOG = os.path.join(HERE, "tts.log")
LISTEN = ("127.0.0.1", 8082)
MAX_BODY = 64 * 1024
DEFAULT_VOICE = os.environ.get("NISDIVE_KOKORO_VOICE", "af_heart")
SPEED = float(os.environ.get("NISDIVE_KOKORO_SPEED", "1.0"))

READY = threading.Event()
LOCK = threading.Lock()
STATE = {"engine": "loading", "voice": DEFAULT_VOICE, "voices": [], "error": "", "warm_secs": 0.0}
ENGINE = {}


def log(msg):
    try:
        with open(LOG, "a", encoding="utf-8") as fh:
            fh.write("%s %s\n" % (time.strftime("%Y-%m-%d %H:%M:%S"), msg))
    except Exception:
        pass


def to_wav(samples, rate):
    import numpy as np

    pcm = np.clip(np.asarray(samples, dtype=np.float32), -1.0, 1.0)
    # 8 ms fades so playback never starts or stops with a click.
    fade = min(len(pcm) // 2, int(rate * 0.008))
    if fade > 0:
        ramp = np.linspace(0.0, 1.0, fade, dtype=np.float32)
        pcm[:fade] *= ramp
        pcm[-fade:] *= ramp[::-1]
    data = (pcm * 32767.0).astype("<i2").tobytes()
    out = io.BytesIO()
    with wave.open(out, "wb") as wf:
        wf.setnchannels(1)
        wf.setsampwidth(2)
        wf.setframerate(int(rate))
        wf.writeframes(data)
    return out.getvalue()


def load_piper():
    spec = importlib.util.spec_from_file_location("nisdive_piper", os.path.join(HERE, "piper-tts-server.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def load():
    started = time.time()
    try:
        from kokoro_onnx import Kokoro

        engine = Kokoro(MODEL, VOICES)
        voices = sorted(engine.get_voices())
        voice = DEFAULT_VOICE if DEFAULT_VOICE in voices else ("af_heart" if "af_heart" in voices else voices[0])
        warm = time.time()
        engine.create("Hello there.", voice=voice, speed=SPEED, lang="en-us")
        ENGINE["kokoro"] = engine
        STATE.update(engine="kokoro", voice=voice, voices=voices, warm_secs=round(time.time() - warm, 2))
        log("kokoro ready voice=%s load=%.2fs warmup=%.2fs" % (voice, warm - started, time.time() - warm))
    except Exception as err:
        STATE["error"] = "%s: %s" % (type(err).__name__, err)
        log("kokoro failed (%s); falling back to piper" % STATE["error"])
        try:
            ENGINE["piper"] = load_piper()
            STATE.update(engine="piper", voice="en_US-lessac-high")
        except Exception as perr:
            STATE.update(engine="none")
            log("piper fallback failed: %s" % perr)
    finally:
        READY.set()


def synthesize(text, voice):
    if not READY.wait(60):
        raise RuntimeError("voice still loading")
    started = time.time()
    if "kokoro" in ENGINE:
        name = voice if voice in STATE["voices"] else STATE["voice"]
        with LOCK:
            samples, rate = ENGINE["kokoro"].create(text, voice=name, speed=SPEED, lang="en-us")
        wav = to_wav(samples, rate)
        log("synth engine=kokoro voice=%s chars=%d bytes=%d secs=%.2f" % (name, len(text), len(wav), time.time() - started))
        return wav
    if "piper" in ENGINE:
        return ENGINE["piper"].synthesize(text)
    raise RuntimeError("no voice engine")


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
        body = {
            "status": "ok",
            "ready": READY.is_set(),
            "engine": STATE["engine"],
            "voice": STATE["voice"],
            "warmup_secs": STATE["warm_secs"],
            "error": STATE["error"],
        }
        self.send_bytes(200, json.dumps(body).encode(), "application/json")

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
        voice = ""
        try:
            data = json.loads(raw.decode("utf-8", "replace"))
            text = data.get("input") or data.get("text") or ""
            voice = str(data.get("voice") or "")
        except Exception:
            text = raw.decode("utf-8", "replace")
        text = " ".join(str(text).split())[:1000]
        if not text:
            self.send_bytes(400, b'{"error":"missing text"}', "application/json")
            return
        try:
            wav = synthesize(text, voice)
        except Exception as err:
            log("error %s" % err)
            self.send_bytes(500, b'{"error":"synthesis failed"}', "application/json")
            return
        self.send_bytes(200, wav, "audio/wav")


if __name__ == "__main__":
    log("kokoro tts server starting on 127.0.0.1:8082")
    server = ThreadingHTTPServer(LISTEN, Handler)
    threading.Thread(target=load, daemon=True).start()
    server.serve_forever()
