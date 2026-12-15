# Data Architecture

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Specify PostgreSQL persistence, graph representation and data boundaries.

## Related specifications

[MEMORY_ENGINE](../05-memory/MEMORY_ENGINE.md) · [KNOWLEDGE_ENGINE](../05-memory/KNOWLEDGE_ENGINE.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md)

## Specification

### REQ-DAT-001 — Schemas

**Requirement:** Partition logical ownership into core, execution, security, memory, knowledge, inference, integration and audit schemas. Use UUID identifiers, UTC timestamps, revision, classification and owner fields where applicable.

**Acceptance (AT-DAT-001):** Migrations and DB roles enforce write ownership.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-DAT-002 — Tables

**Requirement:** Core tables: conversation, message, goal, run, task, task_attempt, approval, policy_revision, outbox, inbox; memory/knowledge tables: memory_record, embedding, source, claim, entity, relation; integration: connection and sync_cursor.

**Acceptance (AT-DAT-002):** Foreign keys and unique idempotency constraints prevent orphaned or duplicate records.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-DAT-003 — Search

**Requirement:** Use PostgreSQL full-text search, JSONB and pgvector; store embedding model/version/dimension and rebuild indexes explicitly when changing models.

**Acceptance (AT-DAT-003):** Search rejects incompatible vectors and enforces classification filters before ranking.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-DAT-004 — Storage

**Requirement:** Store large objects in encrypted owner-controlled storage with content hash, metadata and access policy; SQLite client caches are non-authoritative and encrypted where sensitive.

**Acceptance (AT-DAT-004):** Cache deletion and recreation preserve Core data.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-DAT-005 — Backup

**Requirement:** Version migrations, test restore, encrypt backups, retain deletion tombstones and prevent obsolete restored records from resurfacing.

**Acceptance (AT-DAT-005):** Restore drill demonstrates integrity and reapplies deletion policy.

**Target:** M01 · **Evidence status:** NOT_RUN


Initial DB invariants: `unique(principal_id, command_id)`, `unique(aggregate_id, sequence)`, `unique(consumer_id, event_id)`. External side effects require separate reconciliation metadata; do not hold DB transactions open across remote calls.

## Design traceability

Q22, Q44

## Revision 0.3.0 constraints

Add conversation/turn/summary and usage_event/price_revision/budget_reservation tables with ownership, revision and retention constraints.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
