# Planning Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Produce bounded hierarchical plans and revise them when conditions change.

## Related specifications

[INTENT_ENGINE](INTENT_ENGINE.md) · [GOAL_ENGINE](../04-operations/GOAL_ENGINE.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md) · [EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md)

## Specification

### REQ-PLAN-001 — Dag

**Requirement:** Plan contains goal_id, version, nodes, dependencies, preconditions, expected effects, resource estimates, verification and compensation hints.

**Acceptance (AT-PLAN-001):** Cycles and missing dependencies are rejected.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-PLAN-002 — Policy

**Requirement:** Validate proposed actions against tool schemas and risk policy before dispatch; approvals bind immutable parameters and plan revision.

**Acceptance (AT-PLAN-002):** Replanning after approval invalidates changed action consent.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-PLAN-003 — Replan

**Requirement:** Replan only affected descendants after failure or changed evidence, preserving completed effects and budget accounting.

**Acceptance (AT-PLAN-003):** Failed branch does not repeat completed sibling tasks.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-PLAN-004 — Sim

**Requirement:** Support dry-run where tools can predict effects; label estimates and non-simulatable external actions.

**Acceptance (AT-PLAN-004):** Preview never changes target state.

**Target:** M04 · **Evidence status:** NOT_RUN


## Design traceability

Q15
