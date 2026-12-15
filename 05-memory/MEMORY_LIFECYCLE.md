# Memory Lifecycle

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Manage acquisition, consolidation, retention, correction and deletion.

## Related specifications

[MEMORY_ENGINE](MEMORY_ENGINE.md) · [USER_MODELING](USER_MODELING.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md) · [DATA_ARCHITECTURE](../02-architecture/DATA_ARCHITECTURE.md)

## Specification

### REQ-LIFE-001 — Ingest

**Requirement:** Classify candidate information, verify consent/scope, deduplicate by normalized content and provenance, and distinguish confirmed from inferred.

**Acceptance (AT-LIFE-001):** Sensitive unapproved candidate is rejected.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-LIFE-002 — Consolidate

**Requirement:** Merge only compatible records; retain conflicting claims, source links and version history.

**Acceptance (AT-LIFE-002):** Contradictory fact is not silently overwritten.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-LIFE-003 — Retention

**Requirement:** Apply configurable retention by type and sensitivity; expire working context and stale caches.

**Acceptance (AT-LIFE-003):** Expiry job removes eligible records and indexes.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-LIFE-004 — Delete

**Requirement:** Delete or tombstone primary, derived embeddings, graph references, caches and exports under control; record backup retention limits and reapply tombstones on restore.

**Acceptance (AT-LIFE-004):** Deleted canary cannot be retrieved after restore drill; remaining external copies are disclosed.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-LIFE-005 — Export

**Requirement:** Export owner-authorized records in structured portable format with provenance; encrypt sensitive exports.

**Acceptance (AT-LIFE-005):** Round-trip import preserves IDs and classification.

**Target:** M05 · **Evidence status:** NOT_RUN


## Design traceability

Q25
