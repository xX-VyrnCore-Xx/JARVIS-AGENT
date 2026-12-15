# Memory Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Provide nine memory types with provenance, access control and durable storage.

## Related specifications

[MEMORY_LIFECYCLE](MEMORY_LIFECYCLE.md) · [RETRIEVAL_ENGINE](RETRIEVAL_ENGINE.md) · [DATA_ARCHITECTURE](../02-architecture/DATA_ARCHITECTURE.md)

## Specification

| Type | Content |
|---|---|
| Working | Active context and short-lived task state |
| Episodic | Past conversations and events |
| Semantic | Facts and concepts |
| Procedural | Validated skills and procedures |
| Prospective | Future intentions and reminders |
| User | Approved preferences and profile |
| Project | Decisions and project state |
| Operational | Run results, failures and tool evidence |
| Reflective | Feedback and evaluated improvements |

### REQ-MEM-001 — Record

**Requirement:** Memory record includes ID, type, scope, content reference, classification, source, confidence, validity, revision, retention and deletion state.

**Acceptance (AT-MEM-001):** Records missing provenance or scope fail validation.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-MEM-002 — Access

**Requirement:** All reads and writes pass policy; do not grant global memory access to agents.

**Acceptance (AT-MEM-002):** Restricted memory is filtered before retrieval and prompt construction.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-MEM-003 — Durable

**Requirement:** Distinguish volatile working state from durable checkpoint; persist authorized records across restarts.

**Acceptance (AT-MEM-003):** Restart preserves approved preferences and tasks.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-MEM-004 — Control

**Requirement:** Owner can inspect, correct, export and delete memory, with derived index cleanup.

**Acceptance (AT-MEM-004):** Deleted record is absent from subsequent retrieval.

**Target:** M05 · **Evidence status:** NOT_RUN


## Design traceability

Q21

## Revision 0.3.0 constraints

Conversation ledger owns turns; memory derives authorized entries with provenance and deletion propagation.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
