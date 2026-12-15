# Deployment Spec

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Describe local-first, private server and hybrid deployment profiles.

## Related specifications

[RUNTIME_SPEC](RUNTIME_SPEC.md) · [DATA_ARCHITECTURE](DATA_ARCHITECTURE.md) · [IDENTITY_ACCESS](../06-security/IDENTITY_ACCESS.md) · [TECH_STACK](TECH_STACK.md)

## Specification

### REQ-DEP-001 — Local

**Requirement:** Initial profile runs Core, PostgreSQL and essential services on the primary computer; UI is not required for daemon continuity while host is awake.

**Acceptance (AT-DEP-001):** Close the UI and observe an authorized scheduled task complete.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-DEP-002 — Server

**Requirement:** Private server profile uses authenticated encrypted access and explicit device pairing; no public listening endpoint by default.

**Acceptance (AT-DEP-002):** An unpaired remote client cannot connect; paired client can revoke session.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-DEP-003 — Worker

**Requirement:** Hybrid profile registers workers with scoped capabilities, short-lived leases and heartbeat; no remote worker has unrestricted credentials.

**Acceptance (AT-DEP-003):** Expired worker lease prevents new dispatch.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-DEP-004 — Migrate

**Requirement:** Quiesce source, snapshot and verify encrypted data, restore on destination, rotate credentials and activate one authoritative Core.

**Acceptance (AT-DEP-004):** Migration test preserves IDs and avoids concurrent writers.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-DEP-005 — Recovery

**Requirement:** Maintain offline encrypted backup and documented restore drill; proposed targets RPO 24h and RTO 4h until hardware validation.

**Acceptance (AT-DEP-005):** Restore measured against approved targets; exceptions recorded.

**Target:** M11 · **Evidence status:** NOT_RUN


## Design traceability

Q27

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.
