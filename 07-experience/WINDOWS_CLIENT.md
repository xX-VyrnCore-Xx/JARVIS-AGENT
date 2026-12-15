# Windows Client

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Implement native Windows WinUI 3 experience and authorized platform integration.

## Related specifications

[EXPERIENCE_ARCHITECTURE](EXPERIENCE_ARCHITECTURE.md) · [DESIGN_SYSTEM](DESIGN_SYSTEM.md) · [COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md) · [PRESENCE_ENGINE](PRESENCE_ENGINE.md) · [VOICE_INTERACTION](VOICE_INTERACTION.md)

## Specification

### REQ-WIN-001 — Native

**Requirement:** Use C#, supported .NET LTS, WinUI 3, Windows App SDK, XAML, MVVM and Windows Composition; isolate transport, state and features in projects.

**Acceptance (AT-WIN-001):** Windows CI builds and launches native app.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-WIN-002 — Render

**Requirement:** Use DirectX 12/HLSL with selective C++/WinRT interop; probe GPU and provide lower-cost fallback.

**Acceptance (AT-WIN-002):** Unsupported adapter does not crash client.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-WIN-003 — Permission

**Requirement:** Use WASAPI, UI Automation and Windows Graphics Capture with explicit owner/OS permissions; respect session and integrity boundaries.

**Acceptance (AT-WIN-003):** Denied capture produces explicit unavailable state.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-WIN-004 — Secure

**Requirement:** Use Windows Hello where supported and DPAPI for local session protection; verify signed packages and use least privilege.

**Acceptance (AT-WIN-004):** Session secret cannot be read from plaintext config.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-WIN-005 — Worker

**Requirement:** Separate Windows service from interactive user-session agent; Session 0 does not perform desktop GUI automation.

**Acceptance (AT-WIN-005):** Worker reports unavailable for locked/disconnected desktop.

**Target:** M03 · **Evidence status:** NOT_RUN


Suggested projects: Jarvis.App, Jarvis.Transport, Jarvis.Domain, Jarvis.Design, Jarvis.Presence, Jarvis.Platform. MSIX/installer signing and OS compatibility tested before release.

## Design traceability

Q07, Q43

## Voice-first client refinement
Follow [DESKTOP_DASHBOARDS](DESKTOP_DASHBOARDS.md), [VOICE_PIPELINE](VOICE_PIPELINE.md), [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) and [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md). Voice is primary; text chat is fallback. Google settings follow [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).

## Revision 0.3.0 constraints

Implement Windows-specific visual specification and local analytics.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](DASHBOARD_VISUAL_SPEC.md)
