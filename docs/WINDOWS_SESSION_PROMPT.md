# Prompt for the Windows session

Paste everything below the line into a new Claude Code session opened on a **Windows 11** machine with this repository cloned
(`git clone https://github.com/xX-VyrnCore-Xx/JARVIS-AGENT`). Written in English so it can be pasted anywhere; the owner speaks
Italian, so talk to the owner in Italian and keep code, comments, identifiers and specs in English.

---

You are continuing JARVIS, a private single-owner voice-first AI ecosystem. The Core (Rust, PostgreSQL) and the macOS client are
done; you are building the **Windows client** (C# / .NET 10 / WinUI 3 / Windows App SDK / DirectX 12). Read first, in this order:
`AGENTS.md`, `apps/windows/README.md`, `07-experience/WINDOWS_CLIENT.md`, `07-experience/DESIGN_SYSTEM.md`,
`07-experience/DASHBOARD_VISUAL_SPEC.md`, `docs/IMPLEMENTATION_STATUS.md`, `09-engineering/DECISIONS.md` (ADR-021, ADR-029, ADR-030),
`docs/security/THREAT_MODEL_DELTAS.md` (slice 46). The specification is the single source of truth; if documents conflict, stop
that work and record it in `docs/CONFLICTS.md`.

## Rules that never bend
- No fake implementations in production paths; test doubles only in clearly marked tests. Never fabricate test results,
  conversation history or analytics. Report what you actually ran (OS, toolchain, command, exit status) and what you could not.
- No secrets in the repo, logs or messages (gitleaks runs in `just ci`; build key-shaped fixtures at runtime). No hardcoded
  credentials. FREE_ONLY: no paid dependency (optional Claude only with explicit owner opt-in and budget).
- No Electron/Tauri/WebView shells: native WinUI 3 only. Follow the existing contracts in `contracts/proto`; do not change the
  Core's behaviour to suit the client without an ADR.
- The owner works on `main` (trunk-based): small vertical slices, commit and push to `main`, no PRs, `just ci` green before each
  push. Commit identity `JARVIS Dev <dev@jarvis.invalid>`; commit messages end with the Co-Authored-By line your harness gives you.
- The project must not depend on this PC: no absolute paths, no untracked files. The owner may reinstall on a new machine.
- Ask the owner only for substantial architectural decisions, missing credentials, destructive operations or real blockers.
- Never screenshot the owner's whole screen; verify UI with tests, logs or offscreen renders you produce yourself.

## What already exists (verified on macOS only; nothing below was ever run on Windows)
- `apps/windows/src/Jarvis.Transport`: generated gRPC clients, device identity (P-256), DPAPI sealing, TLS 1.3 pinned channel,
  pairing. `Jarvis.Cli` (`jarvis-device pair|revoke`). `Jarvis.Domain`: link state, presence derivation, conversation replica +
  outbox, endpointer, playback gate (ported from the macOS ClientKit, with tests).
- The Core accepts TLS 1.3 only, so the client needs Windows 11 / Server 2022 (ADR-030). The macOS box skipped the cross-language
  test `core/crates/jarvis-core/tests/remote.rs::the_dotnet_device_transport_pairs_with_the_real_core_and_is_pinned`.

## State of the Core and the macOS client at release 0.7.1 (read before Step 0)
- Conversations: `ListConversations`, `RenameConversation`, `ArchiveConversation` (+ `include_archived`, `archived` field). There is no deletion by design (append-only ledger); archive instead. `.NET` wrappers exist for list/history/rename/archive (`jarvis-device archive`).
- The Core runs as the least-privilege database role `jarvis_core_runtime` (migration 0031, ADR-031). Irrelevant to the client, but a restore on a new cluster creates it by itself.
- Chat answers mail/calendar questions deterministically through `connector.read` (owner policy); remote devices still only read, never change, connectors.
- macOS voice behaviour to mirror on Windows: replies are short (max three sentences); TTS defaults to **Italian** and uses English only for clearly English text; playback starts after the first synthesized sentence while the rest renders (REQ-VOC latency); the wake word "JARVIS" is an opt-in always-listening mode: local STT on each utterance, everything without the name is dropped, "JARVIS" alone arms the next utterance as the command, the microphone is closed while JARVIS speaks. The pure matcher is `apps/macos/JarvisClientKit/Sources/JarvisClientKit/WakeWord.swift` (port it with the same tests).
- Not yet verified anywhere: live microphone/wake word on real speech, the .NET transport against the real Core (needs TLS 1.3, i.e. Windows 11), real Google reads.

## Step 0 — verify the foundations on Windows (before writing anything new)
1. Install what is missing: .NET 10 SDK, Visual Studio 2026 (or Build Tools) with the WinUI/Windows App SDK workload, protoc/buf
   are NOT needed (Grpc.Tools bundles protoc). Rust + PostgreSQL are only needed if you run the Core on this PC.
2. `dotnet test apps/windows/tests/Jarvis.Transport.Tests` and `Jarvis.Domain.Tests`, `Jarvis.Contracts.Tests`. The DPAPI test
   must run (not skip). Run `dotnet format --verify-no-changes`.
3. Pair with the Core on the owner's Mac. The owner enables the listener in the Mac app (Settings → Dispositivi remoti: pick the
   Mac's LAN address, port 7443), taps "Crea codice", and gives you the server fingerprint and the 6-digit code. Then
   `dotnet run --project apps/windows/src/Jarvis.Cli -- pair --host <mac-ip> --port 7443 --fingerprint <sha256> --code <code> --identity-dir <dir>`.
   The device is now bound to the owner's principal (`local-owner`). Record the real result.
4. Fix anything that fails and add a regression test. SChannel/TLS differences from macOS are the likeliest surprises.

## Step 1 — shared history (the owner's explicit goal: same conversations on both clients)
`Jarvis.Transport.ConversationClient` and `jarvis-device conversations|history|rename` already wrap these calls (compiled, never run on Windows). Use `ConversationService.ListConversations` (newest first, paged by `before`), `List` (turns) and `Ask` (idempotent by
`client_turn_id`). The Core, not the device, holds history, so on a new install adopt the newest conversation and offer a history
list exactly like the macOS "Cronologia" menu. Goals, triggers and the autonomy state are readable remotely but never writable (`GoalsReader`, `jarvis-device goals`; ADR-029, slice 48). Non-sensitive memories are readable too (`MemoryService.Search/List`; sensitive ones never leave the Core host; slice 49) but no .NET wrapper exists yet. Connector status, tool runs, agents, security (audit/incidents/devices) and dashboard facts (`SystemService.Overview`, policy `system.read`) are readable too (slice 50); every change stays on the Core host. No .NET wrappers exist for those yet. If
the owner wants them on Windows, propose the smallest slice that exposes one more owner service to paired devices through
`authorize_principal` (default-deny policy, negative tests, threat-model slice) and ask for approval before widening the listener.

## Step 2 — the client, in vertical slices
Projects per the spec: `Jarvis.App` (WinUI 3, MVVM), `Jarvis.Transport`, `Jarvis.Domain`, `Jarvis.Design`, `Jarvis.Presence`,
`Jarvis.Platform`. Suggested order, each slice shipped only with tests and a green gate: (1) app shell + connection state from
`Jarvis.Domain.ConnectionModel`, Italian UI, navigation = `Section`/`Capabilities`; (2) chat with history, offline cache and the
outbox; (3) dashboard from `SystemService`/`EventService` facts when exposed; (4) the holographic core in DirectX 12/HLSL with
the same states and style table as `apps/macos/.../Presence/*` (voice ripples driven by real playback level, a state-change
wave; GPU probe and a cheaper fallback: REQ-WIN-002); (5) voice: WASAPI capture/playback, local STT/TTS candidates from
`07-experience/SPEECH_MODEL_REGISTRY.md` (model downloads only by the owner through an in-app downloader); (6) Windows Hello,
DPAPI, MSIX packaging/signing, a service vs interactive-agent split (REQ-WIN-003..005).
Mark each REQ-WIN line's evidence honestly in `docs/IMPLEMENTATION_STATUS.md`; keep NOT_RUN where nothing was executed.

## Finish each session with
Updated `CHANGELOG.md`, `docs/IMPLEMENTATION_STATUS.md`, relevant specs/ADRs; `just ci` result; a plain list of what was verified
on Windows, what was not, and the next slice. Talk to the owner in Italian.
