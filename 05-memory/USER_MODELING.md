# User Modeling

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain an owner-controlled adaptive profile without ungrounded personal claims.

## Related specifications

[MEMORY_ENGINE](MEMORY_ENGINE.md) · [MEMORY_LIFECYCLE](MEMORY_LIFECYCLE.md) · [PERSONALITY_ENGINE](../07-experience/PERSONALITY_ENGINE.md)

## Specification

### REQ-USR-001 — Profile

**Requirement:** Model preferences, habits, interests, skills, goals and communication style as attributed records with explicit/inferred status, confidence and timestamp.

**Acceptance (AT-USR-001):** Inferred preference cannot override explicit correction.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-USR-002 — Consent

**Requirement:** Sensitive attributes require explicit permission; do not infer identity or private characteristics from unrelated content.

**Acceptance (AT-USR-002):** Unapproved sensitive inference is excluded from profile.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-USR-003 — Update

**Requirement:** Feedback creates versioned profile updates; owner can disable personalization and inspect sources.

**Acceptance (AT-USR-003):** Disabled personalization prevents profile injection.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-USR-004 — Scope

**Requirement:** Use only task-relevant profile fields and minimize remote context.

**Acceptance (AT-USR-004):** Weather request does not transmit unrelated personal history.

**Target:** M05 · **Evidence status:** NOT_RUN


## Design traceability

Q24
