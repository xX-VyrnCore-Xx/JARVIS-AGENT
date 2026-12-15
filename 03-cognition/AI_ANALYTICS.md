# AI Analytics and cost accounting

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Scope
Local-first accounting for every inference attempt, including agent delegation, retries, summarization and cancelled streaming. No prompt or completion content in analytics by default. [Gateway](INFERENCE_GATEWAY.md) emits usage; [cost policy](ZERO_COST_POLICY.md) is authoritative for dispatch.

## Domain and event contract
`UsageEvent{event_id, request_id, attempt_id, provider_id, model_id, model_revision, agent_id, task_id, conversation_id?, started_at, ended_at, outcome, input_uncached, output, cache_read, cache_write_5m, cache_write_1h, total_input, tokenizer_id, source, pricing_revision?, currency, actual_charge?, estimated_charge?, latency_ms}`. Counts are nullable nonnegative integers; source is PROVIDER_REPORTED, LOCAL_TOKENIZER, ESTIMATED or UNKNOWN. Preserve provider-specific raw usage metadata without message content; normalize disjoint categories to prevent double counting cached input. Unique attempt/event identity supports idempotent ingestion and final usage reconciliation; incomplete streams remain unknown or estimated, never zero by assumption. Aggregate per model/provider/agent/day/session; track requests, failures, retries, tokens/sec, latency and quota denials. Retain immutable corrections as revisions.

## Pricing catalog
`PriceRevision{id, provider, model_id, effective_from, observed_at, source_url, currency, input_per_million, output_per_million, cache_read_per_million, cache_write_5m_per_million, cache_write_1h_per_million, tier_rules, status}`. Source: https://platform.claude.com/docs/en/about-claude/pricing and https://platform.claude.com/docs/en/build-with-claude/prompt-caching (reviewed 2026-12-15). Import official rates with owner review, validate units, model ID, effective date and currency; retain historical revisions. Do not silently use outdated or missing prices; show unavailable. Account for applicable tier, context length, region, batch and additional tool charges when known; otherwise mark incomplete. No paid lookup required. No fixed pricing is asserted by this specification.

## Calculation
Use decimal arithmetic, USD as canonical currency, round only display. For normalized disjoint token counts `C = (I*pI + O*pO + R*pR + W5*pW5 + W60*pW60)/1_000_000 + known_extra_charges`. Distinguish provider billed actual (invoice or authoritative billing record), calculated charge (usage times applicable rate), and hypothetical Claude equivalent. For NIM/local calls, calculate comparison for each selected Claude model using observed total input and output tokens at its uncached rates; this is a token-volume proxy, not identical Claude tokenizer usage or quality. Optional local tokenizer estimates must be labeled; never call paid API to estimate without approval. Compare cached scenario only when assumptions explicitly selected; do not map other providers' caching semantics automatically. Example synthetic tariff $3 input/$15 output: 100,000 input + 20,000 output yields $0.60 equivalent; this is a test fixture, not current price. Confirmed no-fee inference records zero provider charge, but electricity/hardware are excluded. Savings estimate is hypothetical difference, not money earned; unknown costs propagate.

## Analytics UI and API
`ListUsage(filter, cursor)`, `GetUsageSummary(range, group_by)`, `CompareClaudeEquivalent(range, price_revision_ids)`, `ExportUsageCSV(filter)`, `GetBudgetState`, `UpdatePriceCatalog` (owner only). Show actual/billed, calculated, hypothetical in distinct cards; input/output stacked trends, per-model tables, date filter, request drilldown, source coverage, quota usage and budget alerts. All charts use real events or explicit empty state. CSV excludes prompts and secrets. Show pricing snapshot date, assumptions and unknown counts. Use local database and no paid telemetry service.

## Tests
Test synthetic exact arithmetic, cached token normalization, missing usage, cancelled streams, retries, decimal precision, historical pricing changes, provider billing reconciliation, unknown tariffs, and duplicate delivery. Verify exports contain no secret or prompt content.

## Normative requirements

### REQ-ANA-001 — Usage ledger

**Requirement:** Capture usage per inference attempt with provenance and nullable counts.

**Acceptance (AT-ANA-001):** Replay duplicate events and cancel a stream; counts are not duplicated and unknown usage is visible.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-ANA-002 — Cost separation

**Requirement:** Separate billed, calculated and hypothetical Claude equivalent costs using immutable pricing revisions.

**Acceptance (AT-ANA-002):** Synthetic fixture yields $0.60; change tariff and retain historical result; missing rate yields unknown.

**Target:** M02 · **Evidence status:** NOT_RUN

### REQ-ANA-003 — Analytics experience

**Requirement:** Provide local analytics views and CSV with model, provider, token categories and comparison filters.

**Acceptance (AT-ANA-003):** Both clients show matching real aggregates and export redacted rows; no fabricated telemetry.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-ANA-004 — Accounting coverage

**Requirement:** Record agent, background and retry inference attempts with correlation and outcome.

**Acceptance (AT-ANA-004):** Execute a multi-agent test with retry and verify every attempt is accounted for once.

**Target:** M08 · **Evidence status:** NOT_RUN
