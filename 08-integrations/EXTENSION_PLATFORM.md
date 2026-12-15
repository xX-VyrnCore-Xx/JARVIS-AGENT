# Extension Platform

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Implement controlled modules, plugins, agent manifests and SDK lifecycle.

## Related specifications

[TOOLS_ENGINE](../04-operations/TOOLS_ENGINE.md) · [AGENT_SYSTEM](../04-operations/AGENT_SYSTEM.md) · [SECURITY_ARCHITECTURE](../06-security/SECURITY_ARCHITECTURE.md) · [REPOSITORY_STRUCTURE](../02-architecture/REPOSITORY_STRUCTURE.md)

## Specification

### REQ-EXT-001 — Manifest

**Requirement:** Extension declares ID, semantic version, API range, artifact hash/signature, dependencies, requested permissions, resource limits and entrypoint.

**Acceptance (AT-EXT-001):** Incompatible, tampered or cyclic dependency is rejected.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-EXT-002 — Install

**Requirement:** Stage, verify, review permissions, test in isolation and activate with explicit owner approval; no automatic privilege growth on update.

**Acceptance (AT-EXT-002):** Upgrade requesting new permissions stays pending.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-EXT-003 — Isolate

**Requirement:** Run untrusted extensions out of process with scoped IPC, no ambient vault access and controlled network/filesystem.

**Acceptance (AT-EXT-003):** Extension cannot mutate Core-owned policy.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-EXT-004 — Rollback

**Requirement:** Maintain previous verified version and compatible data migration plan; quarantine failed update and revoke leases.

**Acceptance (AT-EXT-004):** Upgrade failure restores previous supported version without data corruption.

**Target:** M11 · **Evidence status:** NOT_RUN

### REQ-EXT-005 — Sdk

**Requirement:** Publish versioned contracts, sample test harness and compatibility rules; examples use test fixtures only.

**Acceptance (AT-EXT-005):** Sample extension passes conformance tests.

**Target:** M11 · **Evidence status:** NOT_RUN


## Design traceability

Q08, Q29
