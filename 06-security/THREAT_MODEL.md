# Threat Model

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain a living threat model across native clients, Core, workers, data and providers.

## Related specifications

[SYSTEM_CONTEXT](../01-foundation/SYSTEM_CONTEXT.md) · [SECURITY_ARCHITECTURE](SECURITY_ARCHITECTURE.md) · [EXECUTION_SECURITY](EXECUTION_SECURITY.md)

## Specification

| Threat (STRIDE-informed) | Mitigation | Verification |
|---|---|---|
| Spoofed client/worker | Pairing, scoped identity, expiry | Replay and forged identity denied |
| Tampered command/approval | TLS, digest binding, revision and nonce | Parameter substitution denied |
| Repudiation | Tamper-evident audit and independent anchor | Altered segment detected |
| Information disclosure | Egress classification, vault, data scopes | Canary secrets blocked |
| Denial of service | Quotas, bounded queues, deadlines | Load and crash test |
| Privilege escalation | Default deny, broker and sandbox | Unauthorized tool call denied |
| Indirect prompt injection | Untrusted content boundaries and deterministic enforcement | Malicious web/email fixtures |
| Supply chain compromise | Lockfiles, SBOM, signing, review | Modified extension rejected |
| Lost device | OS storage, session revocation | Revoked device cannot reconnect |
| Duplicate remote effect | Idempotency and reconciliation | Crash-after-send test |

### REQ-THR-001 — Review

**Requirement:** Record assets, attacker assumptions, trust boundaries, likelihood, impact, owner, mitigation and residual risk for each threat.

**Acceptance (AT-THR-001):** Every new privileged capability includes threat review.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-THR-002 — Limit

**Requirement:** Explicitly acknowledge compromised OS/admin, provider retention, GUI automation mistakes and physical access as residual threats; do not claim perfect security.

**Acceptance (AT-THR-002):** Release risk register includes unresolved limitations.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Q31

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.
