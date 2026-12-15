# Agent Governance

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Supervise agents, enforce budgets and detect anomalies.

## Related specifications

[AGENT_SYSTEM](AGENT_SYSTEM.md) · [AUTONOMY_ENGINE](AUTONOMY_ENGINE.md) · [SECURITY_ARCHITECTURE](../06-security/SECURITY_ARCHITECTURE.md) · [AI_EVALUATION](../03-cognition/AI_EVALUATION.md)

## Specification

### REQ-GOV-001 — Limit

**Requirement:** Track per-run time, token, NIM attempt, tool count and monetary budgets when pricing is known; enforce before dispatch.

**Acceptance (AT-GOV-001):** Parallel children cannot exceed shared budget.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-GOV-002 — Supervise

**Requirement:** Detect repeated failures, looping, unauthorized requests, abnormal resource use and conflicting writes; pause or quarantine according to deterministic rules.

**Acceptance (AT-GOV-002):** Loop fixture triggers stop and audit event.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-GOV-003 — Change

**Requirement:** Changes to prompts, manifests and routing policies require versioned review; agents cannot modify own governance.

**Acceptance (AT-GOV-003):** Agent write attempt to policy store is denied.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-GOV-004 — Audit

**Requirement:** Persist parent-child run lineage, policy decisions, model IDs, tool effects and verification evidence with redaction.

**Acceptance (AT-GOV-004):** Owner traces a result to delegated tasks without exposing secrets.

**Target:** M08 · **Evidence status:** NOT_RUN


## Design traceability

Q20
