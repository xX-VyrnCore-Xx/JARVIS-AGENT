# Runtime Spec

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Specify daemon operation, health, recovery and shutdown.

## Related specifications

[CORE_SPEC](CORE_SPEC.md) · [DEPLOYMENT_SPEC](DEPLOYMENT_SPEC.md) · [OBSERVABILITY](../09-engineering/OBSERVABILITY.md) · [INCIDENT_RESPONSE](../06-security/INCIDENT_RESPONSE.md)

## Specification

### REQ-RUN-001 — Lifecycle

**Requirement:** Runtime phases: INITIALIZING, READY, SAFE_MODE, MAINTENANCE, RECOVERING, SUSPENDED, SHUTTING_DOWN, STOPPED. Connectivity (ONLINE/OFFLINE/DEGRADED) and workload (IDLE/ACTIVE/BACKGROUND) are orthogonal status fields.

**Acceptance (AT-RUN-001):** Transition tests reject invalid phase transitions and represent active offline work correctly.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-RUN-002 — Health

**Requirement:** Publish liveness, readiness and dependency health without exposing secrets. Use bounded restart backoff and circuit breakers.

**Acceptance (AT-RUN-002):** Failed database readiness prevents dispatch; failed provider leaves deterministic features available.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-RUN-003 — Recovery

**Requirement:** On startup, acquire an exclusive Core lease, recover outbox and expired task leases, reconcile unknown external effects and resume eligible work.

**Acceptance (AT-RUN-003):** Crash injection at transaction boundaries produces no lost committed event.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-RUN-004 — Shutdown

**Requirement:** Stop accepting work, drain or checkpoint tasks, revoke leases and flush audit records; force termination after a configured deadline.

**Acceptance (AT-RUN-004):** Restart after forced termination reconciles unfinished tasks.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Q09, Q30

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.
