# Experience Architecture

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define shared semantic experience and distinct native presentation layers.

## Related specifications

[DESIGN_SYSTEM](DESIGN_SYSTEM.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md) · [PRESENCE_ENGINE](PRESENCE_ENGINE.md)

## Specification

### REQ-UX-001 — Layers

**Requirement:** Separate Presence, Interaction and Control layers; shared API contracts convey actual state while platform UI owns layout and visual design.

**Acceptance (AT-UX-001):** Both clients render identical run outcomes without sharing UI implementation.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-UX-002 — Nav

**Requirement:** Provide Overview, Conversations, Workspace, Agents, Tasks, Goals, Automations, Memory, Knowledge, Tools, Integrations, Intelligence, Devices, Security, System and Settings, grouped progressively.

**Acceptance (AT-UX-002):** Unimplemented sections are visibly unavailable, not filled with fake data.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-UX-003 — Control

**Requirement:** Show exact approval payloads, permissions, run evidence, cancellation and emergency controls without requiring model availability.

**Acceptance (AT-UX-003):** Offline security control remains accessible where local Core is reachable.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-UX-004 — Resume

**Requirement:** Support stream reconnection, offline read-only cache, explicit stale state and resync.

**Acceptance (AT-UX-004):** Client reconnects without duplicate commands or false online indicator.

**Target:** M03 · **Evidence status:** NOT_RUN


## Design traceability

Q38

## Voice-first client refinement
Follow [DESKTOP_DASHBOARDS](DESKTOP_DASHBOARDS.md), [VOICE_PIPELINE](VOICE_PIPELINE.md), [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) and [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md). Voice is primary; text chat is fallback. Google settings follow [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).
