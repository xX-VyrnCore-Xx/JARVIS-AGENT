# XTTS v2 local speech server

Loopback-only HTTP server (127.0.0.1, bearer token) around Coqui XTTS v2. Install on the machine that speaks (Mac or Windows): `pip install TTS`, then run `server.py` with `JARVIS_XTTS_TOKEN` and `JARVIS_XTTS_REFERENCE` (a clean 6–30 s WAV chosen by the owner).

- The reference recording and the token never enter the repository. Do not commit recordings of third-party performers (film audio, dubbing).
- XTTS v2 weights use the Coqui Public Model License (personal, non-commercial).
- Status: NOT_RUN — written but not executed in this environment (no model, no audio hardware); client integration (Swift/C#) is pending.
- `GET /health` → `{ok, reference}`; `POST /tts {text, language: it|en}` → `audio/wav` (24 kHz mono).
