# Retrieval Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Retrieve relevant classified information using hybrid search and ranking.

## Related specifications

[MEMORY_ENGINE](MEMORY_ENGINE.md) · [KNOWLEDGE_ENGINE](KNOWLEDGE_ENGINE.md) · [DATA_ARCHITECTURE](../02-architecture/DATA_ARCHITECTURE.md)

## Specification

### REQ-RET-001 — Index

**Requirement:** Generate embeddings locally, record model revision and dimension, maintain lexical and vector indexes asynchronously with freshness markers.

**Acceptance (AT-RET-001):** Failed embedding leaves explicit pending index state.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-RET-002 — Filter

**Requirement:** Apply principal, scope, classification, validity and deletion predicates before candidate ranking and graph traversal.

**Acceptance (AT-RET-002):** Forbidden records never appear in candidate set or explanations.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-RET-003 — Rank

**Requirement:** Combine lexical and semantic rank (proposed reciprocal rank fusion), temporal relevance, provenance and task fit; cap context tokens.

**Acceptance (AT-RET-003):** Golden queries retrieve expected sources without exceeding budget.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-RET-004 — Result

**Requirement:** Return record ID, evidence excerpt, score components, source and classification; no-result differs from backend failure.

**Acceptance (AT-RET-004):** Empty query and unavailable index have distinct outcomes.

**Target:** M05 · **Evidence status:** NOT_RUN


## Design traceability

Q22
