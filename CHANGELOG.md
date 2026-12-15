# Changelog

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Record versioned changes to specifications and future software.

## Related specifications

[DECISIONS](09-engineering/DECISIONS.md) · [DEVELOPMENT_GUIDE](09-engineering/DEVELOPMENT_GUIDE.md)

## Specification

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
