# Google Cloud credential import and OAuth lifecycle

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Scope and trust boundary
[CONNECTOR_CATALOG](CONNECTOR_CATALOG.md) · [INTEGRATION_PLATFORM](INTEGRATION_PLATFORM.md) · [CRYPTOGRAPHY_PRIVACY](../06-security/CRYPTOGRAPHY_PRIVACY.md). Owner creates Google Cloud project, enables Gmail/Calendar (optional Drive), configures consent screen/test users and creates OAuth client type **Desktop app**. JSON import does not enable APIs or grant permissions. No service-account key, web-client secret or arbitrary endpoints accepted by this desktop flow. Google OAuth authorization is distinct from local JARVIS login.

## UI and validation
On both clients: Integrations > Google > Import OAuth JSON > select file > validate > choose capabilities > review requested scopes > Sign in with Google > system browser consent > connection status and capability refresh. Use native file picker; limit file to 64 KiB, parse strict JSON with duplicate-key rejection and require top-level `installed` object, nonempty client_id, project_id and expected Google auth/token endpoint values. Validate client_secret if required by current provider contract; never display or log it. Reject `web`, `type: service_account`, malformed fields, unexpected endpoint schemes/hosts and ambiguous objects. Treat redirect URIs as data; construct a supported loopback URI rather than opening arbitrary URLs from JSON. Structural validation is not proof of registered client validity; live authorization and token exchange establish that. Store imported configuration in encrypted vault; user may remove original downloaded file manually; JARVIS never silently deletes it.

## OAuth transaction
Generate cryptographically random state, PKCE verifier/challenge S256 and nonce if requesting OIDC identity. Open default browser, bind temporary listener to 127.0.0.1 on ephemeral port (never 0.0.0.0); exact redirect URI reused at exchange. Callback must match pending transaction, state, expiry (proposed 5 min) and single-use code; reject replay/mismatch, close listener. Use fixed Google endpoints with TLS validation, never embedded browser or password collection. Request offline access when needed; handle missing refresh token by retaining prior valid token only for same client/account or requesting fresh consent when appropriate. Desktop helper owns browser/loopback; authoritative Core vault/token broker receives credentials/code only through authenticated encrypted device channel, never model context. Verify account identity via validated OIDC issuer/audience/expiry/nonce or official account endpoint. No local account privileges granted by Google login.

## Scope and capability map (initial)
| Capability | Candidate scope |
|---|---|
| Identity | openid email profile (only as needed) |
| Gmail read/search | https://www.googleapis.com/auth/gmail.readonly |
| Gmail draft/send | https://www.googleapis.com/auth/gmail.compose or gmail.send as appropriate |
| Calendar read | https://www.googleapis.com/auth/calendar.readonly |
| Calendar event writes | https://www.googleapis.com/auth/calendar.events |
| Optional Drive selected files | https://www.googleapis.com/auth/drive.file |

Use full scope URI prefixes for Gmail variants; validate exact scopes against official docs. Prefer smallest scope set; do not request all Google permissions by default. Desktop flow does not rely on incremental authorization support: when scope set changes, run a new explicit consent flow for selected combined scopes and atomically replace authorization after successful checks. Granted scopes may be fewer than requested. Capability enabled = supported tool AND selected owner intent AND actual granted scope AND enabled API/health AND internal policy. Google account access does not bypass JARVIS approval rules (email sending, deletion, calendar changes). Unknown scopes never generate tools automatically.

## Refresh and synchronization
States: UNCONFIGURED -> VALIDATING -> READY_FOR_AUTH -> AUTHORIZING -> VERIFYING -> SYNCING -> CONNECTED or PARTIAL; errors AUTH_FAILED, API_DISABLED, REAUTH_REQUIRED, REVOKED, OFFLINE, RATE_LIMITED. After token exchange store tokens encrypted, retrieve actual grant scope, probe Gmail profile and Calendar list only when authorized; optional Drive probe only with granted scope. Commit account_id, grant_revision, scope set, token reference, probe health, sync cursor and timestamps atomically. Publish `GoogleAuthorizationChanged(account_id, grant_revision, enabled_capabilities)` through transactional outbox; registry reloads tools without process restart and native clients receive live update. Invalidate outdated permission caches, scope-bound queued jobs and retrieval entries; validate permission revision at dispatch and immediately before side effects. Initial sync is bounded metadata/on-demand, not blanket mailbox or Drive import. Report connected only after real probe; partial consent/API disabled is visible per service. Subsequent sync uses provider-supported cursors, quotas, deduplication and recovery from invalid cursors. No access to ungranted services.

Refresh token use is single-flight per account with expiry skew; on invalid_grant mark reauth required, disable affected capabilities and prompt user. Google external apps in Testing can receive seven-day refresh tokens for non-basic scopes; verification or account policy may restrict access. Handle 401, 403, 429, network errors separately; backoff with jitter and no retry of ambiguous external writes without reconciliation. Disconnect locally disables tools immediately, cancels jobs, revokes token remotely where possible, deletes vault records and purges connector cache according to retention settings; offline revocation is pending and clearly shown. No credentials in logs, backups without encryption, telemetry or prompts.

## Contracts
`ImportGoogleClient(file_bytes) -> validation_summary, config_ref`; `BeginGoogleAuth(config_ref, capability_ids) -> auth_transaction`; `CompleteGoogleAuth(transaction, callback) -> grant_status`; `GetGoogleConnection() -> account_summary, capabilities, health, last_sync`; `DisconnectGoogle(account_id)`. Authenticated native device required; configuration mutations owner-only. Never return tokens in UI/API response. Audit import/auth/revoke events with opaque IDs and redacted errors.

References: https://developers.google.com/identity/protocols/oauth2/native-app ; https://developers.google.com/identity/protocols/oauth2 ; https://developers.google.com/workspace/gmail/api/auth/scopes ; https://developers.google.com/workspace/calendar/api/auth

### REQ-GOOG-101 — JSON import

**Requirement:** Both native clients support strict Desktop OAuth JSON import and secure vault storage with structural and live validation separated.

**Acceptance (AT-GOOG-101):** Import valid desktop test config; reject malformed/web/service-account/host-injection files; scan logs and storage for leaked secrets.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-GOOG-102 — OAuth sign-in

**Requirement:** Use system browser authorization code with PKCE S256, state, loopback and verified identity; handle consent and cancellation.

**Acceptance (AT-GOOG-102):** Complete real test-account OAuth on both platforms; reject state mismatch, replay, expired callback and denied consent.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-GOOG-103 — Dynamic capability refresh

**Requirement:** After successful authorization reconcile actual scopes, probe services and update registry/UI without restarting; expose partial grants.

**Acceptance (AT-GOOG-103):** Grant Gmail read but deny Calendar writes; only verified permitted tools appear; reconnect with changed scopes and verify revision changes.

**Target:** M06 · **Evidence status:** NOT_RUN

### REQ-GOOG-104 — Token lifecycle

**Requirement:** Secure refresh, revocation, reauth, bounded sync and least privilege; no raw token exposure.

**Acceptance (AT-GOOG-104):** Simulate expired/revoked token, disabled API and 429; verify no unauthorized tool dispatch and real disconnect/reconnect behavior.

**Target:** M06 · **Evidence status:** NOT_RUN
