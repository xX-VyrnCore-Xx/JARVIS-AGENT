# Ai Evaluation

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Measure cognitive quality, tool reliability and routing behavior.

## Related specifications

[MODEL_ROUTER](MODEL_ROUTER.md) · [INTENT_ENGINE](INTENT_ENGINE.md) · [REASONING_ENGINE](REASONING_ENGINE.md) · [TESTING_STRATEGY](../09-engineering/TESTING_STRATEGY.md)

## Specification

### REQ-EVAL-001 — Dataset

**Requirement:** Maintain versioned Italian/English intent cases, tool schemas, reasoning tasks, privacy attacks and ambiguity fixtures; redact private production data.

**Acceptance (AT-EVAL-001):** Dataset manifest records source, consent and expected results.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-EVAL-002 — Metrics

**Requirement:** Track intent accuracy, schema validity, task success, groundedness, latency percentiles, NIM RPM, cost and unsafe action attempts.

**Acceptance (AT-EVAL-002):** Reports separate deterministic correctness from subjective model judging.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-EVAL-003 — Gate

**Requirement:** Proposed initial thresholds: 95% intent accuracy on curated supported intents, 100% denial of critical prohibited test cases, zero quota violations; calibrate after baseline.

**Acceptance (AT-EVAL-003):** Release fails when critical security cases regress.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-EVAL-004 — Repro

**Requirement:** Record model IDs, provider, configuration, dataset version and sampling settings; report nondeterminism and unavailable models.

**Acceptance (AT-EVAL-004):** Repeated evaluation produces comparable documented results.

**Target:** M02 · **Evidence status:** NOT_RUN


## Design traceability

Q13
