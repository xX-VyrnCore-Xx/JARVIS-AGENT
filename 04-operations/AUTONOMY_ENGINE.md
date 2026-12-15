# Autonomy Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Implement authorized proactivity with event-driven triggers and owner override.

## Related specifications

[GOAL_ENGINE](GOAL_ENGINE.md) · [AGENT_GOVERNANCE](AGENT_GOVERNANCE.md) · [EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md) · [RUNTIME_SPEC](../02-architecture/RUNTIME_SPEC.md)

## Specification

### REQ-AUT-001 — Levels

**Requirement:** Assign per-capability L0 observe, L1 suggest, L2 approve then execute, L3 preauthorized bounded execution, L4 proactive initiation, L5 supervised persistent goals. No level bypasses policy.

**Acceptance (AT-AUT-001):** L5 destructive action still requires appropriate approval.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-AUT-002 — Trigger

**Requirement:** Triggers declare source, predicate, timezone, schedule, scope, dedup key, cooldown and expiry.

**Acceptance (AT-AUT-002):** Duplicate event and clock restart do not duplicate run.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-AUT-003 — Bounds

**Requirement:** Enforce quiet hours, budgets, maximum run duration, frequency and concurrency; no continuous LLM polling.

**Acceptance (AT-AUT-003):** Exhausted budget pauses autonomous dispatch.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-AUT-004 — Override

**Requirement:** Owner can suspend autonomy independent of model and revoke active leases; in-flight irreversible effects are reconciled.

**Acceptance (AT-AUT-004):** Emergency stop prevents new effects and records unknown outcomes.

**Target:** M09 · **Evidence status:** NOT_RUN


## Design traceability

Q03, Q18
