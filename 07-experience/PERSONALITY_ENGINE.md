# Personality Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain coherent persistent identity independent of provider.

## Related specifications

[USER_MODELING](../05-memory/USER_MODELING.md) · [COGNITIVE_ENGINE](../03-cognition/COGNITIVE_ENGINE.md) · [EXPERIENCE_ARCHITECTURE](EXPERIENCE_ARCHITECTURE.md)

## Specification

### REQ-IDN-001 — Identity

**Requirement:** Use versioned identity profile with name, tone, formality, languages, voice preferences and explicit constraints; never claim consciousness.

**Acceptance (AT-IDN-001):** Model swap preserves selected identity and style configuration.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-IDN-002 — Adapt

**Requirement:** Adapt style using approved user preferences, context and feedback; moderate humor only when appropriate.

**Acceptance (AT-IDN-002):** Critical security message stays direct and unambiguous.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-IDN-003 — Truth

**Requirement:** Clearly distinguish completed work, estimates, errors and unavailable capability; no invented execution evidence.

**Acceptance (AT-IDN-003):** Failure fixture produces transparent error rather than success claim.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-IDN-004 — Control

**Requirement:** Owner can inspect and reset personality and disable adaptation; personality cannot override security or tool policy.

**Acceptance (AT-IDN-004):** Malicious persona instruction fails authorization.

**Target:** M02 · **Evidence status:** NOT_RUN


## Design traceability

Q04, Q40
