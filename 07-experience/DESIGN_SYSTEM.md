# Design System

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define cinematic identity, shared semantic tokens and distinct platform visual systems.

## Related specifications

[EXPERIENCE_ARCHITECTURE](EXPERIENCE_ARCHITECTURE.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md) · [PRESENCE_ENGINE](PRESENCE_ENGINE.md)

## Specification

### REQ-DS-001 — Tokens

**Requirement:** Shared semantic tokens define text, surface, accent, status, focus, spacing and motion intent; platform-specific values live in separate native catalogs.

**Acceptance (AT-DS-001):** Token changes propagate through components without hardcoded status colors.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-DS-002 — Mac

**Requirement:** macOS favors cinematic elegance, restrained translucency, layered surfaces and generous central Core.

**Acceptance (AT-DS-002):** Native design review validates window resizing, keyboard and reduced motion.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-DS-003 — Win

**Requirement:** Windows favors technical command-center density, structured telemetry, adaptive panels and distinct composition.

**Acceptance (AT-DS-003):** Native design review validates scaling, high contrast and keyboard navigation.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-DS-004 — A11Y

**Requirement:** Provide accessible labels, focus order, scalable text, high contrast and reduced motion; never encode critical status by color alone.

**Acceptance (AT-DS-004):** Accessibility tests pass on primary workflows.

**Target:** M03 · **Evidence status:** NOT_RUN


Provisional palette: Deep Space #050B13, Dark Surface #0B1623, Elevated #172B40, Electric Blue #2563EB, Holographic Cyan #22D3EE, Ice White #E1F4FF; success #34D399, warning #FBBF24, critical #F87171, cognition #A78BFA. Exact contrast and platform variants require design validation.

## Design traceability

Q36

## Voice-first client refinement
Follow [DESKTOP_DASHBOARDS](DESKTOP_DASHBOARDS.md), [VOICE_PIPELINE](VOICE_PIPELINE.md), [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) and [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md). Voice is primary; text chat is fallback. Google settings follow [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).
