# Agent System

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Coordinate scoped permanent, temporary, specialist, generalist and verification agents.

## Related specifications

[AGENT_CATALOG](AGENT_CATALOG.md) · [AGENT_GOVERNANCE](AGENT_GOVERNANCE.md) · [EXECUTION_ENGINE](EXECUTION_ENGINE.md) · [MODEL_ROUTER](../03-cognition/MODEL_ROUTER.md)

## Specification

### REQ-AGT-001 — Manifest

**Requirement:** Every agent declares ID, version, purpose, tool capabilities, data scopes, model constraints, resource limits and supervisor.

**Acceptance (AT-AGT-001):** Registry rejects unsigned/unapproved or incompatible manifests.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-AGT-002 — Delegate

**Requirement:** Supervisor creates child runs with intersection of parent and child permissions, scoped context and inherited deadlines; no privilege amplification.

**Acceptance (AT-AGT-002):** Child cannot access a denied parent resource.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-AGT-003 — Collab

**Requirement:** Agents exchange typed task results and references through orchestrator; use dependency graph and resource locks for conflict resolution.

**Acceptance (AT-AGT-003):** Concurrent agents cannot silently overwrite same revision.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-AGT-004 — Temp

**Requirement:** Temporary agents have expiration, bounded depth/fan-out and explicit cleanup; proposed max depth 3 and active child count 4 per run.

**Acceptance (AT-AGT-004):** Recursive delegation terminates within budget.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-AGT-005 — State

**Requirement:** Agent run states CREATED, READY, RUNNING, WAITING, SUCCEEDED, FAILED, CANCELLED; all transitions audited.

**Acceptance (AT-AGT-005):** Restart recovers durable runs and does not resurrect revoked agents.

**Target:** M08 · **Evidence status:** NOT_RUN


## Design traceability

Q16, Q17
