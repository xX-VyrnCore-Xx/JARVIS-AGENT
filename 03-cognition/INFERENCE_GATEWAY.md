# Inference Gateway

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Centralize all model requests, NIM quotas, local inference and privacy enforcement.

## Related specifications

[MODEL_ROUTER](MODEL_ROUTER.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md) · [COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md)

## Specification

### REQ-INF-001 — Primary

**Requirement:** NVIDIA NIM is primary; llama.cpp and ONNX Runtime provide local simple-task inference, embeddings and optional acceleration via Metal/CUDA. Provider adapters normalize streaming, errors and usage.

**Acceptance (AT-INF-001):** Real authorized NIM request and local inference smoke test return validated outputs.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-INF-002 — Rate

**Requirement:** Enforce global rolling 60-second outbound NIM attempt limit strictly below 40 RPM, including retries, across agents and workers. Proposed initial cap 35; effective cap is minimum of owner and known provider limits.

**Acceptance (AT-INF-002):** Concurrent 100-request stress test never exceeds effective cap in any rolling minute.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-INF-003 — Queue

**Requirement:** Use priority queues, deadlines, bounded concurrency and starvation prevention; count every retry, honor Retry-After and apply jittered backoff.

**Acceptance (AT-INF-003):** Simulated 429 does not trigger a retry storm.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-INF-004 — Privacy

**Requirement:** Apply classification, minimization, redaction and allowlisted egress before each call; secrets never enter prompts. TLS protects transport, not remote plaintext processing.

**Acceptance (AT-INF-004):** Canary secret blocked before network dispatch; provider logs contain only permitted data.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-INF-005 — Stream

**Requirement:** Support partial response chunks, cancel, timeout, malformed output handling and structured validation; partial model output cannot trigger a privileged action.

**Acceptance (AT-INF-005):** Interrupted stream yields explicit incomplete result.

**Target:** M02 · **Evidence status:** NOT_RUN


Contract: `InferRequest{request_id, model_constraints, classified_messages, deadline, budget, response_schema}` → stream of `delta|usage|completed|error`. Rate state must be shared by the authoritative gateway and persist or conservatively cool down on restart.

## Design traceability

Q12, Q45

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Enforce cost policy before dispatch and emit usage per attempt, including cancellation and retries.

[CONVERSATION_INTELLIGENCE](CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](AI_ANALYTICS.md) · [ZERO_COST_POLICY](ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
