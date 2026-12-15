# Voice-first pipeline

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Scope and dependencies
[VOICE_INTERACTION](VOICE_INTERACTION.md) · [WAKE_WORD_RUNTIME](WAKE_WORD_RUNTIME.md) · [SPEECH_MODEL_REGISTRY](SPEECH_MODEL_REGISTRY.md) · [COMMUNICATION_SPEC](../02-architecture/COMMUNICATION_SPEC.md).

Native audio adapters own capture/playback on each desktop. Shared Speech Service owns provider adapters, normalized audio, routing and turn lifecycle; the Rust Core owns conversation, intent, policy and execution. Local speech workers run on the active desktop or explicitly paired private host; remote Core does not imply remote idle audio. Use native resampling, noise suppression, acoustic echo cancellation (AEC), gain control and VAD; STT input canonical PCM signed 16-bit mono 16 kHz, TTS output negotiated PCM with sample rate metadata. Avoid lossy transcodes. Audio frames carry sequence, monotonic timestamp, session/turn ID, format and discontinuity flags. Bounded buffers apply backpressure; overflow aborts turn explicitly instead of dropping words silently.

## State and contracts
`DISABLED -> ARMED -> LISTENING -> FINALIZING -> THINKING -> SPEAKING -> FOLLOW_UP -> ARMED`. `ERROR`, `MUTED`, `INTERRUPTED` and `OFFLINE` are explicit transitions; mute closes capture and purges buffers. Follow-up listens for a bounded configurable interval (proposed 8 s); silence returns to ARMED. Initial command timeout 6 s after wake; continuous speech maximum 60 s unless explicitly extended. Preserve command spoken immediately after wake via volatile pre-roll and timestamp trimming.

Proposed protobuf contracts: `VoiceSession.Open(device_id, conversation_id, locale, consent_revision)`; bidirectional `Stream(AudioFrame | ControlEvent) -> TranscriptPartial | TranscriptFinal | VoiceState | AudioChunk | Error`; `Cancel(turn_id, generation)`; `Close(session_id)`. Authenticated stream, scoped device capability, monotonic sequence, bounded message size, session lease and reconnect snapshot. Every final utterance has a unique idempotency key. Only final validated transcript enters Intent Engine; user corrections can cancel pending plans. Barge-in stops local playback immediately, increments generation and cancels outstanding synthesis/inference where possible; already committed external actions are not undone. AEC prevents self-trigger; unsafe residual echo disables full duplex and exposes push-to-talk.

Streaming text from Core is segmented at safe sentence boundaries for TTS; avoid reading markdown syntax, secrets, URLs or raw tool dumps. Speak concise summaries and put detailed evidence on screen. For long actions acknowledge progress from real execution events. Never narrate completion until verified. Text fallback supports attachments, cancellation, approvals, history and identical tools. Switching input cannot duplicate an execution. Remote speech uses TLS and explicit audio/text egress consent per provider; no raw audio retention by default. Local transcripts follow memory retention policy.

## Initial performance targets (proposed, not measured)
On supported benchmark hosts: wake feedback p95 <= 250 ms; playback cancellation p95 <= 300 ms; end-of-turn to final transcript p95 <= 1.2 s; first audible answer p95 <= 2.5 s for simple warm-path queries with network available. Report distributions by hardware/provider, cold start and tool latency separately. Under overload downgrade model, indicate status or offer text fallback; never silently upload audio.

### REQ-VOICE-101 — Primary voice channel

**Requirement:** Default to voice-first interaction on both native clients with shared conversation identity and functional text fallback.

**Acceptance (AT-VOICE-101):** On each OS complete a real voice turn, switch to text and resume the same context without duplicate operations.

**Target:** M03 · **Evidence status:** NOT_RUN

### REQ-VOICE-102 — Full duplex

**Requirement:** Implement VAD, echo cancellation, bounded streaming, endpointing and generation-scoped barge-in.

**Acceptance (AT-VOICE-102):** Interrupt live speech, observe cancellation and verify stale audio never plays; test speaker echo and packet loss.

**Target:** M07 · **Evidence status:** NOT_RUN

### REQ-VOICE-103 — Privacy and recovery

**Requirement:** Do not retain raw audio by default; preserve mute, consent and local-only mode across restart.

**Acceptance (AT-VOICE-103):** Capture outbound traffic before wake and after mute; no audio leaves; revoke remote consent mid-turn and verify fallback.

**Target:** M07 · **Evidence status:** NOT_RUN

## Revision 0.3.0 constraints

Follow-up retains conversation ID; shared voice/text context and local no-fee speech.

[CONVERSATION_INTELLIGENCE](../03-cognition/CONVERSATION_INTELLIGENCE.md) · [AI_ANALYTICS](../03-cognition/AI_ANALYTICS.md) · [ZERO_COST_POLICY](../03-cognition/ZERO_COST_POLICY.md) · [DASHBOARD_VISUAL_SPEC](DASHBOARD_VISUAL_SPEC.md)
