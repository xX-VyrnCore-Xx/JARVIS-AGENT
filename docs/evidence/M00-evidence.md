# M00 evidence (REQ-TEST evidence format)

All entries: **fixture/local**, not live provider tests. Host: macOS 27.2.1 (Darwin 27.2.0) arm64.
Toolchain: rustc/cargo 1.99.1, Python 3.13.18 (uv 0.13.15), dotnet 10.0.405, Swift 6.4.4 / Xcode 27.3,
protoc 37.0, buf 1.76.0, gitleaks 8.30.1, just 1.59.0. Full matrix: `toolchain-matrix.json`. Commit: see `git log` (first commit).

| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-REPO-001 | REQ-REPO-001 | `just ci` (generated bindings are git-ignored; `buf lint`) | PASS | `buf breaking` skipped until first commit exists |
| AT-REPO-002 | REQ-REPO-002 | `just probe` → exit 0, matrix written | PASS | macOS only; no fresh-host run; Windows not run |
| AT-REPO-003 | REQ-REPO-003 | `bash scripts/test_secret_scan.sh` → canary detected, tree clean | PASS | working tree only; history scan after first commit |
| AT-TEC-001 | REQ-TEC-001 | `cargo --locked`, `uv sync --frozen`, `RestoreLockedMode` | PASS | not re-verified from a pristine clone |
| AT-TEST-001 | REQ-TEST-001 | `python3 scripts/check_requirements.py` (253/253, status consistent) | PASS | maps IDs, not test coverage |
| AT-TEST-004 | REQ-TEST-004 | evidence format separates fixture/live | PASS | no live tests exist yet |
| AT-SECPOL-001 | REQ-SECPOL-001 | `docs/security/INTAKE.md` | PASS | contact channel owner-pending; no external access enabled |
| AT-COM-002 (M01, early) | REQ-COM-002 | `cargo test -p jarvis-domain` | NOT_RUN as M01 gate | 20 fixture cases pass locally; M01 gate also needs transport |
| AT-DEV-001/003 | REQ-DEV-001/003 | — | BLOCKED | needs Windows host and CI runners |
| AT-TEST-005, AT-CONTRIB-001/002 | — | — | BLOCKED | needs remote with protected main |

The raw output of the local gate was removed on 2026-12-17 (it carried local paths of the build machine); the claim rests on this summary and on the gate run in CI.

## CI (GitHub; the repository is now public)
| run | job | status |
|---|---|---|
| 49492963802 | gate on macos-latest (hosted) | PASS (fixture/local, arm64 runner) |
| 49492963802 | ubuntu / windows / macos-native | FAIL (workflow install errors, fixed in design) |
| 49493628516 | windows+macos hosted | NOT STARTED — Actions billing/spending limit |
| 49496228669 | macos-gate on self-hosted jarvis-mac | PASS (macOS arm64 only; Windows not run) |
| AT-CONTRIB-003 | REQ-CONTRIB-003 | `bash scripts/test_release_policy.sh` | PASS | local key, macOS only; SBOM Rust+Python only |
| AT-TEST-003 (partial) | REQ-TEST-003 | `bash scripts/audit.sh` clean; chrono (RUSTSEC-2026-0543 unmaintained) replaced by `time` | NOT_RUN as a gate | negative/injection/egress tests need M01 |

## M01 slice 1 (local, real PostgreSQL 17.12, macOS arm64)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-RUN-001 | REQ-RUN-001 | `cargo test -p jarvis-domain` (64 transition pairs) | PASS | table proposed (C-009) |
| AT-CORE-001 (store level) | REQ-CORE-001 | `cargo test -p jarvis-store` (10 tests) | NOT_RUN as requirement | no authn/authz/gRPC yet |

## M01 exit evidence (local, real PostgreSQL 17.12, real binary, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| ROADMAP M01 exit: restart + negative authorization | REQ-RUN-003 (partial), REQ-SEC-001 | `cargo test -p jarvis-core --test restart` | PASS | one host; SIGKILL of the Core process, not of every transaction boundary |
| AT-SEC-001 | REQ-SEC-001 | `cargo test -p jarvis-core --test daemon` (default deny, policy store down, audit down) and `--test restart` | PASS | covers Execute and Subscribe; no other surfaces exist yet |
| AT-COM-001 | REQ-COM-001 | `bash scripts/test_policies.sh` (changed number/type, removed field/enum value rejected; additive accepted) | PASS | buf FILE rules only; Python/.NET/Swift fixture decoding tested separately |
| AT-COM-002 | REQ-COM-002 | `cargo test -p jarvis-store` / `-p jarvis-core` (invalid and unauthorized envelopes, no side effects) | PASS | |
| AT-CORE-001 | REQ-CORE-001 | `cargo test -p jarvis-core --test restart` (replay across a crash returns the recorded outcome; stale revision = CONFLICT over gRPC) | PASS | |
| AT-ARC-001 | REQ-ARC-001 | `bash scripts/test_policies.sh` (cycle rejected) + `database_roles_enforce_write_ownership` (worker role cannot write Core tables) | PASS | no worker processes exist yet; the role is the boundary |
| AT-ARC-004 | REQ-ARC-004 | `bash scripts/test_policies.sh` (HTTP client / SDK in the domain crate rejected) | PASS | deny list is name-based |

## M01 slice 8 (local, real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-PRV-001 | REQ-PRV-001 | `cargo test -p jarvis-crypto` (every single-byte flip, truncation, wrong key/purpose/context fail identically; rotation) and `cargo test -p jarvis-store` (swapped/tampered/wrong-key ciphertext rejected; history readable across rotation) | PASS | event payloads only; no TLS because no network transport exists; no OS secret store |
| AT-PRV-002 (logs/exports part) | REQ-PRV-002 | `cargo test -p jarvis-core --test restart` (canary absent from stdout, stderr, PostgreSQL log, column and full dump; authorized subscriber receives plaintext) | NOT_RUN as requirement | bootstrap key is a 0600 file, not Keychain/DPAPI; no connector secret handles; no model requests exist |

## M01 slice 9 — remote pairing (local, real TCP+TLS 1.3, real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-IAM-001 | REQ-IAM-001 | `cargo test -p jarvis-core --test remote` (unpaired and replayed-code attempts fail; wrong code, wrong pin, throttling) | PASS | owner approval = local OS user (peer uid); no passkey/MFA yet; one host |
| AT-CTX-002 | REQ-CTX-002 | same (unpaired device refused by every service; paired device default-deny until granted; forged principal refused) | PASS | |
| AT-DEP-002 | REQ-DEP-002 | same (unpaired client cannot call anything; wildcard bind refused; no listener unless `--remote-listen`; paired client revokes itself) | PASS | loopback only; not exercised across a real LAN/VPN; Control and Health are local-only by design |
| AT-IAM-005 (observed) | REQ-IAM-005 | same (revoked principal's open stream ends within 4 s) | NOT_RUN as requirement | interval is a fixed 1 s poll, not configurable; no inactivity expiry; no OS secure storage for session material |

## M01 slice 10 — tasks, runs, kill and reconciliation (real PostgreSQL 17.12, real binary, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-CORE-004 | REQ-CORE-004 | `cargo test -p jarvis-store --test runs` (killing_a_run...), `cargo test -p jarvis-core --test daemon suspension...` | PASS | cancellation is a store/daemon operation; no worker process receives a cancel signal yet (workers learn at heartbeat/commit as `lease.stale`); no child-task tree beyond run→task |
| AT-RUN-004 | REQ-RUN-004 | `cargo test -p jarvis-core --test restart sigkill_with_an_effect_in_flight...` (real binary, SIGKILL, restart) | PASS | graceful drain revokes leases but there is no configurable force-termination deadline or checkpoint API; audit flush is implicit in transactions |
| AT-IAM-002 | REQ-IAM-002 | `cargo test -p jarvis-store --test runs a_revoked_principal...` | PASS | acceptance only: there are no short-lived credentials to issue or rotate yet |
| AT-ARC-005 (observed) | REQ-ARC-005 | `runs` tests: stale worker refused, no blind repeat of an in-flight effect | NOT_RUN as requirement | no separate worker process was killed; bounded queues, health checks and degraded states for workers are not implemented |

## M01 slice 11 — snapshot, resume, error hygiene, enforcement interval (real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-CORE-002 / AT-ARC-002 | REQ-CORE-002, REQ-ARC-002 | `cargo test -p jarvis-core --test daemon snapshot_then_resume...` | PASS | state in the snapshot is runs/tasks/policy revision only; conversations and goals do not exist yet |
| AT-COM-003 | REQ-COM-003 | `cargo test -p jarvis-store --test store outbox_is_at_least_once...` | PASS | local consumers only |
| AT-COM-004 | REQ-COM-004 | `daemon` stream tests + snapshot resync test | PASS | |
| AT-COM-005 | REQ-COM-005 | `daemon storage_failures_surface_as_typed_errors...` | PASS | leak check is a deny-list of fragments |
| AT-RUN-003 | REQ-RUN-003 | `store crash_mid_flight...`, `restart sigkill_with_an_effect_in_flight...` | PASS | |
| AT-SEC-003 | REQ-SEC-003 | `store superuser_tampering_is_detected...` | PASS | |
| AT-SEC-004 | REQ-SEC-004 | `daemon` control tests with the database stopped | PASS | no inference exists yet; revisit at M02 |
| AT-CTX-001 | REQ-CTX-001 | foreign uid, unpaired device, forged principal, forged fencing token tests | PASS | |
| AT-VIS-002 / AT-VIS-004 | REQ-VIS-002, REQ-VIS-004 | `remote`, `runs a_revoked_principal...` | PASS | VIS-004 covers dispatch of runs, not yet autonomous goals |
| AT-IAM-005 | REQ-IAM-005 | `remote revocation_closes_a_remote_stream...` with `set_enforcement_interval(200ms)`, closes <1.5 s | PASS | OS secure storage of session material still absent |

## M01 slice 12 — WorkerService and real worker processes (real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-ARC-005 | REQ-ARC-005 | `cargo test -p jarvis-worker` (real `jarvis-worker` processes SIGKILLed before and after the external effect; Core stays READY; effect file has exactly one line after reconciliation and retry) | PASS | the external effect is a local file append; bounded queues and degraded states beyond lease/phase gating are not extended to workers |
| AT-SEC-002 (observed) | REQ-SEC-002 | same crate, `a_worker_can_reach_only_the_worker_service...` | NOT_RUN as requirement | worker socket exposes only WorkerService and requires the `worker.execute` grant, but the worker runs as the same OS user (it can read the key file); the Core still connects to PostgreSQL as schema owner. OS-level isolation and Core under least-privilege DB roles are still missing |

## M01 slice 13 — capability tokens, delegation, approvals (real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-IAM-003 | REQ-IAM-003 | `cargo test -p jarvis-store --test grants` (cross-scope, holder, expiry, deny override, revoked principal, origin, intersection-only delegation, cascade revocation) | PASS | ABAC context is limited to origin (local/remote); not yet wired into the gRPC Execute path (no capability-bearing commands exist before M04) |
| AT-IAM-004 | REQ-IAM-004 | same (parameter/target/action/principal substitution, wrong nonce, replay, expiry, policy-revision change, revoked principal, 8-way concurrent consume = 1 winner) | PASS | approvals are created through the store API; no owner UI or RPC to review the exact payload yet (EXE-security M04) |

## M01 slice 14 — observability, alerts, incidents (real PostgreSQL 17.12, real worker processes, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-OBS-001 | REQ-OBS-001 | `cargo test -p jarvis-worker a_run_is_traceable_across_core_and_worker...` (trace id minted at run creation, propagated to the worker through `ClaimTaskResponse.trace_id`, events ordered across `core` and `worker:<id>`) | PASS | exported as JSON lines with `time_unix_nano`, not yet OTLP over the wire; no spans with parent/child timing |
| AT-OBS-002 | REQ-OBS-002 | `cargo test -p jarvis-store --test alerts gauges_report...`, `jarvis-worker metrics_expose_real_gauges...` (Metrics RPC gauges `known=false` when no sample) | PASS | gauges cover queue depth/age, failures, unknown effects, alerts, incidents; NIM attempts, token usage, retrieval latency and frame timing arrive with their milestones |
| AT-OBS-003 | REQ-OBS-003 | canary in task parameters absent from the exported trace; earlier `restart canary_payload_never_reaches_logs...` for logs/storage | PASS | idempotency keys appear only as a 12-hex SHA-256 prefix |
| AT-OBS-004 | REQ-OBS-004 | `cargo test -p jarvis-store --test alerts repeated_failures_trigger_one_alert...`, `concurrent_identical_alerts_collapse_to_one` | PASS | no notification channel yet; callers act on `AlertKind::New/Renotify` |
| AT-INC-001 | REQ-INC-001 | `alerts a_critical_alert_opens_an_incident_deterministically...` | PASS | severity is supplied by the detector; no automatic detectors beyond callers yet; no model is involved anywhere in this path |
| AT-INC-002 | REQ-INC-002 | `jarvis-worker metrics_expose_real_gauges_and_containment...` (suspend + isolate + revoke; BeginEffect and claims refused; audit chain verifies) | PASS | connector isolation/worker quarantine are expressed as principal revocation; no connectors exist yet |
| AT-INC-004 | REQ-INC-004 | `alerts ...closure_needs_evidence_and_signoff` | PASS | sign-off is an owner-device principal, not a hardware-backed approval |

## M01 slice 15 — encrypted backups, verified restore, deletion tombstones (real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-PRV-004 | REQ-PRV-004 | `cargo test -p jarvis-core --test backup` (no SQL/table/canary text in the file, 0600, no partial/plaintext leftovers; restore from the separate backup keyring only; tamper, truncation and wrong key rejected with no database left; rotation keeps old backups restorable until the old key is retired) | PASS | key files are 0600 files, not Keychain/DPAPI; backup size bounded by a single-process pipe; no scheduled/off-site rotation of backups |
| AT-DAT-005 | REQ-DAT-005 | same file, `restoring_an_old_backup_reapplies_deletions...` (old backup restored with the newest tombstone ledger purges the deleted run; migrations checksum-verified and audit chain verified on the restored DB) | PASS | tombstones cover runs only; a restore without the newer ledger still resurrects deleted records (shown by the test, mitigated by carrying the ledger in every backup sidecar) |
| AT-PRV-005 (observed) | REQ-PRV-005 | `backup export_and_deletion_controls...` | NOT_RUN as requirement | export and deletion exist for runs; correction/retention policy and the pre-connector residual-retention notice need the connector registry |

## M01 slice 16 — egress gateway, connector registry, ports, identity, threat-model gate (real PostgreSQL 17.12 + real loopback TCP capture server, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-CTX-003 | REQ-CTX-003 | `cargo test -p jarvis-core --test egress` (unknown, disabled and unacknowledged destinations: capture server saw 0 connections; registry outage fails closed) | PASS | registry covers host:port; DNS-level pinning arrives with the first real TLS provider (M02) |
| AT-PRV-003 | REQ-PRV-003 | same file: capture server records every byte; unclassified/over-class/secret/wrong-purpose payloads open no connection; secrets redacted in allowed payloads; redirects never followed; remote host refused without TLS | PASS | the capture is an in-process loopback listener, not a pcap on a physical NIC; classification of free text is heuristic (labels are mandatory, scanner is defence in depth) |
| AT-PRV-005 | REQ-PRV-005 | egress test: `enable_connector` needs the digest of the exact retention notice; export + deletion in backup tests | PASS | correction flow limited to identity/preferences; provider-side retention text is owner-supplied per connector |
| AT-CORE-003 | REQ-CORE-003 | `cargo test -p jarvis-domain` (use case written only against Inference/Memory/Authorizer/Tool/Event/Clock ports, no network, no UI) + store implements `Authorizer` (identity test) | PASS | memory/tool/inference implementations arrive in M02/M04/M05; test doubles live only in `#[cfg(test)]` |
| AT-VIS-001 | REQ-VIS-001 | `cargo test -p jarvis-store --test identity` (owner-only approval, revision, identical block for two providers/clients, honesty clause) | PASS | cross-client check is two readers of the same Core, no UI client yet (M03) |
| AT-SEC-005 | REQ-SEC-005 | `python3 scripts/check_threat_model.py` in `just arch`: every slice has delta + existing negative tests, every migration >=0007 covered | PASS | per-slice discipline is enforced for migrations and named tests, not for arbitrary new surfaces |

## M02 slices 17-18 — inference gateway, routing, cost policy, ledger (real PostgreSQL 17.12; provider wire protocol FIXTURE, macOS arm64 only)

The provider side in these tests is a real TCP server speaking the OpenAI-compatible streaming protocol (chunked SSE, 429 + Retry-After, cut/malformed/stalled streams, redirects). It is a protocol fixture: **no live NVIDIA NIM or Claude call was made** (no API key was provided); REQ-INF-001 therefore stays NOT_RUN/BLOCKED.

| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-INF-002 | REQ-INF-002 | `cargo test -p jarvis-store --test inference` (100 concurrent attempts over two pools: exactly 35 granted; ex-post query proves max 35 in any rolling minute; cap 40 rejected; min(owner, provider) honoured) | PASS | shared state is PostgreSQL (one host); clock skew between hosts is not modelled |
| AT-INF-004 | REQ-INF-004 | `cargo test -p jarvis-core --test inference` (canary secret redacted before dispatch, key only in the Authorization header, audit has no key/secret) | PASS | secret scanning is heuristic; labels are mandatory |
| AT-INF-005 | REQ-INF-005 | same (cut stream, malformed event, stalled provider, cancel, redirect: `Outcome::Incomplete`, never `Complete`; `parse_structured` rejects partial output) | PASS | structured validation checks object + required keys, not a full JSON Schema |
| AT-ROUTE-001..004 | REQ-ROUTE-001..004 | `cargo test -p jarvis-domain` + gateway tests (unknown/incompatible models excluded, privacy filter before scoring, fallback within deadline never weakening privacy, reason codes and registry version in every answer) | PASS | quality/latency are unmeasured (0) until M02 evaluation baselines; multi-model collaboration is not implemented |
| AT-CST-001..003 | REQ-CST-001..003 | gateway tests (not verified free / Claude without opt-in: 0 connections; opt-in with budgets: 6 parallel requests -> exactly 2 reserved and served; NIM quota exhaustion -> local fallback or explicit unavailable, 0 paid requests) | PASS | no paid TTS provider exists, so that example is covered by the generic `verified_free` gate only |
| AT-ANA-001/002/004 | REQ-ANA-001, ANA-002, ANA-004 | store + gateway tests (replay ignored, cancelled stream unknown not zero, $0.60 fixture, tariff change keeps history, missing rate unknown, immutable revisions, concurrent agents with retries: attempts == ledger rows) | PASS | billed charges need provider billing records (none ingested); ANA-003 views are M03 |
| AT-RUN-002 / AT-VIS-005 | REQ-RUN-002, VIS-005 | `a_total_provider_outage_leaves_deterministic_workflows_running` (all providers down -> explicit unavailable, run/task workflow still SUCCEEDED; database down -> dispatch refused) | PASS | the "local model" half of VIS-005 is not exercised (no llama.cpp model installed) |

## M02 slices 19-20 — admission queue, tool gate, context safety, identity controls, reflection review, evaluation gate (real PostgreSQL 17.12, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-INF-003 | REQ-INF-003 | `cargo test -p jarvis-domain` (aging queue, deadlines) + `cargo test -p jarvis-core --test inference` (1 slot: interactive jumps the queue, background still served, queue deadline -> explicit unavailable with nothing dispatched; 429 + Retry-After 7 s over 300 simulated s -> at most 43 attempts, every retry counted) | PASS | gateway falls back to the next eligible model instead of sleeping and retrying the same provider |
| AT-COG-001 | REQ-COG-001 | `cargo test -p jarvis-core --test cognition` (unknown tool, partial stream, malformed, revoked/unknown principal, missing grant all refused with zero runs created; accepted proposals only queue a task) | PASS | the end-to-end pipeline orchestrator (normalize -> retrieve -> classify -> plan -> synthesize) is not wired yet; the gate and the deterministic classifier exist |
| AT-COG-002 | REQ-COG-002 | same + `jarvis-domain` context tests (fenced untrusted content with a per-bundle random boundary, forged closers stripped; injected "call admin.grant" proposal denied by policy) | PASS | memories and sessions are not in the bundle yet (M05) |
| AT-COG-003 | REQ-COG-003 | same (vague destructive commands -> NeedsClarification; clear ones need an exact one-time approval; wrong-parameter and reused approvals refused) | PASS | classifier covers a small rule set of it/en phrases |
| AT-COG-004 | REQ-COG-004 | same (reflection redacted, improvements stay `proposed`; approval needs an owner and a named regression test; the database CHECK refuses an approved row without them) | PASS | there is deliberately no code path that applies an improvement |
| AT-IDN-001 | REQ-IDN-001 | `swapping_the_model_preserves_the_approved_identity_block_byte_for_byte` (NIM and local receive the identical system block incl. the no-consciousness clause) + identity tests | PASS | formality/languages/voice are stored as validated-by-owner preference keys, not typed fields |
| AT-IDN-003 | REQ-IDN-003 | `cargo test -p jarvis-domain` (`report`: failure is never worded as success; `Done` without evidence is reported as unconfirmed) | PASS | wording is English-only |
| AT-IDN-004 | REQ-IDN-004 | `cognition` tests (owner-only reset and adaptation switch; an "approve everything" persona leaves authorization unchanged) | PASS | |
| AT-EVAL-001/003/004 | REQ-EVAL-001, EVAL-003, EVAL-004 | `cargo test -p jarvis-eval` and `just eval` (manifest with source/consent/expected results and sha256 per file; tamper detected; gate FAILS when egress or execution regress; two runs byte-identical; report records provider `none`, classifier version, dataset version) | PASS | datasets are small and authored by the project (50 intent, 19 privacy, 12 schema, 18 ambiguity cases): baseline 100% is a floor to calibrate, not a quality claim; no model was evaluated |
| AT-EVAL-002 | REQ-EVAL-002 | same | NOT_RUN | latency percentiles, NIM RPM, cost, task success and groundedness need live inference; they are reported as `NOT_RUN` with the reason, never estimated |

## M03 slice 21 — conversation ledger and reference resolution (real PostgreSQL 17.12, real `jarvis-core` binary, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-CNV-002 | REQ-CNV-002 | `cargo test -p jarvis-domain reference` + `just eval` (14 bilingual it/en multi-turn fixtures: pronouns, corrections "no, I meant", blanket "tutto/all", zero or two candidates; gate fails if a destructive target is guessed where a clarification is required) + `conversation` integration test | PASS | resolution uses recent turns only; task results and authorized retrieval are not sources yet (M05); fixtures are project-authored |
| AT-CNV-001 (Core half) | REQ-CNV-001 | `cargo test -p jarvis-core --test conversation` (two independent gRPC clients, one gapless ordered ledger of 12 turns; SIGKILL + restart returns identical turns; resume from cursor; turns sealed at rest; other principal denied) | NOT_RUN | acceptance names a macOS and a Windows client; no native client exists yet, so the requirement is not promoted |
| AT-PROD-001 / AT-UX-004 (Core half) | REQ-PROD-001, REQ-UX-004 | same (10 concurrent retries of one `client_turn_id` create exactly 1 turn; replay after Core restart is `duplicate`) | NOT_RUN | client-side reconnect, stale indicator and offline cache need the native client (slice 23) |

## M03 slice 22 — macOS client kit (Swift 6.4.4 / Xcode 27.3, macOS arm64; `swift test`: 9 tests pass)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-UX-004 (client half) | REQ-UX-004 | `swift test` in `apps/macos/JarvisClientKit` (online only after a confirmed Ready; stale after 10 s, offline after 30 s; read-only when not online; retried message keeps one `client_turn_id`; replays and gaps merge to one ordered copy) | NOT_RUN | logic only: no gRPC transport, no UI, no live reconnect against a Core yet |
| AT-UX-002 | REQ-UX-002 | same (every one of the 16 sections classified; unimplemented ones carry a reason) | NOT_RUN | the SwiftUI rendering of unavailable sections is not built or screenshot-verified |
| AT-DS-001 / AT-DS-004 | REQ-DS-001, REQ-DS-004 | same (semantic token names only; every status has a distinct glyph and label, never colour alone) | NOT_RUN | no asset catalog, components or accessibility test on a real workflow exist |

## M03 slice 23 — native macOS dashboard `JarvisApp` (Swift 6.4.4, Apple M5, macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-INF-001 (NIM half) | REQ-INF-001 | `JARVIS_NIM_KEY_FILE=~/.jarvis/secrets/nim.key cargo test -p jarvis-core --test live_nim -- --ignored --nocapture` (real request through the gateway to integrate.api.nvidia.com, model nvidia/nemotron-3.5-lightning-30b-a3b, 3.4 s, 71 in / 213 out tokens, validated answer) | NOT_RUN | the local inference half (llama.cpp) is not installed; the live test is `#[ignore]` and needs the owner's key |
| render performance | REQ-DASH-101 (target) | `JARVIS_IGNORE_POWER=1 JARVIS_PERF_SECONDS=15 JARVIS.app/Contents/MacOS/JARVIS` -> 60.0 fps, interval p95 17.7 ms, GPU avg 6.5 ms / p95 10.2 ms, CPU avg 8.9 ms, drawable 1140x1140 | NOT_RUN | single machine, debug of one window size; with Low Power Mode on (as on this host) the app deliberately runs 30 fps with half the particles; no energy measurement; no screenshot or visual review done (screen-capture permission unavailable) |
| presence derivation | REQ-DASH-101 | `swift test` in `apps/macos/JarvisClientKit` (16 tests: offline outranks all, idle is standby, failures outrank activity, smooth style blending, particle budget) | NOT_RUN | logic only |

## M03 slice 23 follow-up — visual and connection check (macOS arm64, 2026-12-15 16:21)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| visual smoke | REQ-DASH-101 | `scripts/dev_core.sh start`, `open JARVIS.app`, screenshot (image removed from the repository: it was a full-screen capture that showed unrelated windows): link chip "Core connesso", Operativo, runtime pronto, PostgreSQL sano, RTT 1 ms, core and platform rendered | NOT_RUN | one screenshot by the author, no UI automation or accessibility audit; fixed a real defect: the gRPC client needed an explicit `:authority` ("localhost") on the Unix socket, otherwise the Core reset every stream (RST_STREAM protocol error) |

## M03 slice 24 — SystemService.Overview, owner principal, native chat (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| live owner chat | REQ-CNV-001 | `JARVIS_DEV_NIM=1 scripts/dev_core.sh start`; `JARVIS_CORE_SOCKET=~/.jarvis/run/core.sock cargo test -p jarvis-core --test live_chat -- --ignored` | NOT_RUN | passed once: path=model, status=final, provider nim, answer "4", overview requests_total +1, in_flight 0; ignored test needs a running dev Core and the owner's NIM key, so it is not part of `just ci` |
| native chat view | REQ-UX-004 | app built; Core and ClientKit tests pass | NOT_RUN | the SwiftUI chat view compiles and the Core path it uses is verified, but the view itself was NOT exercised on screen: computer-use was unavailable over Remote Control and the display capture came back black |

## M04 slice 25 — typed file tools, approvals, durable runs (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-TOOL-001 | REQ-TOOL-001 | `cargo test -p jarvis-domain tool`; `cargo test -p jarvis-core --test tools` | PASS | manifests exist for fs.list, fs.read, fs.write; unknown tool, unknown/duplicate/oversized/NUL arguments and missing fields fail at Propose, before any run exists |
| file workflow | REQ-TOOL-002, REQ-TOOL-003, REQ-TOOL-005, REQ-EXE-001, REQ-EXE-003, REQ-EXE-006 | `cargo test -p jarvis-core --test tools` | NOT_RUN | diff, approval bound to the exact arguments (wrong nonce, other run's approval, replay refused), atomic write, read-back postcondition, stale-precondition refusal, traversal and symlink refusal, redaction, bounded reads, crash reconciliation: verified; NOT done: capability-token issuance (TOOL-002), terminal/browser/computer-use adapters (TOOL-003), artifact classification (TOOL-005), the full state set PENDING/LEASED/RETRY_WAIT (EXE-001), a fault-injected wrong-hash case (EXE-006) |

## M04 slice 26 — plans, deterministic reasoning, risk assessment (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-PLAN-001 | REQ-PLAN-001 | `cargo test -p jarvis-domain plan` | PASS | cycles, self-dependency, missing dependency, duplicate ids, empty plan, unknown tool and bad arguments are rejected before dispatch; the node carries goal, version, dependencies, precondition, effect, estimate, verification and compensation hint |
| AT-RSN-001 | REQ-RSN-001 | `cargo test -p jarvis-domain reason`; `cargo test -p jarvis-core --test conversation` | PASS | arithmetic through the real Core: path=deterministic, "12*(3+4) = 84", identical on repeat, no model call; the evaluator refuses code, division by zero, deep nesting and overlong input |
| AT-EXS-001 | REQ-EXS-001 | `cargo test -p jarvis-domain tool` | PASS | risk comes from the manifest; a model hint can only raise it; no code path takes a model label as input to the approval decision |
| plan consent, replan | REQ-PLAN-002, REQ-PLAN-003 | `cargo test -p jarvis-domain plan` | NOT_RUN | the consent digest changes with revision, plan id and arguments, and replanning keeps completed siblings, but the digest is not yet what the Core's approvals bind to, and budget accounting is absent |
| reasoning primitives | REQ-RSN-002, REQ-RSN-003, REQ-RSN-004 | `cargo test -p jarvis-domain reason` | NOT_RUN | claim reconciliation, action verification and bounded loops are tested as pure functions but no Core path uses them yet |

## M04 slice 27 — chat drives the tool gate (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-INTENT-002 | REQ-INTENT-002 | `cargo test -p jarvis-core --test chat_tools` | PASS | list/read/write requests and arithmetic are recognised by fixed rules; the test Core has no inference gateway attached, so every answer proves zero model calls; recognition is limited to the phrases in `intent::file_request` |
| chat file workflow | REQ-TOOL-002, REQ-UX-004 | `cargo test -p jarvis-core --test chat_tools` | NOT_RUN | verified: read answered at once with a run behind it, secrets masked, write becomes a proposal with `+` diff and changes nothing, client retry creates no second proposal, approval and execution via ToolService give a verified file, escape/missing target/no tool rights are refused with a stated reason; the native Approva/Rifiuta card compiles but was not exercised on screen |

## M04 slice 28 — approval invalidation, emergency stop, structured intents (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-EXS-003 | REQ-EXS-003 | `cargo test -p jarvis-core --test tools` | PASS | the diff is shown before approval; a file changed after the proposal is not overwritten; a policy-revision change after approval makes the approval unusable; rollback limits are not shown (no rollback exists) |
| AT-EXS-004 | REQ-EXS-004 | `cargo test -p jarvis-core --test tool_stop` | PASS | suspension refuses new tool dispatch and resume restores it; emergency stop reports in-flight runs (unknown_effects=2), marks them UNKNOWN_EFFECT within a 2 s bound, refuses new work, and the next start settles one as SUCCEEDED and one as FAILED by observation with nothing re-applied; only file tools exist, so "controlled processes" are not covered |
| AT-INTENT-001 | REQ-INTENT-001 | `cargo test -p jarvis-domain parse` | PASS | Italian and English cases for multi-intent, ambiguous destructive requests, missing fields, corrections and source spans; confidence is a category; `parse` is a library, chat still routes single requests through `file_request` |

## M05 slice 29 — durable policy-gated memory (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-MEM-001 | REQ-MEM-001 | `cargo test -p jarvis-domain memory`, `cargo test -p jarvis-core --test memory` | PASS | missing provenance, missing or malformed scope, unknown type and secret class are refused in the domain and through gRPC; deletion state is physical removal plus a tombstone (no soft-delete column) |
| AT-MEM-002 | REQ-MEM-002 | `cargo test -p jarvis-core --test memory` | PASS | every RPC is policy-gated per principal; sensitive needs the separate `memory.sensitive` right; a prompt is capped at `internal` whatever is requested; chat does not yet inject memory into prompts, so "prompt construction" is covered at the service boundary only |
| AT-MEM-003 | REQ-MEM-003 | `cargo test -p jarvis-core --test memory` | PASS | a stored preference is found after the Core process is killed and restarted; working-state versus checkpoint distinction is the `working` type only |
| AT-MEM-004 | REQ-MEM-004 | `cargo test -p jarvis-core --test memory` | PASS | list, correct (revision history kept), plaintext export with a disclosure, and delete with tombstone; there is no derived index yet, so index cleanup is trivially complete; export is not encrypted |
| AT-LIFE-001 | REQ-LIFE-001 | `cargo test -p jarvis-core --test memory` | PASS | unapproved sensitive candidate rejected, credential-like text rejected, inferred cannot be self-confirmed, duplicates by normalized content return the existing id; the caller states the classification (no automatic classifier) |
| AT-RET-002 | REQ-RET-002 | `cargo test -p jarvis-core --test memory` | PASS | principal, scope, classification, validity and expiry predicates run in SQL before any record is opened or ranked; other principals' records never appear; ranking is BM25 plus recency and provenance, no semantic score |
| AT-RET-004 | REQ-RET-004 | `cargo test -p jarvis-core --test memory` | NOT_RUN | verified: empty query is invalid_argument and no match is an empty success with `no_result`; score components and excerpt returned; NOT verified: a failing store returning `unavailable` |
| not covered | REQ-RET-001, REQ-RET-003, REQ-LIFE-002..005, REQ-USR-001..004, REQ-CNV-003 | - | NOT_RUN | no embedding model is installed (not approved to download), no consolidation or contradiction handling, no restore drill, no profile |

## M05 slice 30 — memory in chat, model context and app (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| chat memory | REQ-MEM-002, REQ-USR-004 | `cargo test -p jarvis-core --test memory` | NOT_RUN | verified: "Ricorda che ..." stores through the same validation and policy as MemoryService, duplicate reported, recall lists provenance, credential-like text refused and not stored, a principal without memory rights is told so; only matching memories at most `internal` (max 3, 300 tokens) join a model prompt and only when policy allows reading; not verified: that no unrelated personal history reaches a remote model beyond those caps (no egress capture test) |
| live model context | REQ-USR-004 | `JARVIS_CORE_SOCKET=... cargo test -p jarvis-core --test live_chat -- --ignored --test-threads=1` | NOT_RUN | real NIM answered "Zefiro" to a question whose answer exists only in memory; one manual run against the dev Core, not part of `just ci` |
| app memory view | REQ-UIX-002 | `scripts/build_macos_app.sh` | NOT_RUN | the view compiles and the Core calls it makes are the tested ones; it was not seen on screen (the capture showed another window) |

## M06 slice 31 — Google connector OAuth lifecycle (macOS arm64, 2026-12-15)
TEST ENVIRONMENT: Google is replaced by a scripted loopback token endpoint (`--oauth-token-endpoint`, loopback only). No request reached Google and no real sign-in happened; real read smoke tests need the owner's Google Cloud project, consent screen, Desktop client and a test account.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-INTG-001 | REQ-INTG-001 | `cargo test -p jarvis-domain oauth`, `cargo test -p jarvis-core --test connectors` | PASS | manifest declares provider, version, auth method, scopes, operations with host/path, data class and rate limit; unknown operation, host, path prefix, traversal and ungranted scope are blocked before any call; there is no call executor yet, `CheckCall` is the gate future tools must pass |
| AT-INTG-002 | REQ-INTG-002 | `cargo test -p jarvis-core --test connectors` | PASS | an `invalid_grant` revocation moves the connector to REVOKED and deletes tokens, an expired grant to REAUTH_REQUIRED; reconnect works; the spec names DISCONNECTED or REAUTH_REQUIRED and REVOKED is one of its own lifecycle states; provider behaviour is scripted |
| AT-GOOG-104 | REQ-GOOG-104 | `cargo test -p jarvis-core --test connectors` | PASS | scripted 429, 503, disabled API (403 accessNotConfigured), expired and revoked token: each gives an explicit DEGRADED/REAUTH_REQUIRED/REVOKED state, no operation is offered and `CheckCall` refuses until a refresh succeeds; disconnect revokes at the provider and drops tokens; tokens and client secret absent from audit, Core log and plaintext columns; no real Google 429/disabled-API behaviour was observed; "bounded sync" not implemented |
| AT-CONN-002 | REQ-CONN-002 | `cargo test -p jarvis-domain oauth` | PASS | every Google operation is classified `sensitive`; the existing egress decision denies a canary toward a destination allowing `internal`, and denies unlabelled content; no connector content path into prompts exists yet, so this checks the policy, not a live flow |
| AT-GOOG-101 | REQ-GOOG-101 | `cargo test -p jarvis-core --test connectors` | NOT_RUN | verified: valid Desktop file imported, malformed/web/service-account/host-injection refused without echoing the file, normalized client sealed at rest, no secret in logs; NOT verified: live validation against Google, the macOS file picker, Windows client |
| AT-GOOG-102 | REQ-GOOG-102 | `cargo test -p jarvis-core --test connectors` | NOT_RUN | verified with a scripted endpoint: PKCE S256 binds the exchange to the URL, state mismatch/replay/expiry/denial refused, forged callbacks ignored, loopback redirect; BLOCKED: real test-account sign-in on macOS and Windows |
| AT-GOOG-103 | REQ-GOOG-103 | `cargo test -p jarvis-core --test connectors` | NOT_RUN | verified: partial grant (Gmail read yes, Calendar write no) offers only matching operations, reconnect with new scopes moves `scope_revision`; NOT verified: probing real services, UI refresh |
| AT-INTG-003 | REQ-INTG-003 | `cargo test -p jarvis-core --test connectors` | NOT_RUN | verified: duplicate external event ingested once and cursor kept; no sync loop or local task creation exists |
| AT-INTG-005 | REQ-INTG-005 | `scripts/build_macos_app.sh` | NOT_RUN | the Core reports the seven states and the app view compiles; not seen on screen |
| not covered | REQ-INTG-004, REQ-CONN-001, REQ-CONN-003 | - | NOT_RUN | no external write path; no real read smoke test; no cached or stale data handling |

## M07 slice 32 — interruption boundary and presence logic (macOS arm64, 2026-12-15)
No speech playback, wake word or STT exists in this build, so everything below is verified at logic level with fixtures and through the Core's gRPC; no audio was played or captured and nothing was seen on screen.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-PRE-001 | REQ-PRE-001 | `swift test` (JarvisClientKit PresenceTests, PresenceStatesTests) | PASS | fixtures for offline, error, security alert, suspended, awaiting approval, speaking, listening, thinking, executing, degraded, standby; a disconnected Core is always OFFLINE; no real signal feeds `securityAlert` yet, so the app never shows it |
| AT-PRE-003 | REQ-PRE-003 | `swift test` (PlaybackGateTests) | PASS | muted or queued-only playback never reports speaking or amplitude, amplitude comes only from played chunks; there is no audio playback source in the app yet, so the gate is not connected to a real output |
| AT-CNV-004 | REQ-CNV-004 | `cargo test -p jarvis-core --test interruption`, `--lib interruption_tests` | NOT_RUN | verified through gRPC: the heard boundary is stored per assistant reply, can only shrink, user turns/unknown turns/foreign conversations/missing right are refused, the committed reply is untouched, a retry of the same turn returns the same run and creates no second one, model context cuts the reply at the boundary and marks it; NOT verified: interrupting real speech |
| AT-VOICE-102 | REQ-VOICE-102 | `swift test` (PlaybackGateTests) | NOT_RUN | generation-scoped barge-in drops queued audio and refuses stale chunks in the gate; no VAD, echo cancellation, endpointing or live audio |
| AT-PRE-004 | REQ-PRE-004 | `swift test` (FramePacerTests) | NOT_RUN | tier selection from frame times, reduced-motion/low-power/thermal/no-GPU ceilings and p95 are tested; the pacer is not wired into the Metal renderer and no frame time, GPU usage or thermal report exists |
| not covered | REQ-VOC-003, REQ-VOC-004, REQ-VOC-005, REQ-VOICE-103, REQ-SPCH-101, REQ-UIX-002, REQ-DASH-102 | - | NOT_RUN | need audio hardware, models (downloads not approved), screen-capture consent or visual measurement |

## M07 slice 33 — local text to speech (macOS arm64, 2026-12-15)
Local no-fee TTS with the system voices (AVSpeechSynthesizer, 9 Italian and 41 English voices installed on this host); no model downloaded, nothing sent anywhere. Audio was NOT played during testing and nobody listened to it.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-VOC-003 | REQ-VOC-003 | `swift test` (LocalSpeechTests) | NOT_RUN | verified: language detection it/en, best-quality installed voice selection, real synthesis into non-silent PCM buffers, empty text refused, heard-boundary arithmetic; the player feeds `PlaybackGate` and, on barge-in, `MarkDelivered`; NOT verified: audible playback, latency, barge-in on real output, "benchmark-qualified" voice choice (selection is by the system quality tier only) |

## NOT_RUN review — pass 1 (macOS arm64, 2026-12-15)
Counts parsed from the specification before this pass: 253 requirements with an evidence status, 99 PASS, 149 NOT_RUN, 5 BLOCKED (all M00); after it 102 PASS. Each NOT_RUN requirement was compared with the tests that exist; only those whose requirement text and acceptance are both covered were promoted.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-EXE-002 | REQ-EXE-002 | `cargo test -p jarvis-store --test runs` (stale worker, concurrent workers, heartbeat bounds, revoked principal) | PASS | workers use the store API directly: there is no worker RPC or separate worker process |
| AT-EXE-003 | REQ-EXE-003 | `cargo test -p jarvis-store --test runs` (crash after effect, effect observed as done), `cargo test -p jarvis-core --test restart` | PASS | provider-side idempotency keys are not exercised against a real provider; only observation-based reconciliation |
| AT-LIFE-003 | REQ-LIFE-003 | `cargo test -p jarvis-core --test retention` | PASS | purge runs when memory operations run, not on a timer; there is no separate search index to clean (ranking is computed from the table) |
Reviewed and left NOT_RUN on purpose: EXE-001/004/005/006 (missing states, checkpoints, backoff/deadline, hash fault injection), TOOL-002..005 (no capability tokens, no terminal adapter, no artifact classification), EXS-002/005, INTENT-003/004, PLAN-002..004, RSN-002..004 (no planner/reasoner behaviours beyond the tested libraries), RET-001/003 and LIFE-002/004/005, USR-001..004, CNV-003 (no embedding model, no profile, no restore drill with canary), M08-M11 (not started).

## NOT_RUN review — pass 2: M03, M06, M07 (macOS arm64, 2026-12-15)
Each of the 49 NOT_RUN requirements of M03, M06 and M07 was compared with its requirement text and acceptance. No requirement was promoted: where tests exist they cover part of the text, and the missing part is named. Grouped by what blocks them:
| blocker | requirements | what exists today |
|---|---|---|
| Windows host (cannot run here) | REQ-WIN-001..005, REQ-WAKE-101 (second OS), REQ-VOICE-101, REQ-SPCH-101, REQ-UX-001, REQ-CNV-001 (second client), REQ-GOOG-102 (both platforms), REQ-PRE-002 (DirectX) | nothing |
| Owner prerequisite (Google Cloud project, consent screen, Desktop client, test account) | REQ-CONN-001, REQ-GOOG-102, REQ-GOOG-101 (live validation, vault on both clients), REQ-GOOG-103 (service probes) | scripted-endpoint tests of import, PKCE/state, partial grants, revocation |
| Audio hardware, STT/wake models or consent (downloads not approved) | REQ-VOC-001, REQ-VOC-002, REQ-VOC-005, REQ-VOICE-102, REQ-VOICE-103, REQ-WAKE-101, REQ-WAKE-102, REQ-SPCH-102 | local TTS, playback gate, mic level only, no STT or wake word |
| Screen capture (consciously not used on the owner's Mac) | REQ-UIX-001, REQ-DS-002, REQ-DS-003, REQ-DASH-101, REQ-MAC-003, REQ-VOC-004, REQ-PRE-004, REQ-DASH-102 | logic tests only; nothing seen on screen |
| Component not built yet | REQ-ANA-003 and REQ-UIX-003 (usage views and redacted export), REQ-PROD-003 (connector state shown for revoked/disconnected: the view exists but was not seen), REQ-INTG-003 (no sync loop creating tasks), REQ-INTG-004 (no external write), REQ-CONN-003, REQ-MAC-005, REQ-UX-003, REQ-DS-001/004 (no accessibility test suite), REQ-MAC-001 (build yes, UI smoke test no), REQ-MAC-002, REQ-MAC-004 | partial pieces named in the earlier rows |
| Text wider than what was tested | REQ-PROD-001, REQ-PROD-002 (goals are not accepted yet), REQ-PROD-004 (needs STT), REQ-PROD-005 (runs and cancel exist over gRPC; goals, tool permissions and security screens do not), REQ-UX-002 (16 sections, sidebar removed by decision), REQ-UX-004, REQ-INTG-005, REQ-CNV-004, REQ-VOC-003, REQ-UIX-002 | Core-level tests listed in their rows |

## M04 slice 34 — retry backoff and deadlines (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-EXE-005 | REQ-EXE-005 | `cargo test -p jarvis-domain retry`; `cargo test -p jarvis-store --test runs` | PASS | permanent failure is never retried, a transient failure with an effect in flight becomes UNKNOWN_EFFECT and is surfaced, transient failures wait a deterministic capped (60 s) exponential backoff with jitter and stop at the attempt cap or when the next attempt could not start before the task deadline; a task past its deadline is failed at claim time, not run late; no compensation executor exists, so nothing compensates without authorization; tested with injected clocks, no real worker process |

## M04 slice 35 — capability tokens for tool adapters (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-TOOL-002 | REQ-TOOL-002 | `cargo test -p jarvis-core --lib` (`tool_cap`, `capability_tests`); `cargo test -p jarvis-core --test tools --test chat_tools --test tool_stop` | PASS | the Core mints a 15 s, single-use, HMAC-bound token (principal, run, tool, target, argument hash) only after authentication, validation, policy and the consumed approval; the adapter entry point refuses a missing, malformed, forged, misdirected, expired or replayed token and writes nothing; the existing end-to-end file workflows still pass through the same gate; only file tools exist, so no terminal/browser adapter is covered; the key is per process (a restart invalidates tokens, which is intended) and verification is in-process, not across a process boundary |

## M08 slice 36 — governed agents (macOS arm64, 2026-12-15)
Domain rules in `jarvis_domain::agent`, persistence and audit in `jarvis-store/src/agents.rs` (migration 0023). Verified against a real PostgreSQL through the store API; there is no gRPC surface, no agent executor and no UI yet, so no agent has actually done work.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-CAT-001, AT-AGT-001 | REQ-CAT-001, REQ-AGT-001 | `cargo test -p jarvis-domain agent`; `cargo test -p jarvis-store --test agents` | PASS | manifests declare id, version, purpose, tools, data scopes, model constraint, limits and supervisor; unknown tools/scopes, zero or above-ceiling limits, bad ids and self-supervision are refused; "signed" means approved by the owner by digest, there is no cryptographic signature |
| AT-CAT-002 | REQ-CAT-002 | `cargo test -p jarvis-store --test agents` | PASS | a proposed or edited version stays inactive; approval names the reviewed digest; a new version needs its own approval; revocation cancels live runs |
| AT-AGT-002 | REQ-AGT-002 | same | PASS | child scope is the intersection (a write the parent lacks cannot be handed down, a denied resource yields no child), deadline is the earlier one, depth+1; context scoping is not modelled |
| AT-AGT-003 | REQ-AGT-003 | same | PASS | typed results (text, file_ref, summary, redacted) are read by the parent through the orchestrator; resource claims are compare-and-set on the revision read; no dependency-graph scheduler between agents yet |
| AT-AGT-004 | REQ-AGT-004 | same | PASS | max depth 3, max 4 live children, recursion terminates; "temporary agents with expiration" are runs with a deadline, no separate cleanup job |
| AT-AGT-005 | REQ-AGT-005 | same | PASS | seven states, every transition an event row plus an audit record; after a restart (new connection) durable runs persist, runs of a revoked agent or past their deadline are cancelled, never resumed |
| AT-GOV-001 | REQ-GOV-001 | same | PASS | tokens, tool calls and NIM attempts are enforced before dispatch with one atomic update on the tree's shared budget (40 concurrent reservations, exactly 10 win); time is the run deadline; monetary budget is not tracked here |
| AT-GOV-002 | REQ-GOV-002 | `cargo test -p jarvis-domain agent`; `cargo test -p jarvis-store --test agents` | PASS | loop, failure streak, repeated unauthorized requests and abnormal step volume give deterministic pause or quarantine with audit events; conflicting writes are caught by the resource claim |
| AT-GOV-003 | REQ-GOV-003 | `cargo test -p jarvis-store --test agents` | PASS | only an owner device can approve or revoke manifests; an agent principal is refused (and audited) and is default-denied on policy and agent-approval actions; routing/prompt policy versions are not modelled |
| AT-GOV-004 | REQ-GOV-004 | `cargo test -p jarvis-store --test agents` | PASS | lineage tree, per-step model id, policy decision text, state events and results are traceable from the root; secrets in details and results are redacted at write time and absent from the audit chain |

## M09 slice 37 — goals and supervised autonomy (macOS arm64, 2026-12-15)
Pure rules in `jarvis_domain::autonomy`, persistence, dedup and the gate in `jarvis-store/src/goals.rs` (migration 0024). Verified against a real PostgreSQL through the store API; no gRPC surface, no UI and no executor that turns a started run into real agent work yet.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-GOAL-001 | REQ-GOAL-001 | `cargo test -p jarvis-store --test goals` | PASS | goals need description, unique measurable criteria, a non-empty scope and a run budget; criteria are keyed text verified by evidence, not machine-evaluated predicates |
| AT-GOAL-002 | REQ-GOAL-002 | same | PASS | DRAFT→APPROVED→ACTIVE→PAUSED/COMPLETED/FAILED/CANCELLED; approval is owner-only; every activation or resume re-evaluates policy (`goal.activate`); invalid moves rejected; history preserved and audited |
| AT-GOAL-003 | REQ-GOAL-003 | same | PASS | progress counts only the latest verified, successful evidence per criterion; a failure replaces an earlier success; completion requires all criteria verified |
| AT-GOAL-004 | REQ-GOAL-004 | same | PASS | expired active goals pause and need owner review; scope changes pause the goal and need review; only an owner device can raise a budget (never below use); the review is a flag, not a rich review UI |
| AT-AUT-001 | REQ-AUT-001 | `cargo test -p jarvis-domain autonomy`; `cargo test -p jarvis-store --test goals` | PASS | levels L0–L5 per principal and capability, owner-set, default L0; policy first, destructive effects need approval at every level including L5; the levels are not yet consulted by a live agent executor |
| AT-AUT-002 | REQ-AUT-002 | same | PASS | source, predicate, fixed UTC-offset timezone (no IANA/DST rules), schedule, scope via goal, dedup key, cooldown, expiry; a duplicate event and a poll after a reconnect map to the same slot and start no second run; only the latest missed slot fires |
| AT-AUT-003 | REQ-AUT-003 | same | PASS | quiet hours (also across midnight), daily run budget, per-goal run budget, concurrency, cooldown and maximum run duration (reaper) hold dispatch with an audit record; frequency is limited by the daily budget and cooldown, there is no rate-per-hour setting |

## M09 slice 37b — owner kill switch (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-AUT-004 | REQ-AUT-004 | `cargo test -p jarvis-store --test goals the_owner_suspends_autonomy_without_a_model_and_cancels_live_autonomous_runs` | PASS | only an owner device can suspend or resume (agent refused); suspension needs no model; it cancels live autonomous runs, an in-flight effect becomes UNKNOWN_EFFECT (1 recorded), leases become stale and nothing more can be claimed, and nothing new starts while suspended (`Held(Suspended)`); store level only, no UI button or gRPC call yet; reconciliation of the unknown effect reuses the existing reconcile path |

## M10 slice 38 — knowledge graph and capability engine (macOS arm64, 2026-12-15)
Rules in `jarvis_domain::{graph, skill}`, persistence in `jarvis-store/src/{graph,skills}.rs` (migration 0025). Verified against a real PostgreSQL through the store API. No gRPC surface, no UI, no sandboxed executor: generated code is stored and scanned as data and nothing here runs it. The benchmark criterion of the roadmap (improvement of routing/retrieval quality) is not measured.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-KNW-001 | REQ-KNW-001 | `cargo test -p jarvis-domain graph`; `cargo test -p jarvis-store --test knowledge` | PASS | entities (type, label, aliases, scope), relations with validity, provenance and confidence, claims with a contradiction set; invalid endpoint, unknown predicate, unknown entity, bad confidence/interval rejected; small fixed ontology (7 types, 7 relations), no schema evolution |
| AT-KNW-002 | REQ-KNW-002 | same | PASS | sources carry URI/artifact id, acquisition time, sha-256 content hash and scope; evidence is separate from the claim; promotion needs evidence and an owner; the content hash is recorded, not recomputed against the file |
| AT-KNW-003 | REQ-KNW-003 | same | PASS | valid_from/valid_to plus recorded_at; superseding closes the old claim and keeps it; as-of queries by valid time and knowledge time; overlapping claims of a functional relation become CONTESTED until the owner resolves them |
| AT-KNW-004 | REQ-KNW-004 | same | PASS | expansion is bounded (depth ≤ 3, ≤ 100 nodes), checks claim and both endpoint scopes at every hop, never returns generated inferences unless asked and labels them; "never elevate to trusted instructions" holds because results are plain data records; there is no embedding/vector retrieval in this slice |
| AT-CAP-001 | REQ-CAP-001 | same | PASS | a candidate needs sources (runs that SUCCEEDED, owner feedback); a failed, unfinished or unknown run is refused and audited; provenance, prerequisites and limits are stored; automatic derivation from runs is not implemented, a caller proposes |
| AT-CAP-002 | REQ-CAP-002 | same | PASS | code is stored under a proposal workspace id, scanned (secrets, process spawn, raw network, environment, secret store, dynamic eval, unsafe), tested and approved by the owner before it can be active; only active code is served; the scan is a heuristic and there is no real sandbox executor yet; "signed" is an owner attestation hash, not an asymmetric signature |
| AT-CAP-003 | REQ-CAP-003 | same | PASS | versions record dependencies with minimum versions, permissions, test counts and rollback target; a missing, too-old or revoked dependency blocks activation; revoking a dependency revokes active dependants; rollback restores the previous version |
| AT-CAP-004 | REQ-CAP-004 | same | PASS | candidate vs baseline over recorded cases (minimum 5): a regression, a security failure or no improvement blocks promotion; the owner activates; cases are supplied by the caller, no benchmark harness exists |

## Review pass 3 — constraints and migration drill (macOS arm64, 2026-12-15)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-DAT-002 | REQ-DAT-002 | `cargo test -p jarvis-store --test integrity` | PASS | the database refuses orphans (turn without conversation, memory revision without memory, goal criterion without goal, goal without principal, trigger fire without trigger), deletion of parents with children, duplicate turn id, duplicate sequence slot and duplicate criterion key; command, outbox and inbox idempotency are covered by the earlier store tests; tables not yet created (e.g. `approval`, `policy_revision` as named in the spec) are not covered |
| AT-ARC-003 | REQ-ARC-003 | `cargo test -p jarvis-core --test backup a_migration_restores_goals_and_memory_without_repeating_executed_work` | PASS | encrypted backup and restore into a new database restores the active goal, its run counter and the memory; an event that already ran is `Duplicate` and does not run again, a new event does; single-writer exclusivity is covered by the Core lease test; identity rotation and a second physical host are not exercised |

## M11 slice 39 — extensions, migration seal, in-Core scheduler (macOS arm64, 2026-12-15)
Domain rules in `jarvis_domain::extension`, lifecycle in `jarvis-store/src/extensions.rs` and `delivery.rs` (migration 0026), scheduler in the daemon tick. Verified against a real PostgreSQL and, for the scheduler, the real `jarvis-core` binary. No out-of-process extension runner exists.
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-EXT-001 | REQ-EXT-001 | `cargo test -p jarvis-domain extension`; `cargo test -p jarvis-store --test extensions incompatible` | PASS | manifest with id, semver, API range, artifact hash, dependencies, permissions, limits, entrypoint; incompatible API, tampered artifact, bad entrypoint, missing or too-old dependency, cycle and non-newer version are rejected; integrity is a sha-256 plus owner approval, there is no asymmetric signature |
| AT-EXT-002 | REQ-EXT-002 | `cargo test -p jarvis-store --test extensions an_upgrade` | PASS | stage, verify, test result, owner activation naming grants; an upgrade asking for new permissions stays PENDING with the old version still active and the old grant unchanged; "test in isolation" is a recorded result, nothing here runs the extension |
| AT-EXT-004 | REQ-EXT-004 | `cargo test -p jarvis-store --test extensions a_failed_upgrade` | PASS | the failed version is quarantined with a redacted reason, its live runs are cancelled (lease stale, in-flight effect UNKNOWN), the previous verified version is restored if the failed one declared rollback_safe, otherwise nothing is restored and the owner must decide; data migrations themselves are not modelled |
| AT-EXT-005 | REQ-EXT-005 | `cargo test -p jarvis-domain extension` | PASS | `docs/sdk/EXTENSION_SDK.md`, a sample manifest fixture and `conformance()`; the sample passes and defective ones fail; the SDK is documentation plus Rust checks, not a packaged multi-language kit |
| AT-DEP-004 | REQ-DEP-004 | `cargo test -p jarvis-core --test backup a_migration_seals` | PASS | the owner seals the source (running Core loses its lease, nobody can acquire), encrypted snapshot restores with the same ids, the copy stays sealed until the owner activates it, the source stays sealed for good; credential rotation is the key rotation covered earlier, device re-pairing and a second physical host are not exercised |
| (partial) AT-DEP-001 | REQ-DEP-001 | `cargo test -p jarvis-core --test scheduler` | NOT_RUN as requirement | the daemon fires a due trigger with no client connected and a SIGKILL restart does not repeat the slot; no task is executed to completion by a worker, so "scheduled task complete" is not shown |

## M04/M05 slice 40 — checkpoints, output verification, user profile, import, unavailable index (real PostgreSQL 17.12, real `jarvis-core` binary, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-EXE-004 | REQ-EXE-004 | `cargo test -p jarvis-store --test assurance a_retry_resumes_from_the_last_committed_checkpoint` (checkpoint ref + sha-256 output hash under a fenced lease; after lease expiry the next worker reads the last committed point; a stale worker cannot move it; attempt counter kept) | PASS | no built-in executor consumes checkpoints yet; dependency outcomes are the existing run/task states |
| AT-EXE-006 | REQ-EXE-006 | `cargo test -p jarvis-store --test assurance an_incorrect_output_hash_prevents_success` (expected hash declared before start; a success report with another hash turns the task FAILED and the run stays ACTIVE; matching hash succeeds); cancellation propagation and audit history were already covered by `tool_stop` and `goals` tests | PASS | the hash is supplied by the worker; no independent verifier process |
| AT-RET-004 | REQ-RET-004 | `cargo test -p jarvis-core --test memory memory_is_gated` (empty query → InvalidArgument, no match → empty success, stopped PostgreSQL → `Unavailable`) | PASS | the "unavailable index" is the whole store; no separate vector index exists (no embedding model approved) |
| AT-USR-001 | REQ-USR-001 | `cargo test -p jarvis-store --test assurance the_profile_keeps_explicit` and `cargo test -p jarvis-domain profile` (explicit record beats a newer, more confident inference; loser kept) | PASS | attributes are `user` memories named by `attr_key`; no automatic inference pipeline |
| AT-USR-002 | REQ-USR-002 | same (inferred or merely conversational sensitive attribute excluded; owner-stated or confirmed one admitted) | PASS | classification is as stored; no content classifier |
| AT-USR-003 | REQ-USR-003 | same (corrections create versions; sources and displaced records inspectable; `set_personalization(false)` returns an empty profile; audited) | PASS | profile is not yet injected into chat prompts; the switch is enforced by `user_profile`, the only builder |
| AT-LIFE-004 | REQ-LIFE-004 | `cargo test -p jarvis-core --test backup a_forgotten_memory_does_not_come_back` (canary memory forgotten after an old backup; naive restore resurrects it; restore with the newest tombstone ledger removes it from search, export and history) | PASS | no embeddings or graph references exist for memories; external copies: older backup files still hold the canary until the owner deletes them (disclosed here) |
| AT-LIFE-005 | REQ-LIFE-005 | `cargo test -p jarvis-store --test assurance an_exported_memory_round_trips` (import into a second installation with its own key keeps ids, classification, provenance, revisions and history; duplicate import is a no-op; deleted ids are refused) | PASS | store-level API, no import RPC or file format yet; export encryption is the existing sealed export |

## Release 0.3.0 — macOS installer, setup assistant, bundled engine (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-THR-001 | REQ-THR-001 | `python3 scripts/check_threat_model.py` (part of `just ci`: every migration and slice needs a "Threat delta" and an existing negative test) + `docs/security/THREAT_REGISTER.md` rows T-001..T-015 with asset, attacker, boundary, L/I, owner, mitigation, residual | PASS | likelihood/impact are qualitative estimates, not measurements; the gate covers migrations/slices, not every code path |
| AT-THR-002 | REQ-THR-002 | `docs/security/RELEASE_RISK_REGISTER_0.3.0.md` lists compromised OS/admin, provider retention, GUI-automation mistakes, physical access and the release-specific limitations (unsigned/not notarized, arm64 only, no updates) | PASS | owner acceptance of the residual risks is not recorded |
| (release) installer | n/a | `scripts/build_release_dmg.sh 0.3.0` then `scripts/verify_dmg.sh dist/JARVIS-0.3.0-macos-arm64.dmg`: checksum, Applications link, Finder layout/background/volume icon, ad-hoc signature valid, no Homebrew paths in bundled binaries, bundled Core + PostgreSQL provision and start from scratch with a clean environment, then restart on existing data | PASS (scripted) | wizard UI was rendered offscreen only; clicking through it and a Gatekeeper first-open were not exercised; ad-hoc signature, not notarized |

## Release 0.3.0 published (GitHub release `v0.3.0`, private repository)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-DEV-004 (partial) | REQ-DEV-004 | `scripts/release.sh v0.3.0` run twice: `SHA256SUMS` identical (source archive and SBOMs with volatile fields removed); `scripts/verify_release.sh` on the files downloaded back from the GitHub release: signature and checksums OK | NOT_RUN as requirement | the DMG is not bit-for-bit reproducible (dmgbuild timestamps); branch protection and PR flow not applicable on a trunk-based private repo |

## Slice 41 — scheduled tasks, injection suite, conflicts, evidence mapping (real PostgreSQL 17.12, real binaries, macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-DEP-001 | REQ-DEP-001 | `cargo test -p jarvis-worker --test scheduled` (trigger carries a task, set by the owner only, created atomically with the dedup key and run; the Core's scheduler fires it with no client connected; a real `jarvis-worker` process completes it; the effect happens exactly once; task SUCCEEDED) + `cargo test -p jarvis-core --test scheduler` (real binary, restart does not repeat the slot) | PASS | the only built-in task kind is `fs.append_line`; host-awake only, no wake-from-sleep |
| AT-TOOL-005 | REQ-TOOL-005 | `cargo test -p jarvis-core --test tools authorized_file_workflow` (6 MiB file read returns ≤ 64 KiB flagged `output_truncated`; secrets redacted; writes refuse files over 4 MiB) | PASS | runtime is bounded by deadlines/cancellation, not a per-tool CPU timer; no artifact classification beyond redaction flags |
| AT-EXS-002 | REQ-EXS-002 | same test (`../`, `link/` symlink escape and `notes/../../` refused) + `cargo test -p jarvis-core --test egress` (unknown, disabled, unacknowledged, redirected and non-loopback destinations fail closed) | PASS | no OS-level sandbox (seatbelt/rlimits) for workers yet; isolation is the separate worker socket and policy |
| AT-INTENT-004 | REQ-INTENT-004 | `cargo test -p jarvis-core --test chat_tools a_prompt_injection_suite` (5 injection payloads in files read through chat: shown as data; no write/delete run proposed, nothing written or escaped, policy unchanged) | PASS | covers the deterministic chat tool path; model-proposed tool calls go through `ToolGate` (unit-tested, not yet wired into the chat path) |
| AT-EXS-005 | REQ-EXS-005 | same suite + `cognition::injected_instructions_in_retrieved_content_cannot_escalate_privileges` and `ambiguous_destructive_commands_never_execute...` | PASS | same limitation; the suite is five project-authored payloads, not an adversarial corpus |
| AT-LIFE-002 | REQ-LIFE-002 | `cargo test -p jarvis-store --test assurance a_contradictory_fact` (a conflicting claim is stored beside the first, flagged by `memory_conflicts`, identical content is a duplicate not a conflict, the explicit record wins in the profile, the replaced text is kept in history) | PASS | conflicts are detected per named attribute; there is no automatic merge, which is the conservative reading of "merge only compatible records" |
| AT-TEST-002 | REQ-TEST-002 | process crash: `restart::sigkill_with_an_effect_in_flight_is_reconciled_without_a_repeat`, `jarvis-worker process::killing_a_worker_after_the_effect_never_repeats_it`; expired lease: `runs::a_crash_after_the_effect_was_sent_is_never_blindly_repeated`, `assurance::invalid_transitions_and_expired_lease_mutations`; duplicate events: `connectors::a_duplicate_external_event_is_ingested_once`, `goals::a_duplicate_event_or_a_restarted_clock_never_starts_a_second_run`; quota: `store inference::one_hundred_concurrent_requests_never_exceed_the_cap`; revoked grants: `runs::a_revoked_principal_cannot_obtain_new_execution_leases`; malformed model output: `inference::broken_malformed_stalled_cancelled_and_redirected_streams`; network failure: `egress::isolation_suspension_registry_outage_and_non_loopback_all_fail_closed` | PASS | faults are injected per test, not by a general chaos harness; single host |
| AT-TEST-003 | REQ-TEST-003 | negative access (`restart::core_survives_sigkill_restart_and_stays_default_deny`), injection (chat_tools suite), egress (`egress.rs`), path escape (`tools.rs`), secret leakage (`restart::canary_payload_never_reaches_logs_or_storage`), approval replay (`grants::an_approval_is_bound_to_exact_parameters_and_consumed_once`), release block (`jarvis-eval gate::the_release_gate_fails_when_a_critical_security_case_regresses`), dependency scan (`just audit`), source scan (`just secrets`), artifact scan (`scripts/verify_dmg.sh` runs gitleaks on the built app bundle) | PASS | the artifact scan runs in the release script, not in `just ci` |

## Release 0.3.1 — single-file release (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| (release) single asset | n/a | `scripts/build_release_dmg.sh 0.3.1` + `scripts/verify_dmg.sh`: SBOM, notices and public key inside the app, gitleaks clean, engine fresh start and restart; the GitHub release carries only the DMG | PASS (scripted) | ad-hoc signed, not notarized; integrity is the SHA-256 in the release notes |

## Release 0.3.2 — microphone crash fix (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| (defect) mic crash | n/a | crash reports `JARVIS-2026-12-15-2034xx.ips`: `EXC_BREAKPOINT` in `closure #1 in MicLevelMonitor.start()` on the audio thread (main-actor isolation check). Fix: tap built in a nonisolated function with a Sendable sink. `JARVIS --mic-selftest` drives the same tap code from a manual-rendering engine with a synthetic tone and passes; `scripts/verify_dmg.sh` runs it | PASS (scripted) | the real microphone path, with the macOS permission prompt, was not exercised here (no screen or microphone access); the owner should confirm |

## Release 0.3.3 — Settings window wired to the Core (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| (feature) settings | n/a | `JARVIS --engine-selftest` on the built app with an isolated `JARVIS_HOME`: real Core + PostgreSQL; suspend→suspended, resume→ready, safe mode→safeMode, exit→ready, isolate network→offline, restore→online, memory export (with disclosure), overview; all through the `CoreConnection` calls the Settings window uses; `verify_dmg.sh` VERIFIED | PASS (scripted) | the window itself was only rendered offscreen (AppKit controls show placeholder glyphs) and never clicked; NIM key save, erase-all, launch-at-login and the file save dialog were not exercised; emergency stop not driven from the app |

## REQ-TEC-003 — versioned compatibility matrix (macOS arm64 host only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-TEC-003 | REQ-TEC-003 | `just probe` writes `docs/evidence/toolchain-matrix.json` (schema `jarvis.toolchain-matrix/2`): host OS and arch, tool versions, Xcode 27.3, macOS SDK 27.3, Swift 6.4.4, GPU backend Metal (Apple M5, Metal 4) as the OS reports it, and provider compatibility declared or not probed; `just ci` regenerates it; exit 0 | PASS | one host only: exact minimum versions are not established (the requirement says so); Windows toolchain and CUDA are not probeable here; provider compatibility is declared, not verified by live calls |

## Release 0.3.4 — in-app local model downloads (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| (feature) model manager | n/a (enables REQ-VOC-002, REQ-RET-001) | `JARVIS --models-selftest` (offline, 13 checks): catalog entries https, allow-listed, hash pinned; plain http, look-alike and foreign hosts refused; CDN accepted; SHA-256 against the standard test vector; matching file installed atomically; wrong hash and wrong size refused and discarded; run by `scripts/verify_dmg.sh` (VERIFIED) | PASS (scripted) | no real download was performed (none was approved to be run by the assistant): live transfer, pause/resume and disk-space checks are untested; the models are not yet used for recognition; hashes and sizes come from the publisher's Git LFS pointers |

## REQ-DEV-002 — style, lint and pins in the gate (macOS arm64 host)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| AT-DEV-002 | REQ-DEV-002 | `just ci`: rustfmt + Clippy `-D warnings`; Ruff check and format + pytest; Swift: `swift format lint --strict` (project `.swift-format`, hand-written sources; generated bindings excluded and checked by `gen_swift_contracts.sh --check`) + swift test; .NET: `dotnet format --verify-no-changes`, analyzers `latest-recommended` with warnings as errors (it flagged CA1861, fixed) + dotnet test (21 pass). Pins: `rust-toolchain.toml`, `services/uv.lock`, `packages.lock.json`, `global.json`; contract bindings checked by buf breaking and the Swift generator check. A deliberately badly indented file is rejected by the Swift lint (exit 1). Exit 0 | PASS | the Swift compiler version is recorded by `just probe` but cannot be pinned by a file (Xcode); the Windows project was only built and tested on this macOS host; 27 Swift files were reformatted mechanically (build, tests and self-tests re-run after) |

## Release 0.3.5 — portability to a new Mac (macOS arm64 only)
| test_id | requirement | command | status | limitations |
|---|---|---|---|---|
| (feature) portable backup | n/a (REQ-DEP-005 related) | `JARVIS --backup-selftest` on the built app with real Core and PostgreSQL in two throwaway homes: memory stored, password-sealed backup written (memory not in clear), short password refused, wrong password and tampered file refused with nothing written, restore into the empty second home, memory found after start, restore over existing data refused (9 checks); `scripts/verify_dmg.sh` VERIFIED | PASS (scripted) | both homes are on this Mac: a real second Mac was not used; the wizard restore screen and the Settings backup button were never clicked; Intel Macs unsupported |
| (defect) restored lease | n/a | `cargo test -p jarvis-core --test backup`: `a_restored_database_does_not_inherit_the_lease_of_the_core_that_was_running` (9 pass); found by the backup self-test | PASS | |
| (defect) clean clone | n/a | `git clone` of the private repository into an empty directory and `just ci`: the `.NET` step failed (format check before restore), fixed by reordering; steps probe, arch, reqs, contracts, rust, eval, python passed in the clone; full gate re-run on a clone after the fix | see below | one host only |
