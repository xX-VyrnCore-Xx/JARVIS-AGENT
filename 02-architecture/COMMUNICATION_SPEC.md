# Communication Spec

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define typed IPC, remote API, command/event envelopes and delivery guarantees.

## Related specifications

[CORE_SPEC](CORE_SPEC.md) · [DATA_ARCHITECTURE](DATA_ARCHITECTURE.md) · [IDENTITY_ACCESS](../06-security/IDENTITY_ACCESS.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md)

## Specification

### REQ-COM-001 — Contract

**Requirement:** Use Protocol Buffers/gRPC for typed Core and service contracts; Axum exposes limited HTTP health and authorized endpoints; WebSocket is optional for clients lacking suitable streaming.

**Acceptance (AT-COM-001):** Contract compatibility check rejects reused field numbers and breaking changes.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-COM-002 — Envelope

**Requirement:** Commands include IDs, principal, deadline, schema version and expected revision; events include event_id, aggregate_id, sequence, timestamp, causation_id and classification.

**Acceptance (AT-COM-002):** Invalid or unauthorized envelopes are rejected before side effects.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-COM-003 — Delivery

**Requirement:** Transactional outbox plus durable consumer inbox implement at-least-once delivery with deduplication; no exactly-once claim for remote effects.

**Acceptance (AT-COM-003):** Duplicate event delivery does not repeat local mutations.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-COM-004 — Stream

**Requirement:** Authenticated streams support cursor, backpressure, bounded buffers, cancellation and resync on expired cursor.

**Acceptance (AT-COM-004):** Slow consumer cannot exhaust Core memory; gaps trigger snapshot recovery.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-COM-005 — Error

**Requirement:** Standard error classes: INVALID_ARGUMENT, UNAUTHENTICATED, PERMISSION_DENIED, CONFLICT, RESOURCE_EXHAUSTED, UNAVAILABLE, DEADLINE_EXCEEDED, INTERNAL, UNKNOWN_EFFECT.

**Acceptance (AT-COM-005):** Client renders typed recovery behavior without leaking internal stack traces.

**Target:** M01 · **Evidence status:** NOT_RUN


Initial service names: CoreService, ConversationService, RunService, ApprovalService, MemoryService, HealthService. API version namespace `jarvis.v1`; exact field tags are finalized in M00 contract review.

## Design traceability

Q28, Q44

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Version conversation and usage events; expose authorized analytics APIs.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
