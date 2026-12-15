# Goal Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain persistent desired outcomes and measurable progress.

## Related specifications

[PLANNING_ENGINE](../03-cognition/PLANNING_ENGINE.md) · [AUTONOMY_ENGINE](AUTONOMY_ENGINE.md) · [EXECUTION_ENGINE](EXECUTION_ENGINE.md)

## Specification

### REQ-GOAL-001 — Model

**Requirement:** Goal has ID, owner, description, success criteria, priority, deadline, scope, budget, parent, state, revision and evidence.

**Acceptance (AT-GOAL-001):** Goal cannot activate without measurable criteria and authorized scope.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-GOAL-002 — State

**Requirement:** DRAFT → APPROVED → ACTIVE → PAUSED/COMPLETED/FAILED/CANCELLED; pause and resume require policy reevaluation.

**Acceptance (AT-GOAL-002):** State machine rejects invalid transitions and preserves history.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-GOAL-003 — Progress

**Requirement:** Compute progress from verified completed criteria, not invented percentages; record blocked dependencies and cost/time use.

**Acceptance (AT-GOAL-003):** Failed step never counts as success.

**Target:** M09 · **Evidence status:** NOT_RUN

### REQ-GOAL-004 — Review

**Requirement:** Expiring goals or changed scope require owner review; no autonomous expansion of purpose or budget.

**Acceptance (AT-GOAL-004):** Agent cannot raise its goal budget.

**Target:** M09 · **Evidence status:** NOT_RUN


## Design traceability

Q03, Q19
