# Tools Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Register and execute typed tools through policy and isolated adapters.

## Related specifications

[EXECUTION_SECURITY](../06-security/EXECUTION_SECURITY.md) · [EXECUTION_ENGINE](EXECUTION_ENGINE.md) · [EXTENSION_PLATFORM](../08-integrations/EXTENSION_PLATFORM.md) · [CONNECTOR_CATALOG](../08-integrations/CONNECTOR_CATALOG.md)

## Specification

### REQ-TOOL-001 — Schema

**Requirement:** Tool manifest specifies name, version, input/output schema, side effects, resource scope, risk, timeout, idempotency, dry-run, verification and adapter.

**Acceptance (AT-TOOL-001):** Invalid parameters fail before execution.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-002 — Gate

**Requirement:** Authenticate caller, validate input, evaluate policy, obtain bound approval, issue short-lived capability token, execute and verify.

**Acceptance (AT-TOOL-002):** Calling adapter without token fails independently of model.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-003 — Native

**Requirement:** Support filesystem, terminal, browser, Computer Use, screen analysis and native APIs; prefer reliable scoped APIs over GUI automation.

**Acceptance (AT-TOOL-003):** File tool blocks traversal/symlink escape; terminal uses argument arrays and sandbox.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-004 — Mcp

**Requirement:** Treat MCP server tools and metadata as untrusted until owner-approved; wrap calls with local schemas, egress and policy.

**Acceptance (AT-TOOL-004):** MCP instructions cannot grant new permissions.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-005 — Output

**Requirement:** Cap output bytes and runtime, redact secrets, classify artifacts and distinguish partial results.

**Acceptance (AT-TOOL-005):** Oversized tool output cannot exhaust Core memory.

**Target:** M04 · **Evidence status:** NOT_RUN


## Design traceability

Q07, Q08
