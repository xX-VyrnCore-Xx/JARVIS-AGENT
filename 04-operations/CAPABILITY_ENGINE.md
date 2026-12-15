# Capability Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Learn reusable skills and propose new tools without uncontrolled self-modification.

## Related specifications

[TOOLS_ENGINE](TOOLS_ENGINE.md) · [AGENT_GOVERNANCE](AGENT_GOVERNANCE.md) · [EXTENSION_PLATFORM](../08-integrations/EXTENSION_PLATFORM.md) · [MEMORY_ENGINE](../05-memory/MEMORY_ENGINE.md)

## Specification

### REQ-CAP-001 — Learn

**Requirement:** Derive candidate procedures from verified successful runs and owner feedback, with provenance, prerequisites and applicability limits.

**Acceptance (AT-CAP-001):** Failed run cannot automatically become approved skill.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-CAP-002 — Generate

**Requirement:** New tool code is a proposal in isolated workspace without production secrets; review, scan, test and sign before install.

**Acceptance (AT-CAP-002):** Generated code cannot execute in production without approval.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-CAP-003 — Version

**Requirement:** Capability versions record dependencies, permissions, test evidence and rollback target.

**Acceptance (AT-CAP-003):** Incompatible or revoked dependency prevents activation.

**Target:** M10 · **Evidence status:** NOT_RUN

### REQ-CAP-004 — Measure

**Requirement:** Compare candidate against baseline on representative cases; owner approves promotion.

**Acceptance (AT-CAP-004):** Regression or security failure blocks promotion.

**Target:** M10 · **Evidence status:** NOT_RUN


## Design traceability

Q10
