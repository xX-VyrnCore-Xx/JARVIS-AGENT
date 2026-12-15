# Development Guide

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Establish reproducible multi-platform engineering workflow.

## Related specifications

[REPOSITORY_STRUCTURE](../02-architecture/REPOSITORY_STRUCTURE.md) · [TECH_STACK](../02-architecture/TECH_STACK.md) · [AGENTS](../AGENTS.md) · [TESTING_STRATEGY](TESTING_STRATEGY.md)

## Specification

### REQ-DEV-001 — Boot

**Requirement:** M00 creates private repo, Cargo workspace, Python workspace, native projects, contract build, local development DB and example config; actual commands are verified and recorded after scaffold exists.

**Acceptance (AT-DEV-001):** Clean checkout bootstrap succeeds on supported macOS and Windows hosts.

**Target:** M00 · **Evidence status:** BLOCKED

### REQ-DEV-002 — Style

**Requirement:** Use rustfmt/Clippy, Ruff/Pytest, Swift formatting/testing and .NET analyzers; pin tools, enforce warnings policy and generated bindings checks.

**Acceptance (AT-DEV-002):** CI catches formatting and lint regressions.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEV-003 — Ci

**Requirement:** Build and test Rust/Python on supported hosts, native macOS on macOS runner and native Windows on Windows runner; keep credentials in protected environments.

**Acceptance (AT-DEV-003):** Native build evidence exists for both platforms.

**Target:** M00 · **Evidence status:** BLOCKED

### REQ-DEV-004 — Deliver

**Requirement:** Protect main, use PRs, feature flags, Conventional Commits and release signing; track ADR and requirement links.

**Acceptance (AT-DEV-004):** Release artifact and SBOM are reproducible and verifiable.

**Target:** M00 · **Evidence status:** NOT_RUN

### REQ-DEV-005 — Dod

**Requirement:** Require real implementation, tests, error handling, security checks, evidence, documentation and target-platform verification; mark unrun tests and blockers.

**Acceptance (AT-DEV-005):** PR cannot mark unsupported functionality complete.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Q49
