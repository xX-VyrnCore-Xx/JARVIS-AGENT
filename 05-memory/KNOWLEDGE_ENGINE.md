# Knowledge Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain a relational knowledge graph, ontologies and grounded retrieval.

## Related specifications

[DATA_ARCHITECTURE](../02-architecture/DATA_ARCHITECTURE.md) · [RETRIEVAL_ENGINE](RETRIEVAL_ENGINE.md) · [MEMORY_ENGINE](MEMORY_ENGINE.md)

## Specification

### REQ-KNW-001 — Graph

**Requirement:** Entity has ID, type, canonical label, aliases; relation has source, predicate, target, validity, provenance and confidence; claim links evidence and contradiction set.

**Acceptance (AT-KNW-001):** Invalid endpoint or ontology relation is rejected.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-KNW-002 — Provenance

**Requirement:** Track source URI or local artifact ID, acquisition time, content hash and access scope; separate claims from evidence.

**Acceptance (AT-KNW-002):** Every promoted fact has traceable provenance.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-KNW-003 — Temporal

**Requirement:** Support valid_from/valid_to and recorded_at; preserve superseded claims and uncertain conflicts.

**Acceptance (AT-KNW-003):** Historical query returns appropriate version.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-KNW-004 — Rag

**Requirement:** Retrieve permitted sources and graph neighbors with bounded traversal; label generated inferences, never elevate content to trusted instructions.

**Acceptance (AT-KNW-004):** Unauthorized edge does not leak through graph expansion.

**Target:** M10 · **Evidence status:** NOT_RUN


## Design traceability

Q23
