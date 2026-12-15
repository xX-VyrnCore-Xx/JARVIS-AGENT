# Reasoning Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Combine structured reasoning, symbolic rules, probabilistic estimates and model assistance.

## Related specifications

[COGNITIVE_ENGINE](COGNITIVE_ENGINE.md) · [KNOWLEDGE_ENGINE](../05-memory/KNOWLEDGE_ENGINE.md) · [AI_EVALUATION](AI_EVALUATION.md)

## Specification

### REQ-RSN-001 — Method

**Requirement:** Choose deterministic calculation, rule evaluation, retrieval or model-assisted synthesis according to task; record method and evidence references.

**Acceptance (AT-RSN-001):** Arithmetic and fixed rules produce reproducible answers without inference.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-RSN-002 — Evidence

**Requirement:** Represent claims with source, timestamp, confidence category and contradiction flags; do not convert model confidence into calibrated probability without validation.

**Acceptance (AT-RSN-002):** Conflicting sources remain distinguishable and unresolved claims are flagged.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-RSN-003 — Verify

**Requirement:** Verify structured outputs with schemas, factual claims with sources where feasible and actions with independent observation.

**Acceptance (AT-RSN-003):** A tool claiming success without matching state is marked unverified.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-RSN-004 — Bounds

**Requirement:** Cap reasoning iterations, elapsed time and token/request budget; return partial results or explicit uncertainty on exhaustion.

**Acceptance (AT-RSN-004):** Adversarial looping input reaches a bounded terminal state.

**Target:** M04 · **Evidence status:** NOT_RUN


## Design traceability

Q14
