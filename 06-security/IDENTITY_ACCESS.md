# Identity Access

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Manage owner, device, service and agent identities and granular permissions.

## Related specifications

[SECURITY_ARCHITECTURE](SECURITY_ARCHITECTURE.md) · [EXECUTION_SECURITY](EXECUTION_SECURITY.md) · [COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md)

## Specification

### REQ-IAM-001 — Auth

**Requirement:** Single owner onboarding uses local OS-backed authentication and passkey/MFA where supported; remote pairing requires strong owner approval and mutual identity verification.

**Acceptance (AT-IAM-001):** Replay and unpaired device attempts fail.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-IAM-002 — Principal

**Requirement:** Each service, device and agent has unique scoped principal; issue short-lived credentials and rotate or revoke them independently.

**Acceptance (AT-IAM-002):** Revoked principal cannot obtain new execution leases.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-IAM-003 — Policy

**Requirement:** Combine RBAC role eligibility, ABAC contextual restrictions and scoped capability tokens; deny overrides allow; delegated scope is intersection only.

**Acceptance (AT-IAM-003):** Cross-scope negative tests and expiry tests pass.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-IAM-004 — Approval

**Requirement:** Approval binds action digest, parameters, target, principal, policy revision, expiry and nonce; consume once and reevaluate before execution.

**Acceptance (AT-IAM-004):** Parameter substitution, replay or expired approval is rejected.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-IAM-005 — Session

**Requirement:** Protect session material with OS secure storage; disconnect, revocation and inactivity expiration invalidate tokens.

**Acceptance (AT-IAM-005):** Revoked remote device stream closes within configured enforcement interval.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Q32
