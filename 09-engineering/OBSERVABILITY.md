# Observability

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Provide privacy-preserving logs, metrics, tracing and diagnostics.

## Related specifications

[RUNTIME_SPEC](../02-architecture/RUNTIME_SPEC.md) · [AGENT_GOVERNANCE](../04-operations/AGENT_GOVERNANCE.md) · [SECURITY_ARCHITECTURE](../06-security/SECURITY_ARCHITECTURE.md) · [INFERENCE_GATEWAY](../03-cognition/INFERENCE_GATEWAY.md)

## Specification

### REQ-OBS-001 — Trace

**Requirement:** Correlate command, goal, run, task, attempt and provider request with trace IDs and structured events; use OpenTelemetry-compatible instrumentation.

**Acceptance (AT-OBS-001):** A run can be traced across Core and worker.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-OBS-002 — Metric

**Requirement:** Track queue age, failure counts, retry, health, memory retrieval latency, NIM rolling attempts, token usage, tool verification and native frame timing.

**Acceptance (AT-OBS-002):** Dashboard reads actual metrics; absent sample displays unknown.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-OBS-003 — Redact

**Requirement:** Exclude raw secrets, sensitive prompts and unrestricted file contents from default telemetry; classify and limit retention.

**Acceptance (AT-OBS-003):** Secret canary never appears in logs or exported trace.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-OBS-004 — Alert

**Requirement:** Configure bounded alerts, threshold/cooldown and incident links; avoid continuous model calls for monitoring.

**Acceptance (AT-OBS-004):** Repeated failure triggers one deduplicated alert.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Q35

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Usage ledger provides local accounting; logs exclude prompts and secrets.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
