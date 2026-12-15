# System Context

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Identify actors, boundaries and data flows.

## Related specifications

[ARCHITECTURE](../02-architecture/ARCHITECTURE.md) · [SECURITY_ARCHITECTURE](../06-security/SECURITY_ARCHITECTURE.md) · [DEPLOYMENT_SPEC](../02-architecture/DEPLOYMENT_SPEC.md)

## Specification

```mermaid
flowchart LR
  O[Owner] --> C[Native clients]
  C --> G[Authenticated Core gateway]
  G --> R[Authoritative Rust Core]
  R --> P[Private persistence]
  R --> W[Isolated workers]
  R --> E[Policy-gated egress]
  E --> N[NVIDIA NIM]
  E --> X[Authorized external services]
  R --> L[Local inference]
```
### REQ-CTX-001 — Boundary

**Requirement:** Treat clients, workers, plugins, external content and model responses as separate trust principals; only the Core owns authoritative goals and policy decisions.

**Acceptance (AT-CTX-001):** A forged client or worker cannot mutate protected state.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-CTX-002 — Owner

**Requirement:** The owner controls onboarding, pairing, credentials, approvals and deletion.

**Acceptance (AT-CTX-002):** A new device remains untrusted until explicitly paired.

**Target:** M01 · **Evidence status:** NOT_RUN

### REQ-CTX-003 — External

**Requirement:** Record all external destinations, transmitted data classes and purposes in the connector registry.

**Acceptance (AT-CTX-003):** Unknown destinations fail closed.

**Target:** M01 · **Evidence status:** NOT_RUN


## Design traceability

Supporting specification; see linked domains.
