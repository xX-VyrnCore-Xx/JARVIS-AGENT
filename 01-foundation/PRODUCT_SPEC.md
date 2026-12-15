# Product Spec

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Specify user-facing capabilities and product boundaries.

## Related specifications

[VISION](VISION.md) · [SYSTEM_CONTEXT](SYSTEM_CONTEXT.md) · [ROADMAP](../09-engineering/ROADMAP.md) · [EXPERIENCE_ARCHITECTURE](../07-experience/EXPERIENCE_ARCHITECTURE.md)

## Specification

### REQ-PROD-001 — Session

**Requirement:** Offer voice-first conversations with streaming audio, durable session identity, cancellation, attachments and context retrieval; text chat is a fully functional fallback sharing the same session and policy path.

**Acceptance (AT-PROD-001):** Reconnect to a session without duplicating a user message.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-PROD-002 — Operate

**Requirement:** Accept a goal, explain proposed effects, request approval when required, execute and report evidence.

**Acceptance (AT-PROD-002):** A file edit produces an approved diff and a verification result; failure is visibly distinct from success.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-PROD-003 — Connect

**Requirement:** Offer owner-managed GitHub, Gmail, Calendar, web search, weather, location and map capabilities via scoped integrations.

**Acceptance (AT-PROD-003):** Disconnected or revoked connectors display actionable unavailable states rather than fabricated data.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-PROD-004 — Voice

**Requirement:** Support Italian and English voice interactions, local wake detection, interruption and explicit microphone/screen permission.

**Acceptance (AT-PROD-004):** Muting disables capture; interruption stops playback.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-PROD-005 — Control

**Requirement:** Expose agent runs, goals, memory controls, tool permissions, security status and emergency controls in native clients.

**Acceptance (AT-PROD-005):** Owner can inspect and cancel a run without using an LLM.

**Target:** M03 · **Evidence status:** NOT_RUN


## Design traceability

Q01, Q02, Q06

## Revision 0.3.0 constraints

Conversation continuity, no-fee operation, optional Claude and native analytics are product capabilities.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
