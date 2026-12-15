# Zero mandatory service cost policy

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Policy
Default profile FREE_ONLY. No subscriptions, paid APIs, automatic billing activation, paid trials that convert to billing, or mandatory paid speech, search, map, storage, analytics or connector services. Local software and verified no-fee endpoints are preferred. Hardware, electricity, connectivity and existing account costs are not guaranteed zero. Free quotas and terms can change; NVIDIA NIM availability and free access are not guaranteed. Verify exact endpoint/account terms before enabling. If unavailable, queue, degrade or use local deterministic/simple inference; never automatically spend money. Google APIs use authorized no-fee quotas only, disable chargeable services. No quota evasion. Local model and voice licenses must be reviewed independently of runtime license.

## Sole exception: optional Anthropic Claude
`CostPolicy{mode, allowed_paid_provider, monthly_limit_usd, per_request_limit_usd, revision}`. Default monthly and per-request budgets zero; Claude disabled even when key exists. Owner explicitly enables `CLAUDE_OPT_IN`, sets positive budgets and selects model. Store API key in vault, not prompts. Before every paid attempt atomically reserve conservative worst-case input/output/cache/tool cost at validated current rates; reject unknown rates, missing output cap, or insufficient budget. Count concurrent reservations and retries. Reconcile reservation against actual usage; hold uncertain charges until reconciled, stop dispatch on accounting failure. Local budget is a protective bound, not a provider billing guarantee; provider-side caps where available and independent invoice review. No automatic fallback from NIM to Claude. Owner revocation blocks new paid requests; cancellation cannot undo already accrued charges. `FREE_ONLY` still permits hypothetical analytics. No other paid provider permitted.

## Operational contract
`EvaluateDispatch(provider, model, cost_policy_revision, quota_state, maximum_cost)` returns ALLOW_FREE, ALLOW_RESERVED, DENY_COST, DENY_UNKNOWN_PRICE, DENY_QUOTA. Enforce at gateway and connector egress, not only UI. All endpoints registered with terms source, reviewed date, fee status, quota and expiry; unknown means deny. Fail closed if policy store unavailable. User-visible degradation identifies unavailable provider rather than fabricating a result.

## Speech and integrations
Local whisper.cpp, openWakeWord, Kokoro/Piper candidates and installed OS voices; no paid TTS/STT provider. Verify voice/model licenses and actual availability. Web, weather and maps require verified no-fee providers or local datasets; disable unavailable capabilities. GitHub and Google remain subject to account authorization and quota.

## Normative requirements

### REQ-CST-001 — Free-only default

**Requirement:** Block all unverified or paid dispatch except explicitly authorized Claude.

**Acceptance (AT-CST-001):** Attempt paid TTS, unknown fee endpoint and paid fallback; all denied before network dispatch.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-CST-002 — Claude opt-in

**Requirement:** Require explicit owner opt-in and atomic budget reservation before each paid Claude attempt.

**Acceptance (AT-CST-002):** Parallel requests exceeding budget are denied; key import alone enables no paid call.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-CST-003 — Quota degradation

**Requirement:** Degrade without billing or quota evasion when free capacity is unavailable.

**Acceptance (AT-CST-003):** Simulate NIM quota exhaustion and verify local fallback or clear unavailable state, no paid requests.

**Target:** M02 · **Evidence status:** NOT_RUN
