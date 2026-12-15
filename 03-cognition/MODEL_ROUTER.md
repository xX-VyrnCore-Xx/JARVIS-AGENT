# Model Router

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Select the least costly suitable authorized inference or deterministic path.

## Related specifications

[INFERENCE_GATEWAY](INFERENCE_GATEWAY.md) · [AI_EVALUATION](AI_EVALUATION.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md)

## Specification

### REQ-ROUTE-001 — Registry

**Requirement:** Model profile includes provider, model ID, modalities, context limits, tool/schema support, cost metadata, privacy eligibility and observed quality/latency.

**Acceptance (AT-ROUTE-001):** Unknown or incompatible models cannot be selected automatically.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-ROUTE-002 — Select

**Requirement:** Filter by privacy, required capabilities and availability before scoring quality, latency, cost and complexity; prefer local for simple tasks and NIM for complex authorized tasks.

**Acceptance (AT-ROUTE-002):** Restricted context never reaches remote provider regardless of score.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-ROUTE-003 — Fallback

**Requirement:** Try only eligible alternatives within total deadline and budget; never weaken privacy to recover availability.

**Acceptance (AT-ROUTE-003):** Provider outage returns degraded or explicit unavailable result.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-ROUTE-004 — Evaluate

**Requirement:** Use benchmark evidence and versioned routing policy; multi-model collaboration only when benefit justifies extra requests.

**Acceptance (AT-ROUTE-004):** Router decisions expose reason codes and model registry version.

**Target:** M02 · **Evidence status:** NOT_RUN


## Design traceability

Q12, Q13

## Revision 0.3.0 constraints

Filter by cost eligibility before ranking; never silently route to paid Claude.

[CONVERSATION_INTELLIGENCE](CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](AI_ANALYTICS.md) · [ZERO_COST_POLICY](ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
