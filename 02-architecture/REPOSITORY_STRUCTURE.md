# Repository Structure

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define monorepo boundaries and bootstrap ownership.

## Related specifications

[TECH_STACK](TECH_STACK.md) · [DEVELOPMENT_GUIDE](../09-engineering/DEVELOPMENT_GUIDE.md) · [AGENTS](../AGENTS.md)

## Specification

```text
jarvis/
  apps/macos/           # Xcode project and Swift packages
  apps/windows/         # .NET solution and native projects
  core/                 # Cargo workspace crates by domain
  services/             # Python workspace and service adapters
  workers/{macos,windows,generic}/
  tools/  connectors/  extensions/  sdk/
  contracts/            # protobuf and compatibility fixtures
  design/{shared,macos,windows}/
  infrastructure/  migrations/  configuration/
  tests/  benchmarks/  scripts/  docs/
  README.md  AGENTS.md  CONTRIBUTING.md  SECURITY.md  CHANGELOG.md
```
### REQ-REPO-001 — Layout

**Requirement:** Keep generated contract bindings separate from handwritten adapters and verify regeneration in CI.

**Acceptance (AT-REPO-001):** Clean regeneration yields no uncommitted changes.

**Target:** M00 · **Evidence status:** PASS

### REQ-REPO-002 — Boot

**Requirement:** Bootstrap scripts detect platform prerequisites, install only approved dependencies and never silently elevate privileges.

**Acceptance (AT-REPO-002):** Fresh host returns explicit missing prerequisites or successful smoke test.

**Target:** M00 · **Evidence status:** PASS

### REQ-REPO-003 — Config

**Requirement:** Commit example configuration only; local credentials and generated build output are ignored.

**Acceptance (AT-REPO-003):** Secret scanning passes and real keys are not in source control.

**Target:** M00 · **Evidence status:** PASS


## Design traceability

Q46

## Revision 0.2.0 cross-domain constraints
Apply [voice pipeline](../07-experience/VOICE_PIPELINE.md), [wake runtime](../07-experience/WAKE_WORD_RUNTIME.md) and [Google OAuth](../08-integrations/GOOGLE_OAUTH.md) contracts: native user-session audio, no idle audio egress, turn-scoped cancellation, secure token broker, scope-revision enforcement and redacted metrics. Integrate their negative tests at the specified milestone.
