# Presence Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Render original procedural 3D presence from genuine observable state.

## Related specifications

[DESIGN_SYSTEM](DESIGN_SYSTEM.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md) · [RUNTIME_SPEC](../02-architecture/RUNTIME_SPEC.md) · [VOICE_INTERACTION](VOICE_INTERACTION.md)

## Specification

### REQ-PRE-001 — State

**Requirement:** Derive READY, LISTENING, THINKING, SPEAKING, EXECUTING, AWAITING_APPROVAL, DEGRADED, SECURITY_ALERT, OFFLINE and SUSPENDED from typed telemetry; prioritize alerts and approvals over decorative state.

**Acceptance (AT-PRE-001):** State fixture yields correct indicator; disconnected Core never appears online.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-PRE-002 — Render

**Requirement:** Support original 3D holographic Core, alternative avatars, orbital geometry, particles, light and transitions; share semantic state mapping, not shaders.

**Acceptance (AT-PRE-002):** Metal and DirectX implementations independently render fixtures.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-PRE-003 — Audio

**Requirement:** Drive speech visualization from actual playback amplitude/viseme metadata where available; do not fake active speech.

**Acceptance (AT-PRE-003):** Muted playback does not show speaking animation.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-PRE-004 — Perf

**Requirement:** Adaptive frame pacing, quality tiers and reduced-motion mode; proposed 60 FPS target on supported hardware with measured fallback.

**Acceptance (AT-PRE-004):** Performance report includes frame time, GPU usage and thermal behavior.

**Target:** M07 · **Evidence status:** NOT_RUN


## Design traceability

Q37

## Voice-first client refinement
Follow [DESKTOP_DASHBOARDS](DESKTOP_DASHBOARDS.md), [VOICE_PIPELINE](VOICE_PIPELINE.md), [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) and [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md). Voice is primary; text chat is fallback. Google settings follow [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).
