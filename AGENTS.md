# Agents

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Govern all human and AI-assisted implementation work.

## Related specifications

[REQUIREMENTS](01-foundation/REQUIREMENTS.md) · [DECISIONS](09-engineering/DECISIONS.md) · [ROADMAP](09-engineering/ROADMAP.md) · [DEVELOPMENT_GUIDE](09-engineering/DEVELOPMENT_GUIDE.md) · [TESTING_STRATEGY](09-engineering/TESTING_STRATEGY.md) · [SECURITY_ARCHITECTURE](06-security/SECURITY_ARCHITECTURE.md)

## Specification

### REQ-DEVAG-001 — Spec

**Requirement:** Before editing, identify milestone, requirement IDs, owning modules, contracts, relevant ADRs and tests. If the documents conflict, stop the affected work and record the conflict; do not silently select a design.

**Acceptance (AT-DEVAG-001):** A PR links the relevant requirement and ADR IDs and a test plan.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEVAG-002 — Real

**Requirement:** Never claim that stubs, mocks, fake metrics or simulated integrations are production functionality. Test doubles are allowed only in clearly marked test environments.

**Acceptance (AT-DEVAG-002):** Release smoke tests exercise real local components and authorized provider sandboxes where relevant.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEVAG-003 — Sec

**Requirement:** Never expose secrets, bypass authorization, disable security tests or perform destructive external actions for convenience.

**Acceptance (AT-DEVAG-003):** Secret scan and negative authorization tests pass; logs contain no credentials.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEVAG-004 — Change

**Requirement:** Use small vertical slices, preserve compatibility and update specifications with approved changes.

**Acceptance (AT-DEVAG-004):** Each PR states migration, rollback, test evidence and residual risk.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEVAG-005 — Report

**Requirement:** Report actual execution results, unrun tests and blockers explicitly. Do not claim cross-platform verification from a single host.

**Acceptance (AT-DEVAG-005):** Evidence includes OS, toolchain, commands and exit status.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Q48, Q50

## Revision 0.3.0 constraints

Enforce FREE_ONLY by default; no paid dependency other than explicit budgeted Claude. Never fabricate conversation history or analytics.

[CONVERSATION_INTELLIGENCE](03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](07-experience/DASHBOARD_VISUAL_SPEC.md)
