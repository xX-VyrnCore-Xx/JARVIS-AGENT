# Voice Interaction

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Deliver explicit-consent bidirectional voice and multimodal input.

## Related specifications

[INFERENCE_GATEWAY](../03-cognition/INFERENCE_GATEWAY.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md)

## Specification

### REQ-VOC-001 — Capture

**Requirement:** Local wake word and VAD process microphone stream only when enabled; visible capture indicator, mute and push-to-talk override.

**Acceptance (AT-VOC-001):** Muted microphone sends no frames to STT or provider.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-VOC-002 — Stt

**Requirement:** Shared STT adapters handle Italian/English and streaming partials; Whisper is the local baseline, with benchmark-qualified streaming alternatives. Final transcript is distinct from partial; sensitive audio stays local.

**Acceptance (AT-VOC-002):** Partial transcript cannot execute a privileged command.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-VOC-003 — Tts

**Requirement:** Use the highest-quality benchmark-qualified voice profile permitted by privacy and cost policies; local no-fee TTS is the default; paid speech services are prohibited. Queue audio chunks with cancellation and playback events.

**Acceptance (AT-VOC-003):** Barge-in stops playback and cancels stale response.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-VOC-004 — Multi

**Requirement:** Accept text, images, documents and explicitly authorized screen capture with classification and bounded storage.

**Acceptance (AT-VOC-004):** Revoked screen permission stops ingestion and prevents further upload.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-VOC-005 — Latency

**Requirement:** Measure wake-to-capture, transcript finalization, first response and interruption; proposed interruption target 300 ms on supported hardware.

**Acceptance (AT-VOC-005):** Native audio benchmark reports measured p95; unsupported targets are documented.

**Target:** M07 · **Evidence status:** NOT_RUN


Voice session states: DISABLED, IDLE, LISTENING, TRANSCRIBING, RESPONDING, SPEAKING, INTERRUPTED, ERROR. Capture and playback are independent streams; no continuous remote audio upload by default.

## Design traceability

Q39, Q45

## Voice-first normative extensions

[VOICE_PIPELINE](VOICE_PIPELINE.md) · [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md) · [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md). These specifications refine this domain. Voice is the default interaction channel, not an optional chat attachment. The local wake phrase is exactly **Hey Jarvis**. A user can mute, stop, switch to push-to-talk or open text chat at any time. All modalities share one conversation ID and the same authorization path. No transcription partial, wake detection or speaker recognition is sufficient authorization for a privileged action.

## Revision 0.3.0 constraints

Speech is no-fee; no paid TTS. Preserve context across turns.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](DASHBOARD_VISUAL_SPEC.md)
