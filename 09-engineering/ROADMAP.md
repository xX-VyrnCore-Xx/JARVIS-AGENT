# Roadmap

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Sequence delivery into usable, tested vertical slices.

## Related specifications

[ARCHITECTURE](../02-architecture/ARCHITECTURE.md) · [REQUIREMENTS](../01-foundation/REQUIREMENTS.md) · [TESTING_STRATEGY](TESTING_STRATEGY.md) · [DEVELOPMENT_GUIDE](DEVELOPMENT_GUIDE.md)

## Specification

Milestones are ordered gates, not calendar commitments. Each slice must include security, persistence where applicable, tests and observability. No scope is complete merely because files compile.

| Milestone | Scope | Exit evidence |
|---|---|---|
| M00 Foundation | Private repo, workspaces, toolchain probes, contracts, CI, threat model | Reproducible bootstrap and contract check on target hosts |
| M01 Core Runtime | Daemon, database, command handling, policy, health, recovery | Restart and negative authorization integration test |
| M02 Functional Intelligence | Real NIM, local simple inference, streaming responses and text fallback, rate limiter, free-only policy, optional budgeted Claude and usage ledger | Authorized live inference and concurrent quota, budget reservation and cost arithmetic tests |
| M03 Native Desktop | SwiftUI and WinUI voice-first clients, authenticated Core connection, initial native background wake, local speech, persistent conversation ledger and native analytics | Both native smoke tests, background Hey Jarvis, real STT/TTS turn, fallback chat, cross-client multi-turn continuity, analytics and reconnect evidence |
| M04 Operational Intelligence | Typed file tools, execution, planning, verification | Authorized file workflow with diff, approval and postcondition |
| M05 Persistent Memory | Nine memory types progressively, retrieval, lifecycle | Recall after restart and deletion/restore test |
| M06 Connected Ecosystem | GitHub, Google JSON/OAuth and dynamic capability refresh, web, weather, maps/location | Real authorized connector smoke tests and revocation |
| M07 Voice & Presence | Full-duplex speech, benchmark-qualified STT/TTS, follow-up, echo cancellation and native 3D rendering | Voice interruption and actual telemetry visualization |
| M08 Multi-Agent | Scoped agents, delegation, parallelism and governance | Multi-agent goal with bounded budget and verified result |
| M09 Supervised Autonomy | Persistent goals, triggers, scheduling and override | Restart-safe scheduled goal and kill-switch test |
| M10 Advanced Intelligence | Graph, feedback, skills, routing optimization | Benchmark improvement with no security regression |
| M11 Platform Maturity | Extensions/SDK, private server migration, hardening | Signed extension, restore/migration and release evidence |

First useful release spans M01–M07 with a limited verified capability set. M00 begins with an end-to-end scaffold, not every future service. High-risk spikes: native permission boundaries, DirectX/Metal rendering, voice latency, provider quotas and external write reconciliation. A failed spike changes the relevant ADR or narrows the supported capability; never bypass OS policy.

## Design traceability

Q50

M05 additionally gates context summarization and deletion propagation. M07 gates interruption continuity and native visual polish. All milestones enforce [zero cost policy](../03-cognition/ZERO_COST_POLICY.md).
