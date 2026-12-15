# Glossary

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Provide canonical terms across the system.

## Related specifications

[ARCHITECTURE](../02-architecture/ARCHITECTURE.md) · [COGNITIVE_ENGINE](../03-cognition/COGNITIVE_ENGINE.md) · [AGENT_SYSTEM](../04-operations/AGENT_SYSTEM.md)

## Specification

| Term | Meaning |
|---|---|
| Core | Authoritative coordinator and state owner, implemented primarily in Rust. |
| Agent | Scoped execution persona with a manifest, capabilities and budget; not necessarily a separate process or model. |
| Tool | Typed, policy-gated operation with defined side effects and verification. |
| Capability | Permissioned ability composed of tools, procedures and constraints. |
| Goal | Persistent desired outcome with owner, scope, budget and acceptance criteria. |
| Task | Durable execution unit within a goal or workflow. |
| Worker | Isolated process that executes delegated operations. |
| Run | Instance of a workflow or agent execution, with correlation and trace IDs. |
| Policy | Deterministic authorization rule; model output is not policy. |
| Approval | Expiring owner consent bound to an exact action and parameters. |
| Memory | Classified persisted information with provenance and lifecycle. |
| Knowledge | Claims and relationships with evidence, validity and confidence. |
| RAG | Retrieval-augmented generation; retrieval results are untrusted data. |
| NIM | NVIDIA inference service used as the primary remote provider. |
| RPM | Requests per minute, counting outbound attempts including retries. |
| ADR | Architecture Decision Record. |
| SSOT | Single source of truth for a given decision, state or requirement. |
| Holographic Core | Rendered 3D visual representation of observable system state, not a physical hologram. |
| Local-first | Prefer owner-controlled persistence and processing; cloud calls remain explicit and policy-bound. |

## Design traceability

Supporting specification; see linked domains.
