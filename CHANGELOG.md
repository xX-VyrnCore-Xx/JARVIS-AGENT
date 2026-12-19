# Changelog

**Baseline:** 0.3.0 | **Status:** Design specification — not implemented

## Purpose

Record versioned changes to specifications and future software.

## Related specifications

[DECISIONS](09-engineering/DECISIONS.md) · [DEVELOPMENT_GUIDE](09-engineering/DEVELOPMENT_GUIDE.md)

## Specification

## Unreleased — 2026-12-19 — keyed web search
- Added: `web.search` (ADR-050, conflict C-019 recorded): keyed web search through Tavily's free plan; key in a 0600 file (`--web-search-key-file`, `--web-search-accept-notice`), egress-audited, four results as title, snippet and host. macOS and Windows Settings have a "Ricerca web" card; "cerca sul web …" in chat and `/web` on Telegram. Paid model providers are not built until the owner sets a budget cap.

## Unreleased — 2026-12-18 — proactive assistant, mail drafts, README
- Added: proactive engine (ADR-042) — morning brief, event reminders, security watch (new/revoked device, incident, audit chain), anomaly watch (burst of refused requests, backup older than 7 days or never recorded), suggestions from repeated tool failures stored as improvement proposals; opt-in flags `--proactive-brief-at`, `--proactive-remind-min`, `--proactive-security`, `--proactive-learn`, delivered on Telegram; macOS Settings switches.
- Added: `calendar.event.create` and `gmail.draft.create` (ADR-040), approval-bound, never send; chat may propose both. New optional Google scope `gmail.compose`.
- Added: read-only network connectors (ADR-044, conflict C-017 resolved): new tool class `NetworkRead`, `weather.now` (Open-Meteo, free, no key) through the egress policy; enable with `--weather-accept-notice`. Not in automations or goals.
- Added: GitHub connector (ADR-045, conflict C-018): read repositories, issues and pull requests; with the owner's approval per call, create a repository (private by default), create/comment/close an issue, close a pull request. One configured login only, no delete/merge/push, token in a 0600 file (`--github-token-file`, `--github-user`, `--github-accept-notice`). macOS Settings has a GitHub card.
- Added: merge a pull request (GitHub), change or delete a calendar event, and draft a reply inside a mail thread (ADR-045 amended, ADR-046); each needs the owner's approval of the exact fields.
- Added: weather and Wikipedia lookups from plain words in chat and Telegram, answered by the Core itself (deterministic rule, policy gate, audited).
- Added: workspace folder tools `fs.mkdir`/`fs.move`/`fs.delete` (trash, never final) and sub-agents forecaster, devops, secretary, gardener, coder (ADR-047); Telegram commands `/codice /spiega /riassumi /traduci /agenti`; optional local XTTS v2 voice; Windows `crash.log`.
- Added: settings requests from a paired device (ADR-048): the Windows client can ask the Mac to change the workspace, Telegram, GitHub and weather; the owner approves each on the Mac. New Windows Impostazioni page.
- Added: Core for Windows, slices 1-2 (ADR-049): one owner-only file module, database reachable only over a Unix socket or (Windows) literal loopback, owner listener on loopback TCP with a bearer token where Unix sockets do not exist, backup tools over loopback. Compiled for Windows from Linux, never run there; not yet usable (no bundled PostgreSQL, no DPAPI key, no sync, client not wired).
- Added: Core for Windows, slices 3-6 (ADR-049): keyring key sealed by DPAPI, private loopback PostgreSQL (`jarvis-core pg-start`/`pg-stop`, pinned archive in the installer), two-Core memory and personalization sync over mTLS (`--sync-serve-principal`, `--sync-peer`, `jarvis-core sync-pair`), installer ships the Core and PostgreSQL. The Windows CI job builds the Core with MSVC and runs the PostgreSQL bootstrap test on Windows.
- Changed: chat answers no longer include internal tool/agent tags.
- Fixed: the release job attaches a DMG built later for the same commit to a release that was published without one (it extends SHA256SUMS and never replaces published files).
- Added: `news.headlines` (ANSA RSS, five titles) and "ultime notizie" in chat.
- Added: `wiki.search` (Wikipedia, read-only, same rules as `weather.now`).
- Added: what the proactive engine announced survives a Core restart (`core.proactive_mark`, migration 0032).
- Added: Telegram bot (ADR-041) and Tailscale listening (`--remote-listen tailscale`).
- Changed: Windows is released only as a signed setup `.exe` (no MSIX); two releases are kept.
- Docs: README rewritten to say what JARVIS does and does not do; repository scanned for secrets and personal data (only synthetic test canaries and public example addresses found).

## Unreleased — 2026-12-16 — Windows client: foundations verified, app shell
- Verified on Windows 11 (build 26300, .NET SDK 10.0.405): Transport 11, Domain 21→24, Contracts 21 tests pass (DPAPI test ran, not skipped); `dotnet format` passes.
- Fixed: `.gitattributes` forces LF; with `core.autocrlf=true` Windows checkouts were CRLF and `dotnet format --verify-no-changes` failed (ENDOFLINE).
- Added: `Jarvis.App` (WinUI 3, unpackaged, self-contained Windows App SDK 1.6, builds with the `dotnet` CLI, no Visual Studio), Italian navigation from `Section`/`Capabilities`, link banner from `ConnectionModel`; `Jarvis.Domain.ShellModel` + 3 tests; `just windows-app`.
- Not done: pairing with the Core (skipped by the owner for now), Core on Windows, `just ci` (just not installed here), chat/dashboard/presence/voice slices.

- Added (slice 6, security and packaging): `OwnerLock` (optional app lock after 5 idle minutes, turned on/off only after a Windows Hello verification, never on when Hello is unavailable, voice wake switched off while locked) with `HelloVerifier` (UserConsentVerifier through the window-handle interop); `WorkerAvailability` + `DesktopSessionProbe` (Session 0, disconnected session and locked desktop make GUI automation/screen capture explicitly unavailable); DPAPI test that no file in the identity folder holds the private key in any readable form; `apps/windows/packaging` (AppxManifest template + `build-msix.ps1`: self-contained publish, generated tile assets, makeappx pack, signtool sign with a throw-away certificate or the owner's PFX). Domain 75, Platform 9, Transport 13 tests.
- Added (slice 5, voice): `WakeWord`/`WakeController` and `LocalSpeech` (language, sentences) ported from the macOS client with the same cases; `VoiceSession` (capture until the endpointer ends the request → local recognition → text; wake-word mode drops everything without the name, a bare "JARVIS" arms the next utterance, the mic stays closed while JARVIS speaks or a reply is pending; a denied/missing microphone or missing model is an explicit status, never an invented transcript); `SpeechModelRegistry` (Whisper large-v3-turbo q5_0 and small q5_1, size/SHA-256/revision/license read from the Hugging Face file listing, files not downloaded here) and `ModelDownloader` (needs an `OwnerConfirmation` matching id/size/hash, HTTPS only, verifies size and SHA-256, deletes partial files); `Jarvis.Platform` (NAudio WASAPI capture resampled to 16 kHz, `MicrophoneAccessCheck` for the Windows privacy switches, offline SAPI speech (Italian default, English only when clearly English), WASAPI playback whose level/speaking come from chunks really pulled, Whisper.net recognizer); chat view gets Parla, wake-word and read-replies switches and an owner-confirmed model download dialog; the holographic core receives the real playback level. Domain 63, Platform 7 tests. New third-party dependencies: NAudio 2.2.1 (MIT), Whisper.net 1.9.1 (MIT), System.Speech.
- Added (slice 4, holographic core): `Jarvis.Presence` (portable: style table of the 11 states, smoothing, particle budget, frame pacer, deterministic particle seeds, `PresenceAnimator` with state-change wave and voice level), `Jarvis.Presence.D3D12` (GPU probe hardware → WARP → none, HLSL port of the Metal shaders, offscreen renderer, swap-chain renderer for a `SwapChainPanel`), `PresenceView` on the Panoramica with a XAML fallback and a caption naming the renderer; `PresenceSignals` derives the state only from reported facts (link, database, pending approvals, model requests in flight). 8 Presence tests, 8 D3D12 tests, Domain 41. ADR-032 (Vortice) proposed.
- Verified (slice 4): the HLSL compiles; offscreen renders on the RTX 5060 Ti and on WARP show a bright core on a dark field, states differ (offline dimmer, alert redder), ripples add light only with audio, the state-change wave shows then fades, identical inputs give identical pixels; two PNGs were looked at. The app starts and the caption reads «Non collegato · DirectX 12 · NVIDIA GeForce RTX 5060 Ti».
- Not verified (slice 4): the swap-chain picture on screen (no screenshot of the owner's screen by policy), frame rate and GPU cost, the XAML fallback and the adapter-loss path, voice ripples with real playback (no audio yet, level is 0), thinking/executing from real activity beyond `InFlight`, HDR/DPI changes, C++/WinRT interop.
- Added (slice 3, dashboard): Panoramica from `SystemService.Overview` (already readable by paired devices under `system.read`, no listener change): `SystemReader` (Transport), `DashboardTiles`/`DashboardSession` (Domain), `DashboardView` (nine cards plus connectors, status always written out, old data labelled «Dati non aggiornati», absent facts shown as absent). 6 Domain tests (Domain 40 pass). Not done: EventService live facts, charts, sections other than Overview and Conversations.
- Not verified (slice 3): against a real Core (test double only); only the unpaired state of the view was inspected through UI Automation.
- Added (slice 2, chat): `Jarvis.Domain.ChatSession` (adopts the newest active conversation or creates the first, pulls turns by cursor with gap resync, idempotent outbox by `client_turn_id`, offline cache), `JsonReplicaStore` (DPAPI-protected file in the app), `ConversationClient.CreateAsync/AskAsync`, `ConnectionConfig` (saved by `jarvis-device pair` into the identity dir), `ChatView` with history list, "Nuova conversazione", unsent messages marked. 10 Domain tests + 1 Transport test (Domain 34, Transport 12 pass).
- Not verified: chat against a real Core (not paired; the Core's `Ask` path was only exercised through a test double); only the unpaired state of the UI was inspected, through UI Automation (notice shown, input disabled). Rename/archive from the UI, streaming of replies and voice are not in this slice.
## 0.7.2 — 2026-12-16 — .NET readers for overview and connectors
- Added: `SystemReader`, `jarvis-device overview|connectors` (read-only, compiled only). Fixed stale status text about voice. The macOS app is unchanged apart from its version.

## 0.7.1 — 2026-12-16 — faster, Italian voice, connectors in chat, wake word
- Changed: chat replies are capped and asked to be brief; the voice starts after the first sentence is synthesized instead of the whole reply; speech defaults to Italian unless the text is clearly English; chat questions about mail or calendar read through the connected account under the `connector.read` policy (deterministic, no model call); new always-listening wake word «JARVIS» (Settings → Microfono, local recognition, non-matching speech dropped).
- Not verified here: live microphone and wake word on real speech, measured model latency (the NIM test key was refused with 403 today), real Google reads.

## 0.7.0 — 2026-12-16 — the Core no longer runs as the database owner
- Changed: the daemon works as `jarvis_core_runtime` (migration 0031, ADR-031): no DDL, no DELETE/TRUNCATE, no rewriting of turns or audit; migrations run on a separate owner connection. Verified by a store test that tries 8 forbidden statements and by the Core's end-to-end suites (conversation, restart, automation, memory, remote) running under the role.
- Not changed: the worker process and tools that open their own store connections; a per-service split of the role.

## 0.6.1 — 2026-12-16 — archive conversations
- Added: `ArchiveConversation` and `include_archived` (migration 0030; nothing is deleted, the ledger stays append-only), "Archivia" and an "Archiviate" switch in the chat, `.NET ArchiveAsync` and `jarvis-device archive`. Tested on real PostgreSQL over the TLS listener; the .NET command is compiled, not run end-to-end here.
- Deleting conversations remains deliberately unsupported (ledger immutability, REQ-CNV-001).

## 0.6.0 — 2026-12-16 — read-only views on the other device
- Added (owner-approved read-only exposure): paired devices can read connector status, tool runs, agents, audit/incidents/devices and the dashboard facts (`system.read`, now seeded for the owner). All changes, mailbox reads and device revocation stay on the Core host (ADR-029, slice 50). Real-PostgreSQL test over the TLS listener. No client UI or .NET wrapper for these yet.

## Windows client library (after 0.5.3)
- Added: `Jarvis.Transport.MemoryReader` and `jarvis-device memories` (compiled; end-to-end NOT_RUN, no TLS 1.3 in .NET on macOS). The macOS app is unchanged, so no new release.
- Not done, needs an owner decision: deleting conversations (the ledger is append-only by design, `jarvis_core_writer` has no DELETE on `core.turn`) and exposing connectors/tools/settings/security to paired devices.

## 0.5.3 — 2026-12-16 — memories on the other device (read-only, never sensitive)
- Added: paired devices can search and list public/internal memories (`ReadOnlyMemory`); sensitive memories never leave the Core host; remember/correct/forget/export stay on the host (ADR-029, slice 49). Real-PostgreSQL test over the TLS listener. No .NET wrapper yet.
- Not done: connectors, tools, settings and security views for remote devices.

## 0.5.2 — 2026-12-16 — goals on the other device (read-only)
- Added: paired devices can read goals, triggers and the autonomy state (`ReadOnlyAutomation`); all writes stay on the Core host (ADR-029, slice 48). .NET `GoalsReader` and `jarvis-device goals` (compiled; end-to-end run NOT_RUN on this host, no TLS 1.3 in .NET on macOS). Real-PostgreSQL test over the TLS listener.
- Not done: memory, connectors, tools, settings and security views for remote devices; writing goals from a second device.

## 0.5.1 — 2026-12-16 — rename conversations, history from the .NET client
- Added: `ConversationService.RenameConversation` (own conversations only, title 1–200 characters, turns untouched; owner action `conversation.rename`), a "Rinomina" button in the chat, `Jarvis.Transport.ConversationClient` and `jarvis-device conversations|history|rename`. Tested against real PostgreSQL over the TLS listener (rename from a second device, blank title refused, stranger cannot rename); the .NET CLI path is compiled but its end-to-end run is SKIPPED on this Mac (no TLS 1.3 in .NET here) and still needs Windows 11/Linux.

## 0.5.0 — 2026-12-16 — history on every device, livelier core
- Added: `ConversationService.ListConversations` (own conversations, newest first, paged) with a real-PostgreSQL test over the TLS listener; the chat has a "Cronologia" menu and adopts the newest conversation on a fresh install or second device; conversation titles come from the first message; devices paired from Settings are bound to the owner (ADR-029, threat model slice 46).
- Changed: the core shows voice ripples while sound plays and a shock wave when its state changes; fixed a visible seam in the energy filaments (checked on offscreen renders only).
- Not verified: the history menu and the new animation on a live screen (no screen capture by policy); a Windows device against this Core.

## Windows foundations (shipped with 0.5.0)
- Added: `apps/windows/src/Jarvis.Transport` (device identity, DPAPI/0600 protection, TLS 1.3 certificate-pinned gRPC channel, pairing/revoke over the generated contracts), `Jarvis.Cli` (`jarvis-device`), `tests/Jarvis.Transport.Tests` (10 pass, 1 Windows-only skipped on macOS) and the cross-language test `remote.rs::the_dotnet_device_transport_pairs_with_the_real_core_and_is_pinned`. All are part of `just ci` (the `dotnet` recipe).
- Found: .NET has no TLS 1.3 on macOS and Windows 10 lacks it, so the Core's TLS 1.3-only listener cannot be reached by this client there. The end-to-end test reports SKIPPED on this Mac; the Windows client will require Windows 11. See `apps/windows/README.md`.
- Added: `Jarvis.Domain` (link, presence, replica/outbox, endpointer, playback gate, capabilities) with 21 tests, so the Windows client can share the macOS behaviour without a UI.
- Not done: the WinUI 3 application and everything that needs a Windows host (REQ-WIN-001..005). No macOS app change, so no new release.

## 0.4.10 — 2026-12-16 — Run a goal now
- Added: `RunGoalNow` RPC and an «Esegui ora» button on active goals that have steps. The owner starts one run immediately; it passes the same gate as an automatic start (autonomy switch, quiet hours, daily and concurrent limits, the goal's run budget) plus a one-minute cooldown between manual runs, uses the same step executor and levels, and is counted and audited like any other start. The refusal reason is shown in plain words.
- Changed: the workspace is only scanned for file events when a `file.changed` trigger exists (a manual trigger no longer counts).
- Tests: `automation.rs` file-event test extended (manual start runs, an immediate second one is held, a stranger is refused).

## 0.4.9 — 2026-12-16 — File-change triggers
- Added: event triggers now have a real source. While an enabled event trigger exists, the Core looks at the workspace on every scheduler tick (no dotfiles, no symlinks, depth 6, at most 5000 files) and raises `file.changed` for files created or modified since its last look (the first look is only a baseline). A trigger can be limited to one workspace folder; at most one run a minute per trigger, at most 20 events per tick. Runs started this way pass the same gate (budget, quiet hours, concurrency, kill switch) and the same step executor and autonomy levels as scheduled ones.
- Added: «Se un file cambia» in the Programma sheet of Obiettivi; `AddTrigger.kind = "event"` with `event_dir` (refuses absolute paths, `..`).
- Tests: `automation.rs::a_file_change_in_the_chosen_folder_starts_the_goal_once_and_other_folders_do_not` (real Core: nothing for a change elsewhere, exactly one run for a change in the folder).
- Not done: events from other sources (mail, calendar), watching outside the workspace, screens not looked at.

## 0.4.8 — 2026-12-16 — No setup wizard, one menu, in-app updates, honest Core boxes
- Fixed: the setup wizard came back after updates. The setup file was decoded strictly, so any release that added a field made it unreadable and the app fell back to a fresh install. It is now decoded tolerantly (self-test: `an older setup file still loads`), and the wizard no longer runs on first launch either: the engine is prepared silently with safe defaults and the microphone, provider key and remote devices are asked in Settings when wanted. «Ripeti la configurazione guidata» in Settings still opens it.
- Fixed: two menus on the dashboard. Search, notifications and settings moved into the navigation bar; the header keeps only the wordmark, version and link state. The profile popover (it only said there is no account) is gone.
- Added: in-app updates from the private GitHub repository (Settings → Informazioni → Aggiornamenti). The owner gives a read-only token once (stored in the Keychain); the app checks every six hours, downloads the release DMG, verifies size, SHA-256 (from the release notes), code signature, bundle identity and version, swaps itself and reopens; data stays in Application Support. A rollback restores the old app if the swap fails. `JARVIS --update-selftest <dmg> <version>` runs the verification path on a real DMG and is part of `verify_dmg.sh`.
- Added (Core): `Overview.engine` — version, uptime, measured database round trip, counts of memories, agents, goals, tool runs in 24 h, audit chain length and autonomy state. Test: `automation.rs`.
- Changed (dashboard): Servizi Core, Memoria, Voce and Modello Attivo show those measured facts instead of «non riportato dal Core» / «non installato», and each box carries a state dot and a header rule.
- Limits: the updater trusts the SHA-256 in the release notes fetched with the same token (it catches corruption and a wrong asset, not a compromised repository); the app is still ad-hoc signed. The updater's download and swap were checked piecewise (verification on a real DMG, swap and rollback script) but not end to end against GitHub, and the screens were not looked at.

## 0.4.7 — 2026-12-16 — Remote listener switch and device pairing in the app
- Added: Settings → Dispositivi remoti. The owner turns the opt-in listener on from the app: one private IPv4 address of this Mac (read at run time; wildcard and public addresses are never offered) and a port; the engine restarts with `--remote-listen` and an identity kept in the app's support directory. The Core fingerprint is shown for out-of-band comparison and a one-time pairing code (5 minutes, single use) is created from the app; paired devices appear in Sicurezza and can be revoked there.
- Added: `jarvis-core ensure-identity <dir>` (idempotent: creates the TLS identity once, keeps it afterwards so paired devices keep trusting it, key 0600, directory 0700).
- Tests: `remote.rs::the_app_creates_the_core_identity_once_and_never_replaces_it`; the existing mutual-TLS pairing, replay, throttling and revocation tests still pass.
- Not verified: the listener from a second machine over a real network (only loopback is tested), the Settings pane on screen. There is still no client application for another device, so nothing can use the pairing code yet except a test client.

## 0.4.6 — 2026-12-16 — Restart recovery and editable autonomy limits
- Added: when the Core starts, autonomous step-only runs still ACTIVE from a previous Core (whose executor is gone) are closed as FAILED and audited (`autonomy.run_interrupted`); they are never re-run. Runs carrying a worker task are left to that task.
- Added: `SetPolicy` RPC (owner only, range-checked: 1-200 runs a day, 1-8 at once, 10-3600 s each) and, in Obiettivi, controls for quiet hours, daily limit, concurrency and maximum duration.
- Tests: store test for the interruption (closed once, audited), `automation.rs` policy round trip with out-of-range refusals.
- Still not done: second-device pairing UI (needs the remote listener), semantic knowledge index (no embedding model), Windows client, notarization, event-based triggers in the UI.

## 0.4.5 — 2026-12-16 — Autonomous execution of goal steps (migration 0029)
- Added: a goal can carry up to 8 fixed steps (read-only tools inside its own scope, arguments validated when it is written, immutable afterwards). When a schedule starts a run, the Core performs the steps itself, one after another, with no client present: policy and the owner's per-tool autonomy level (L3 «Autonomo») are re-checked at each step; a step that would change anything, is outside scope or below the level is HELD, never run; the run stops at the first failed or held step, when the kill switch cancels it, or at the owner's time limit. A step tied to a criterion records what the Core observed as verified evidence (success or failure).
- Added: `SetLevel` RPC (read-only tools only; a write can never be made autonomous) and Obiettivi screen controls: autonomy level per tool, a steps editor, and the latest step results on each goal.
- Fixed: runs started by a schedule stayed ACTIVE forever and counted against the concurrency limit, so after two starts every further start was held; runs now end SUCCEEDED or FAILED.
- Fixed: a schedule fired a slot that lay before the trigger existed (a daily 09:00 trigger made at 10:00 ran at once); it now starts from its creation.
- Tests: `automation.rs::an_approved_goal_runs_its_read_only_steps_on_schedule_and_never_beyond_its_level` (real Core, gRPC, PostgreSQL, real scheduler tick), store test for creation-relative slots.
- Still not done: writes are never autonomous (by design); a Core restart mid-run leaves that run ACTIVE until the owner's time limit reaps it; not visually verified.

## 0.4.4 — 2026-12-16 — Sub-agents in chat, pathless tools, goals, automations, security, knowledge
- Added: chat requests the sub-agents can serve («che ore sono», «panoramica del workspace», «cerca nei file X») are planned by the orchestrator and given, step by step and in waves, to the narrowest *approved* agent; the reply names who ran each step. Steps no approved agent may run are run by the Core and the reply says so. Read-only by construction. New built-in agent `clerk`.
- Added: pathless tools `time.now` and `calc.eval` (no approval, no path; a path is refused).
- Added: `AutomationService` (goals with measurable criteria and a run budget, owner approval, owner-attested evidence, schedules every N seconds or daily, per-trigger switch, kill switch with visible state) and `SecurityService` (audit chain re-verified on each visit, open incidents, bound devices with revoke). Policy actions `goal.*`, `autonomy.*`, `security.*` are seeded for the owner only.
- Added: Obiettivi (goals + automations + kill switch), Sicurezza (audit, incidents, devices, autonomy) and Conoscenza (word search across memories and workspace files; no embeddings) screens; navigation has 11 sections, ⌘1…⌘9 for the first nine.
- Honest limits: a fired schedule is recorded and accounted for (budget, quiet hours, daily cap, kill switch) but the goal's steps are not yet executed autonomously; pairing a second device needs the remote listener, which this build does not enable; knowledge search is lexical.
- Tests: `automation.rs` (real Core, gRPC, PostgreSQL), `chat_tools.rs` sub-agent flow, pathless tools in `tools.rs`, delegation rules in `orchestrator.rs`.

## 0.4.3 — 2026-12-16 — Google file import, permissions, live context, navigation bar
- Added: Connectors: drop (or choose) the OAuth client JSON; it is imported and the browser sign-in opens straight away. Clear messages for a wrong file type (Web, service account) and for missing permission.
- Added: Settings → Permessi: microphone state with a request button, what the Core lets JARVIS do on its own, the workspace folder.
- Added: Core: every model call now carries a situational note (identity, local date and time with zone, Core phase, network state) and an instruction not to invent news, weather or mail. Tests in `conversation.rs`.
- Added: navigation bar under the header (the single place to pick sections, also in the new «Vai» menu, ⌘1…⌘8), with live chips: next calendar event (only if Calendar is granted), approvals waiting, active model, network, date and clock. Badges for agents to review.
- Changed: removed the duplicated Chat/Search buttons from the voice dock, the duplicate clock in the status bar, the duplicate title in the header and the per-section back button (Esc still returns).
- Fixed: the holographic core showed rectangular seams (precision loss in the sine-based noise hash); now sine-free hashes. `JARVIS --render-core <dir>` renders the core offscreen to PNG for checking without a screen capture.
- Not verified: the live window, the Google sign-in with a real client, the new navigation bar on screen.

## 0.4.2 — 2026-12-16 — Agents, Tools and Analytics screens; clearer installer
- Added: Agenti screen over a new `AgentService` (policy `agent.read`, `agent.decide`): review each proposed sub-agent (purpose, tools, data, limits, digest), approve, reject or revoke. The approval names the digest shown; a stale or different digest is refused by the Core.
- Added: Strumenti screen: run `fs.list|tree|stat|read|search` at once, prepare an `fs.write` with its diff and approve it, see recent runs and output. Read tools may now name the workspace root as `.`; a write to the root is still refused.
- Added: AI Analytics screen with what the Core really counts (model requests, in flight, pending approvals, database size, every counter). Costs and tokens are stated as not recorded, not estimated.
- Changed: the installer window shows the whole background (the title bar had cut off the first-open hint), readable labels, dashed drop target around Applications and a clearer arrow.
- Verification: `agents.rs` integration test (real Core, gRPC, PostgreSQL), root-tree assertions in `tools.rs`. NOT verified: how the three screens and the installer look on screen (no screen capture was taken).

## 0.4.1 — 2026-12-16 — Try Gmail and Calendar from the Connectors screen
- Fixed: the owner principal was never allowed `connector.import|auth|read|disconnect` in a real install (default-deny), so the Connectors screen could not work outside tests. `ensure_owner` now seeds them, also on existing installs.
- Added: `ConnectorService.Read` (policy `connector.read`): recent Gmail headers (subject, sender, date, 240-character snippet) and upcoming Calendar events (title, place, start). Only operations the granted scopes allow; the Core refreshes and attaches the token itself and never returns it; a 401 from Google moves the connector to a re-sign-in state. Writes are not reachable through it.
- Added: "Prova" section in Connettori with one button per granted operation and the result list; clear Italian messages for a disabled API, a refused token or no connection.
- Verification: `the_owner_reads_mail_and_events_only_for_granted_scopes` (real Core binary, gRPC, PostgreSQL) against a scripted loopback double of Google. NOT verified: a real Google account (needs the owner's Google Cloud project, Gmail and Calendar APIs enabled, and the owner as a test user on the consent screen).

## 0.4.0 — 2026-12-15 — Voice, tools, sub-agents, steadier Core
- Added: local speech recognition. whisper.cpp v1.9.6 (MIT, pinned to a commit, built by `scripts/build_whisper.sh`) is bundled in the app; the microphone button listens, ends the sentence on silence (`Endpointer`), recognizes it with the Whisper model downloaded in Settings and sends it as a chat message. Nothing leaves the Mac. Without a model the button only meters the level and says why.
- Added: English replies use a calm British male system voice (Daniel when installed). It is a generic style, not an imitation of any real person.
- Added: read-only tools `fs.stat`, `fs.tree`, `fs.search` (bounded: 2000 entries, 6 levels, 300 lines, 1 MB per file; symbolic links never followed; paths confined to the workspace) with owner policy actions `tool.fs.stat|tree|search`.
- Added: orchestrator and sub-agents. `jarvis_domain::orchestrator` defines `orchestrator`, `scout`, `reader`, `scribe`, `keeper` manifests (least privilege), assigns each plan step to the narrowest agent that may use its tool, and hands out ready steps in waves of at most four. The Core proposes them at startup; every one waits for the owner's approval of its exact digest. The orchestrator is not yet driven by the chat path: it is the validated planning layer.
- Fixed: the Core no longer stays in SAFE_MODE after its own lease lapsed (Mac sleep, a slow disk). It takes the lease back and leaves the mode it entered itself; a SAFE_MODE requested by the owner is never undone, and a real second Core still triggers it.
- Changed: the client polls overview and connector state every 5 s instead of every second and only writes observable state when it changed; the background animation runs at 15 fps. Measured on screen: not done (no screen capture); only the number of calls and invalidations was reduced.
- Fixed: `gen_swift_contracts.sh` built both plugins in one command, which left one missing on a clean clone.
- Verification: `JARVIS --speech-selftest` (system voice → resampler → endpointer → Whisper small-q5_1: Italian 100%, English 100% of the words; silence gives no text). A live microphone and the permission prompt were not exercised.

## 0.3.5 — 2026-12-15 — Portable across Macs
- Added: portable backup (Settings → Dati e privacy → Passare a un nuovo Mac): one password-sealed file with the database and keys; restore from the first-run screen of a fresh install ("Ho già JARVIS su un altro Mac").
- Fixed: a database restored from a backup kept the lease of the Core that was running when the backup was taken, so the first Core waited for it to expire. Restore now frees it (`restore_backup`, covered by a Rust test).
- Fixed: on a clean clone the `.NET` step of `just ci` failed (format check ran before the protobuf types existed). Found by building from a fresh clone of the private repository.
- Changed: build scripts no longer assume `/opt/homebrew`; `docs/release/NEW_MAC.md` (also inside the app) describes install, data move, rebuild and key handling.
- Verification: `JARVIS --backup-selftest` (run by `scripts/verify_dmg.sh`) moves a memory from one throwaway install to an empty one.

## 0.3.4 — 2026-12-15 — Local model downloads inside the app
- Added: Settings → Modelli locali. The owner downloads Whisper speech models manually (source, exact size and pinned SHA-256 shown); https from huggingface.co and its CDN only; pause/resume; verified, atomically installed, removable. Nothing is fetched automatically. The models are not yet used for recognition.
- Verification: `JARVIS --models-selftest` (offline) is run by `scripts/verify_dmg.sh`.

## 0.3.3 — 2026-12-15 — Settings window wired to the Core
- Added: the gear opens a real Settings window (⌘,) with General, Core and controls, Model, Voice, Data and privacy, About. Owner controls (suspend, resume, safe mode, network isolation, emergency stop), memory export, NIM key and model, engine restart, logs, erase-all-data and launch at login act on the real Core and engine.
- Verification: `JARVIS --engine-selftest` now also drives suspend/resume, safe mode, network isolate/restore, memory export and the overview through the same calls the window uses.

## 0.3.2 — 2026-12-15 — Microphone crash fix
- Fixed: the app crashed when the microphone was enabled (the audio-thread tap inherited main-actor isolation and trapped). Regression check: `JARVIS --mic-selftest`, run by `scripts/verify_dmg.sh`.

## 0.3.1 — 2026-12-15 — First macOS release (single-file)
- Added: installable `JARVIS-0.3.0-macos-arm64.dmg` (drag-to-Applications), generated app icon, first-run setup assistant, bundled Core and PostgreSQL 17 (`scripts/build_release_dmg.sh`, `scripts/verify_dmg.sh`).
- Added: slices 36–40 (agents, goals/autonomy, knowledge graph and capabilities, extensions/scheduler/migration, checkpoints/profile); migrations 0023–0027.
- Security: release risk register (`docs/security/RELEASE_RISK_REGISTER_0.3.0.md`). The app is ad-hoc signed and not notarized.
- Changed: the release is a single DMG; SBOM, notices and the signing public key live inside the app (`Contents/Resources/legal`). Includes slices 40–41 (migrations 0027–0028).
- Not done: Windows client, hardware voice, remaining NOT_RUN requirements listed in `docs/IMPLEMENTATION_STATUS.md`.

## 0.2.0 — 2026-12-15 — Voice-first and Google OAuth
- Added shared speech pipeline, background wake runtime, speech model registry, native dashboard specification and Google OAuth lifecycle.
- Advanced initial voice capability to M03; M07 focuses on full-duplex and rendering maturity.
- Added traceable acceptance tests; no software tests executed.

## 0.1.0 — 2026-12-15 — Initial design baseline
- Consolidated the 50 approved design choices and owner constraints into the greenfield documentation set.
- No software implementation or test execution is claimed.
- Added provisional engineering defaults, risk controls, acceptance tests and milestone gates.

Future entries distinguish Added, Changed, Fixed, Security, Deprecated and Removed. Link each entry to affected requirement IDs and ADRs. Record breaking changes, migration procedures and release evidence.

## Design traceability

Supporting specification; see linked domains.

## 0.3.0 — 2026-12-15

Persistent cross-client conversation, FREE_ONLY policy with optional budgeted Claude, usage ledger and Claude-equivalent analytics, detailed native visual design. Paid speech candidates removed. All new acceptance tests NOT_RUN.

## Unreleased — M00 Foundation (in progress)

### Added
- Monorepo scaffold, `jarvis.v1` common/health contracts with shared fixtures, Rust `jarvis-domain` envelope validation, Python/.NET/Swift fixture consumers, toolchain probe, quality gates (`just ci`), threat register, conflicts log and implementation registry (`docs/`). Requirements REQ-REPO-001/002/003, REQ-TEC-001, REQ-TEST-001/004, REQ-SECPOL-001 now PASS on macOS arm64 only; REQ-DEV-001/003, REQ-TEST-005, REQ-CONTRIB-001/002 BLOCKED. See `docs/IMPLEMENTATION_STATUS.md`.
