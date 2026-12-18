# JARVIS for Meta Quest 3

Status: **project skeleton, never built, never run on a headset.** Decision record: ADR-043 in `09-engineering/DECISIONS.md`.

## What exists

| File | What it is |
|---|---|
| `project.godot` | Godot 4.4 project: OpenXR on, mobile renderer, transparent background (passthrough), hand tracking |
| `scenes/main.tscn`, `scripts/main.gd` | Starts OpenXR, asks for passthrough, places the core and a status label in the room |
| `scripts/core_orb.gd`, `shaders/orb.gdshader` | The holographic core with the eleven states of the other clients (it shows a state it is given) |
| `scripts/hand_input.gd` | Pinch detection from OpenXR hand tracking |
| `export_presets.cfg.example` | Template for the Android export; the real file and any keystore are ignored by git |

## The Rust link (`core/crates/jarvis-link`)

Pairing with a one-time code and the read-only facts of the Core (version, uptime, database, pending approvals, goals, model), over the same pinned mTLS channel as the other clients. Tested on Linux against the real remote listener (`cargo test -p jarvis-link`). The Godot extension that will call it does not exist yet.

## What it does NOT do (yet)

* It is **not connected to the Core**: the core stays «offline» and the label says «Non collegato al Core». Nothing is shown that the Core did not report.
* No voice, no dashboard panels, no approvals: see ADR-043 and conflict C-016 in `docs/CONFLICTS.md` for why each needs a decision first.
* Nothing here has been compiled: this repository's CI has no Godot step yet, and the development host has no Godot, no Android SDK and no headset.

## Build (owner's machine)

1. Godot 4.4, its export templates, Android SDK/NDK, and the Godot OpenXR Vendors plugin for Meta (all free and open source).
2. Open `apps/quest` in Godot, copy `export_presets.cfg.example` to `export_presets.cfg`, create your own debug keystore (never committed), export the APK.
3. Developer mode on the Quest, then `adb install build/JARVIS-quest.apk`.

Expect the first build to need fixes: setting names and plugin versions were written from documentation, not from a running editor.
