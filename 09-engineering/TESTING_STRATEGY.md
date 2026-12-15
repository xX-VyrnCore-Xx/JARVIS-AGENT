# Testing Strategy

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define layered testing, acceptance evidence and quality gates.

## Related specifications

[AI_EVALUATION](../03-cognition/AI_EVALUATION.md) · [DEVELOPMENT_GUIDE](DEVELOPMENT_GUIDE.md) · [THREAT_MODEL](../06-security/THREAT_MODEL.md) · [ROADMAP](ROADMAP.md)

## Specification

### REQ-TEST-001 — Layers

**Requirement:** Unit tests cover domain invariants; integration tests cover DB, IPC and adapters; E2E tests cover real workflows; hardware tests cover native audio/rendering and GUI permissions.

**Acceptance (AT-TEST-001):** Each normative requirement has a mapped acceptance test ID.

**Target:** M00 · **Evidence status:** PASS

### REQ-TEST-002 — Fault

**Requirement:** Inject process crash, network failure, expired lease, duplicate events, quota, revoked grants and malformed model output.

**Acceptance (AT-TEST-002):** Recovery does not repeat unauthorized or unknown external effects.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-TEST-003 — Sec

**Requirement:** Test negative access, injection, egress, path escape, secret leakage and approval replay; scan dependencies and artifacts.

**Acceptance (AT-TEST-003):** Critical security regressions block release.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-TEST-004 — Provider

**Requirement:** Use fixtures in CI and real provider tests in isolated owner-authorized environments; never claim live tests from mocks.

**Acceptance (AT-TEST-004):** Reports explicitly distinguish live and simulated results.

**Target:** M00 · **Evidence status:** PASS

### REQ-TEST-005 — Gate

**Requirement:** Require all applicable critical acceptance tests, build/lint, migration validation, vulnerability review and evidence on target OS. Proposed thresholds must be calibrated before becoming release promises.

**Acceptance (AT-TEST-005):** Failing gate blocks merge or release.

**Target:** M00 · **Evidence status:** BLOCKED


Evidence format: test_id, requirement_id, build/commit, OS, toolchain, fixture or live, command, status, duration, artifact reference and limitations. Status values NOT_RUN, PASS, FAIL, BLOCKED; initial baseline is NOT_RUN.

## Design traceability

Q49, Q50

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Add multi-turn, cost arithmetic, budget concurrency, quota denial and native screenshot acceptance tests.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
