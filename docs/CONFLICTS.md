# Documentation conflicts and open decisions

Recorded per AGENTS REQ-DEVAG-001: conflicts are never silently resolved. "Proposed" means the
affected work continues under the stated assumption until the owner decides.

| ID | Conflict / gap | Affected | Proposed resolution | Status |
|---|---|---|---|---|
| C-001 | REPOSITORY_STRUCTURE puts specs under `docs/`; the baseline keeps numbered spec folders (`01-foundation` … `09-engineering`) at the repo root and links to them everywhere. | REQ-REPO-001 | Keep spec folders at root (moving would break every link). `docs/` holds only implementation records (status, evidence, conflicts, security registers). | PROPOSED, applied |
| C-002 | 8 requirements targeted at M00 have behavioral acceptance tests that need Core components first built in M01 (REQ-CTX-001/002/003, REQ-VIS-001…005 e.g. "forged client cannot mutate protected state", "revocation prevents autonomous side effects"). They cannot honestly PASS at M00. | REQ-CTX-*, REQ-VIS-* | Treat M00 gate as scaffold + process requirements; keep these `NOT_RUN`, tracked as "verified at M01+". Retargeting needs owner approval (ADR). | RESOLVED 2026-12-15 — owner approved; ADR-025, targets moved to M01 |
| C-003 | Several M00 acceptance tests need a git host and Windows host (protected main, owner review, signed releases, Windows bootstrap/CI): REQ-DEV-001/003, REQ-TEST-005, REQ-CONTRIB-001/002. | those | Marked `BLOCKED` with the missing prerequisite; not claimed. | OPEN — needs remote + Windows host |
| C-004 | ADR-005 (cap strictly below 40 RPM, ACCEPTED) and ADR-012 (35 RPM, PROPOSED) are compatible but the example config uses 35 only as PROPOSED default. | M02 | Keep 35 as default; must be validated against the live NIM limit before M02 gate. | NOTED |
| C-005 | TECH_STACK defers exact versions to M00 probes. Chosen: Rust 1.99.1 (edition 2024), Python 3.13 (3.15 is the system default but is too new for reliable ML wheels), .NET 10 SDK, Swift 6.4 / Xcode 27.3 on macOS 27.2.1. | REQ-TEC-001/003 | Record as ADR-024 (PROPOSED) after owner review. Python 3.13 pinned via `services/.python-version`. | RESOLVED 2026-12-15 — ADR-024 ACCEPTED |
| C-006 | `GUIDA_INTRODUTTIVA_IT.md` header says version 0.1.0 while all other documents say baseline 0.3.0. | docs | Cosmetic; update at next documentation revision. | NOTED |
| C-007 | `tonic` 0.14 generated clients need extra `hyper`/transport crates; the registry index resolved inconsistently during M00 (`hyper ^1.13.1` required but only ≤1.13.0 selectable). M00 therefore generates message/service stubs with `build_transport(false)`; the Core server transport is added in M01. | REQ-COM-001 | Re-evaluate at M01 start. | NOTED |
