# Core Spec

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Specify the authoritative Core lifecycle, command handling and service ports.

## Related specifications

[ARCHITECTURE](ARCHITECTURE.md) · [RUNTIME_SPEC](RUNTIME_SPEC.md) · [COMMUNICATION_SPEC](COMMUNICATION_SPEC.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md)

## Specification

### REQ-CORE-001 — Command

**Requirement:** Accept typed commands with command_id, principal_id, correlation_id, expected_revision and deadline; authenticate, validate, authorize, transact and emit events.

**Acceptance (AT-CORE-001):** Repeating a command ID returns the recorded outcome; stale revisions return CONFLICT.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-CORE-002 — State

**Requirement:** Keep owner identity, active goals, run state and policy revision durable; clients consume snapshots followed by ordered event streams.

**Acceptance (AT-CORE-002):** Reconnect at a stored cursor and recover missed state.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-CORE-003 — Ports

**Requirement:** Define interfaces for inference, memory, authorization, tools, event publication and clock.

**Acceptance (AT-CORE-003):** Unit tests run without network or native UI dependencies.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-CORE-004 — Cancel

**Requirement:** Propagate cancellation to child tasks and workers; mark unresolved external effects UNKNOWN pending reconciliation.

**Acceptance (AT-CORE-004):** Killing a run leaves no new dispatched operations and records uncertain effects.

**Target:** M01 · **Evidence status:** NOT_RUN


Suggested ports: `CommandHandler.execute(CommandEnvelope) -> CommandResult`; `StateQuery.snapshot(scope, cursor)`; `EventSubscription.resume(cursor)`; `Clock.now()`. Domain errors are typed; no unbounded task spawning.

## Design traceability

Q26, Q41
