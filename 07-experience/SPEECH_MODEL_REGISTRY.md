# Speech model registry and voice identity

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Candidates and selection
[VOICE_PIPELINE](VOICE_PIPELINE.md) · [INFERENCE_GATEWAY](../03-cognition/INFERENCE_GATEWAY.md). The following are candidates, not a claim of universal superiority or installed availability. Select winners on actual hardware and Italian/English evaluation; pin model revision, license, checksum, provider ID and tested runtime. Remote speech is allowed only if verified no-fee and explicitly authorized.

| Role | Initial candidate | Deployment |
|---|---|---|
| Local STT balanced | Whisper large-v3-turbo via whisper.cpp | Metal/Core ML on macOS, CUDA on compatible Windows GPU, CPU fallback |
| Local STT accuracy | Whisper large-v3 | Same runtime, if benchmark permits |
| Streaming STT | NVIDIA Parakeet multilingual RNNT / Nemotron ASR Streaming | Compatible NVIDIA host or approved service; verify Italian support per exact model |
| Primary local TTS candidate | Kokoro-82M | Benchmark British English and Italian profiles; validate license per voice |
| Alternative local TTS | Piper | Benchmark licensed en_GB and it_IT voices; validate runtime and voice licenses |
| Local neural TTS | Kokoro-82M | Candidate for Italian/English; verify model/voice licenses and quality |
| Emergency speech | Native AVSpeechSynthesizer / Windows speech synthesis | Offline availability depends on installed voices |

Use one `VoiceProfile` shared across both clients: profile_id, locale, provider_voice_id, model_revision, style, pace, pronunciation lexicon, consent and license metadata. Design an original voice inspired by cinematic JARVIS: mature male timbre, refined British English, natural Italian diction, calm, controlled pacing, restrained irony. Do not copy an actor recording or clone an identifiable performer without appropriate rights and consent. Preview licensed or original candidate voices with fixed scripts; choose by owner listening preference plus blind naturalness ratings. Same profile and provider should give consistent identity across OS; fallback voices may sound different and must be disclosed. Do not claim exact movie voice equivalence.

STT routing uses privacy, locale, WER/CER, entity accuracy, latency and available compute; TTS uses naturalness, voice consistency, intelligibility, first audio latency, cost and privacy. Test at least 100 utterances per language covering names, paths, dates, code and noise; measure WER, task accuracy, p50/p95 latency, real-time factor and memory. TTS blind comparisons use at least 20 utterances per language with names and numbers. Choose a qualified Pareto candidate rather than hardcode a marketing ranking. Remote speech must be verified no-fee and has independent quotas; any NIM requests use global <40 RPM cap. Never route confidential content to cloud merely because local model is unavailable. Fallback chain: preferred authorized engine -> qualified local engine -> installed OS speech -> text-only; STT failure offers retry or text, never fabricated transcript.

References: https://github.com/openai/whisper ; https://github.com/ggml-org/whisper.cpp ; https://docs.nvidia.com/nim/speech/latest/reference/support-matrix/asr.html ; https://github.com/OHF-Voice/piper1-gpl/blob/main/docs/VOICES.md ; https://huggingface.co/hexgrad/Kokoro-82M

### REQ-SPCH-101 — Shared registry

**Requirement:** Use shared versioned STT/TTS registry and voice profiles across macOS and Windows; select by measured quality and constraints.

**Acceptance (AT-SPCH-101):** Both clients resolve the same profile revision and produce benchmark evidence in Italian and English.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-SPCH-102 — Speech fallback

**Requirement:** Provide offline neural or native speech fallback and text fallback; enforce provider consent and cost limits.

**Acceptance (AT-SPCH-102):** Disable network and revoke TTS consent; local speech or text remains usable and no prohibited egress occurs.

**Target:** M03 · **Evidence status:** NOT_RUN
