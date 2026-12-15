# Cryptography Privacy

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Protect data, secrets, backups and egress using established cryptography.

## Related specifications

[SECURITY_ARCHITECTURE](SECURITY_ARCHITECTURE.md) · [INFERENCE_GATEWAY](../03-cognition/INFERENCE_GATEWAY.md) · [MEMORY_LIFECYCLE](../05-memory/MEMORY_LIFECYCLE.md)

## Specification

| Class | Default handling |
|---|---|
| C0 PUBLIC | Authorized external transfer permitted |
| C1 INTERNAL | Minimized and destination-scoped transfer |
| C2 CONFIDENTIAL | Local by default; explicit policy and owner consent for exceptions |
| C3 RESTRICTED | Never send to model prompts; secret broker may use credential only at authorized endpoint |

### REQ-PRV-001 — Crypto

**Requirement:** Use vetted TLS and authenticated encryption (proposed AES-GCM or ChaCha20-Poly1305 through reviewed libraries); unique nonces, key separation, rotation and versioned ciphertext. Never design custom primitives.

**Acceptance (AT-PRV-001):** Tampered ciphertext and wrong key fail authentication.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-PRV-002 — Vault

**Requirement:** Store bootstrap keys in Keychain/DPAPI or approved server secret store; connector obtains scoped secret handle; never log or prompt raw secrets.

**Acceptance (AT-PRV-002):** Canary keys absent from model requests, logs and exports.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-PRV-003 — Egress

**Requirement:** Classify payload, deny uncertain/high-risk transfer by default, redact/minimize, validate destination and block unauthorized redirects; remote model sees permitted plaintext after TLS termination.

**Acceptance (AT-PRV-003):** Network capture and gateway fixtures prove disallowed data never dispatched.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-PRV-004 — Backup

**Requirement:** Encrypt backups with separately recoverable keys and test rotation and restore.

**Acceptance (AT-PRV-004):** Recovery works without plaintext backup artifacts.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-PRV-005 — Privacy

**Requirement:** Provide export, correction, deletion and retention controls; communicate limits for provider-side retention and inaccessible external copies.

**Acceptance (AT-PRV-005):** Owner sees residual retention limitations before enabling external connector.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Q33

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.

## Revision 0.3.0 constraints

Conversation and analytics storage follow classification, encrypted persistence and retention.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
