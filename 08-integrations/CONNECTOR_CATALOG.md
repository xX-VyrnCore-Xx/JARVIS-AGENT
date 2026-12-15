# Connector Catalog

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define initial real integrations and permission boundaries.

## Related specifications

[INTEGRATION_PLATFORM](INTEGRATION_PLATFORM.md) · [EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md) · [TOOLS_ENGINE](../04-operations/TOOLS_ENGINE.md)

## Specification

| Connector | Initial read capabilities | Controlled writes / restrictions |
|---|---|---|
| GitHub | Repositories, issues, PRs, metadata | Scoped branch edits/PR creation; approval for publication; no unrestricted token |
| Gmail | Search, read, summarize messages | Draft creation; send requires contextual approval by default |
| Google Calendar | Events, availability | Create/update/cancel with exact preview; explicit time zone |
| Web search | Query and retrieve cited sources | No arbitrary authenticated browsing by default; treat content as untrusted |
| Weather | Forecast by authorized location | Include observation/forecast time and provider attribution |
| Location | Device location with permission or manual entry | No background tracking by default; minimize coordinate retention |
| Maps | Geocoding, places, directions | No invented route/time; distinguish cached results |
| MCP | Approved server discovery and tool calls | Per-tool allowlist, schema validation and scoped execution |

### REQ-CONN-001 — Real

**Requirement:** Use official provider APIs where available; Google Cloud project setup, OAuth consent, scopes and credentials are owner prerequisites. Exact scopes and endpoints validated before activation.

**Acceptance (AT-CONN-001):** Each enabled connector passes authenticated real read smoke test; authorized writes tested in dedicated sandbox/test account.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-CONN-002 — Privacy

**Requirement:** External location, email, calendar and repository content is classified before model use; no blanket export.

**Acceptance (AT-CONN-002):** Sensitive canary blocked by egress policy.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-CONN-003 — Error

**Requirement:** Handle permission revocation, expired tokens, quota, unavailable provider and stale cached data explicitly.

**Acceptance (AT-CONN-003):** No connector returns fabricated success or freshness.

**Target:** M06 · **Evidence status:** NOT_RUN


## Design traceability

Supporting specification; see linked domains.

## Google authorization refinement
[GOOGLE_OAUTH](GOOGLE_OAUTH.md) is normative for desktop JSON import, OAuth, scope reconciliation, registry refresh and revocation. No account login implies blanket permission.

## Revision 0.3.0 constraints

All connectors subject to no-fee quota and terms; disable paid operations.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
