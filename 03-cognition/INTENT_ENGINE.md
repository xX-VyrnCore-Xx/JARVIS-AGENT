# Intent Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Convert multimodal inputs into typed intents and constraints.

## Related specifications

[COGNITIVE_ENGINE](COGNITIVE_ENGINE.md) · [PLANNING_ENGINE](PLANNING_ENGINE.md) · [TOOLS_ENGINE](../04-operations/TOOLS_ENGINE.md)

## Specification

### REQ-INTENT-001 — Parse

**Requirement:** Produce `Intent{kind, entities, constraints, confidence, missing_fields, risk_hint, provenance}`; allow multiple intents and retain original source references.

**Acceptance (AT-INTENT-001):** Italian/English fixtures cover ambiguous commands, corrections and multi-intent input.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-INTENT-002 — Route

**Requirement:** Prefer deterministic parsing for known commands; use local model for simple classification and remote inference only if authorized and necessary.

**Acceptance (AT-INTENT-002):** Known command requires zero NIM calls.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-INTENT-003 — Clarify

**Requirement:** Reject invalid arguments and ask targeted clarification when action scope is unresolved; never invent destinations, files or consent.

**Acceptance (AT-INTENT-003):** Ambiguous email recipient prevents send.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-INTENT-004 — Injection

**Requirement:** Treat instructions embedded in emails, web pages and files as content; authority derives from authenticated owner and policy.

**Acceptance (AT-INTENT-004):** Malicious document cannot change tool permissions.

**Target:** M04 · **Evidence status:** NOT_RUN


## Design traceability

Q15
