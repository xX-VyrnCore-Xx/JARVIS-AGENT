"""Local XTTS v2 speech server for JARVIS (loopback only, token protected).

Run:  JARVIS_XTTS_TOKEN=<random> JARVIS_XTTS_REFERENCE=<owner.wav> python server.py
The reference recording is chosen by the owner and stays on their machine; it is never
part of the repository. Model: Coqui XTTS v2 (Coqui Public Model License: personal,
non-commercial use). Nothing is sent to any external service at synthesis time.
"""

from __future__ import annotations

import hmac
import io
import json
import os
import sys
import wave
from functools import cache
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

MAX_TEXT = 1200
LANGS = {"it", "en"}


@cache
def _model():
    """The XTTS model, loaded on first use (the import is heavy)."""
    from TTS.api import TTS  # noqa: PLC0415

    return TTS("tts_models/multilingual/multi-dataset/xtts_v2")


def synth(text: str, language: str) -> bytes:
    """Returns a mono 16-bit WAV."""
    ref = os.environ["JARVIS_XTTS_REFERENCE"]
    samples = _model().tts(text=text, speaker_wav=ref, language=language)
    pcm = b"".join(
        int(max(-1.0, min(1.0, s)) * 32767).to_bytes(2, "little", signed=True) for s in samples
    )
    buf = io.BytesIO()
    with wave.open(buf, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(24000)
        w.writeframes(pcm)
    return buf.getvalue()


class Handler(BaseHTTPRequestHandler):
    server_version = "JarvisXTTS"

    def log_message(self, *_args) -> None:  # never log request bodies (they hold the owner's text)
        pass

    def _reply(self, code: int, body: bytes, kind: str = "application/json") -> None:
        self.send_response(code)
        self.send_header("Content-Type", kind)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def _authorized(self) -> bool:
        want = os.environ.get("JARVIS_XTTS_TOKEN", "")
        got = self.headers.get("Authorization", "").removeprefix("Bearer ")
        return bool(want) and hmac.compare_digest(want, got)

    def do_GET(self) -> None:
        if self.path == "/health" and self._authorized():
            ref = os.environ.get("JARVIS_XTTS_REFERENCE", "")
            self._reply(200, json.dumps({"ok": True, "reference": os.path.isfile(ref)}).encode())
        else:
            self._reply(404, b"{}")

    def do_POST(self) -> None:
        if self.path != "/tts" or not self._authorized():
            self._reply(404, b"{}")
            return
        try:
            n = int(self.headers.get("Content-Length", "0"))
            req = json.loads(self.rfile.read(min(n, 8192)))
            text, lang = str(req["text"]).strip(), str(req.get("language", "it"))
            if not text or len(text) > MAX_TEXT or lang not in LANGS:
                raise ValueError("bad request")
            if not os.path.isfile(os.environ.get("JARVIS_XTTS_REFERENCE", "")):
                self._reply(409, b'{"error":"no reference recording"}')
                return
            self._reply(200, synth(text, lang), "audio/wav")
        except (KeyError, ValueError, json.JSONDecodeError):
            self._reply(400, b'{"error":"bad request"}')


def main() -> int:
    if not os.environ.get("JARVIS_XTTS_TOKEN"):
        print("JARVIS_XTTS_TOKEN is required", file=sys.stderr)
        return 2
    port = int(os.environ.get("JARVIS_XTTS_PORT", "8765"))
    ThreadingHTTPServer(("127.0.0.1", port), Handler).serve_forever()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
