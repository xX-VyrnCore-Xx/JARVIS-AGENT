# Decisions

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Maintain accepted design choices and proposed engineering defaults.

## Related specifications

[VISION](../01-foundation/VISION.md) · [ARCHITECTURE](../02-architecture/ARCHITECTURE.md) · [TECH_STACK](../02-architecture/TECH_STACK.md) · [ROADMAP](ROADMAP.md) · [REQUIREMENTS](../01-foundation/REQUIREMENTS.md)

## Specification

Status: ACCEPTED means owner approved the design choice; PROPOSED means an engineering default introduced in this baseline requiring validation. Supersede rather than erase decisions.

| ADR | Status | Decision | Rationale / tradeoff |
|---|---|---|---|
| ADR-001 | ACCEPTED | Greenfield private single-owner system | No legacy code dependency; not commercial SaaS |
| ADR-002 | ACCEPTED | Rust-first modular Core and Python AI services | Isolation and typed boundaries; multi-language build complexity |
| ADR-003 | ACCEPTED | Native SwiftUI/Metal and WinUI/DirectX clients | Platform-specific UX; two independent UI test paths |
| ADR-004 | ACCEPTED | NVIDIA NIM primary, local simple inference | Quality and portability; remote privacy and quota constraints |
| ADR-005 | ACCEPTED | Global NIM cap strictly below 40 RPM | Owner requirement; throughput constrained |
| ADR-006 | ACCEPTED | PostgreSQL, pgvector, relational graph | Consolidated persistence; later extraction only when justified |
| ADR-007 | ACCEPTED | Hybrid agents with supervised autonomy | Flexible delegation; deterministic security required |
| ADR-008 | ACCEPTED | Nine memory types and lifecycle | Persistent context; retention and deletion complexity |
| ADR-009 | ACCEPTED | Default deny, scoped identity, egress controls | Containment over convenience |
| ADR-010 | ACCEPTED | Local-first deployment with migration path | One authoritative Core; availability depends on host |
| ADR-011 | ACCEPTED | Private monorepo and incremental vertical slices | Shared contracts; coordinated release gates |
| ADR-012 | PROPOSED | Initial NIM cap 35 RPM, rolling 60s | Headroom; adjust downward to provider limit |
| ADR-013 | PROPOSED | Outbox/inbox, lease fencing and reconciliation | At-least-once delivery; no universal exactly-once effect |
| ADR-014 | PROPOSED | RPO 24h/RTO 4h and native performance targets | Initial measurable goals; validate on hardware |
| ADR-015 | PROPOSED | Agent depth 3/fan-out 4 and initial evaluation thresholds | Bound resource use; tune from benchmarks |
| ADR-016 | PROPOSED | Risk/data classes and initial catalog details | Concrete security defaults; owner can tighten |

| ADR-017 | ACCEPTED | Voice-first with local Hey Jarvis and text fallback | Owner revision 0.2.0; privacy and native session limits |
| ADR-018 | ACCEPTED | Google Desktop JSON import and live capability reconciliation | Owner revision 0.2.0; least privilege |
| ADR-019 | SUPERSEDED | Speech candidates and dashboard layout | See ADR-020–023 |
| ADR-020 | ACCEPTED | Free-only default; optional owner-budgeted Claude only | No mandatory paid services |
| ADR-021 | ACCEPTED | Persistent voice-first conversation continuity | Shared cross-client context |
| ADR-022 | ACCEPTED | Per-model usage and Claude equivalent analytics | Separate actual from hypothetical |
| ADR-023 | PROPOSED | Local speech candidates and detailed native visual design | Benchmark and owner review required |
| ADR-024 | ACCEPTED | M00 toolchain: Rust 1.99.1 (edition 2024), Python 3.13, .NET 10, Swift 6.4/Xcode 27.3, buf, protoc 37 | Owner-approved 2026-12-15; probed on macOS arm64 only, Windows unverified; docs/CONFLICTS.md C-005 |
| ADR-025 | ACCEPTED | Behavioral ATs of REQ-CTX-001/002/003 and REQ-VIS-001…005 retargeted M00→M01 | Need Core runtime/IAM; owner-approved 2026-12-15 (CONFLICTS C-002) |
| ADR-026 | SUPERSEDED by ADR-034 | CI runs on owner-controlled self-hosted runners (macOS now, Windows VM later); no quota evasion, repo stays private | Free; runner host is trusted code-execution surface (docs/ci/RUNNERS.md) |
| ADR-027 | ACCEPTED | M00 gate closed with documented BLOCKED/NOT_RUN items (Windows host, branch protection, behavioral security ATs deferred to M01+) so M01 may start | Owner instruction 2026-12-15 ("Concludi la M00 e procedi con la M1"); every waived item stays tracked in docs/IMPLEMENTATION_STATUS.md |
| ADR-028 | ACCEPTED | M01 gate closed with documented NOT_RUN/BLOCKED items; M02 and M03 proceed in parallel with remaining M01 work, each slice shipping only with a green `just ci` | Owner instruction 2026-12-15 ("Procedi a completare la M01 e procedi fino alla M03 in completa autonomia"); resolves CONFLICTS C-012; every waived item stays tracked in docs/IMPLEMENTATION_STATUS.md and the register keeps NOT_RUN where evidence is missing |
| ADR-029 | ACCEPTED | Multi-device continuity: one Core is the single source of truth; additional clients (Windows) pair through the remote listener as the owner's principal and read history, settings and goals from the Core, never from a device copy | Owner request 2026-12-16; extends ADR-021. Two independent Cores are NOT merged (no conflict-resolution protocol); a device sees what the Core host holds, so the Core host must be on and reachable. `ConversationService.ListConversations` added; goals, triggers and the autonomy state are readable by paired devices, never writable (0.5.2); non-sensitive memories are readable by paired devices, never writable (0.5.3); connectors (status), tool runs, agents, security (audit, incidents, devices) and the dashboard facts are readable (0.6.0); every change, mailbox reads and device revocation stay on the Core host. Owner approval of read-only exposure: 2026-12-16. **Strict carve-out (2026-12-17, owner choice, ADR-035):** a paired device may additionally `Claim` and `Report` device tasks that the Core host owner created for that exact device; it still cannot propose, approve, execute or cancel anything |
| ADR-030 | PROPOSED | Windows client requires Windows 11 / Server 2022 (SChannel TLS 1.3) because the Core listener accepts TLS 1.3 only | Found while building Jarvis.Transport; a Windows 10 mode would need its own security review; owner decision pending |
| ADR-031 | ACCEPTED | The running Core connects as `jarvis_core_runtime` (union of the core, security and worker service roles; no DDL, no DELETE, no rewrite of the ledger or audit chain); migrations run through a separate owner connection | Closes the M04 carry-over of REQ-DAT-001. A bug or injection in the Core can no longer drop or rewrite history; the owner credential stays in-process for migrations only. Per-service connection split (separate worker process role) remains later |
| ADR-032 | PROPOSED | The Windows client reaches Direct3D 12 through Vortice.Windows (MIT, NuGet: Vortice.Direct3D12/DXGI/D3DCompiler 3.9.0) from C#, compiling the HLSL at start with the system `d3dcompiler_47`; no C++/WinRT layer yet | FREE_ONLY, builds with the `dotnet` CLI without Visual Studio, keeps one language. REQ-WIN-002 names "selective C++/WinRT interop": add it only if a measured need appears. Third-party dependency to review before release (owner decision pending) |
| ADR-033 | PROPOSED | The Windows client does voice with NAudio 2.2.1 (MIT, WASAPI), Whisper.net 1.9.1 + Whisper.net.Runtime (MIT, whisper.cpp, CPU) for local STT over an owner-downloaded ggml model pinned by SHA-256, and System.Speech (SAPI) as the offline TTS fallback; models download only after the owner confirms in the app | FREE_ONLY, fully local (SPEECH_MODEL_REGISTRY fallback chain: qualified local engine → OS speech → text). Kokoro/Piper neural TTS and the ONNX wake-word detector are not yet built; Whisper models are quantized candidates not yet measured on this PC. Third-party dependencies to review before release (owner decision pending) |
| ADR-034 | ACCEPTED | CI runs on GitHub-hosted runners (`macos-latest`, `windows-latest`); no self-hosted runner is registered or documented; the repository is made public temporarily by the owner when releases are built | Owner decision 2026-12-16. Removes the runner-host remote-code-execution surface; Windows gets a real CI job (REQ-DEV-001/003, REQ-WIN-001 evidence still needs a green run). The workflow in this form has not run yet |
| ADR-035 | ACCEPTED | Tools that act on a paired device (volume, window layout on Windows) go through the Core: the Core proposes, approves, mints a capability token bound to run/tool/device/arguments and audits; the device claims the task over its existing mutually authenticated channel, runs an allow-listed local adapter and reports a result with read-back. Alternative rejected: client-only tools with a local log (no Core policy, no Core audit chain, no bound approval). | Owner choice 2026-12-17 (option B). Core dispatch implemented 2026-12-17 (owner proposes/dispatches on the Core host; device claims/reports under ADR-029's strict carve-out; low risk only). Still needs Swift bindings regenerated on macOS, Windows adapters (Core Audio, Win32 window placement); REQ-TOOL-006..008; Windows 11 only |
| ADR-036 | PROPOSED | The orchestrator picks the NIM model per task from a measured registry: `scripts/bench_models.py` scores each invocable model on the dataset's validation split (few-shot from train, never test) and the Core loads quality (field accuracy) and median latency via `--nim-models-file`; complex tasks rank by exact quality, simple tasks by 10-point quality band then latency; only models that answered every request are registered; no figure is estimated | Owner request 2026-12-17; a model listed by the API may still be unusable for the key (two returned 404), so listing is not availability. Router change in `jarvis-domain::inference::route` (existing local/NIM/Claude ordering and all privacy, cost and quota filters unchanged). Quality is a small-sample relative ranking, not an absolute capability score. |
| ADR-037 | PROPOSED | Local embeddings: new crate `jarvis-embed` runs `intfloat/multilingual-e5-small` (MIT, 384 dimensions, multilingual incl. Italian) on candle 0.11 (Apache-2.0/MIT) and tokenizers (Apache-2.0), CPU only, no network; weights (471 MB) are downloaded once by `scripts/fetch_embedding_model.sh` at a pinned revision and refused unless SHA-256 matches | Owner request 2026-12-17 (free, local-first). First use: dataset calibration and contamination report (`jarvis-eval dataset semantic`); memory search is NOT yet switched to it. Model license verified from the Hub model card (MIT); candle and tokenizers licenses taken from crates.io metadata, not independently reviewed. Cosines of e5 are compressed (0.86-0.92 here), so absolute thresholds are unreliable. Supply chain: `cargo audit --deny warnings` flags `paste` 1.0.15 (RUSTSEC-2024-0436, unmaintained, not a vulnerability; compile-time proc-macro via candle->gemm); it is the only exception, listed with its reason in `core/.cargo/audit.toml`. |
| ADR-038 | PROPOSED | The keyring file can be wrapped (XChaCha20-Poly1305, AAD `jarvis-keyring-v1`, magic `JKR1`) under a random 32-byte key-encryption key held in the macOS Keychain (`security-framework` 3.7.0, MIT/Apache-2.0, built on macOS only); `jarvis-core wrap-keys <path>` migrates a plaintext keyring in place after reading it back; the daemon opens either form, warns on plaintext and fails closed when a wrapped file meets a platform without a secret store | Closes the "key file sits next to the data it protects" gap (REQ-PRV-002) | Keychain access is NOT verified on this Linux host: only the wrap/unwrap format, tamper and wrong-key behavior and the fail-closed path are tested here; the macOS code compiles only in macOS CI and has never run. Windows DPAPI is not implemented (the Core does not run on Windows). A lost Keychain item makes the wrapped keyring, and so every sealed row, unreadable: back it up separately. |

For each new ADR record context, alternatives, decision, consequences, requirement IDs, validation, owner and date. Exact dependency versions, OS minima, hardware targets, provider model IDs, pricing and live quota remain open until validated. No external API or hardware verification has been performed by this documentation delivery.

## Design traceability

Q47
