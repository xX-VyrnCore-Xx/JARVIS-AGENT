# Macos Client

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Implement a native macOS SwiftUI experience and authorized platform integration.

## Related specifications

[EXPERIENCE_ARCHITECTURE](EXPERIENCE_ARCHITECTURE.md) · [DESIGN_SYSTEM](DESIGN_SYSTEM.md) · [COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md) · [PRESENCE_ENGINE](PRESENCE_ENGINE.md) · [VOICE_INTERACTION](VOICE_INTERACTION.md)

## Specification

### REQ-MAC-001 — Native

**Requirement:** Use Swift, advanced SwiftUI, Observation, Swift Concurrency and AppKit bridges; modular Swift packages separate transport, state, features and design.

**Acceptance (AT-MAC-001):** Xcode build and UI smoke test run on macOS.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-MAC-002 — Render

**Requirement:** Use Metal/MetalKit for procedural 3D Core with adaptive quality and reduced-motion fallback.

**Acceptance (AT-MAC-002):** GPU probe selects supported renderer and UI remains responsive when rendering is disabled.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-MAC-003 — Permission

**Requirement:** Use AVFoundation/Speech as appropriate, ScreenCaptureKit and Accessibility API only with explicit OS/owner authorization; distinguish denied and revoked permissions.

**Acceptance (AT-MAC-003):** Revoking screen permission stops capture and updates UI.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-MAC-004 — Secure

**Requirement:** Keychain and LocalAuthentication protect session material and approvals; use approved background service registration, never bypass OS consent.

**Acceptance (AT-MAC-004):** No plaintext session tokens in cache or logs.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-MAC-005 — Worker

**Requirement:** User-session adapter provides approved GUI actions separately from daemon; no assumption that locked or sleeping Mac can perform GUI tasks.

**Acceptance (AT-MAC-005):** Locked-session task is unavailable or safely deferred.

**Target:** M03 · **Evidence status:** NOT_RUN


Suggested packages: JarvisTransport, JarvisDomain, JarvisDesign, JarvisPresence, JarvisFeatures, JarvisPlatform. Signing/notarization and minimum OS validated during native build milestone.

## Design traceability

Q07, Q42

## Voice-first client refinement
Follow [DESKTOP_DASHBOARDS](DESKTOP_DASHBOARDS.md), [VOICE_PIPELINE](VOICE_PIPELINE.md), [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) and [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md). Voice is primary; text chat is fallback. Google settings follow [GOOGLE_OAUTH](../08-integrations/GOOGLE_OAUTH.md).

## Revision 0.3.0 constraints

Implement macOS-specific visual specification and local analytics.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](DASHBOARD_VISUAL_SPEC.md)
