# Architecture

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define system decomposition, ownership and architectural invariants.

## Related specifications

[SYSTEM_CONTEXT](../01-foundation/SYSTEM_CONTEXT.md) · [CORE_SPEC](CORE_SPEC.md) · [COMMUNICATION_SPEC](COMMUNICATION_SPEC.md) · [DATA_ARCHITECTURE](DATA_ARCHITECTURE.md) · [SECURITY_ARCHITECTURE](../06-security/SECURITY_ARCHITECTURE.md)

## Specification

### REQ-ARC-001 — Hybrid

**Requirement:** Use a Rust-first modular Core with in-process domain boundaries; isolate Python inference, native execution and untrusted extensions behind typed interfaces. Extract additional services only with measured isolation or scaling need.

**Acceptance (AT-ARC-001):** Dependency checks reject cycles and workers cannot write Core-owned tables directly.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-ARC-002 — Ownership

**Requirement:** Core owns goals, runs, policies and event ordering; memory owns memory records; connector adapters own external protocol translation; clients own presentation/cache only.

**Acceptance (AT-ARC-002):** A client reconnects and reconciles with authoritative revisions.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-ARC-003 — Portability

**Requirement:** Maintain one active authoritative Core per installation; migration uses quiesce, encrypted backup, restore and identity rotation, not dual writers.

**Acceptance (AT-ARC-003):** Migration restores goals and memory without duplicate execution.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-ARC-004 — Boundaries

**Requirement:** Domains expose ports and adapters; dependencies point toward domain interfaces, with no UI or provider SDK in domain logic.

**Acceptance (AT-ARC-004):** Architecture test detects an imported provider SDK in domain packages.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-ARC-005 — Failure

**Requirement:** Provide bounded queues, deadlines, cancellation, health checks and degraded states.

**Acceptance (AT-ARC-005):** Killing a worker cannot crash the Core or duplicate an external effect.

**Target:** M01 · **Evidence status:** NOT_RUN


Core domains: cognition, agents, autonomy, goals, execution, governance, security, events and runtime. Specialized services: inference, memory, knowledge, retrieval, voice, tools and connectors. Logical boundaries do not imply separate deployments.

## Design traceability

Q26

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Core owns conversation ledger and usage ledger; clients are projections.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
