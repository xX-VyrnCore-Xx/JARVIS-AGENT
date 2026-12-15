# Execution Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Provide durable workflow execution, checkpointing and reconciliation.

## Related specifications

[COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md) · [TOOLS_ENGINE](TOOLS_ENGINE.md) · [EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md) · [DATA_ARCHITECTURE](../02-architecture/DATA_ARCHITECTURE.md)

## Specification

### REQ-EXE-001 — State

**Requirement:** Task states PENDING, READY, LEASED, RUNNING, WAITING_APPROVAL, RETRY_WAIT, VERIFYING, SUCCEEDED, FAILED, CANCELLED, UNKNOWN_EFFECT. Transitions use revision CAS and durable events.

**Acceptance (AT-EXE-001):** Invalid transition and expired lease mutation fail.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXE-002 — Lease

**Requirement:** Workers claim tasks with expiring lease and fencing token; heartbeat renews within bounds.

**Acceptance (AT-EXE-002):** Stale worker cannot commit result after reassignment.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXE-003 — Effect

**Requirement:** Persist attempt and idempotency key before external effect; use provider idempotency if supported; otherwise reconcile via observation before retry.

**Acceptance (AT-EXE-003):** Crash after remote send does not blindly repeat send.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXE-004 — Checkpoint

**Requirement:** Store typed checkpoint references, output hashes, dependency outcomes and attempt counters.

**Acceptance (AT-EXE-004):** Restart resumes from last committed point.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXE-005 — Retry

**Requirement:** Classify transient/permanent/unknown errors; retry only safe operations with capped backoff and deadline; compensation is explicit and separately authorized.

**Acceptance (AT-EXE-005):** Permanent failure does not retry and unknown effect is surfaced.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXE-006 — Verify

**Requirement:** Success requires postcondition evidence, not only exit code; cancellation propagates and preserves audit history.

**Acceptance (AT-EXE-006):** Incorrect output hash prevents success.

**Target:** M04 · **Evidence status:** NOT_RUN


Proposed worker contract: `ClaimTask(capabilities)`, `Heartbeat(lease_token)`, `ReportAttempt(result,evidence)`, `CancelTask(run_id)`. External effects cannot be made exactly-once by a local database transaction.

## Design traceability

Q09
