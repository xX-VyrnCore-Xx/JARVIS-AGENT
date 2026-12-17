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

**Target:** M04 · **Evidence status:** PASS

### REQ-TOOL-002 — Gate

**Requirement:** Authenticate caller, validate input, evaluate policy, obtain bound approval, issue short-lived capability token, execute and verify.

**Acceptance (AT-TOOL-002):** Calling adapter without token fails independently of model.

**Target:** M04 · **Evidence status:** PASS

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

**Target:** M04 · **Evidence status:** PASS


### REQ-TOOL-006 — Device

**Requirement:** A tool that acts on a paired device (for example master volume or window layout on the Windows client) is proposed, approved, capability-tokenised and audited by the Core exactly like a Core tool; the device only executes. The run names the target device, the token is bound to run, tool, device and argument digest, and the device reports a signed-by-channel result with a read-back that the Core verifies as the postcondition.

**Acceptance (AT-TOOL-006):** A device with no valid token, another device's token, a replayed token or changed arguments executes nothing; the run, the approval and the result appear in the Core audit chain.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-007 — Adapter

**Requirement:** A device runs only adapters compiled into the client from a fixed allow-list, validates every argument itself (range, enumeration, no free-form command, no shell, no path), applies a timeout and refuses anything outside the list even with a valid Core token. First allow-list: `device.volume.get`, `device.volume.set` (level 0–100), `device.volume.mute` (true/false), `device.window.layout` (snap_left, snap_right, maximize, minimize_all, restore_all).

**Acceptance (AT-TOOL-007):** An unknown adapter, an out-of-range volume or a layout name outside the enumeration is refused by the device and reported as refused.

**Target:** M04 · **Evidence status:** NOT_RUN

### REQ-TOOL-008 — Risk

**Requirement:** Device tools carry a risk level in the Core manifest, not in the model output. Reads and reversible low-risk changes (volume, window layout) run without a modal but are always logged with the previous value; anything not reversible (power, delete, send) needs a bound approval with the exact effect shown.

**Acceptance (AT-TOOL-008):** A model-supplied risk label cannot lower the manifest risk; a low-risk run records the previous value so it can be undone.

**Target:** M04 · **Evidence status:** NOT_RUN

## Design traceability

Q07, Q08
