# Native dashboard visual and interaction specification

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Shared semantics, separate aesthetics
Use [dashboard architecture](DESKTOP_DASHBOARDS.md), [design tokens](DESIGN_SYSTEM.md), [conversation](../03-cognition/CONVERSATION_INTELLIGENCE.md) and [analytics](../03-cognition/AI_ANALYTICS.md). Do not use shared web UI. Both dashboards make voice the primary affordance. Real telemetry only, with loading, stale, unavailable and disconnected states.

## macOS — cinematic precision
Reference canvas 1440x900 logical points; 28pt exterior margins, 24pt section gaps. Top 76pt native toolbar: left brand mark and JARVIS wordmark, subtitle PERSONAL INTELLIGENCE; truly centered three-section segmented navigation independent of side widths; right connection, microphone/privacy and settings. Main grid 248pt left / flexible center / 248pt right with 24pt gutters. Three vertically centered cards per side: system health, inference usage, memory; active goals, agent activity, integrations. Large central MetalKit hologram (target 440–520pt diameter), layered orbital rings, depth, soft cyan glow, subtle particles, restrained motion. Under Core: actual voice state, live waveform, latest transcript (two lines), mute/push-to-talk/interrupt and compact text fallback. Bottom status strip shows current task and privacy state. Background #050B13, surfaces #101C2B, edge #263C52, cyan #63DDF5, text #E6F3FF; restrained translucent materials, no excessive glow. SF system typography with 24pt brand, 13pt labels, 11pt metadata, tabular metrics. Native window and menu-bar controls remain available.

## Windows — technical command center
Reference canvas 1600x900 DIPs; 24 DIP outer margins and 16 DIP gaps. Top 80 DIP header: left identity and runtime version, centered command navigation, right device, security and connectivity. Main three-column grid 280 / flexible / 300 DIPs. Left stacked CPU/GPU/runtime, NIM quota and memory; right active agents, workflows and goals, connector health. Central DirectX 12/HLSL Core with geometric segmented concentric rings, volumetric-style depth, directional data paths, restrained reticle grid; target 480–560 DIPs. Below center: audio amplitude, state, short transcript and transport controls. Bottom expandable event strip with real timestamps. Deep navy #080F1A, surfaces #122235, edges #294258, accent #40C7F4; Segoe UI Variable, tabular numerals, crisp 6–10 DIP corners. Use Windows Composition and Mica where supported, solid fallback. Tray provides microphone state and quick mute.

## Adaptive layout and accessibility
At widths below 1180 logical units reduce side columns; below 1000 collapse both to accessible drawers and preserve center voice controls; below 760 use vertical stack, no clipping. Validate 1280x720, 1440x900, 1920x1080, HiDPI and 200% Windows scale. Keyboard order header -> Core controls -> cards -> status; accessible labels for every control; status changes announced without excessive repetition. Contrast target WCAG AA; reduced motion swaps particles for static state symbols; color never sole signal. Render at proposed 60fps, degrade to 30/static when GPU constrained; audio thread independent. No fake numbers or simulated state in production. Screenshot fixtures clearly marked test-only.

## Analytics workspace
Separate page: top range/model selectors, three distinct monetary metrics (actual, calculated, hypothetical), input/output/cache token trend, model table, quota chart, pricing provenance and export. macOS uses spacious cards and native split detail; Windows uses dense sortable grid and inspector pane. No monetary figure shown as actual when it is hypothetical. Empty state offers explanation not random data.

## Visual review gate
Create native screenshot baselines with deterministic test data, owner review of hierarchy and visual identity, native UI automation for real event bindings, contrast and motion checks. Final aesthetics require owner approval on actual rendered clients; this is a specification, not final artwork.

## Normative requirements

### REQ-UIX-001 — Distinct visual hierarchy

**Requirement:** Implement platform-specific layouts, typographic hierarchy, central Core and voice controls.

**Acceptance (AT-UIX-001):** Native screenshot review at reference sizes verifies distinct design, no clipping and accessible controls.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-UIX-002 — Live rendering

**Requirement:** Render state and audio amplitude from real events with graceful GPU fallback.

**Acceptance (AT-UIX-002):** Verify event-to-visual mapping, reduced motion and GPU failure without audio disruption.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-UIX-003 — Analytics workspace

**Requirement:** Implement platform-native analytics views with provenance and distinct cost categories.

**Acceptance (AT-UIX-003):** Inspect real usage fixture on both clients and verify filter, drilldown, empty and unknown states.

**Target:** M03 · **Evidence status:** NOT_RUN
