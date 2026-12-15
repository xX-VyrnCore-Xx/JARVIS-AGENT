# Security Architecture

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define independently enforced trust boundaries and security invariants.

## Related specifications

[IDENTITY_ACCESS](IDENTITY_ACCESS.md) · [CRYPTOGRAPHY_PRIVACY](CRYPTOGRAPHY_PRIVACY.md) · [EXECUTION_SECURITY](EXECUTION_SECURITY.md) · [THREAT_MODEL](THREAT_MODEL.md) · [INCIDENT_RESPONSE](INCIDENT_RESPONSE.md)

## Specification

### REQ-SEC-001 — Default

**Requirement:** Apply Security/Privacy by Design, Zero Trust, Defense in Depth, Default Deny and least privilege; policy enforcement is deterministic and independent of inference.

**Acceptance (AT-SEC-001):** All undeclared permissions fail closed, including when policy service is unavailable.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-SEC-002 — Boundary

**Requirement:** Authenticate every principal, isolate workers and extensions, restrict database roles and network egress; keep privileged broker separate from untrusted execution.

**Acceptance (AT-SEC-002):** Compromised worker cannot read vault or change policy.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-SEC-003 — Audit

**Requirement:** Audit authorization, approvals, sensitive reads, external calls and policy changes with sequence, timestamps, redaction and tamper-evident chaining; protect signing keys independently.

**Acceptance (AT-SEC-003):** Modified or removed audit segment is detected by anchored verification.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-SEC-004 — Control

**Requirement:** Provide independent suspend, network isolation, Safe Mode, revoke and emergency stop controls.

**Acceptance (AT-SEC-004):** Controls remain usable when inference is unavailable.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-SEC-005 — Risk

**Requirement:** Apply continuous threat modeling and security verification at every milestone.

**Acceptance (AT-SEC-005):** New connector PR includes threat model delta and negative tests.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Q05, Q31
