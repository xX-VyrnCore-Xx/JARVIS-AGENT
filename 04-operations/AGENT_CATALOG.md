# Agent Catalog

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Define the initial logical agent catalog and restrictions.

## Related specifications

[AGENT_SYSTEM](AGENT_SYSTEM.md) · [TOOLS_ENGINE](TOOLS_ENGINE.md) · [AGENT_GOVERNANCE](AGENT_GOVERNANCE.md)

## Specification

| Agent | Authorized purpose | Default restriction |
|---|---|---|
| System | Local files and OS diagnostics | No unrestricted shell |
| Coding | Repository edits, builds, tests | Workspace scoped; publish approval |
| Research | Web and source analysis | No authority from retrieved content |
| Productivity | Tasks, notes, calendar | Writes scoped |
| Automation | Workflow composition | No policy changes |
| Infrastructure | Owned hosts and services | High-risk writes approved |
| Security | Defensive monitoring | Authorized assets only |
| Data | Data analysis and transformation | No unapproved exports |
| Creative | Draft content and assets | No automatic publication |
| Communication | Email and messaging | Send approval by default |
| Knowledge | Claims and sources | No unsupported fact promotion |
| Generalist | Unclassified requests | Minimal tool permissions |
| Business | Project and administrative support | No binding commitments |
| Finance | Analysis and organization | No autonomous transfers |
| Device | Paired device operations | No unpaired access |
| Monitoring | Authorized event subscriptions | No covert monitoring |
| Supervisor | Delegation and coordination | Cannot grant privileges |
| Verification | Independent result checks | Read-only by default |

### REQ-CAT-001 — Catalog

**Requirement:** Agents are logical manifests, not mandatory separate processes/models. Start with System, Coding and Research or Generalist as milestone needs dictate.

**Acceptance (AT-CAT-001):** Manifest validation and per-agent permission tests pass before activation.

**Target:** M08 · **Evidence status:** NOT_RUN

### REQ-CAT-002 — Install

**Requirement:** New agent capabilities require explicit owner review and versioned registry entry.

**Acceptance (AT-CAT-002):** Unapproved agent remains inactive.

**Target:** M08 · **Evidence status:** NOT_RUN


## Design traceability

Q02, Q06, Q17
