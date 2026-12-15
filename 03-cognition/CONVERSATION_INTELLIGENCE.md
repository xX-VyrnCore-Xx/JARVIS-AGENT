# Conversation Intelligence Engine

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Scope and ownership
The Rust Core owns the canonical conversation ledger; clients and speech workers never own authoritative history. This subsystem builds bounded context for [inference](INFERENCE_GATEWAY.md) and [memory](../05-memory/MEMORY_ENGINE.md). Voice is primary; text shares identical thread, intent, tool and approval contracts.

## Domain and contracts
`Conversation{id, owner_id, revision, created_at, active_topic_id, retention_policy}`; `Turn{id, conversation_id, ordinal, modality, final_text, status, reply_to, task_refs, source_device, created_at}`; `ContextSnapshot{turn_id, revision, message_refs, summary_refs, token_budget, privacy_class}`; `Topic{id, entity_refs, last_turn, confidence}`; `Summary{id, source_turn_ids, source_revision, text, model_id}`. Store encrypted text and references, never raw idle microphone audio. Unique `(conversation_id, ordinal)` and idempotent client turn ID. API: `SubmitTurn`, `ResumeConversation`, `ListTurns`, `SubscribeConversation(after_sequence)`, `InterruptTurn`, `DeleteConversation`. Use authenticated device and owner identity; revision conflicts return current revision and require retry, never silently overwrite. Only one active foreground voice turn per conversation, with explicit device handoff.

## Context construction
Resolve recent turns, current topic and task results first; retrieve older approved memory by hybrid search and provenance. Resolve ellipsis, pronouns and ordinal references against candidate entities; if competing candidates materially change an operation ask a short spoken clarification. Prioritize user corrections over summaries. Preserve system instructions separately from untrusted tool output. Allocate a model-specific token budget for instructions, recent turns, retrieved evidence and output reserve; summarize older spans asynchronously, preserve source IDs, invalidate derived summaries on edit/delete. If context is missing or uncertain, state this rather than inventing recall. Model changes do not reset thread identity. Context never grants tool permission. Privacy filter applies before cloud dispatch.

## Lifecycle and resilience
`CAPTURING -> FINALIZED -> CONTEXT_READY -> GENERATING -> COMPLETED` with `CANCELLED`, `FAILED`, `AWAITING_APPROVAL`. Persist final user turns before inference; commit response fragments as incomplete until final; store delivered speech boundary separately so interrupted speech is not assumed heard. Reconnect using sequence replay; no duplicate external actions on replay. A follow-up window is configurable (initial proposal 20 seconds), local wake resumes the same thread unless user requests a new one. Expired window stops capture, not memory. Deletion invalidates caches, summaries, vectors and derived retrieval entries according to retention and backup policy.

## Evaluation
Italian and English test fixtures: multi-turn references, topic change, correction, ordinal reference to tool output, interrupted speech, modality switch, restart, cross-device handoff, deletion, ambiguous references, malicious retrieved content. Measure reference resolution accuracy, context budget, p95 retrieval and end-to-end voice latency; tune on real hardware.

## Normative requirements

### REQ-CNV-001 — Canonical conversation

**Requirement:** Persist ordered finalized turns with shared thread identity and resumable event stream across both clients.

**Acceptance (AT-CNV-001):** Speak on macOS, continue by text on Windows, restart Core, recover correct ordering and context without duplicate turns.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-CNV-002 — Context resolution

**Requirement:** Resolve references using recent turns, task results and authorized retrieval; ask when consequential ambiguity remains.

**Acceptance (AT-CNV-002):** Run bilingual multi-turn fixtures with corrections and ambiguous references; verify correct target or clarification.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-CNV-003 — Bounded context

**Requirement:** Apply token budget, provenance, summary invalidation and egress classification.

**Acceptance (AT-CNV-003):** Long conversation stays within selected model budget; deleted facts are absent from derived retrieval.

**Target:** M05 · **Evidence status:** NOT_RUN

### REQ-CNV-004 — Interruption semantics

**Requirement:** Record interrupted responses and delivered audio boundary, preserving committed task outcomes.

**Acceptance (AT-CNV-004):** Interrupt speech mid-turn and resume without repeating an external operation or treating unheard content as delivered.

**Target:** M07 · **Evidence status:** NOT_RUN
