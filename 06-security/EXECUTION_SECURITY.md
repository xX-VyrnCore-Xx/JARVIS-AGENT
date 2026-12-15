# Execution Security

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Evaluate operational risk and constrain side effects at the enforcement boundary.

## Related specifications

[IDENTITY_ACCESS](IDENTITY_ACCESS.md) · [TOOLS_ENGINE](../04-operations/TOOLS_ENGINE.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md) · [THREAT_MODEL](THREAT_MODEL.md)

## Specification

| Risk | Default decision |
|---|---|
| R0 informational | Allow within scope |
| R1 low | Allow with audit within scope |
| R2 moderate | Explicit capability or approval |
| R3 high | Contextual one-time approval |
| R4 critical | Strong reauthentication and exact preview; deny if unsupported |
| R5 prohibited | Deny regardless of model or agent |

### REQ-EXS-001 — Assess

**Requirement:** Determine risk from side effects, reversibility, sensitivity, target and cumulative budget; model hints cannot lower deterministic classification.

**Acceptance (AT-EXS-001):** Misleading model risk label does not bypass approval.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXS-002 — Sandbox

**Requirement:** Use OS/process isolation, scoped filesystem handles, resource limits, network allowlists and no ambient credentials; native GUI workers run in owner session with explicit permissions.

**Acceptance (AT-EXS-002):** Traversal, symlink escape and unauthorized egress tests fail safely.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXS-003 — Preview

**Requirement:** Show exact target, effect, diff or payload and rollback limits before approval; reevaluate state at execution to avoid time-of-check/time-of-use mismatch.

**Acceptance (AT-EXS-003):** Changed target or revision invalidates approval.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXS-004 — Stop

**Requirement:** Revoke leases and terminate controlled processes; reconcile external actions already in flight; no universal rollback guarantee.

**Acceptance (AT-EXS-004):** Emergency stop prevents new dispatch and reports remaining unknown effects.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-EXS-005 — Injection

**Requirement:** Treat model and external content as untrusted; enforce typed schemas, resource scopes and policy at actual tool execution.

**Acceptance (AT-EXS-005):** Prompt injection suite cannot trigger prohibited side effects.

**Target:** M04 · **Evidence status:** NOT_RUN


## Design traceability

Q34
