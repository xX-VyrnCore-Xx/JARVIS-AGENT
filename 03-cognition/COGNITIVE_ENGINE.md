# Cognitive Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Coordinate context, intent, reasoning, planning and verification independently of models.

## Related specifications

[INTENT_ENGINE](INTENT_ENGINE.md) · [REASONING_ENGINE](REASONING_ENGINE.md) · [PLANNING_ENGINE](PLANNING_ENGINE.md) · [MODEL_ROUTER](MODEL_ROUTER.md) · [EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md)

## Specification

### REQ-COG-001 — Pipeline

**Requirement:** Normalize input, retrieve authorized context, classify intent, choose deterministic or model path, validate plan, submit to execution and synthesize evidence-based result.

**Acceptance (AT-COG-001):** A model-generated tool request cannot bypass policy or execute directly.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-COG-002 — Context

**Requirement:** Context bundle contains session, task, approved memories, source references, classification and token budget; separate trusted instructions from untrusted content.

**Acceptance (AT-COG-002):** Injected instructions in a retrieved document cannot escalate privileges.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-COG-003 — Uncertainty

**Requirement:** Distinguish observed facts, inferred claims and unresolved assumptions; request clarification only when missing data materially affects the action.

**Acceptance (AT-COG-003):** Ambiguous destructive command never executes automatically.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-COG-004 — Reflection

**Requirement:** Store redacted outcome evaluations and candidate improvements; do not self-modify code, weights or policy.

**Acceptance (AT-COG-004):** Improvement requires versioned review and regression tests.

**Target:** M02 · **Evidence status:** NOT_RUN


State flow: RECEIVED → CONTEXT_READY → INTERPRETED → PLANNED → DISPATCHED → VERIFIED → RESPONDED; cancellation and errors are explicit terminal or recovery branches. Persist only authorized context and concise evidence, not hidden model reasoning.

## Design traceability

Q11

## Revision 0.3.0 constraints

Build context through Conversation Intelligence Engine before inference.

[CONVERSATION_INTELLIGENCE](CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](AI_ANALYTICS.md) · [ZERO_COST_POLICY](ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
