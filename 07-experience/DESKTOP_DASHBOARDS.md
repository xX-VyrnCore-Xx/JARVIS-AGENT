# Native desktop dashboards

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Layout specification
[DESIGN_SYSTEM](DESIGN_SYSTEM.md) · [MACOS_CLIENT](MACOS_CLIENT.md) · [WINDOWS_CLIENT](WINDOWS_CLIENT.md) · [VOICE_PIPELINE](VOICE_PIPELINE.md) · [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).

Both clients launch into a voice-first Overview rather than a chat timeline. Header: identity left, centered navigation, connection/privacy and device controls right. Center: large procedural holographic Core, real state label, live audio waveform and short transcript. Side panels: left system/inference/memory; right goals/agents/integrations; panels align vertically and collapse responsively. Bottom: microphone mute, push-to-talk, interrupt, audio device picker, compact text fallback and current task status. Dedicated conversation screen preserves transcripts, attachments and results. Security approval overlay displays exact target/action and requires supported strong approval; spoken yes alone is insufficient for critical actions. Integrations screen includes Google import wizard, selected scopes, account, health, last sync, reconnect and disconnect. All telemetry sourced from actual events; unknown/stale/unavailable states explicit.

macOS: SwiftUI navigation split views and custom centered toolbar, spacious cinematic surfaces, MetalKit Core, restrained cyan highlights, menu bar quick controls and keyboard shortcuts. Windows: WinUI 3 adaptive NavigationView/custom header, technical command center with Windows Composition/Mica where supported, DirectX/HLSL Core, tray controls and denser optional telemetry. Distinct layouts and components, shared semantic state tokens and protocol. Never embed a web dashboard as the primary native UI. Respect reduced motion, contrast, keyboard navigation, screen readers and DPI scaling. Audio controls reachable even when renderer is disabled. Layout prototypes at 1280x720, 1920x1080 and HiDPI; test small windows and 200% scale. Proposed target 60 fps on supported hardware with adaptive 30 fps/static fallback; audio thread never blocked by rendering. No claim that these are final visual mockups.

### REQ-DASH-101 — Native voice dashboards

**Requirement:** Ship distinct polished native voice-first dashboards with accessible audio controls, real Core state and fallback chat.

**Acceptance (AT-DASH-101):** Run native screenshots and UI tests at target sizes; verify no overlap and real voice states, stale states, mute and text fallback.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-DASH-102 — Presence polish

**Requirement:** Deliver procedural 3D Core with real amplitude and operational states, adaptive GPU workload and reduced motion.

**Acceptance (AT-DASH-102):** Measure frame time and audio underruns during real speech; verify fallback with GPU unavailable.

**Target:** M07 · **Evidence status:** NOT_RUN

## Revision 0.3.0 constraints

Detailed visual specification supersedes earlier layout defaults.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](DASHBOARD_VISUAL_SPEC.md)
