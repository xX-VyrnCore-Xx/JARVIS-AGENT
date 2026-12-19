# Implementation status (handover registry)

Single place for another agent to resume work. Update in the same commit as any change it describes.
Last updated: 2026-12-18 · Baseline spec: 0.3.0 · Host used: macOS 27.2.1 arm64 (Xcode 27.3).

## Current milestone

**M00 Foundation — CLOSED WITH WAIVERS (ADR-027, owner instruction 2026-12-15).** M01 Core Runtime is IN PROGRESS.
Waived/unmet M00 items stay tracked below and must be closed when their prerequisites exist.

## M01 Core Runtime — slice 1 (branch `m01/core-runtime-slice1`)

Implemented and verified on macOS arm64 against a real throwaway PostgreSQL 17.12 cluster (no mocks):
* `jarvis-domain::runtime` — 8-phase lifecycle with orthogonal connectivity/workload; invalid transitions rejected (REQ-RUN-001 **PASS**; transition table is PROPOSED, CONFLICTS C-009).
* `jarvis-store` — migration runner with checksum tamper detection; `core.command_ledger` with `unique(principal_id, command_id)`; `unique(aggregate_id, sequence)`; transactional outbox row per event; `Store::execute` gives exactly-once application, recorded replay, `command.id_reuse` conflict, recorded `command.stale_revision` CONFLICT, and no side effects for invalid envelopes; plaintext-TCP connections refused. 10 integration tests incl. 16-way concurrent duplicate and 20-way concurrent distinct commands.
* Contract change: `CommandEnvelope.aggregate_id` = 9 (CONFLICTS C-008).
Evidence for AT-CORE-001 (replay + stale revision) exists at store level, but REQ-CORE-001 stays NOT_RUN: authentication, authorization, event publication and the gRPC surface are not implemented.

Still NOT implemented in M01: daemon process and gRPC/Axum servers, IAM/pairing/default-deny policy engine, audit hash chain, outbox delivery/inbox, event streams with cursors, DB roles/schema ownership, encryption/vault, startup recovery/leases, health endpoint, OpenTelemetry, kill-switch controls, backups. These gate M01.

## M01 slice 2 (on `main`)

Implemented and verified on macOS arm64 against real PostgreSQL 17.12 and real gRPC over a Unix socket (no mocks):
* `jarvis-domain::policy` — deterministic default-deny evaluation (no rule = deny, explicit deny overrides allow, revoked/unknown principal denied first).
* `jarvis-store::security` + migration `0002_security` — `security.principal`, `security.rule` (exact-match actions, no wildcards), policy revision counter; `authorize()` errors are mapped to denial by callers (fail closed).
* `jarvis-core` daemon — gRPC on a Unix socket only (no TCP listener), socket mode 0600, peer-uid authentication (`UNAUTHENTICATED` for foreign uid), second instance on the same socket refused, `HealthService` (Live/Ready with real DB ping; ready=false when DB down while Live still answers), `CoreService.Execute` (phase gate -> envelope validation -> default-deny authorization -> exactly-once execution), graceful SIGINT/SIGTERM shutdown (SHUTTING_DOWN -> STOPPED, socket removed). 8 end-to-end tests.
* `jarvis-testkit` — shared throwaway PostgreSQL cluster for tests only.
* Contract: `core.proto` (`CoreService.Execute`); buf lint exemption for the shared envelope as RPC type is recorded in `contracts/buf.yaml`.

Status impact: REQ-SEC-001 and REQ-CORE-001 stay NOT_RUN. Missing: paired-device authentication (peer uid is a local-owner placeholder, not IAM pairing), audit hash chain (denials are only logged), policy changes are not yet commands/audited, no TLS/remote transport, recovery/leases, outbox delivery, event streams, DB roles, vault, observability export.

## M01 slice 3 (on `main`)

Verified on macOS arm64 with real PostgreSQL 17.12 (no mocks):
* `security.audit_log` hash chain (SHA-256 over seq, time, length-prefixed fields, previous hash); append-only triggers (UPDATE/DELETE/TRUNCATE rejected); head row lock serializes 25 concurrent appenders into a valid chain.
* Anchored verification: `audit_anchor(key)` yields an HMAC-signed (seq, hash) to be stored OUTSIDE the database; `verify_audit` detects modified records, gaps, and a truncated tail whose head was rewritten (only the anchor catches that), and rejects a forged anchor.
* Policy changes (principal registered/revoked, rule added) are audited in the same transaction as the change. Every `Execute` authorization decision (allow and deny) is audited before taking effect; if auditing fails the request is denied (`audit.unavailable`). Records hold identifiers only, never payloads; fields are clipped and control characters stripped.
* One-time pairing codes (store level): 244-bit random code, only its SHA-256 stored, single use, expiry, unknown/used/expired are indistinguishable (`pairing.invalid`), rejections audited, pairing grants no rules (still default-deny).

Not done: custody of the anchoring secret and scheduled anchoring (callers pass it in; nothing manages it yet), pairing over gRPC and mutual device authentication/passkeys (REQ-IAM-001 stays NOT_RUN), short-lived principal grants with rotation, ABAC and capability scopes, audit of sensitive reads and external calls (none exist yet), redaction beyond identifiers, audit export. REQ-SEC-003 stays NOT_RUN until anchoring is operated, not just verifiable.

## M01 slice 4 (on `main`)

Verified on macOS arm64 with real PostgreSQL 17.12 (no mocks):
* Outbox delivery, at-least-once: `claim_outbox` (FOR UPDATE SKIP LOCKED, claim lease, attempt counter), `ack_outbox`, redelivery after an expired claim, and a durable per-consumer `core.inbox` (`consume_once`) so duplicate delivery does not repeat a local mutation. 6 concurrent claimers never share a live claim. No exactly-once claim for remote effects.
* Exclusive Core lease with fencing epoch (`acquire/renew/release_core_lease`): second Core on the same database is refused (`runtime.lease_held`) until the first releases or the lease expires; the daemon takes the lease in `start()`, renews every 10 s, drops to SAFE_MODE if renewal fails, and releases on graceful shutdown.
* Startup `recover()` reports undelivered outbox items and expired claims; nothing is dropped.
* AT-RUN-003 crash injection at the database level: PostgreSQL is killed with an immediate shutdown while 600 commands are in flight (about 110-130 acknowledged); after crash recovery every acknowledged command has its event and outbox row, no event lacks an outbox row, sequences are gapless and aggregate revisions equal their event logs. Run 3 times; passes.

Not done: no outbox dispatcher or consumers run inside the daemon yet (there is nothing to deliver to), task leases and reconciliation of unknown external effects (no tasks or external effects exist), crash injection of the Core process itself (only the database was crashed) and at other transaction boundaries, event streams with cursors (REQ-COM-004), lease takeover while the old holder is still alive but partitioned is fenced by epoch only at the lease row, not yet on writes. REQ-RUN-003 and REQ-COM-003 stay NOT_RUN.

## M01 slice 5 (on `main`)

Verified on macOS arm64 with real PostgreSQL 17.12 and real gRPC over a Unix socket (no mocks):
* Global event cursor: `core.event.global_seq`, assigned under a locked counter row, so cursor order is commit order and gapless (rollbacks and stale-revision rejections consume none).
* `EventService.Subscribe` (new, CONFLICTS C-011): peer-uid authenticated, default-deny `events.subscribe` action, decisions audited, fail closed. Replays after a cursor, tails live commits, resumes exactly after a given cursor (no loss, no duplicate).
* Bounded buffers and backpressure: per-subscriber channel of 64 messages and pages of 100; the producer parks when the reader is slow, so writers are never blocked (400 x 4 KiB events written while a subscriber read nothing, then drained in order). Cancellation ends the producer; graceful shutdown is not blocked by open streams.
* Resync: cursor below the retention floor or beyond the head, and any gap detected in the log (simulated deletion), yield one `Resync{floor, head}` message and end the stream instead of skipping.

Not done: the retention floor is a pointer only (the log is never truncated; there is no snapshot service yet, so `Resync` has nothing to fetch), subscriber memory is bounded by construction but not measured, no per-principal stream limit or rate limit, no classification-based filtering of events, no reconnect from the client libraries. REQ-COM-004 stays NOT_RUN.

## M01 slice 6 (on `main`)

Verified on macOS arm64 with real PostgreSQL 17.12 and real gRPC (no mocks):
* DB roles (migration 0006): NOLOGIN `jarvis_worker` (read events only), `jarvis_core_writer` (writes core.*, reads policy, no delete), `jarvis_security_writer` (policy/pairing, append-only audit, no core access). A test probes each role under `SET ROLE` and checks the denials (AT-DAT-001 database part; AT-SEC-002 database part).
* `ControlService` (new, additive): SUSPEND/RESUME, SAFE_MODE/EXIT_SAFE_MODE, ISOLATE/RESTORE_NETWORK (connectivity; `egress_allowed()` gate for future effects), REVOKE_PRINCIPAL, EMERGENCY_STOP. Authenticated by peer uid only and independent of the policy store: suspend and emergency stop were exercised with PostgreSQL stopped. Suspended/safe-mode Cores create no events and end open streams; invalid transitions return FAILED_PRECONDITION; every control is audited best-effort (a failed audit is counted, never blocks the control).
* Metrics: in-process monotonic counters (`commands.applied/denied/rejected/unavailable/unauthenticated`, `controls.*`) via `ControlService.Metrics`; structured command log lines carry correlation id, command type and outcome only.

Honest gaps: the daemon itself still connects as the schema owner, so the roles are enforced for future per-service connections and tests but not yet by the running Core; no migration of table ownership; no real network egress exists, so ISOLATE/RESTORE only change a flag; no worker quarantine, connector isolation or evidence preservation (REQ-INC-002 partial), no alert intake or incident queue (REQ-INC-001), no OpenTelemetry/exporters or log redaction framework (observability partial), controls are not yet reachable from a remote paired device. REQ-DAT-001, REQ-SEC-004 and REQ-INC-* stay NOT_RUN.

## M01 slice 7 — exit evidence (on `main`)

* Real-binary restart test: the `jarvis-core` binary is started against a real cluster, a command is applied, the Core is SIGKILLed, restarted (it waits out the dead instance's lease, removes the stale socket, recovers), replay returns the recorded outcome, a stale revision is a CONFLICT over gRPC, unknown/ungranted/revoked principals stay denied, the audit chain verifies, and SIGTERM exits 0 releasing the lease. `--lease-ttl-secs` added.
* `scripts/test_policies.sh` (in `just arch`): architecture and contract gates are shown to REJECT broken copies and accept the pristine/additive ones.
* Register: PASS for REQ-SEC-001, REQ-COM-001, REQ-COM-002, REQ-CORE-001, REQ-ARC-001, REQ-ARC-004 (plus REQ-RUN-001 earlier) = 7 of 54 M01 requirements. 47 stay NOT_RUN.
* **M01 is NOT closed.** The roadmap exit evidence exists, but the milestone gate is unmet (CONFLICTS C-012, owner decision: waiver ADR-028 or more slices). Next slices if continuing: crypto/vault and encrypted backup (PRV, DAT-005), remote pairing + short-lived tokens (IAM/CTX), task/run model with kill and reconciliation (CORE-003/004, RUN-004, ARC-005), OpenTelemetry + redaction (OBS), snapshot service for Resync, Core connecting under least-privilege roles.

## M01 slice 8 — encryption at rest (on `main`)

* New crate `jarvis-crypto`: XChaCha20-Poly1305 (RustCrypto) with random 192-bit nonces, HKDF-SHA256 per-purpose key separation, versioned envelope `version|key_id|nonce|ciphertext|tag` whose header, purpose and row context (event id, aggregate id, sequence) are authenticated; keyring with rotation and retirement, stored 0600 and refused otherwise; authentication failures are indistinguishable.
* Event payloads are sealed in `Store::execute` and opened in stream and outbox reads. The daemon now REQUIRES `--key-file` (create with `jarvis-core init-keys <path>`); `Store::connect` without a cipher stays plaintext for tests and tooling only.
* Evidence: byte-flip exhaustive test, swapped-row and wrong-key rejection, rotation with old data readable, real-binary canary test over logs, PostgreSQL log, column and full pg_dump.
* REQ-PRV-001 PASS (8 of 54 M01 requirements PASS).

Not done: bootstrap key in Keychain/DPAPI (the 0600 key file sits next to the data it protects unless the owner places it elsewhere), automatic re-wrap job and key-rotation command, encryption of other columns (event_type, ids, ledger, audit are plaintext metadata), encrypted backups and restore (REQ-PRV-004), scoped connector secret handles, egress classification (PRV-003), export/delete/retention controls (PRV-005), vault. REQ-PRV-002..005 stay NOT_RUN.

## M01 slice 12 — WorkerService and reference worker (on `main`)

* `WorkerService` (ClaimTask, Heartbeat, BeginEffect, ConfirmEffect, ReportAttempt) is served on its own 0600 Unix socket (`--worker-socket`) and exposes nothing else: no Control, no Execute. Calls need the `worker.execute` grant (claims are audited); revoked or ungranted principals are denied; lease length is bounded to 1..=300 s; new effects are refused while the Core is suspended or isolated.
* New crate `jarvis-worker` (reference worker, built-in kind `fs.append_line` whose stall parameters are documented fault-injection hooks). Migration 0009 adds `execution.task.params`.
* Verified with real processes: SIGKILL before the effect leaves it absent and the retry performs it once; SIGKILL after the effect (before confirmation) never repeats it. The Core stays READY and reconciles by itself within its lease tick.
* REQ-ARC-005 PASS. REQ-SEC-002 stays NOT_RUN (same-uid worker, Core connects as schema owner).

## M01 slice 13 — capabilities and approvals (on `main`)

* `jarvis_domain::Scope` (pure): exact actions + segment-aware resource prefix, `intersect` for delegation. Migration 0010 adds `security.capability` and `security.approval`.
* Capabilities only narrow RBAC: allow requires rule-allow (deny overrides) AND a valid chain AND scope AND origin. Delegation grants the intersection with the parent, an expiry no later than the parent's, inherits origin restrictions, and chains are re-validated on every use so revocation cascades.
* Approvals bind action, target, parameter digest, principal, policy revision, expiry and a secret nonce (hash stored); one generic rejection code; consumed atomically in the transaction that re-evaluates policy. A pool-exhaustion deadlock found by the concurrency test was fixed by evaluating policy on the same connection.
* REQ-IAM-003 and REQ-IAM-004 PASS (17 of 54 M01 requirements PASS).

## M01 slice 14 — observability, alerts and incidents (on `main`)

* Migration 0011. Every run has a `trace_id`; the store records ordered `execution.trace_event`s from `core` and `worker:<id>` (run created, task claimed, effect intent/confirmed, attempt result, lease expired, run cancelled). The trace id reaches workers in `ClaimTaskResponse`. `export_trace` writes JSON lines; telemetry never contains parameters, payloads or raw keys.
* `ControlService.Metrics` adds real gauges (`queue.*`, `alerts.open`, `incidents.open`); a missing sample is `known=false`, never zero; if storage is down all gauges are unknown.
* `raise_alert` deduplicates by key under an advisory lock, with cooldown/renotify; a critical alert opens an incident in a queue with a timeline, deterministically and without any model. `Daemon::contain_incident` suspends dispatch, isolates egress and revokes named principals; `close_incident` needs root cause, residual risk, remediation evidence and an active owner-device sign-off.
* REQ-OBS-001..004, REQ-INC-001/002/004 PASS (24 of 54 M01 requirements PASS). REQ-INC-003 stays NOT_RUN (no artifact verification drill).

## M01 slice 15 — backups, restore drill, tombstones (on `main`)

* `jarvis-crypto::{seal_stream, open_stream}`: chunked XChaCha20-Poly1305 with per-chunk index/final context (reorder, drop, duplicate, append and truncation are detected).
* `jarvis_core::backup`: `pg_dump` piped through the stream cipher into a 0600 file with a sealed tombstone sidecar; restore creates a NEW database, loads through `psql --single-transaction`, then checks migration checksums, re-applies tombstones and verifies the audit chain; any failure drops the new database. CLI: `jarvis-core backup|restore`.
* Migration 0012 `core.tombstone`; `Store::delete_run` (finished runs only), `tombstones`, `apply_tombstones`, `export_principal_data`.
* REQ-PRV-004 and REQ-DAT-005 PASS (26 of 54 M01 requirements PASS). REQ-ARC-003 stays NOT_RUN (goals/memory do not exist yet), REQ-PRV-005 stays NOT_RUN.

## M01 slice 16 — egress, registry, ports, identity (on `main`)

* `jarvis-domain`: `egress` (DataClass, pure `decide`, secret scan/redaction), `ports` (Inference/Memory/Authorizer/Tool/EventPublisher + Clock), `identity` (deterministic block + honesty clause).
* Migration 0013: `integration.connector` (host:port, purposes, max class, retention notice + digest, enable only with matching digest by an owner), `core.identity`.
* `jarvis_core::egress::Gateway`: decision audited before send, payload never audited, redirects never followed, non-loopback needs TLS (arrives with M02 provider).
* `scripts/check_threat_model.py` + `docs/security/THREAT_MODEL_DELTAS.md` wired into `just arch`.
* REQ-CORE-003, CTX-003, PRV-003, PRV-005, VIS-001, SEC-005 PASS.

## M02 slices 17-18 — inference gateway (on `main`)

* `jarvis-domain::inference`: model registry (versioned), pure router (privacy/capability/cost filters before ranking, reason codes), `evaluate_dispatch`, nano-USD price arithmetic, backoff, effective cap < 40.
* Migration 0014: `inference.attempt/limit_state/price_revision (immutable)/budget/reservation/usage`; `Store::acquire_slot` (advisory-locked rolling window), 429 cooldown, atomic reservations, usage ledger, Claude-equivalent cost.
* `jarvis-core`: minimal HTTP/1.1+SSE client (TLS via rustls + Mozilla roots for non-loopback), `Gateway::approve_messages`, `InferenceGateway` (route, egress approval, slot, reservation, stream, ledger), `Outcome::{Complete, Incomplete}`.
* PASS: INF-002, INF-004, INF-005, ROUTE-001..004, CST-001..003, ANA-001, ANA-002, ANA-004, RUN-002, VIS-005. Open: INF-001 (needs a NIM key and a local model: BLOCKED), INF-003 (priority queue / starvation prevention not built).

## M02 slices 19-20 — cognition and evaluation (on `main`)

* `jarvis-domain`: `queue` (aging priority queue), `context` (fenced untrusted content), `intent` (it/en rule classifier + execution decision), `style` (humor/adaptation limits, truthful status reports).
* `jarvis-core`: `PriorityGate` (bounded concurrency) in the inference gateway; `cognition::ToolGate` (only door from model output to a queued task).
* Migration 0015: `cognition.reflection/improvement` (approval needs owner + regression test), `core.identity.adaptation`; owner reset/adaptation controls.
* New crate `jarvis-eval` + `eval/` datasets and manifest; `just eval` is part of `just ci` and writes `docs/evidence/eval-report.json`.
* PASS: INF-003, COG-001..004, IDN-001, IDN-003, IDN-004, EVAL-001, EVAL-003, EVAL-004. Still open in M02: INF-001 (BLOCKED: no NIM key, no local model), IDN-002 (feedback adaptation), EVAL-002 (live metrics).

## M03 slice 21 — conversation ledger (migration 0016)

`ConversationService` (Create / Ask / List) over the same Unix-socket and mTLS listeners, default-deny policy per action (`conversation.create|ask|read`), idempotent by `client_turn_id`, gapless `seq`, content sealed with the data key, reply stored only when final (an unfinished stream becomes an explicit `unavailable` turn). Deterministic answers (clock) and the capability-unavailable report need no model; other chat goes through the inference gateway when one is attached (`Daemon::set_inference`), otherwise an honest "unavailable". Promoted: REQ-CNV-002. Core halves of CNV-001, PROD-001 and UX-004 are tested but stay `NOT_RUN` until a native client exercises them.

## M04 slice 25 — typed file tools
- Domain `tool` module: manifests, validation, workspace confinement, line diff, redaction, caps (6 unit tests).
- Migration 0017 `core.tool_run` + `core.tool_run_event`: durable run with revision CAS and one event per transition; no arguments or contents stored.
- `ToolService` (Propose / Approve / Execute / Cancel / ListRuns) with `--workspace-root`; owner-only approval over the local socket; startup reconciliation of runs left RUNNING.
- REQ-TOOL-001 PASS. The other M04 requirements stay NOT_RUN; the remaining gaps are named in the evidence table.

## M04 slice 26 — plans, reasoning, risk
- `jarvis-domain::plan`: validated DAG, deterministic order, per-node consent digest bound to plan id and revision, replan that keeps completed work.
- `jarvis-domain::reason`: fixed-rule arithmetic (wired into chat, no model), claims with contradiction flags, action verification, bounded loops.
- `tool::assess`: deterministic risk that a model label cannot lower.
- PASS: REQ-PLAN-001, REQ-RSN-001, REQ-EXS-001. Others of the three groups stay NOT_RUN with the gaps named in the evidence table.

## M04 slice 27 — chat to tools
- Core: `Daemon::propose_tool` / `run_tool` shared by ToolService and chat; `file_request` parser; reads run under policy and answer in chat, writes are proposals with a diff; turns carry `run_id` (migration 0018). Dev Core uses `~/.jarvis/workspace`.
- App: chat shows an Approva/Rifiuta card while the Core reports WAITING_APPROVAL, then the verified outcome.
- REQ-INTENT-002 PASS. Not verified on screen; no delete tool yet (delete requests still report unavailable).

## M04 slice 28 — stop, approval invalidation, intents
- Emergency stop marks in-flight tool runs UNKNOWN_EFFECT (bounded), reports the count in `ControlResponse.unknown_effects`, and the next start settles them by observation.
- Policy-revision change invalidates an issued approval (test added).
- `jarvis-domain::parse`: multi-intent parsing with spans, entities, missing fields, manifest-derived risk hints, `next_step`.
- PASS: REQ-EXS-003, REQ-EXS-004, REQ-INTENT-001.

## M05 slice 29 — durable memory
- `MemoryService` (Remember, Search, List, Correct, Forget, Export) over `core.memory` (migration 0019): sealed content, mandatory provenance and scope, no secrets, per-principal policy, filters before ranking, lexical ranking, tombstones.
- PASS: REQ-MEM-001..004, REQ-LIFE-001, REQ-RET-002. Not done: embeddings, consolidation, restore drill, user profile, chat integration, app view.

## M05 slice 30 — memory in chat and app
- Chat: "Ricorda che …" / "Cosa ricordi di …" (IT/EN) and relevant memories (≤ internal, ≤3, ≤300 tokens) added to model prompts. Dev owner principal now also holds memory and file-tool rights.
- App: Memoria view (list, lexical search, delete with confirmation, provenance and classification shown). Not seen on screen.
- No requirement promoted; live NIM test passed once.

## M06 slice 31 — connectors (Google OAuth)
- `ConnectorService` (ImportClient, BeginAuth, Status, Refresh, CheckCall, Disconnect), manifest-driven gate, PKCE S256 + state loopback flow, sealed client/tokens (migration 0020), seven lifecycle states, sync ledger. Connectors view in the app.
- PASS: REQ-INTG-001, REQ-INTG-002, REQ-GOOG-104, REQ-CONN-002 (scripted provider). BLOCKED on the owner: Google Cloud project, consent screen, Desktop client, test account.

## M07 slice 32 — interruption boundary and presence logic
- Core: `ConversationService.MarkDelivered`, `core.turn_delivery` (migration 0021), model context cuts interrupted replies at the heard boundary. ClientKit: full presence state set, `PlaybackGate` (muted/stale audio never speaks), `FramePacer` tiers. Status bar labels the new states.
- PASS: REQ-PRE-001, REQ-PRE-003 (fixture level). Voice, STT, TTS, wake word and the rest of M07 stay NOT_RUN: no audio pipeline or approved models in this build.

## M07 slice 33 — local text to speech
- `LocalSpeech`/`SpeechPlayer` (system voices, offline), "Voce" toggle in the dock (off by default), replies are read only when final, any new message, mic toggle or Interrompi stops the audio and reports the heard characters to the Core. Presence shows speaking only while audio really plays. Not heard or timed by anyone: REQ-VOC-003 stays NOT_RUN.

## NOT_RUN review — pass 1
- Re-checked every NOT_RUN requirement of M01-M05 against the existing tests. Promoted REQ-EXE-002, REQ-EXE-003 and REQ-LIFE-003 (new `tests/retention.rs`); the rest keep their named gaps in the evidence table.

## NOT_RUN review — pass 2 (M03, M06, M07)
- All 49 NOT_RUN requirements re-read against their text and acceptance; none promoted. The remaining gaps are classified in the evidence file by blocker: Windows, owner prerequisites for Google, audio hardware and models, screen review, components not built, and text wider than the tests.

## M04 slice 34 — retry backoff and deadlines
- `jarvis_domain::retry` (capped, jittered backoff; deadline-aware decision), migration 0022 (`retry_at`, `deadline_at`), claim honours both. PASS: REQ-EXE-005.

## M04 slice 35 — capability tokens
- `tool_cap` (HMAC, 15 s, single use, bound to run/tool/target/args). `perform` needs a `Grant` that only token verification creates. PASS: REQ-TOOL-002.

## M08 slice 36 — governed agents
- Agent registry with owner-approved manifest digests, run tree with permission intersection, depth/fan-out bounds, shared atomic budget, deterministic governance, resource claims, typed results, lineage and restart recovery. Store and domain only: no gRPC, executor or UI yet.

## M09 slice 37 — goals and autonomy
- Goals with verified-evidence progress, owner-only budget/scope/levels, triggers with dedup, dispatch gate and kill switch (`suspend_autonomy` cancels live autonomous runs). Store and domain only. REQ-AUT-004 is closed in a follow-up commit (in-flight effect recorded as unknown, leases made stale).

## M09 slice 37b — kill switch
- REQ-AUT-004 closed: see evidence.

## M10 slice 38 — knowledge graph and capabilities
- Temporal graph with provenance, contradiction handling and scoped bounded expansion; versioned capabilities with scan, tests, baseline comparison, dependencies, rollback and owner approval. Store and domain only; no executor, no UI, no vector retrieval.

## Review pass 3
- REQ-DAT-002 and REQ-ARC-003 promoted (integrity constraints test; migration drill with goals, trigger dedup and memory).

## M11 slice 39 — extensions, migration, scheduler
- Extension registry with staged, owner-granted, quarantinable and rollback-able versions; migration seal; scheduler inside the Core tick. Open: EXT-003 (no out-of-process runner), DEP-001 (no completed scheduled task), DEP-003, DEP-005 (targets not approved, no representative dataset).

## M04/M05 slice 40 — checkpoints, output hash, user profile (migration 0027)

Tasks store a checkpoint reference and output hash under the fenced lease and can declare an expected output hash: success with another hash becomes a failure. A resolved user profile (explicit beats inferred, sensitive needs owner statement, per-principal personalization switch), memory import preserving ids and history, and an `Unavailable` result when the store is down. Promoted: REQ-EXE-004, REQ-EXE-006, REQ-RET-004, REQ-USR-001..003, REQ-LIFE-004, REQ-LIFE-005. Still NOT_RUN: EXE-001 (no WAITING_APPROVAL/VERIFYING task states), RET-001/003 (no embedding model), LIFE-002, USR-004, TOOL-003, PLAN/RSN items without a Core path.

## Release 0.3.0 — installable macOS app

`JARVIS-0.3.0-macos-arm64.dmg` (drag-to-Applications window with background and volume icon), generated app icon, first-run setup assistant (database and keys, microphone, optional NVIDIA NIM key), the Core and a relocated PostgreSQL 17 inside the bundle, engine stop on quit. Ad-hoc signed, not notarized. Promoted: REQ-THR-001, REQ-THR-002. See `docs/release/INSTALL_macOS.md` and `docs/security/RELEASE_RISK_REGISTER_0.3.0.md`.

## Release v0.3.0 published

Tag `v0.3.0` and a GitHub release with the DMG, its checksum, signed `SHA256SUMS`, source archive and SBOMs; downloaded back and verified. The release script now strips volatile SBOM fields so source archive and SBOMs rebuild identically.

## Slice 41 — scheduled tasks and remaining verifiable NOT_RUN (migration 0028)

Triggers can carry the task their run starts with (owner-set, atomic with the dedup key), so a scheduled task now completes in a real worker with no client connected. Added a prompt-injection suite through the real chat tool path, memory conflict detection, and an artifact secret scan in the DMG verification. Promoted: REQ-DEP-001, REQ-TOOL-005, REQ-EXS-002, REQ-INTENT-004, REQ-EXS-005, REQ-LIFE-002, REQ-TEST-002, REQ-TEST-003.

## Release v0.3.1 — one file

The release now contains only `JARVIS-0.3.1-macos-arm64.dmg`; the Core, PostgreSQL, SBOM, notices and the signing public key are inside the app. Supersedes v0.3.0, which was removed. Includes slices 40–41.

## Release v0.3.2 — microphone crash fix

Enabling the microphone crashed the app: the audio-thread tap inherited main-actor isolation. Fixed and covered by `--mic-selftest` (part of `verify_dmg.sh`).

## Release v0.3.3 — Settings window

The gear opens a Settings window wired to the Core and the local engine. Control calls verified by the engine self-test; UI interaction not verified here.

## Compatibility matrix (REQ-TEC-003)

The toolchain probe now records SDK, GPU backend and provider compatibility next to tool versions. Single-host: minimums remain unestablished.

## Release v0.3.4 — local model downloads

Settings → Modelli locali lets the owner download Whisper models manually, with pinned size and SHA-256. Offline self-test passes; no live download was run and recognition is not wired yet.

## Style gate (REQ-DEV-002)

`just ci` now also lints Swift formatting (strict) and runs .NET analyzers and the format check, with .NET SDK pinned in `global.json`.

## Release v0.3.5 — portable across Macs

One password-sealed backup file moves data and keys to a new Mac; restore is offered on a fresh install. A clean-clone build exposed and fixed a CI ordering bug and a restore-lease bug. `docs/release/NEW_MAC.md` (also inside the app) describes install, data move, rebuild and key handling.

## M01 slice 10 — tasks, runs, kill and reconciliation (on `main`)

* Migration 0008 (`execution.run/task/attempt/effect`) and `jarvis-store::runs`: tasks are claimed with an expiring lease and a global fencing token; every worker mutation re-checks token, lease expiry and run state, so a stale or cancelled worker is refused (`lease.stale`, `run.cancelled`). Claims skip runs of revoked principals.
* Effects are journaled as INTENT before they happen. An attempt that ends, expires, is cancelled or dies with an effect in flight turns it into UNKNOWN and the task into UNKNOWN_EFFECT; nothing is dispatched or re-sent until `resolve_effect` records what observation showed (CONFIRMED → skipped later, ABSENT → may retry). Success needs every effect confirmed; permanent failures do not retry; transient ones stop at `max_attempts`.
* Daemon: `claim_task` only dispatches while the Core is READY (suspend, emergency stop, safe mode, shutdown stop dispatch); `cancel_run`; at start and on every lease-renewal tick expired leases are reconciled, at start and graceful shutdown all leases are revoked. Verified with a real SIGKILL of the binary with an effect in flight.
* A real bug was caught by the tests and fixed: a self-referencing subquery in reconciliation marked unrelated tasks UNKNOWN_EFFECT.
* REQ-CORE-004, REQ-RUN-004, REQ-IAM-002 PASS (14 of 54 M01 requirements PASS).

Not done: no worker protocol/RPC (workers use the store API directly; `ClaimTask/Heartbeat/ReportAttempt/CancelTask` are not in the proto), no worker process was killed (ARC-005 stays NOT_RUN), no checkpoints/output hashes/backoff timers (EXE-004/005/006, M04), RETRY_WAIT has no delay, cancel/unknown effects emit no outbox events or stream notifications, Core still connects as schema owner rather than the `jarvis_core_writer` role.

## M01 slice 9 — remote pairing (on `main`)

* Opt-in remote listener (`--remote-listen ip:port --identity-dir dir`; `jarvis-core init-identity <dir>` prints the Core fingerprint to give the device out of band): TCP + TLS 1.3 only, ALPN h2, mutual authentication by pinned SHA-256 certificate fingerprints (device pins the Core; Core binds the device). Wildcard addresses refused, handshakes bounded (64) with a 5 s deadline. Only CoreService, EventService and PairingService are mounted remotely; Control and Health stay on the Unix socket.
* Pairing: owner (local peer uid) calls `ControlService.Apply(CREATE_PAIRING)` and gets a single-use 5-minute code; the device calls `PairingService.Pair(code)`; the Core binds its certificate fingerprint to the principal in one transaction (`security.device`, migration 0007). Unknown/used/expired codes and re-pairing a bound certificate are the same refusal, 5 attempts per certificate per minute.
* Authorization for remote calls: the principal comes from the certificate binding; an envelope or subscription claiming another principal is refused (`principal.mismatch`). A paired principal is still default-deny until rules are added. Revoked principals or devices are unauthenticated on the next call, and their open streams end within the 1 s poll. A device can revoke itself (`PairingService.Revoke`).
* REQ-IAM-001, REQ-CTX-002, REQ-DEP-002 PASS (11 of 54 M01 requirements PASS).

Not done: passkey/MFA and OS-backed owner approval beyond the local uid, certificate expiry/rotation and short-lived session tokens (IAM-002/005), pairing-code delivery UI (owner reads the code from the control response), pairing code entropy/attempt limits are per-certificate only (an attacker with many certificates is not throttled globally), tested only on loopback, no TLS for the PostgreSQL link (Unix socket), no OS secret store for the Core's identity key (0600 file), Windows/macOS client code. Post-quantum key exchange is out of scope (classical TLS 1.3, see ADR to follow).

## Done — M00 (verified on macOS arm64 only)

| Item | Requirement | Evidence |
|---|---|---|
| Monorepo skeleton per REPOSITORY_STRUCTURE (`core/`, `services/`, `apps/`, `contracts/`, `scripts/`, `configuration/`) | REQ-REPO-001 | tree; `docs/CONFLICTS.md` C-001 |
| `jarvis.v1` protos: envelopes, error classes, health/runtime enums, `HealthService` (field tags final for review) | REQ-COM-001/002/005, REQ-RUN-001 | `buf lint` PASS |
| Bindings generated, never committed (Rust: tonic/prost build.rs; Python: grpcio-tools; .NET: Grpc.Tools) | REQ-REPO-001 | `just ci` |
| `jarvis-domain`: `Clock` port, command/event envelope validation with typed redacted errors | REQ-COM-002, REQ-CORE-003 | `cargo test`: 2 fixture tests (20 cases) |
| Shared cross-language fixtures consumed by Rust (validation), Python (round-trip), .NET (round-trip), Swift (decode + vocabulary) | REQ-TEC-002 (partial) | pytest 22, dotnet 21, swift 1 test/2 cases |
| Toolchain probe + matrix; never installs or elevates | REQ-REPO-002, REQ-TEC-003 (partial) | `docs/evidence/toolchain-matrix.json` |
| Lockfiles: `Cargo.lock`, `services/uv.lock`, NuGet `packages.lock.json`; CI uses `--locked/--frozen` | REQ-TEC-001 | `just ci` |
| Quality gates: rustfmt, clippy `-D warnings` (+ unwrap/expect/panic denied), ruff, buf, architecture-boundary, requirement-register and evidence-status consistency, gitleaks with planted canary | REQ-DEV-002, REQ-TEST-001, REQ-REPO-003 | the M00 gate output (log file removed 2026-12-17, it carried local paths; see docs/evidence/M00-evidence.md) |
| Threat register + residual limits; intake doc; PR template; example config | REQ-THR-001/002, REQ-SECPOL-001, REQ-REPO-003 | `docs/security/*` |

## M00 requirement status (37 requirements as originally targeted)

PASS (8): REQ-REPO-001, REQ-REPO-002, REQ-REPO-003, REQ-TEC-001, REQ-TEST-001, REQ-TEST-004, REQ-SECPOL-001, REQ-CONTRIB-003 (signed release verification; local macOS key, passwordless minisign key kept in ~/.jarvis/signing).
BLOCKED (5): REQ-DEV-001 and REQ-DEV-003 (need Windows host and CI runners), REQ-TEST-005, REQ-CONTRIB-001, REQ-CONTRIB-002 (need a git remote with branch protection).
NOT_RUN (24, of which REQ-CTX-001/002/003 and REQ-VIS-001…005 retargeted to M01 by ADR-025): REQ-DEV-002/004/005, REQ-DEVAG-001…005, REQ-SECPOL-002/003, REQ-TEC-002/003, REQ-TEST-002/003, REQ-THR-001/002 (+ the 8 retargeted).
Partial progress exists for REQ-TEC-002/003, REQ-DEV-002, REQ-THR-001/002, REQ-SECPOL-003 but the acceptance text is not yet fully met, so they stay NOT_RUN.
Authoritative per-requirement status: `01-foundation/REQUIREMENTS.md` (checked by `scripts/check_requirements.py`).

## In progress / next actions

1. Owner decisions: C-002 (retarget behavioral M00 ATs to M01) and C-005 (ADR-024 toolchain versions).
2. Owner prerequisites: a private git remote with protected `main`; a Windows host or runner (WinUI 3 / Windows App SDK) — neither exists here.
3. Create first commit, then enable `buf breaking` against it (gate currently skipped, no baseline).
4. SBOM + signed-artifact process (REQ-CONTRIB-003, REQ-DEV-004) — not started.
5. Add Windows WinUI 3 project and macOS SwiftUI app shell only when they can be built and verified (M03); nothing speculative is committed.
6. Then M01 Core Runtime (daemon, PostgreSQL, command handling, policy, health, recovery).

## Not implemented (by design, later milestones)

Everything beyond M00: daemon, database, IAM, inference gateway, memory, voice, connectors, clients, agents.
No endpoint, credential, provider or model is configured or contacted by this repository.

## Known blockers and limitations

* No Windows host: .NET tests ran on macOS (contracts only); WinUI 3, DirectX and Windows CI are **unverified**.
* Swift test covers fixture decoding only; no protobuf binding, SwiftUI or Metal code exists yet.
* `.github/workflows/ci.yml` (self-hosted runners, ADR-026) has never run: no remote or runner registered yet.
* Dependency installation used the network outside the command sandbox (Homebrew, crates.io, PyPI, NuGet); versions are pinned by lockfiles.
* Python 3.13 used (system 3.15 not used). macOS may mark uv `.pth` files "hidden", so pytest sets `pythonpath` explicitly.

## Technical debt

* `jarvis-contracts` generates stubs with `build_transport(false)` (C-007); server transport arrives in M01.
* Python `jarvis-contracts-py` is a loader for generated code only; no `buf generate` pipeline yet.
* Dependency scanning is wired (`just audit`: cargo-audit, pip-audit, dotnet) and clean, but REQ-TEST-003 also needs negative/injection/egress/secret-leak tests that arrive with M01 capabilities.
* Release signing key is passwordless and local to this Mac; rotate to a hardware/password-protected key before any real release. SBOM covers Rust and Python only (no .NET SBOM tool); reproducibility of builds is not verified (REQ-DEV-004).
* Runner `jarvis-mac` is started manually and runs as the owner user; restart with `cd ~/actions-runner-jarvis && nohup ./run.sh &`.

## Files created or modified in M00

Created: `.gitignore .editorconfig .gitleaks.toml justfile`, `.github/{workflows/ci.yml,pull_request_template.md}`,
`configuration/jarvis.example.toml`, `contracts/{buf.yaml,proto/jarvis/v1/{common,health}.proto,fixtures/*.json}`,
`core/{Cargo.toml,Cargo.lock,rust-toolchain.toml,rustfmt.toml,crates/jarvis-contracts/**,crates/jarvis-domain/**}`,
`services/{pyproject.toml,uv.lock,.python-version,jarvis-contracts-py/**}`,
`apps/windows/tests/Jarvis.Contracts.Tests/**`, `apps/macos/JarvisContracts/**`,
`scripts/{probe_toolchain,check_architecture,check_requirements,gen_contracts_py}.py scripts/test_secret_scan.sh`,
`docs/{IMPLEMENTATION_STATUS.md,CONFLICTS.md,security/*,evidence/*}`.
Modified: status fields in `01-foundation/REQUIREMENTS.md`, `CONTRIBUTING.md`, `SECURITY.md`,
`02-architecture/{REPOSITORY_STRUCTURE,TECH_STACK}.md`, `09-engineering/{TESTING_STRATEGY,DEVELOPMENT_GUIDE}.md`, `CHANGELOG.md`.

## Decisions

Proposed, awaiting owner: ADR-024 toolchain selection (Rust 1.99.1 / Python 3.13 / .NET 10 / Swift 6.4). No ACCEPTED ADR was changed.

## M01 closure (owner decision ADR-028; macOS arm64 host only)

M01 stands at **43 of 54 requirements PASS**. The remaining eleven stay `NOT_RUN` in the register (never promoted without evidence) and are carried forward with an explicit owner milestone:

| Requirement | Why still open | Carried to |
|---|---|---|
| REQ-ARC-003 | needs goals/memory aggregates that do not exist yet | M05 |
| REQ-DAT-001 | schema partition exists; DB roles are created but Core still connects as schema owner, so write ownership is not enforced by roles | M04 (least-privilege connection split with tools) |
| REQ-DAT-002 | conversation/message/goal/memory tables not yet created | M03 (conversation ledger), M05 (memory) |
| REQ-DAT-003 | pgvector not installed on this host; search filters unproven | M05 |
| REQ-DAT-004 | blob store and client cache not built | M03 |
| REQ-INC-003 | artifact verification drill needs a signed release artifact flow beyond `verify_release.sh` | M04 |
| REQ-PRV-002 | keys are 0600 files, not Keychain/DPAPI; acceptance needs model requests | M03 (macOS Keychain from the native client) |
| REQ-RUN-002 | provider-failure half belongs to the inference gateway | M02 |
| REQ-SEC-002 | workers run as the same uid and Core connects as schema owner; compromised-worker test would be a false claim | M04 |
| REQ-VIS-003 | needs an authorized task with a verifiable artifact end to end | M04 |
| REQ-VIS-005 | needs a provider and its outage handling | M02 |

Remaining honest limits: ISOLATE flips a flag only; OTLP is not on the wire; ABAC is limited to origin; no Windows or second-host verification.

## M03 status (owner decision ADR-028; macOS arm64 host only)

**Built and verified:** conversation ledger and `ConversationService` in the Core (slice 21, real PostgreSQL, real gRPC, SIGKILL restart, two clients), reference resolution with bilingual fixtures in the evaluation gate (REQ-CNV-002 PASS), and the platform-neutral macOS client logic `JarvisClientKit` (slice 22, 9 Swift tests).

**Not built — M03 is NOT closed:**
| Area | State | Why |
|---|---|---|
| macOS SwiftUI app, gRPC channel, Keychain, Metal presence | not started | needs grpc-swift/SwiftProtobuf package fetch and a UI session; no UI or screenshot has been verified |
| Windows WinUI 3 client, DirectX, WASAPI, DPAPI, Windows smoke tests (WIN-001..005) | BLOCKED | no Windows host available; nothing is claimed |
| Voice: microphone, wake word, STT/TTS turn (WAKE-101/102, VOC, VOICE-101, SPCH-102) | BLOCKED | needs audio hardware and local speech models (download needs owner permission) |
| Analytics RPC and redacted CSV export, run inspect/cancel RPCs (ANA-003, UIX-003, PROD-005) | not started | slice planned |
| REQ-CNV-001, PROD-001, UX-004 | NOT_RUN | Core half tested; acceptance needs real clients |
| REQ-INF-001 | BLOCKED | no NIM API key and no local model; the owner must supply a key and permit a model download |

## M03 slice 23 — macOS dashboard (not yet visually verified)

`apps/macos/JarvisApp` (SwiftUI + Metal + gRPC over the Core's Unix socket; macOS 15+, required by grpc-swift 2). Procedural Metal core (shell, nine tilted rings, filaments, arcs, up to 12 000 orbit particles), vector background and platform, header, eight panels (no sidebar: sections open from the voice dock and the command palette, Esc returns), voice dock and status bar; host CPU/RAM/GPU/disk from the OS, link state, latency and task rate from the Core. Panels show "n/d" or "non riportato" wherever the Core publishes nothing (provider/model, connectors, Memory Engine, AI req/min): no invented values. The microphone button originally metered input level only; local STT/TTS arrived in 0.4.0 and the opt-in wake word in 0.7.1. Differences from the reference: bloom is additive halos rather than a post pass; Metal source is compiled at launch. Not done: screenshot review, energy measurement, Windows, awaiting-approval and thinking states have no real signal yet.
Build: `scripts/build_macos_app.sh`; local Core: `scripts/dev_core.sh start|stop`; contract regeneration and drift gate: `scripts/gen_swift_contracts.sh [--check]`.

## M03 slice 24 — Core overview signals and chat
- Core: `SystemService.Overview` (owner peer only): inference binding, in-flight and per-minute model requests, connector list, pending approvals, database size. `Daemon` tracks real model requests; `--owner-principal`, `--nim-key-file/--nim-model/--nim-accept-notice` configure the owner and the NIM binding (key file must be 0600; the connector stays disabled unless the owner passes the acknowledgement flag).
- App: chat view over Conversation Create/Ask/List (idempotent client turn id), model/connectors/memory panels fed by Overview; THINKING now follows a real in-flight model request, AWAITING_APPROVAL a real pending approval.
- SPEAKING now follows real playback (since 0.4.0); before that it had no signal. Chat view not yet exercised visually. Requirements unchanged.

## 0.4.0 — voice, tools, sub-agents (macOS arm64, single host)
- Voice input: whisper.cpp bundled; `--speech-selftest` passed on this Mac with the real model (small-q5_1). NOT verified: live microphone capture, the macOS permission prompt, a second Mac, background noise.
- Voice output: system voices (it: Alice; en: Daniel). Not a copy of any person's voice.
- Tools: `fs.stat`, `fs.tree`, `fs.search` added and tested through the real gRPC service (confinement, no link following). Pathless tools (time, calculator) are not built: the tool service resolves a workspace path for every call.
- Sub-agents: manifests, narrowest-agent assignment and wave scheduling are pure domain code with unit tests; proposals are recorded at startup and wait for owner approval. Execution of a plan by sub-agents through chat is NOT wired.
- Core: lease loss no longer causes a permanent SAFE_MODE (three integration tests with a 3 s lease).
- Client fluidity: fewer RPCs and invalidations; no on-screen measurement was possible without screen capture.
- Not done, by nature: Windows, hardware wake word, notarization (no Developer ID), real Google OAuth, second-host verification.

## 0.4.1 — Google connector readable from the app
- `ConnectorService.Read` and the "Prova" section of Connettori; owner connector actions now seeded. Tested against a scripted loopback double only; no real Google account was used (BLOCKED on the owner's Google Cloud project and sign-in).

## 0.4.2 — screens
- Agenti, Strumenti and AI Analytics are available in the macOS client. Sub-agents can be approved by the owner but are still not driven by the chat path. Windows client: not started. Not visually verified.

## 0.4.4 — chat sub-agents, goals, security
- Chat delegates clock, workspace overview and file search to approved sub-agents (`clerk`, `scout`); the rest of the chat is unchanged. Goals, schedules, kill switch, audit verification and device listing/revocation are reachable from the macOS client. Not done: autonomous execution of a fired goal's steps, second-device pairing UI, semantic knowledge index. Not visually verified.

## 0.4.5 — autonomous goal steps
- Scheduled goals now execute their read-only steps inside the Core under policy and per-tool autonomy levels, with results and evidence recorded. Writes are never autonomous. Restart recovery: runs interrupted by a restart are closed as failed at startup (0.4.6); the owner edits quiet hours and limits in the client.

## 0.4.7 — remote listener switch
- The macOS app can enable the opt-in remote listener (one private address, mutual TLS with pinned fingerprints) and create one-time pairing codes; devices are listed and revoked in Sicurezza. Not done: a client app for any other device, certificate rotation, verification across a real network.

## 0.4.8 — updater, no wizard, one menu
- The app updates itself from the private GitHub repository using a read-only token kept in the Keychain; the first-run wizard is gone (silent provisioning); the dashboard has a single bar; `Overview.engine` feeds the Core boxes with measured facts. Not verified: an end-to-end update against GitHub, the screens on display.

## 0.4.9 — file-change triggers
- Goals can start when a file in the workspace (optionally one folder) is created or changed; polled by the Core's scheduler tick, deduplicated, rate-limited, gated like every autonomous run. Other event sources are not implemented.

## 0.4.10 — manual start
- Active goals with steps can be started now by the owner through the same gate as automatic starts (one-minute cooldown).

## Windows foundations (after 0.4.10)
* `apps/windows/src/Jarvis.Transport` + `Jarvis.Cli` + `tests/Jarvis.Transport.Tests`: transport, identity and pairing for a .NET device; unit tests pass on macOS; the end-to-end test against the real Core is SKIPPED here because .NET lacks TLS 1.3 on macOS. REQ-WIN-001..005 stay NOT_RUN (no WinUI app, no Windows host).

## Windows client, first run on Windows 11 (2026-12-16)
Host: Windows 11 build 26300, .NET SDK 10.0.405, no Visual Studio (the Windows App SDK builds through the `dotnet` CLI).
* Verified: Transport 11/11 (DPAPI test executed), Domain 24/24, Contracts 21/21, `dotnet format --verify-no-changes` on all .NET projects; `Jarvis.App` (WinUI 3 shell) builds with 0 warnings/errors and starts: process alive, window title «JARVIS», responding after 7 s. Found and fixed: CRLF checkouts broke the format gate (`.gitattributes`); the framework-dependent Windows App SDK 1.6 fails to bootstrap on this PC (no 1.6 DDLM installed), so the app is self-contained.
* REQ-WIN-001 stays NOT_RUN: its acceptance is a Windows CI run, and Windows Composition/MVVM data binding are not used yet. Evidence so far is a local build and launch, no UI render inspected.
* Slice 2 (chat): Domain 34/34 and Transport 12/12 pass; `ChatSession` is tested against a clearly marked in-memory test double (`FakeCore` in `ChatTests.cs`), not the real Core. The app launched unpaired and UI Automation showed the explanatory notice with input and history disabled. The real gRPC path (`CoreChatBackend`, `ConversationClient.AskAsync/CreateAsync`) is compiled but never run against a Core.
* Slice 3 (dashboard): Domain 40/40; `DashboardSession` tested against `FakeOverview` (test double). `CoreDashboardBackend` and `SystemReader` compiled, never run against a Core. App launched unpaired, UI Automation showed «Panoramica» and «Nessun dato: dispositivo non associato al Core.». No charts, no EventService.
* Slice 4 (holographic core): Presence 8/8, D3D12 8/8 (hardware RTX 5060 Ti and WARP both rendered), Domain 41/41. REQ-WIN-002 stays NOT_RUN: the probe and fallback logic exist and the software adapter renders, but "unsupported adapter does not crash the client" was not exercised on a machine without D3D12 and the swap-chain output was not seen on screen. Voice ripples are wired to the audio level but nothing feeds it yet.
* Not run: pairing with the Core (owner deferred), Transport against the real Core, `just ci` (`just`, Rust and PostgreSQL absent on this PC), REQ-WIN-002..005.

## macOS client — what is final and what is not
* Delivered and tested against a real Core and PostgreSQL: chat with tools and sub-agents, memory, knowledge (lexical), goals/automations with autonomous read-only steps (schedule, file-change, run-now), security/audit/devices, connectors (Google import and sign-in code path), remote listener and pairing, in-app updates, portable backup, local voice (system TTS, Whisper STT).
* Not verified by a person on screen (no screen capture by policy): every view's appearance; real Google sign-in; live microphone; the update from one release to the next against GitHub.
* Out of reach from this Mac: notarization (no Developer ID), second-host verification, ~176 requirements still NOT_RUN for lack of recorded evidence.

## 0.5.0 — history across devices
* Core: `ListConversations`; remote devices paired as the owner. Test: real PostgreSQL + TLS listener. Not done: goals, memory, connectors and settings are still local-socket only, so a Windows device sees chat history now and the rest in later slices (ADR-029).
* Core view: voice ripples (driven by the measured playback level) and a state-change shock wave; offscreen renders reviewed, not a live screen.

## 0.5.1 — rename conversations
* Core `RenameConversation` tested on real PostgreSQL via the TLS listener. Rename button not seen on a live screen. .NET `ConversationClient` and CLI history commands: built, end-to-end run NOT_RUN on this host.

## 0.5.2 — goals readable remotely
* `AutomationService` reads over the TLS listener tested on real PostgreSQL; writes denied. .NET `goals` command compiled, not run end-to-end here.

## 0.5.3 — memory readable remotely
* `MemoryService` reads over the TLS listener tested on real PostgreSQL (sensitive filtered, writes denied). No client UI uses it yet on any platform.

## 0.6.0 — read-only views of the remaining services
* Reads over the TLS listener tested on real PostgreSQL; writes/mailbox reads/revocation refused. Owner approved the read-only scope on 2026-12-16. No client uses these on any platform yet.

## 0.6.1 — what is complete and what cannot be closed from this host
* Complete and tested on this Mac (Core on real PostgreSQL, macOS client logic, offscreen renders, DMG self-tests): every section in the macOS navigation, chat with history/rename/archive, goals with autonomous read-only steps, memory, knowledge (lexical), connectors (code path), tools with approvals, sub-agents, security/audit, remote listener with owner-bound pairing and read-only views, in-app updater, portable backup, local voice.
* Cannot be closed here, by nature: Windows client UI and every Windows requirement (REQ-WIN-001..005: no Windows host); the .NET transport run against a real Core (no TLS 1.3 in .NET on macOS); notarization (no Developer ID); live Google sign-in (needs the owner's credentials); microphone and live screen checks (policy: no screen capture; audio needs a person); second-host verification; the update flow between two real releases from GitHub; semantic search (needs an embedding model the owner downloads); ~176 requirement lines stay NOT_RUN until evidence is recorded per requirement.
* Decisions kept by design: no conversation deletion; remote devices read but never change goals, memory, connectors, tools, agents or security.

## 0.7.0 — least-privilege runtime role
* REQ-DAT-001 carry-over closed in code: the Core runs as `jarvis_core_runtime`. Evidence: `jarvis-store/tests/runtime_role.rs` plus the end-to-end suites above. Requirement lines in the register are unchanged (no per-requirement evidence entry was written).

## Windows client, voice (slice 5, 2026-12-16)
Host: Windows 11 build 26300, .NET SDK 10.0.405.
* Verified: Domain 63/63 (wake word, wake controller, language/sentences, voice session with marked doubles, model registry, downloader against a real loopback HTTP server incl. wrong hash, short file, missing confirmation, plain HTTP refused); Platform 7/7 on this PC: resampler keeps a 440 Hz tone and length ratio, offline SAPI speech rendered Italian (Elsa) and English (Zira, no en-GB voice installed) with measurable audio, the playback level follows chunks pulled by a stand-in device and drops to 0 on barge-in/end, the recognizer reports a missing model, and (opt-in `JARVIS_TEST_MIC=1`, ran once) the real default microphone delivered ~2 s of 16 kHz frames through WASAPI and nothing after Close; `dotnet format` clean; `Jarvis.App` builds 0 warnings/errors and starts.
* NOT verified: speech recognition itself (no Whisper model has been downloaded: the owner downloads it from the in-app dialog, then checks Italian/English accuracy and latency); real speaker output (playback ran only against a stand-in device); the voice controls on screen (the chat page is only visible when paired, and pairing with a Core was never done); the wake-word mode with a human speaking; Whisper.net native runtime loading; GPU/CUDA Whisper; no neural TTS (Kokoro/Piper) yet, only the OS fallback; wake word is the text matcher over Whisper output, not the ONNX detector of WAKE_WORD_RUNTIME (idle audio is held only in memory, but each utterance is transcribed, as on macOS).
* REQ-SPCH-101/102 and REQ-WIN-003 stay NOT_RUN.

## Windows client, security and packaging (slice 6, 2026-12-16)
Host: Windows 11 build 26300, .NET SDK 10.0.405.
* Verified: Domain 75/75 (lock policy and worker-availability matrix, with marked doubles); Platform 9/9 on this PC: the session probe reads session 1, Active, input desktop accessible and allows automation only for the interactive agent; `UserConsentVerifier` reports Windows Hello as available (no prompt shown); Transport 13/13 incl. a test that no file in the identity folder contains the private scalar, a PKCS#12 or a PEM key; the `Jarvis.App` window starts and exposes the lock switch. `build-msix.ps1` produced a 87 MB `Jarvis.msix` (577 files) and signed it with a throw-away certificate: `Get-AuthenticodeSignature` reports the chain ends in an untrusted root, as expected for a self-signed certificate.
* NOT verified: the Hello prompt itself (enabling/unlocking needs the owner's face/PIN; the window-handle interop call is compiled but never exercised); lock/unlock in the UI; installation of the MSIX (`Add-AppxPackage` needs a trusted certificate: no certificate was installed in any store) and launch from the package; a signature from a real code-signing certificate and signature verification at install/update time; the Windows service: **none exists**, because there is no background capability yet to put in it; only the rule and the availability probe (REQ-WIN-005) are implemented, and the probe was run in one interactive session only (not Session 0, a locked or a disconnected desktop); UI Automation and Windows Graphics Capture are not implemented.
* REQ-WIN-003/004/005 stay NOT_RUN.
## 0.7.2 — read-only .NET wrappers for the Core overview and connectors
* `Jarvis.Transport.SystemReader` and `jarvis-device overview|connectors` (policy `system.read` / `connector.read` over the paired channel). Compiled and format-checked only: never run against the real Core (this Mac has no .NET TLS 1.3). Agents, security audit and tool-run readers are still without .NET wrappers.

## CI runners (2026-12-16)
Self-hosted runners were removed (ADR-034): the registered runner `jarvis-mac`, `docs/ci/RUNNERS.md` and `scripts/setup_runner_macos.sh` are gone and `ci.yml` uses `macos-latest` and `windows-latest`. Earlier evidence that names the self-hosted runner (run 49496228669) stays as history. The new workflow has not run yet; whether the hosted images carry buf, gitleaks and the Swift toolchain is unknown until it does.

`.github/workflows/release.yml` (2026-12-16): on every push to `main` builds the MSIX (windows-latest, owner certificate from the secrets `JARVIS_PFX_BASE64`/`JARVIS_PFX_PASSWORD` if set, otherwise a throw-away test certificate and the release says so) and the macOS DMG (macos-14, may fail without blocking the release), then tags `v0.8.<run number>` and publishes the release with SHA256SUMS. Never run: untested on GitHub, and the DMG job in particular depends on Homebrew `postgresql@17` and the whisper.cpp build working on a hosted image.

## CI and release on GitHub-hosted runners (2026-12-17)
First real runs of `ci.yml` and `release.yml` on hosted images. What they showed, and what was changed (PR #4, PR #5):
* Hosted macOS needs `postgresql@17` (jarvis-core tests use a real cluster), `cargo-audit`, `pip-audit`, `protobuf`, `uv` and `cargo-cyclonedx` installed by the workflow; the image does not carry them.
* `scripts/check_architecture.py` now judges only direct NuGet dependencies in `packages.lock.json`: `Microsoft.Web.WebView2` is a transitive dependency of WindowsAppSDK and the app stays native WinUI 3. A direct WebView2 reference is still rejected.
* `scripts/audit.sh` no longer aborts silently on Windows-only test projects (not restored on macOS); they are skipped with a message and audited by the `windows-gate` instead.
* Release `v0.8.9` was published with the signed MSIX and SHA256SUMS only. Its macOS DMG job failed (`protoc` not found); the release notes did not say so, because the job has `continue-on-error` (its result is always success) and the MSIX name had an empty signing label (`x64--signed`). Fixed in PR #5; the DMG build itself has NOT yet succeeded on a hosted runner.
* Runner label: `macos-latest` sometimes got no runner for tens of minutes (jobs queued, then cancelled); both workflows now use `macos-15` (the client requires macOS 15+). Whether that is enough is not known beyond the runs observed.
* NOT verified: the MSIX has never been installed; the release workflow is not a gate (it runs on every push to `main` regardless of `ci.yml`); branch protection is unavailable (C-003).

## Release gated on CI (2026-12-17)
`release.yml` now starts from `workflow_run` of `ci` on `main` and runs only when that run concluded `success`; it builds and tags the commit that `ci` tested. A manual `workflow_dispatch` is not gated. Release `v0.8.10` (MSIX + DMG) was the last one produced by the old push trigger.
* This covers the "a failing gate blocks the release" half of AT-TEST-005 only: merges are still not blocked (branch protection unavailable, C-003), so REQ-TEST-005 stays BLOCKED. The new trigger has not run yet.

## Release publishing and tag clean-up (2026-12-17)
* `release.yml` publish: the release is created as a draft, every file is uploaded, the asset count is checked, and only then it is published as Latest; a failed upload leaves a draft, never a half-published release. `SHA256SUMS` is computed over exactly the uploaded files and verified with `sha256sum -c` before upload (a tampered copy is detected: tried in isolation). Notes now include the generated change list since the previous release and say the DMG is not notarized. A re-run replaces a leftover draft and refuses to touch an already published release.
* `scripts/prune_releases.sh` + `.github/workflows/prune-releases.yml` (manual): keeps the newest N published releases (default 5) and the Latest one; removes older releases with their tags, drafts older than a day and version tags without a release. It is a dry run unless `apply` is ticked. Dry run tried against this repository with `KEEP=1` (lists v0.8.9, v0.8.0, v0.7.2 as candidates); NO deletion has been run. This session cannot delete releases or tags itself (proxy 403), the workflow runs on GitHub with the repository token.
* Not verified: the new publish steps have never run on GitHub (first real run is the next release); `gh release create --generate-notes` together with `--notes` is relied on to append, not checked.

## macOS: background listening hardening (2026-12-17)
Found by reading the code; changed WITHOUT a Swift toolchain on this host (compiled and run only by the macOS CI gate, never exercised with a real microphone):
* `MicLevelMonitor` now observes `AVAudioEngineConfigurationChange` (input device changed, headphones, sleep) and reports `onInterrupted`; before, the engine stopped silently while the app kept showing "listening". The view model clears the capture state so the always-listening loop opens the microphone again.
* Wake-word loop: a missing or unplugged input device no longer switches the wake word off for good (and saves that choice); it retries with backoff (4 s … 30 s, six attempts). A denied or restricted permission still switches it off, now with a message that says why.
* `WhisperEngine.transcribe`: stderr goes to the null device (reading stdout to the end while stderr sat on an unread pipe could hang the process) and a watchdog stops a recognizer that runs longer than max(30 s, 8x the audio).
* Not done: no automated test for the interruption path (needs an audio device), no handling of `NSWorkspace.didWakeNotification` beyond the engine notification.
* Core connection (same caveat: not compiled or run here): the polling loop slows from 1 s to 3 s after five unanswered polls and builds a fresh gRPC client every 20 failed polls (a client is run once, so an old one that gave up could not recover); both counters reset on the first answer. Reconnect after a Core restart was not tested against a real restart.

## Windows: setup wizard, tray icon, uninstaller (not yet verified on a real machine)

What was added (code only, built by CI, never installed or run by hand on a real Windows 11 desktop):

* `apps/windows/packaging/installer/JARVIS.iss` + `build-installer.ps1`: Inno Setup wizard (Italian/English), per-user by default
  (optional "for all users"), Windows 11 only, Start-menu entry, optional desktop icon, optional "start with Windows" (hidden, `--background`),
  Add/Remove Programs entry, in-place upgrade (fixed AppId). Icon and wizard images are generated at build time (no binary assets in the repo).
* Uninstall / upgrade stop the resident app first: `Jarvis.App.exe --quit` (clean exit), then `taskkill /F /T` if it is still alive after 8 s;
  if it cannot be stopped the uninstall/upgrade is refused with a message. The uninstaller asks whether to delete `%LOCALAPPDATA%\Jarvis`
  (default: keep; `/PURGE=1` for silent runs) and removes the autostart value.
* `Jarvis.App`: notification-area icon (`TrayIcon.cs`, plain Win32 `Shell_NotifyIcon`, menu "Apri JARVIS" / "Esci da JARVIS"), closing the window
  hides it to the tray (background listening keeps running), single instance (`SingleInstance.cs`; a second launch shows the first), `--background`, `--quit`.
* CI (`windows-gate`) now builds the installer and runs a silent install + uninstall; the release attaches `JARVIS-<v>-windows-x64-setup.exe`
  (signed only if the owner's certificate secrets exist, otherwise SmartScreen warns). If the installer build fails the release still ships the MSIX.

Not verified: the wizard UI, the tray icon and its menu, hide-to-tray, autostart, the clean `--quit` path and force-kill on a real desktop session,
upgrade over an older install, ARM64 (the installer is x64 only). The CI install test does not launch the app.

## Windows HUD layout and global shortcut (compiled by CI only)

`Jarvis.App`: dark HUD tokens (`App.xaml`), 80 DIP header (identity, local clock and date, link bar, lock), Overview as a 280 / flexible / 300 grid with the real Core tiles split left and right of the Direct3D 12 Core (below 1000 DIP the side columns are hidden and the tiles go under the Core), **Alt+Space** (`GlobalHotKey.cs`: window to the front, conversation open, cursor in the message box) and **Esc** (window to the background, services keep running).
Not done: weather and next events (need M06 connectors, no placeholder values), intermediate 1000–1180 DIP layout, drawers, transcript/transport strip under the Core, event strip, Mica, the Chat page restyle. Never looked at on a real screen: visual quality, the narrow state and the shortcut are unverified.

## Windows: tools page and confirmation modal (domain tests written, not yet run)

`Jarvis.Domain/Tools.cs` (`ToolSession`, `IToolBackend`, `ToolCatalog`), `Jarvis.App/CoreToolBackend.cs` (real `ToolService` client; **over the remote channel only `ListRuns` works** — `Propose/Approve/Execute/Cancel` are refused by design on the remote listener (ADR-029), so the page is effectively a run log until the Core host exposes a way to request tools; the Propose → Approve → Execute code path is written but not usable from Windows), `ToolsView` and a `ContentDialog` that shows risk, exact target, the Core's diff and the digest; **Annulla is the default button** so Enter/Esc never approve. Reads run at once; the only write tool (`fs.write`) always needs the confirmation; declining cancels the run on the Core. The recent-runs list is the Core's own `ListRuns`.
`ToolSessionTests` (7 tests, test double marked) are written but not run on this Linux host: only `windows-gate` runs them. Not built: other tool families of the blueprint (audio, windows, power, ...), a risk-coloured modal, an audit-log viewer, "Mostra comando completo". Never opened on a real desktop.

## Device tools: contract, Core dispatch and Windows adapters written (ADR-035, REQ-TOOL-006..008), not yet run on Windows

* `contracts/proto/jarvis/v1/core.proto`: additive `DeviceToolService` (`Claim`, `Report`), `DeviceTask`, `DeviceTaskStatus`, and `ProposeRequest.device_id`. Rust bindings compile; `cargo check/clippy --workspace --all-targets -D warnings` and `cargo fmt --check` pass on Linux. Not run here: `buf lint`, `buf breaking`, PostgreSQL integration tests, Swift.
* `jarvis-domain::device_tool`: the allow-list (`device.volume.get/set/mute`, `device.window.layout`), strict argument validation (plain digits 0–100, fixed words), risk assessment (a model label can only raise it) and the postcondition check; 7 unit tests pass.
* Core dispatch (`jarvis-core/src/device_tool_svc.rs`, ADR-029 strict carve-out): the **owner on the Core host** proposes (`ProposeRequest.device_id`) and dispatches (`Execute`); the paired device can only `Claim` tasks created for its own fingerprint and `Report` them. Low-risk only: anything above low is refused until the approval flow for device targets exists. The capability token is minted at claim time, bound to run, adapter, device and arguments (15 s, single use); the report is checked against the read-back postcondition (`RUNNING → VERIFYING → SUCCEEDED`, or `FAILED postcondition_failed`). Unclaimed tasks fail after 120 s; claimed but never reported become `UNKNOWN_EFFECT` after 60 s; a restart marks interrupted device runs `UNKNOWN_EFFECT` (never guessed). New policy actions seeded for the owner: `tool.device.*`, `device.claim`, `device.report`.
* Tests run on Linux (real TLS, gRPC, PostgreSQL as non-root): `device_tools` (2 tests: happy path with once-only claim and replay refused; wrong read-back fails, other device cannot claim/report/impersonate, the device cannot propose, bad arguments/unknown tool/unpaired id create no run), plus `tools`, `tool_stop`, `remote` unchanged and green; `clippy -D warnings` and `fmt` clean.
* Windows side (written, **not built or run here**: no .NET on this host, only `windows-gate` compiles it): `Jarvis.Domain/DeviceTools.cs` (allow-list mirrored from the Core, `DeviceTaskExecutor` re-validates, refuses unknown adapters, time limit, errors reduced to the exception type name, `DeviceTaskLoop`), 7 xunit tests in `DeviceToolTests.cs` with a marked test double; `Jarvis.Platform` adapters `VolumeGet/Set/MuteAdapter` (Core Audio through NAudio, read-back of level/mute) and `WindowLayoutAdapter` (Win32: snap left/right and maximize on the foreground window, minimize/restore the windows JARVIS minimized; a layout is reported only if the system confirms it); `Jarvis.App/CoreDeviceTaskBackend.cs` + `DeviceWorker` (long-poll claim loop started when paired, 10 s backoff on connection errors). Known limit: the Core compares the requested volume with the read-back value exactly, so a device that quantizes volume steps will end `FAILED postcondition_failed` instead of being reported as OK.
* Not done: real run on Windows 11 (audio, window placement, claim loop), Windows UI to *request* a device tool (a remote device cannot propose; the request is made on the Core host), approval flow for device targets above low risk, real run on Windows 11, `buf lint/breaking`, Swift regeneration (done by the `regen-swift-contracts` workflow on macOS: `core.pb.swift`/`core.grpc.swift` regenerated on this branch; the `macos-gate` run on this head is the check).

## Dataset registry, benchmark and evaluation dashboard (JARVIS Mixed v1.0)

Built on Linux and tested there: `jarvis-domain::dataset` (validation, dedup, leakage, privacy), `jarvis-domain::nlu` (naive Bayes + rule engines), `jarvis-eval` `registry` / `bench` / `feedback`, Core `EvaluationService`, macOS AI Analytics section (written, **not compiled here**), `just bench` in `just ci`. No LLM fine-tuning; "semantic" dedup is lexical; the rules engines do not generalize to the sealed test scenarios (see `docs/evidence/dataset-integration-report.md`). Windows: an "Valutazione dataset" tile (`DashboardTiles.Evaluation`, `SystemReader.LatestEvaluationAsync`, one domain test) is written but **not built or run here** (no .NET on this host; only `windows-gate` compiles it). Not done: feedback CLI, engines for 6 domains, Core contracts for 11 dataset agents.

Swift bindings for `EvaluationService` were regenerated by CI (`regen-swift-contracts.yml`); the macOS section is compiled and tested only by `macos-gate`.

Evaluation figures are now drawn as bars (macOS `DomainBars`, Windows text bars `DashboardTiles.Bar`); a figure the Core did not report draws no bar. Not done: evaluation history chart (the Core summary carries only the number of recorded runs). Verified only by `macos-gate` / `windows-gate`; no screenshot was taken.

## Per-task NIM model selection (ADR-036, PROPOSED)

`route` ranks NIM models per task from measured quality/latency; `--nim-models-file` registers them; `scripts/bench_models.py` measures them on the validation split. Seven models measured, six registered (details and limits in `docs/evidence/model-selection.md`). Not run: a real chat through the Core with the key. Not done: embedding model, TTS/STT and background-listening improvements, new dataset work.

## Local embedding model (ADR-037, PROPOSED)

`jarvis-embed` loads `multilingual-e5-small` on candle (hash-pinned; weights fetched by `scripts/fetch_embedding_model.sh`, not committed). Run on the real weights on Linux: `cargo test -p jarvis-embed --release` with `JARVIS_EMBED_DIR` (2 real-model tests pass; without the variable they print "NOT run"). `jarvis-eval dataset semantic` measured the dataset (`eval/history/semantic.json`): same-scenario mean cosine 0.917, same-domain other scenario 0.878, other domain 0.865; closest held-out/train pairs are 0.95-0.96 but belong to different scenarios (no paraphrase leak found). Because e5 cosines are compressed, no absolute dedup threshold is adopted. Not done: memory search and the dataset import do not use it yet; not built on macOS/Windows (the Core is the only user); `cargo deny` not run.

## Keyring wrapped under the macOS Keychain (ADR-038, PROPOSED)

`Keyring::save_wrapped/load_wrapped` seal the keyring file under a key-encryption key; `jarvis-core wrap-keys <path>` migrates it and the daemon opens both forms. Tested on Linux: format, no key bytes in clear, wrong key and flipped byte are the same opaque failure, plaintext loader refuses a wrapped file, and `wrap-keys` fails closed (exit 1, file untouched) where there is no secret store. NOT verified: real Keychain access (macOS code only compiles in macOS CI). Not done: DPAPI, rotation of the KEK, a re-wrap command. Stale entry corrected: the runtime already runs as the least-privilege role `jarvis_core_runtime` (migration 0031, `Store::connect_runtime`).

## Hybrid memory search with the local embedding (ADR-039, PROPOSED)

`rank_hybrid` fuses BM25 with the e5 cosine (reciprocal rank, gate 0.82 / 0.03); `jarvis-core --embed-model-dir <dir>` turns it on, otherwise search stays lexical and says so in `semantic_index`. The query side of BM25 now ignores function words. Measured with `jarvis-eval memory` on `eval/datasets/memory_retrieval.json` (authored by the assistant, 24 memories, 30 queries, not independent, gate tuned on the same set): recall@1 0.708 -> 0.917, recall@3 0.750 -> 0.958, paraphrase recall@1 0.417 -> 0.833, false positives 0%; result in `eval/history/memory.json`. The end-to-end test `tests/memory_semantic.rs` ran on Linux against the real Core, PostgreSQL 16 and the real weights (it prints NOT run without `JARVIS_EMBED_DIR`). Not verified: macOS/Windows, real memories, latency under load (the first search embeds every candidate; later ones hit the in-memory cache).

## Windows release: signed setup wizard only (2026-12-18)

Owner request: publish only the signed `.exe` for Windows. `release.yml` job `windows-setup` builds the Inno Setup wizard, signs it with Authenticode (owner certificate from `JARVIS_PFX_BASE64`/`JARVIS_PFX_PASSWORD` if set, otherwise a self-signed code-signing certificate created for that build), fails if the file carries no signature, and uploads only the `.exe`. The MSIX build, `build-msix.ps1` and the AppX manifest are removed; a failing installer build now fails the release instead of falling back to an MSIX.

* NOT verified: no Windows host here; the job has never run. The `New-SelfSignedCertificate`/`signtool` steps and the `Get-AuthenticodeSignature` check are untested until a release runs.
* A self-signed signature proves integrity after the build, not the publisher: SmartScreen still warns, and a new certificate is created on every release (the owner would have to trust each one). A fixed owner certificate in the two secrets removes that.

## Tailscale listening for the remote listener (2026-12-18)

`jarvis-core --remote-listen tailscale[:port] --identity-dir <dir>` listens on this machine's tailnet address (asked of the local Tailscale client with `tailscale ip -4`; default port 7443). `remote::bind` now also refuses any publicly routable address (only loopback, RFC 1918, link-local, 100.64.0.0/10 and IPv6 unique-local are accepted), so a typo can never open the Core to the internet. Transport and pairing are unchanged (mutual TLS 1.3, pinned identities, default-deny principals, ADR-029).

* Verified (Linux, PostgreSQL 16): 2 new unit tests (address classification, parsing of the client output) and the existing remote suite 13/13 including the new public-address refusal.
* NOT verified: detection against a real Tailscale client (this host has none), a connection between two real devices over a tailnet, and the apps starting the Core with the flag. The macOS/Windows apps do not yet start the Core with `tailscale`, and Windows pairing is still the `jarvis-device pair` command line.
* Tailscale itself is the owner's tailnet (free personal plan); nothing here calls Tailscale's servers.

## Telegram bot (ADR-041, 2026-12-18)

`jarvis-core --owner-principal <p> --telegram-token-file <path> --telegram-allow-ids 123,456`: the Core long-polls the Telegram Bot API and answers only the listed user ids in private chats, through `Daemon::converse` (the gRPC `Ask` now uses the same function). Commands: `/start`, `/stato`, `/nuova`. Mail, calendar and file answers are skipped on this channel; approvals stay in the app.

* Verified (Linux, PostgreSQL 16, stand-in Bot API on loopback): the allow-list, private-chat-only rule, offset acknowledgement of rejected updates, memory answer and `/stato` end to end through the real binary, the mail request not served by the connector, startup refusals (no allow-list, no token, bad id); unit tests for parsing, clipping and token redaction. Existing conversation, chat_tools, interruption and connectors suites still pass after the refactor.
* NOT verified: any call to the real api.telegram.org (TLS, rate limits, real update shapes beyond the fields read), a real phone.
* NOT done: voice messages, calls (a bot cannot make calls), dashboard integration, conversation persistence across restarts, starting the bot from the apps.

## Calendar and mail writes, proactive assistant (ADR-040, ADR-042, 2026-12-18)

* `calendar.event.create` and `gmail.draft.create`: High risk, `SideEffect::External`, owner approval bound to the exact fields; the Core manifest has no mail-send operation. Chat can propose either through a `[[JARVIS-PROPOSAL ...]]` line that the Core filters (policy, validation, no marker shown). `gmail.compose` is a new optional scope.
* Proactive engine (`jarvis-core/src/proactive.rs`, rules in `jarvis-domain/src/proactive.rs`): brief, reminders, security watch, anomaly watch, learning from repeated tool failures; all need the Telegram channel and are opt-in; macOS Settings has the switches.
* Verified (Linux, PostgreSQL 16, stand-in Telegram and Google on loopback): `tests/proactive.rs` 4/4, `tests/connectors.rs` 5/5, `tests/proposal.rs`, domain unit tests; clippy `-D warnings`, fmt.
* NOT verified: any call to real Google, Telegram or Tailscale; the Swift and C# changes compile only in CI; the backup age relies on a `backup.created` audit record written by `jarvis-core backup` (earlier backups count as none).
* NOT done: sending or replying to mail, editing or deleting events, Telegram proposals and voice messages, in-app notice channel (needs contract change and regenerated bindings), Windows device-pairing UI, new connectors, developer/cybersecurity mode, isolated browser.

## Read-only network connectors: weather (ADR-044, 2026-12-18)

- **Done:** `SideEffect::NetworkRead`; tool `weather.now` (place → current conditions in Italian) over Open-Meteo geocoding and forecast; each destination is decided and audited by the egress policy before sending; only the place and coordinates rounded to two decimals leave the machine; secrets and invalid places are refused before any byte is sent; excluded from automations and goals; flags `--weather` and `--weather-accept-notice`; grant `tool.weather.now` for the owner.
- **Tests (Linux, PostgreSQL 16):** `weather` 2/2 against a real loopback HTTP server (disabled connector sends nothing, rounded coordinates, bad place, key-shaped place, unknown place), domain unit tests.
- **App:** macOS Settings has a "Meteo" toggle that restarts the Core with `--weather-accept-notice` (Swift unverified here, CI only; Windows runs no local Core).
- **Not done:** no live call to the real Open-Meteo was made; news, web search, GitHub read-only; threat-model entry.
- **Wikipedia search (`wiki.search`):** same class and rules; host `it.wikipedia.org`, purpose `wiki`, registered and enabled together with the weather connectors (same flags and Settings toggle); returns up to three titles with snippets. Test `weather` 3/3 (not registered sends nothing, bad phrase refused, rounded query on the wire). Web search beyond Wikipedia and news feeds are not done.
- **Chat and Telegram:** "che tempo fa a Roma?" and "cerca su Wikipedia Alan Turing" are recognised by a deterministic rule (`intent::lookup_request`), never chosen by the model; the policy gate (`tool.weather.now`, `tool.wiki.search`) and the connector switch still decide, and a refusal is explained in words. Test `conversation` 2/2 (refused without the grant; "not enabled" with the grant and no connector, nothing sent).
- **News (`news.headlines`):** five titles from ANSA's public RSS feed (`www.ansa.it`, purpose `news`, enabled with the same flag and Settings toggle); asked as "ultime notizie" in chat. The feed path was probed once from the build sandbox (HTTP 200, RSS 2.0 with CDATA titles); the Core's own call was tested only against a loopback server. Open-Meteo was not reachable from the build sandbox (proxy), so the weather endpoints are unverified live. The ANSA feed says "for personal use only": fine for this single-owner assistant, not for redistribution.

## GitHub connector with approved writes (ADR-045, 2026-12-19)

- **Done (Core):** pure rules in `jarvis-domain/src/github.rs`; eight tools in `tool.rs`; `jarvis-core/src/github.rs` (reads through `NetworkRead`, writes through the `External` approval path); `http::request_text` (GET/PATCH, GitHub media type, generic `User-Agent: JARVIS`); chat note so the model can propose a write; flags `--github-token-file`, `--github-user`, `--github-accept-notice`, test seam `--github-test-port`.
- **Tests (Linux, PostgreSQL 16, loopback stand-in for GitHub):** `tests/github.rs` 6/6: disabled connector sends nothing; reads carry the token and only the owner's repositories; writes carry exactly the approved fields and repositories are private by default; a pull request GitHub still reports open is not claimed closed; secrets, bad numbers, foreign repositories and a delete tool never leave; token file must be 0600 and never prints; end-to-end through the real binary: foreign repository refused at proposal, ungranted tool refused, nothing sent by a proposal, execute without approval refused, one approval runs once. Domain unit tests; workspace clippy `-D warnings`; `weather`, `connectors`, `chat_tools`, `tools`, `telegram`, `conversation`, `proposal`, `automation` still pass.
- **NOT verified:** no call to the real `api.github.com` was made (the sandbox has no token and none was requested); response shapes follow GitHub's documented REST API. Fine-grained token permissions needed: repository Administration (create), Issues and Pull requests (write).
- **NOT done:** merge, delete, push, branch and settings tools (deliberately absent); Windows has no GitHub setting (it runs no local Core).
- **App (CI-only, not compiled here):** macOS Settings has a "GitHub" card (token into a 0600 file under `secrets`, one login, Core restarted with `--github-token-file --github-user --github-accept-notice`); Windows shows a pairing dialog (`PairDialog.cs`) on the first start without a pairing, instead of asking for the `jarvis-device` command line (address, port, fingerprint and one-time code; saves `connection.json`; the owner reopens the app).
- **Not done in this slice:** Quest GDExtension over `jarvis-link` (needs Godot and an Android toolchain, absent here), further Windows/macOS graphics polish.
- **Chat and Telegram reads:** "mostra i miei repository", "le mie issue aperte su NOME", "pull request aperte di owner/NOME" are recognised by `intent::github_lookup` (deterministic, reads only; a bare name means one of the owner's) and answered through the policy gate like weather. A write is never recognised from plain words.

## Merge, calendar change/delete, mail reply (ADR-045 amended, ADR-046, 2026-12-19)

- **Done:** `github.pull.merge`; `calendar.event.update` and `calendar.event.delete` (event found by exact title and start, must be unique); `gmail.draft.reply` (draft in the thread of the latest message with that subject, to its sender, threading headers; never sent). Chat can propose all of them.
- **Tests (Linux, PostgreSQL 16, loopback stand-ins):** `tests/connectors.rs` 7/7 including ambiguous/missing event (nothing changed), delete by id, patch with exactly the approved fields, reply to the right sender and thread, a quote in the subject refused at proposal; `tests/github.rs` 7/7 including merge and a non-mergeable pull request; domain 145/145; workspace clippy `-D warnings`.
- **NOT verified:** no call to real Google or GitHub. Existing Google sign-ins keep working for update/delete (same scope); mail reply needs both read and compose permission (a new sign-in if only compose was granted).
- **Telegram (C-019, RESOLVED, read-only):** the bot (and any channel that leaves the machine) can now show a proposal with every field and the risk, and says the approval can only be given in the app within 15 minutes; the run waits in the app's list. Mail, calendar and file contents are still never sent to Telegram. `tests/proposal.rs` updated: a remote channel records a run that waits, never executes.

## Folders, agents, Telegram commands, voice (ADR-047, 2026-12-19)

- **Done (Core, tested on Linux):** `fs.mkdir`, `fs.move`, `fs.delete` (to `.cestino`); agents forecaster, devops, secretary, gardener, coder; chat answers no longer carry `[tool · agent]` tags; Telegram menu with `/codice /spiega /riassumi /traduci /agenti` and the earlier commands.
- **Written, NOT run here:** Windows `crash.log` and guarded tray/hotkey; Windows core renderer pipelined per back buffer and opaque (no alpha); optional local XTTS v2 server (`services/xtts`) and clients (`xtts.json`) on macOS and Windows; macOS Telegram activate/pause button; Italian male system voice preferred as fallback. Swift and C# compile only in CI; XTTS was never executed (no model, no audio hardware); the "voice identical to the film" cannot be claimed or verified.
- **Not done:** Settings UI for the XTTS reference file, application launching, STT quality work, macOS navbar move, connector API-key fields beyond Telegram/GitHub.

## Settings from Windows (ADR-048, 2026-12-19)

- **Done (Core, tested on Linux, PostgreSQL 16):** `SettingsService` with validation, owner-only inbox, bound of 8, no token echoed, snapshot from the host app, nothing applied by the Core (`tests/settings.rs`).
- **Written, NOT run here:** macOS inbox watcher, snapshot publishing, approve/refuse list in Settings → Dispositivi remoti; Windows Impostazioni page (workspace, Telegram, GitHub, weather requests; local XTTS card) and `SettingsRules` with a unit test. Swift and C# compile only in CI; the Windows → Mac round trip over real mTLS was never exercised.
- **Not covered:** connector API keys other than Telegram/GitHub; picking a folder on the Mac from Windows (the path is typed).

## Windows Core (ADR-049, slices 1-2, 2026-12-19)
- Done and tested on Linux/PG16: `jarvis-crypto::fsperm`, store host rule, `Daemon::serve_loopback` + `tests/loopback.rs`, `--pg-host/--pg-port/--pg-password-file/--owner-endpoint-file` flags. Unix behaviour unchanged (daemon 28/28, remote 13/13, backup 9/9, settings 1/1).
- Compiled only: `cargo check --target x86_64-pc-windows-gnu -p jarvis-core` clean (lib and binary). Never executed on Windows.
- Slices 3-5 code: DPAPI key (compiled only), `pg_local` (tested on Linux, run on Windows by the CI job), peer sync (tested with two real Cores over mTLS on Linux).
- Not done / unverified: worker sockets on Windows, delta cursor for sync, running the Windows Core end to end (the client wiring is in the Windows app and is only compiled in CI).

## Keyed web search (ADR-050)
- Done: `web.search` (domain parser, Core connector, tool manifest, policy action `tool.web.search`, `forecaster` sub-agent, flags). Tested on Linux with a real loopback server: nothing sent unless enabled, bad phrase refused, key sent once as bearer, 401 and 429 give stable reasons (`web_search` 2/2, domain 2 unit tests).
- Chat and Telegram: "cerca sul web …" / `/web …` is recognised by a deterministic rule (`intent::web_query`, unit-tested), then goes through the policy gate (`tool.web.search`) and the egress policy like the other lookups; the chat path itself has no integration test yet. Windows has a "Ricerca web" card that saves the key in the profile and passes it to the Core (compiled in CI only).
- Not done / unverified: Tavily was never called (no real key here); the macOS and Windows cards are only compiled in CI; news with a key and the generic key list; paid model providers (blocked by the budget decision).
