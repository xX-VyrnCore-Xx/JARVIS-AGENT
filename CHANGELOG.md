# Changelog

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Record versioned changes to specifications and future software.

## Related specifications

[DECISIONS](09-engineering/DECISIONS.md) · [DEVELOPMENT_GUIDE](09-engineering/DEVELOPMENT_GUIDE.md)

## Specification

## 0.3.4 — 2026-12-15 — Local model downloads inside the app
- Added: Settings → Modelli locali. The owner downloads Whisper speech models manually (source, exact size and pinned SHA-256 shown); https from huggingface.co and its CDN only; pause/resume; verified, atomically installed, removable. Nothing is fetched automatically. The models are not yet used for recognition.
- Verification: `JARVIS --models-selftest` (offline) is run by `scripts/verify_dmg.sh`.

## 0.3.3 — 2026-12-15 — Settings window wired to the Core
- Added: the gear opens a real Settings window (⌘,) with General, Core and controls, Model, Voice, Data and privacy, About. Owner controls (suspend, resume, safe mode, network isolation, emergency stop), memory export, NIM key and model, engine restart, logs, erase-all-data and launch at login act on the real Core and engine.
- Verification: `JARVIS --engine-selftest` now also drives suspend/resume, safe mode, network isolate/restore, memory export and the overview through the same calls the window uses.

## 0.3.2 — 2026-12-15 — Microphone crash fix
- Fixed: the app crashed when the microphone was enabled (the audio-thread tap inherited main-actor isolation and trapped). Regression check: `JARVIS --mic-selftest`, run by `scripts/verify_dmg.sh`.

## 0.3.1 — 2026-12-15 — First macOS release (single-file)
- Added: installable `JARVIS-0.3.0-macos-arm64.dmg` (drag-to-Applications), generated app icon, first-run setup assistant, bundled Core and PostgreSQL 17 (`scripts/build_release_dmg.sh`, `scripts/verify_dmg.sh`).
- Added: slices 36–40 (agents, goals/autonomy, knowledge graph and capabilities, extensions/scheduler/migration, checkpoints/profile); migrations 0023–0027.
- Security: release risk register (`docs/security/RELEASE_RISK_REGISTER_0.3.0.md`). The app is ad-hoc signed and not notarized.
- Changed: the release is a single DMG; SBOM, notices and the signing public key live inside the app (`Contents/Resources/legal`). Includes slices 40–41 (migrations 0027–0028).
- Not done: Windows client, hardware voice, remaining NOT_RUN requirements listed in `docs/IMPLEMENTATION_STATUS.md`.

## 0.2.0 — 2026-12-15 — Voice-first and Google OAuth
- Added shared speech pipeline, background wake runtime, speech model registry, native dashboard specification and Google OAuth lifecycle.
- Advanced initial voice capability to M03; M07 focuses on full-duplex and rendering maturity.
- Added traceable acceptance tests; no software tests executed.

## 0.1.0 — 2026-12-15 — Initial design baseline
- Consolidated the 50 approved design choices and owner constraints into the greenfield documentation set.
- No software implementation or test execution is claimed.
- Added provisional engineering defaults, risk controls, acceptance tests and milestone gates.

Future entries distinguish Added, Changed, Fixed, Security, Deprecated and Removed. Link each entry to affected requirement IDs and ADRs. Record breaking changes, migration procedures and release evidence.

## Design traceability

Supporting specification; see linked domains.

## 0.3.0 — 2026-12-15

Persistent cross-client conversation, FREE_ONLY policy with optional budgeted Claude, usage ledger and Claude-equivalent analytics, detailed native visual design. Paid speech candidates removed. All new acceptance tests NOT_RUN.

## Unreleased — M00 Foundation (in progress)

### Added
- Monorepo scaffold, `jarvis.v1` common/health contracts with shared fixtures, Rust `jarvis-domain` envelope validation, Python/.NET/Swift fixture consumers, toolchain probe, quality gates (`just ci`), threat register, conflicts log and implementation registry (`docs/`). Requirements REQ-REPO-001/002/003, REQ-TEC-001, REQ-TEST-001/004, REQ-SECPOL-001 now PASS on macOS arm64 only; REQ-DEV-001/003, REQ-TEST-005, REQ-CONTRIB-001/002 BLOCKED. See `docs/IMPLEMENTATION_STATUS.md`.
