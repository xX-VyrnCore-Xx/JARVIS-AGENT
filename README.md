# Readme

**Baseline:** 0.3.0 | **Status:** Core and macOS client implemented, Windows client in progress; specifications remain the source of truth

## Purpose

Provide the entry point and authoritative navigation for the private JARVIS project.

## Related specifications

[VISION](01-foundation/VISION.md) · [PRODUCT_SPEC](01-foundation/PRODUCT_SPEC.md) · [ARCHITECTURE](02-architecture/ARCHITECTURE.md) · [ROADMAP](09-engineering/ROADMAP.md) · [AGENTS](AGENTS.md)

## Specification

JARVIS is a private, single-owner operational AI ecosystem. One authoritative Rust Core coordinates native macOS and Windows clients, Python AI services, supervised agents, persistent memory, tools and connectors. The specifications in this repository are normative; the code follows them, and where they disagree the conflict is recorded in [docs/CONFLICTS.md](docs/CONFLICTS.md) instead of being silently resolved.
Nothing here connects an account, stores a credential or reaches a model by itself: every connection (Google, Telegram, NVIDIA NIM, Tailscale) is switched on by the owner from the app, and secrets live only on the owner's machine, never in this repository.
Read the Italian introduction, architecture, requirements and roadmap before choosing a work item. Consult the domain specification and its dependencies before implementation. The requirement register is generated from the domain requirements; the domain specification owns the normative wording.

## Cosa fa JARVIS

JARVIS è un assistente personale privato, per un solo proprietario. Il **Core** (Rust + PostgreSQL) gira sul Mac del proprietario e decide tutto ciò che conta: permessi, approvazioni, memoria, strumenti. I modelli di linguaggio non decidono mai cosa è consentito.

| Area | Cosa fa | Stato |
|---|---|---|
| Conversazione | Chat testuale e vocale (Whisper locale, parola di attivazione «JARVIS»), risposte parlate, memoria dei fatti che chiedi di ricordare, ricerca ibrida (testo + embedding locale) | Core e macOS implementati; Windows: chat, voce, dashboard |
| Strumenti sul computer | Leggere, cercare e scrivere file nell'area di lavoro, regolare volume e finestre, tutto con permessi e conferma per ciò che ha effetti | Implementato |
| Google (Gmail e Calendario) | Legge posta e prossimi eventi; **scrive solo dopo la tua approvazione** sui campi esatti: crea eventi (`calendar.event.create`) e salva **bozze** di mail (`gmail.draft.create`). Non invia mai posta | Implementato, verificato solo con un Google simulato |
| Assistente proattivo | Su Telegram: riepilogo del mattino, avviso prima di ogni evento, controllo di sicurezza (nuovi dispositivi, incidenti, catena di audit, raffica di richieste rifiutate, backup vecchio o mancante), suggerimenti quando uno strumento fallisce spesso (salvati come proposte che approvi tu). Rispetta ore di silenzio e interruttore di arresto | Implementato, verificato con un Telegram simulato |
| Bot Telegram | Risponde solo agli ID autorizzati, in chat private; il token si inserisce nelle Impostazioni dell'app e resta in un file `0600` sul tuo computer | Implementato |
| Accesso remoto | Il client Windows e altri dispositivi si collegano al Core con mTLS; `--remote-listen tailscale` ascolta solo sulla tua rete Tailscale e rifiuta indirizzi pubblici | Implementato lato Core |
| Sicurezza | Policy deny-by-default nel Core, audit con catena di hash, abbinamento dispositivi, approvazioni legate ai parametri esatti, scansione segreti in CI | Implementato |
| Costi | `FREE_ONLY`: nessun servizio a pagamento senza tua autorizzazione esplicita; modelli locali e piano gratuito NVIDIA NIM con quota | Politica applicata |

**Non fa** (ancora): chiamate telefoniche (un bot Telegram non può farle), messaggi vocali su Telegram, invio di mail, risposte alle mail, modifica o cancellazione di eventi, browser isolato, pannello di avvisi dentro le app (richiede una modifica al contratto e la rigenerazione dei binding Swift/C#).

**Verifica onesta:** i test girano su Linux (Core, PostgreSQL, Telegram e Google simulati) e in CI su macOS e Windows. Non è stato provato contro Google, `api.telegram.org` o Tailscale reali, né installato su un secondo dispositivo; ogni funzione lo dichiara in [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).

## Design traceability

Supporting specification; see linked domains.

## Development quickstart

Trunk-based on `main` (owner instruction 2026-12-15, CONFLICTS C-010). Implementation status and next steps:
[docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md); open decisions: [docs/CONFLICTS.md](docs/CONFLICTS.md).

```bash
just probe   # detect prerequisites (installs nothing)
just ci      # full local gate: arch, requirements, contracts, Rust, Python, .NET, audit, secrets, Swift
```

## Clients and releases

* **Core** (Rust, PostgreSQL) and the **macOS client** (SwiftUI + Metal): implemented, see [docs/IMPLEMENTATION_STATUS.md](docs/IMPLEMENTATION_STATUS.md).
* **Windows client** (`apps/windows`, C# / .NET 10 / WinUI 3 / DirectX 12): app shell, chat, dashboard, holographic core, voice (WASAPI, local Whisper, wake word «JARVIS»), Windows Hello lock, signed setup wizard. It does not run a Core: it connects over mTLS to the Core running on the Mac. Windows 11 required (the Core accepts TLS 1.3 only). Build and test with `dotnet`; details and the honest list of what is **not** verified (no pairing with a real Core yet, no speech model run, installer never run on a clean PC) are in [apps/windows/README.md](apps/windows/README.md).
* **Meta Quest 3 client** (`apps/quest`, Godot 4 + OpenXR): project skeleton only (holographic core with passthrough and hand pinch detection); not connected to the Core, never built or run on a headset. See [apps/quest/README.md](apps/quest/README.md) and ADR-043.
* **CI**: GitHub-hosted runners only, no self-hosted runner ([ADR-034](09-engineering/DECISIONS.md)). `.github/workflows/ci.yml` runs the gates (`macos-gate`, `windows-gate`); `.github/workflows/release.yml` builds the signed Windows setup wizard (`.exe`) and the macOS DMG after `ci` has passed on a commit of `main` (a red or cancelled `ci` releases nothing; a manual run is not gated) and publishes a release `v0.8.<run number>` with `SHA256SUMS`, keeping only the newest two releases. The `.exe` is signed with the owner's certificate from the repository secrets when they exist, otherwise with a throw-away self-signed one, so Windows asks to trust the certificate first. The DMG is not notarized.
* **Secrets**: none belong in this repository. `just secrets` scans for them in CI; the NVIDIA key, the Telegram token and the Google client are entered through the apps and stay on the owner's machine (files `0600`, macOS Keychain, or environment secrets in CI).

## Complete document index

### Root

- [README.md](README.md) — Provide the entry point and authoritative navigation for the private JARVIS project.
- [AGENTS.md](AGENTS.md) — Govern all human and AI-assisted implementation work.
- [CONTRIBUTING.md](CONTRIBUTING.md) — Define contributor workflow for the private monorepo.
- [SECURITY.md](SECURITY.md) — Describe the private project security policy and vulnerability handling.
- [CHANGELOG.md](CHANGELOG.md) — Record versioned changes to specifications and future software.

### 01-foundation

- [VISION.md](01-foundation/VISION.md) — Define identity, purpose, boundaries and principles.
- [PRODUCT_SPEC.md](01-foundation/PRODUCT_SPEC.md) — Specify user-facing capabilities and product boundaries.
- [REQUIREMENTS.md](01-foundation/REQUIREMENTS.md) — Index the normative requirements and acceptance evidence.
- [GLOSSARY.md](01-foundation/GLOSSARY.md) — Provide canonical terms across the system.
- [SYSTEM_CONTEXT.md](01-foundation/SYSTEM_CONTEXT.md) — Identify actors, boundaries and data flows.
- [GUIDA_INTRODUTTIVA_IT.md](01-foundation/GUIDA_INTRODUTTIVA_IT.md) — Guida introduttiva per il proprietario.

### 02-architecture

- [ARCHITECTURE.md](02-architecture/ARCHITECTURE.md) — Define system decomposition, ownership and architectural invariants.
- [CORE_SPEC.md](02-architecture/CORE_SPEC.md) — Specify the authoritative Core lifecycle, command handling and service ports.
- [RUNTIME_SPEC.md](02-architecture/RUNTIME_SPEC.md) — Specify daemon operation, health, recovery and shutdown.
- [COMMUNICATION_SPEC.md](02-architecture/COMMUNICATION_SPEC.md) — Define typed IPC, remote API, command/event envelopes and delivery guarantees.
- [DATA_ARCHITECTURE.md](02-architecture/DATA_ARCHITECTURE.md) — Specify PostgreSQL persistence, graph representation and data boundaries.
- [DEPLOYMENT_SPEC.md](02-architecture/DEPLOYMENT_SPEC.md) — Describe local-first, private server and hybrid deployment profiles.
- [TECH_STACK.md](02-architecture/TECH_STACK.md) — Record approved technology families and dependency selection rules.
- [REPOSITORY_STRUCTURE.md](02-architecture/REPOSITORY_STRUCTURE.md) — Define monorepo boundaries and bootstrap ownership.

### 03-cognition

- [COGNITIVE_ENGINE.md](03-cognition/COGNITIVE_ENGINE.md) — Coordinate context, intent, reasoning, planning and verification independently of models.
- [INTENT_ENGINE.md](03-cognition/INTENT_ENGINE.md) — Convert multimodal inputs into typed intents and constraints.
- [REASONING_ENGINE.md](03-cognition/REASONING_ENGINE.md) — Combine structured reasoning, symbolic rules, probabilistic estimates and model assistance.
- [PLANNING_ENGINE.md](03-cognition/PLANNING_ENGINE.md) — Produce bounded hierarchical plans and revise them when conditions change.
- [MODEL_ROUTER.md](03-cognition/MODEL_ROUTER.md) — Select the least costly suitable authorized inference or deterministic path.
- [INFERENCE_GATEWAY.md](03-cognition/INFERENCE_GATEWAY.md) — Centralize all model requests, NIM quotas, local inference and privacy enforcement.
- [AI_EVALUATION.md](03-cognition/AI_EVALUATION.md) — Measure cognitive quality, tool reliability and routing behavior.

### 04-operations

- [AGENT_SYSTEM.md](04-operations/AGENT_SYSTEM.md) — Coordinate scoped permanent, temporary, specialist, generalist and verification agents.
- [AGENT_CATALOG.md](04-operations/AGENT_CATALOG.md) — Define the initial logical agent catalog and restrictions.
- [AUTONOMY_ENGINE.md](04-operations/AUTONOMY_ENGINE.md) — Implement authorized proactivity with event-driven triggers and owner override.
- [GOAL_ENGINE.md](04-operations/GOAL_ENGINE.md) — Maintain persistent desired outcomes and measurable progress.
- [EXECUTION_ENGINE.md](04-operations/EXECUTION_ENGINE.md) — Provide durable workflow execution, checkpointing and reconciliation.
- [TOOLS_ENGINE.md](04-operations/TOOLS_ENGINE.md) — Register and execute typed tools through policy and isolated adapters.
- [CAPABILITY_ENGINE.md](04-operations/CAPABILITY_ENGINE.md) — Learn reusable skills and propose new tools without uncontrolled self-modification.
- [AGENT_GOVERNANCE.md](04-operations/AGENT_GOVERNANCE.md) — Supervise agents, enforce budgets and detect anomalies.

### 05-memory

- [MEMORY_ENGINE.md](05-memory/MEMORY_ENGINE.md) — Provide nine memory types with provenance, access control and durable storage.
- [MEMORY_LIFECYCLE.md](05-memory/MEMORY_LIFECYCLE.md) — Manage acquisition, consolidation, retention, correction and deletion.
- [KNOWLEDGE_ENGINE.md](05-memory/KNOWLEDGE_ENGINE.md) — Maintain a relational knowledge graph, ontologies and grounded retrieval.
- [RETRIEVAL_ENGINE.md](05-memory/RETRIEVAL_ENGINE.md) — Retrieve relevant classified information using hybrid search and ranking.
- [USER_MODELING.md](05-memory/USER_MODELING.md) — Maintain an owner-controlled adaptive profile without ungrounded personal claims.

### 06-security

- [SECURITY_ARCHITECTURE.md](06-security/SECURITY_ARCHITECTURE.md) — Define independently enforced trust boundaries and security invariants.
- [IDENTITY_ACCESS.md](06-security/IDENTITY_ACCESS.md) — Manage owner, device, service and agent identities and granular permissions.
- [CRYPTOGRAPHY_PRIVACY.md](06-security/CRYPTOGRAPHY_PRIVACY.md) — Protect data, secrets, backups and egress using established cryptography.
- [EXECUTION_SECURITY.md](06-security/EXECUTION_SECURITY.md) — Evaluate operational risk and constrain side effects at the enforcement boundary.
- [THREAT_MODEL.md](06-security/THREAT_MODEL.md) — Maintain a living threat model across native clients, Core, workers, data and providers.
- [INCIDENT_RESPONSE.md](06-security/INCIDENT_RESPONSE.md) — Contain incidents and recover safely without dependence on AI.

### 07-experience

- [EXPERIENCE_ARCHITECTURE.md](07-experience/EXPERIENCE_ARCHITECTURE.md) — Define shared semantic experience and distinct native presentation layers.
- [DESIGN_SYSTEM.md](07-experience/DESIGN_SYSTEM.md) — Define cinematic identity, shared semantic tokens and distinct platform visual systems.
- [MACOS_CLIENT.md](07-experience/MACOS_CLIENT.md) — Implement a native macOS SwiftUI experience and authorized platform integration.
- [WINDOWS_CLIENT.md](07-experience/WINDOWS_CLIENT.md) — Implement native Windows WinUI 3 experience and authorized platform integration.
- [PRESENCE_ENGINE.md](07-experience/PRESENCE_ENGINE.md) — Render original procedural 3D presence from genuine observable state.
- [VOICE_INTERACTION.md](07-experience/VOICE_INTERACTION.md) — Deliver explicit-consent bidirectional voice and multimodal input.
- [PERSONALITY_ENGINE.md](07-experience/PERSONALITY_ENGINE.md) — Maintain coherent persistent identity independent of provider.

### 08-integrations

- [INTEGRATION_PLATFORM.md](08-integrations/INTEGRATION_PLATFORM.md) — Provide scoped connector lifecycle, credential mediation and external effect reconciliation.
- [CONNECTOR_CATALOG.md](08-integrations/CONNECTOR_CATALOG.md) — Define initial real integrations and permission boundaries.
- [EXTENSION_PLATFORM.md](08-integrations/EXTENSION_PLATFORM.md) — Implement controlled modules, plugins, agent manifests and SDK lifecycle.

### 09-engineering

- [DEVELOPMENT_GUIDE.md](09-engineering/DEVELOPMENT_GUIDE.md) — Establish reproducible multi-platform engineering workflow.
- [TESTING_STRATEGY.md](09-engineering/TESTING_STRATEGY.md) — Define layered testing, acceptance evidence and quality gates.
- [OBSERVABILITY.md](09-engineering/OBSERVABILITY.md) — Provide privacy-preserving logs, metrics, tracing and diagnostics.
- [ROADMAP.md](09-engineering/ROADMAP.md) — Sequence delivery into usable, tested vertical slices.
- [DECISIONS.md](09-engineering/DECISIONS.md) — Maintain accepted design choices and proposed engineering defaults.

## Voice-first and Google extensions (0.2.0)

Voice is the primary interaction mode. See [Voice pipeline](07-experience/VOICE_PIPELINE.md), [Wake runtime](07-experience/WAKE_WORD_RUNTIME.md), [Speech models](07-experience/SPEECH_MODEL_REGISTRY.md), [Dashboards](07-experience/DESKTOP_DASHBOARDS.md) and [Google OAuth](08-integrations/GOOGLE_OAUTH.md).

## First implementation prompt

```text
Read AGENTS.md, README.md, the requirements register, architecture and roadmap. Implement only M00, in small verified increments. Report missing prerequisites, exact commands, test results and decisions requiring approval. Do not invent implementations or skip security controls. Stop at the M00 gate and provide evidence before starting M01.
```

## Revision 0.3.0 constraints



[CONVERSATION_INTELLIGENCE](03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](07-experience/DASHBOARD_VISUAL_SPEC.md)
