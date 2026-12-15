# Integration Platform

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Provide scoped connector lifecycle, credential mediation and external effect reconciliation.

## Related specifications

[CONNECTOR_CATALOG](CONNECTOR_CATALOG.md) · [TOOLS_ENGINE](../04-operations/TOOLS_ENGINE.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md) · [EXECUTION_ENGINE](../04-operations/EXECUTION_ENGINE.md)

## Specification

### REQ-INTG-001 — Manifest

**Requirement:** Connector declares provider, version, endpoints, auth method, scopes, operations, data classes, rate limits and verification method.

**Acceptance (AT-INTG-001):** Unknown endpoint or scope is blocked.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-INTG-002 — Auth

**Requirement:** Use official OAuth flows and least scopes where supported, encrypted token storage, refresh/revocation and explicit owner consent; never ask models to handle credentials.

**Acceptance (AT-INTG-002):** Revoked grant transitions connector to DISCONNECTED or REAUTH_REQUIRED.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-INTG-003 — Sync

**Requirement:** Persist sync cursors and deduplicate events; use bounded polling/webhooks, retries and provider-specific rate handling.

**Acceptance (AT-INTG-003):** Duplicate event cannot create duplicate local task.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-INTG-004 — Effect

**Requirement:** External writes require policy, idempotency/reconciliation and evidence; distinguish unavailable, failed and unknown outcomes.

**Acceptance (AT-INTG-004):** Crash after external write triggers read-back or owner review.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-INTG-005 — Lifecycle

**Requirement:** States UNCONFIGURED, AUTHORIZING, CONNECTED, DEGRADED, REAUTH_REQUIRED, DISCONNECTED, REVOKED; owner controls disconnect and retained local data.

**Acceptance (AT-INTG-005):** UI shows real connector status.

**Target:** M06 · **Evidence status:** NOT_RUN


## Design traceability

Supporting specification; see linked domains.

## Google authorization refinement
[GOOGLE_OAUTH](GOOGLE_OAUTH.md) is normative for desktop JSON import, OAuth, scope reconciliation, registry refresh and revocation. No account login implies blanket permission.

## Revision 0.3.0 constraints

Require verified no-fee connector operations and fail closed for uncertain billing.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
