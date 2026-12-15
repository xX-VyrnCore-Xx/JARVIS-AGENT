# Tech Stack

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Record approved technology families and dependency selection rules.

## Related specifications

[ARCHITECTURE](ARCHITECTURE.md) · [MACOS_CLIENT](../07-experience/MACOS_CLIENT.md) · [WINDOWS_CLIENT](../07-experience/WINDOWS_CLIENT.md) · [INFERENCE_GATEWAY](../03-cognition/INFERENCE_GATEWAY.md) · [DEVELOPMENT_GUIDE](../09-engineering/DEVELOPMENT_GUIDE.md)

## Specification

| Layer | Approved technology family |
|---|---|
| Core | Rust, Tokio, Serde, Axum, Tonic |
| AI services | Python, local embeddings, NLP and ML libraries |
| Data | PostgreSQL, pgvector, full-text search, JSONB, relational graph, SQLite cache |
| Contracts | gRPC, Protocol Buffers; optional WebSocket/streaming |
| macOS | Swift, SwiftUI, AppKit, Observation, Metal/MetalKit, Swift Concurrency |
| Windows | C#, .NET LTS, WinUI 3, Windows App SDK, XAML, MVVM, Composition, DirectX 12, HLSL, selective C++/WinRT |
| AI inference | NVIDIA NIM primary, llama.cpp, ONNX Runtime, Metal/CUDA as available |
| Voice | Shared speech adapters: whisper.cpp, ONNX wake detector, VAD/AEC, benchmark-selected no-fee local neural TTS; see [speech registry](../07-experience/SPEECH_MODEL_REGISTRY.md) |
| Tooling proposals | Cargo, uv, Ruff, Pytest, Xcode, SPM, Visual Studio, NuGet, Buf, Docker Compose, OpenTelemetry, GitHub Actions |

### REQ-TEC-001 — Pin

**Requirement:** Pin supported compatible versions and lockfiles after M00 platform probes; do not use floating production dependencies.

**Acceptance (AT-TEC-001):** Fresh build reproduces dependency graph from lockfiles.

**Target:** M00 · **Evidence status:** PASS

### REQ-TEC-002 — Native

**Requirement:** Keep platform-specific code in client/worker adapters; avoid Electron and duplicated cognitive logic.

**Acceptance (AT-TEC-002):** Both native clients consume shared contract fixtures.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-TEC-003 — Validate

**Requirement:** Record compiler, SDK, OS, GPU backend and provider compatibility in a versioned matrix; exact minimum versions are not yet established.

**Acceptance (AT-TEC-003):** CI matrix and hardware probes support each declared platform.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Q41

## Revision 0.3.0 constraints

Local TTS candidates Kokoro/Piper; no paid speech. Claude adapter optional.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](../07-experience/DASHBOARD_VISUAL_SPEC.md)
