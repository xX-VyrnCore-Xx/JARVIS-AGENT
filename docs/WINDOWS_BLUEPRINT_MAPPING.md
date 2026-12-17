# Windows master blueprint → JARVIS specifications

Input: the owner's document "J.A.R.V.I.S. Windows — Documento Unico Master" (17 pages, parts 01–04, 40 design answers).
Decision (owner, 2026-12-17): the document is a **product specification to follow**; the architecture stays **native (Swift / C#) + Rust Core + PostgreSQL**.
Windows stays **Windows 11 only** (ADR-030). Where the document and the baseline disagree, see conflict **C-014** in `CONFLICTS.md`.

Status words: DONE = exists and has evidence, PARTIAL, SPEC = only in the specifications, NEW = not specified yet (needs requirements before code).

| Blueprint item | JARVIS target | Milestone | Status |
|---|---|---|---|
| HUD holographic look, animated core, 4 visual states (1.2, 2.5) | `DESKTOP_DASHBOARDS` REQ-DASH-101/102, `DASHBOARD_VISUAL_SPEC` | M03/M07 | PARTIAL (D3D12 / Metal core with states) |
| 3-zone layout: top bar, telemetry column (clock, weather, next events), chat + input dock (2.4, 2.6) | `DASHBOARD_VISUAL_SPEC` | M03 | PARTIAL (80 DIP header with identity + real local clock; 280/flex/300 grid with real Core tiles; narrow window hides the side columns. Weather and events need the M06 connectors and are NOT shown, no placeholder data) |
| Palette and typography tokens (2.2, 2.3) | `DESIGN_SYSTEM` | M03 | The baseline Windows palette (`DASHBOARD_VISUAL_SPEC`: #080F1A / #122235 / #294258 / #40C7F4) is used, not the blueprint's (#050B14, #00E5FF, …): see C-015 |
| Global hotkey Alt+Space, Esc hides to tray (1.2, 4.1) | `EXPERIENCE_ARCHITECTURE` | M03 | PARTIAL (Alt+Space registered with a visible note if taken; Esc hides; tray + hide-to-tray; not run on a real desktop) |
| System tray, autostart, `.exe` installer (1.2, 3.1) | `DEPLOYMENT_SPEC` | M03 | PARTIAL (Inno Setup wizard, tray, hide-to-tray, autostart task; not tested on a real desktop) |
| Wake-word, local Whisper STT, conditional TTS with barge-in (4.1) | `CONVERSATION_INTELLIGENCE`, M07 | M03/M07 | PARTIAL (wake-word + local Whisper + SAPI; barge-in is M07) |
| Hybrid router local (Ollama) / cloud (3.4) | `MODEL_ROUTER`, `INFERENCE_GATEWAY`, `ZERO_COST_POLICY` | M02 | SPEC (cloud limited to the free tier and budgeted Claude) |
| Chat history, long-term memory, RAG on folders (3.3, 4.5) | `MEMORY_ENGINE`, `RETRIEVAL_ENGINE`, `KNOWLEDGE_ENGINE` | M05 | SPEC (conversations done; memory and RAG not built) |
| Windows tools: audio/display, apps/windows, power/network, files, documents, clipboard, screen/OCR, browser, terminal/Git (4.2–4.4, 4.7) | `TOOLS_ENGINE` REQ-TOOL-001…008, `EXECUTION_ENGINE`, ADR-035 | M04 | PARTIAL (Core file tools exist; device tools volume/window layout are specified by REQ-TOOL-006…008 and ADR-035 PROPOSED, not built) |
| Confirmation modal for critical actions, risk levels, audit log (1.1, 4.6, 4.7) | `EXECUTION_SECURITY`, `IDENTITY_ACCESS` | M04 | PARTIAL (Windows "Strumenti" page: confirmation modal with target, risk, exact diff and digest, Annulla by default; run log = the Core's `ListRuns`; the Core already enforces digest-bound approvals; no separate audit viewer) |
| Private-folder blacklist, privacy filter for screen capture (4.4, 4.6) | `CRYPTOGRAPHY_PRIVACY`, `EXECUTION_SECURITY` | M04 | NEW |
| Credentials in Windows Credential Manager / DPAPI (3.5) | `CRYPTOGRAPHY_PRIVACY` | M01/M03 | PARTIAL (device identity under DPAPI; provider keys live in the Core) |
| Plugins folder and MCP clients (3.5, 4.6) | REQ-TOOL-004, M11 extensions | M04/M11 | SPEC |
| Routines (Good morning, Study, Gaming, Close all), triggers, schedules (4.5) | `AUTONOMY_ENGINE`, `GOAL_ENGINE` | M09 | SPEC |
| Study, focus mode, time tracking, email/calendar, phone messaging (4.5) | M06 connectors, `AGENT_CATALOG` | M06 | SPEC for Google; Telegram / focus mode / time tracking NEW |
| Settings panel: API keys, local models, routines editor, memory manager, mic test (2.6, 4.6) | `EXPERIENCE_ARCHITECTURE` | M03+ | PARTIAL (macOS has settings; Windows has no settings page) |
| Idle RAM < 150 MB, models loaded on demand (1.1, 4.6) | `RUNTIME_SPEC` | M03 | NEW: no measurement yet (WinUI + D3D12 + Whisper will need a measured budget) |
| Sidecar heartbeat 3 s and restart with backoff (1.4) | n/a (no Python sidecar) | — | Replaced by the Core link state machine (reconnect with backoff, done) |
| Phases 1–6 and generation order (1.2, 1.3) | `ROADMAP` M03–M09 | — | Mapped above; no separate roadmap is created |

## Proposed order for Windows (owner priorities: tools with confirmation, Alt+Space, 3-zone HUD, memory and routines)

1. HUD layout and Alt+Space / Esc (M03), tokens first checked against `DESIGN_SYSTEM`.
2. Confirmation modal + action log, before any tool (M04 gate).
3. First low-risk typed tools: volume, window layout, file search (M04), each with schema, risk level and negative tests.
4. Memory and routines (M05, M09) once tools run end to end.

Each step is a small PR that cites its requirement IDs; the matrix above is updated with the evidence.

## Device tools (ADR-035, owner option B, 2026-12-17)

Files tools already run in the Core workspace. Tools that act on the Windows PC (volume, window layout) are routed through the Core: it proposes, approves, mints the capability token and audits; the device claims the task, runs an allow-listed adapter and reports a result with read-back.

Build order, each a separate PR:
1. Contract (written): additive `DeviceToolService` (Claim, Report) and `ProposeRequest.device_id` in `core.proto`; allow-list, argument validation and postcondition as pure Rust in `jarvis-domain::device_tool` (7 unit tests, run). Core dispatch built (step 1b, PR with `device_tool_svc.rs`): owner proposes/dispatches on the Core host, device only claims/reports; integration tests pass on Linux. The committed Swift bindings must be regenerated on macOS (`scripts/gen_swift_contracts.sh`, then commit): until then `macos-gate` fails on contract drift.
2. Windows adapters (Core Audio volume, Win32 window placement) with their own validation and tests, then the claim loop in the app. Written; compiled and tested only by `windows-gate`; never run on a real Windows 11.
3. Evidence: contract round trip, negative tests (wrong device, replay, changed arguments), a real run on a Windows 11 desktop.
