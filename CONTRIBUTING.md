# Contributing

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define contributor workflow for the private monorepo.

## Related specifications

[DEVELOPMENT_GUIDE](09-engineering/DEVELOPMENT_GUIDE.md) · [TESTING_STRATEGY](09-engineering/TESTING_STRATEGY.md) · [DECISIONS](09-engineering/DECISIONS.md)

## Specification

### REQ-CONTRIB-001 — Branch

**Requirement:** Use trunk-based development with short-lived branches, protected main and pull requests. Conventional Commits describe intent; feature flags isolate unfinished paths.

**Acceptance (AT-CONTRIB-001):** Direct pushes to main are rejected and CI gates merges.

**Target:** M00 · **Evidence status:** BLOCKED

### REQ-CONTRIB-002 — Review

**Requirement:** PRs include scope, requirement IDs, tests, security impact and migration/rollback notes; owner approval is required for policy and trust boundary changes.

**Acceptance (AT-CONTRIB-002):** Sample security PR cannot merge without owner review.

**Target:** M00 · **Evidence status:** BLOCKED

### REQ-CONTRIB-003 — Release

**Requirement:** Tag releases and retain build provenance, SBOM, checksums and signed artifacts where the platform supports them.

**Acceptance (AT-CONTRIB-003):** Verification detects modified artifacts and unsigned releases are rejected by release policy.

**Target:** M00 · **Evidence status:** NOT_RUN


## Design traceability

Q49
