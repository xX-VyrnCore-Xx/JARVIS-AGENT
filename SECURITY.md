# Security

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Describe the private project security policy and vulnerability handling.

## Related specifications

[SECURITY_ARCHITECTURE](06-security/SECURITY_ARCHITECTURE.md) · [INCIDENT_RESPONSE](06-security/INCIDENT_RESPONSE.md) · [CRYPTOGRAPHY_PRIVACY](06-security/CRYPTOGRAPHY_PRIVACY.md)

## Specification

### REQ-SECPOL-001 — Report

**Requirement:** Report vulnerabilities through a private owner-controlled channel; avoid publishing sensitive proof or live credentials.

**Acceptance (AT-SECPOL-001):** A documented incident intake path is configured before external access is enabled.

**Target:** M00 · **Evidence status:** PASS

### REQ-SECPOL-002 — Scope

**Requirement:** Only test assets explicitly owned or authorized by the owner; never run security tests against production third-party systems without permission.

**Acceptance (AT-SECPOL-002):** Integration test configuration uses allowlisted targets and scoped credentials.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-SECPOL-003 — Contain

**Requirement:** Critical vulnerabilities block affected release paths; rotate exposed secrets and follow incident response.

**Acceptance (AT-SECPOL-003):** A simulated credential leak triggers revocation, redaction and a remediation record.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Supporting specification; see linked domains.
