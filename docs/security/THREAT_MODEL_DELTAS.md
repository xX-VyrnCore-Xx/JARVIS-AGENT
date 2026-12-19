# Threat model deltas

Every slice that adds an attack surface records here what changed in the threat picture and which
**negative tests** (tests that must fail closed) prove the control. `scripts/check_threat_model.py`
(run by `just arch`) fails the gate when a slice has no delta, no negative test, the named test does
not exist, or a migration is not mentioned (REQ-SEC-005, AT-SEC-005).

### Slice 9 — remote pairing over mutual TLS (migration 0007)
- Threat delta: a network listener now exists (opt-in, never wildcard). Spoofed or unpaired clients, pairing-code guessing/replay, forged principals, stale device sessions.
- Negative test: `core/crates/jarvis-core/tests/remote.rs::unpaired_device_can_do_nothing_and_a_wrong_pin_cannot_even_connect`
- Negative test: `core/crates/jarvis-core/tests/remote.rs::a_pairing_code_cannot_be_replayed_by_another_device_or_reused`
- Negative test: `core/crates/jarvis-core/tests/remote.rs::pairing_attempts_are_throttled_per_certificate`
- Negative test: `core/crates/jarvis-core/tests/remote.rs::the_remote_listener_refuses_wildcards_and_survives_garbage`

### Slice 10 — tasks, runs, fencing (migration 0008)
- Threat delta: workers/attempts can be stale, duplicated or killed; effects can be repeated blindly.
- Negative test: `core/crates/jarvis-store/tests/runs.rs::a_stale_worker_cannot_commit_after_its_lease_expired_and_the_task_was_reassigned`
- Negative test: `core/crates/jarvis-store/tests/runs.rs::a_crash_after_the_effect_was_sent_is_never_blindly_repeated`
- Negative test: `core/crates/jarvis-store/tests/runs.rs::a_revoked_principal_cannot_obtain_new_execution_leases`

### Slice 12 — worker service (migration 0009)
- Threat delta: a separate worker process talks to the Core; a compromised worker may try to reach control, policy or other principals' data.
- Negative test: `core/crates/jarvis-worker/tests/process.rs::a_worker_can_reach_only_the_worker_service_and_only_with_a_grant`
- Negative test: `core/crates/jarvis-worker/tests/process.rs::killing_a_worker_after_the_effect_never_repeats_it`

### Slice 13 — capabilities and approvals (migration 0010)
- Threat delta: delegated authority can widen, outlive its parent or be replayed; approvals can be substituted or reused.
- Negative test: `core/crates/jarvis-store/tests/grants.rs::delegation_is_intersection_only_and_revocation_cascades`
- Negative test: `core/crates/jarvis-store/tests/grants.rs::an_approval_is_bound_to_exact_parameters_and_consumed_once`
- Negative test: `core/crates/jarvis-store/tests/grants.rs::concurrent_consumption_has_exactly_one_winner`

### Slice 14 — telemetry, alerts, incidents (migration 0011)
- Threat delta: telemetry and alerts can leak content; alert floods; incomplete incident closure.
- Negative test: `core/crates/jarvis-worker/tests/process.rs::a_run_is_traceable_across_core_and_worker_and_the_export_leaks_nothing`
- Negative test: `core/crates/jarvis-store/tests/alerts.rs::concurrent_identical_alerts_collapse_to_one`
- Negative test: `core/crates/jarvis-store/tests/alerts.rs::a_critical_alert_opens_an_incident_deterministically_and_closure_needs_evidence_and_signoff`

### Slice 15 — backups, restore, tombstones (migration 0012)
- Threat delta: backup files can be read, tampered, truncated or replayed; deleted data can resurface after a restore.
- Negative test: `core/crates/jarvis-core/tests/backup.rs::tampered_truncated_and_wrong_key_backups_fail_and_leave_no_database`
- Negative test: `core/crates/jarvis-core/tests/backup.rs::encrypted_backup_restores_without_any_plaintext_artifact_and_data_is_intact`
- Negative test: `core/crates/jarvis-core/tests/backup.rs::restoring_an_old_backup_reapplies_deletions_so_obsolete_records_do_not_resurface`

### Slice 16 — connector registry, egress gateway, identity (migration 0013)
- Threat delta: the Core can now send data to external destinations; a prompt-injected or buggy caller may try to exfiltrate secrets, use an unregistered host, follow a redirect or override the identity.
- Negative test: `core/crates/jarvis-core/tests/egress.rs::unknown_disabled_and_unacknowledged_destinations_never_see_a_byte`
- Negative test: `core/crates/jarvis-core/tests/egress.rs::disallowed_data_never_reaches_the_wire_and_secrets_are_redacted_in_allowed_data`
- Negative test: `core/crates/jarvis-core/tests/egress.rs::redirects_are_reported_and_never_followed`
- Negative test: `core/crates/jarvis-core/tests/egress.rs::isolation_suspension_registry_outage_and_non_loopback_all_fail_closed`
- Negative test: `core/crates/jarvis-store/tests/identity.rs::identity_is_owner_approved_versioned_and_identical_for_every_provider_and_client`

### Slices 17-18 — inference gateway, cost policy, usage ledger (migration 0014)
- Threat delta: prompts now flow to remote model providers and a paid provider exists; prompt-injected or buggy callers may exfiltrate sensitive context, burn the free quota (account ban risk), trigger paid calls, or act on partial or malformed model output.
- Negative test: `core/crates/jarvis-core/tests/inference.rs::restricted_or_unclassified_context_never_reaches_a_remote_provider`
- Negative test: `core/crates/jarvis-core/tests/inference.rs::without_a_free_alternative_the_result_is_explicitly_unavailable_not_paid_not_fabricated`
- Negative test: `core/crates/jarvis-core/tests/inference.rs::claude_runs_only_after_opt_in_with_atomic_reservations_and_exact_settlement`
- Negative test: `core/crates/jarvis-core/tests/inference.rs::broken_malformed_stalled_cancelled_and_redirected_streams_are_explicit_never_complete`
- Negative test: `core/crates/jarvis-store/tests/inference.rs::one_hundred_concurrent_requests_never_exceed_the_cap_in_any_rolling_minute`
- Negative test: `core/crates/jarvis-store/tests/inference.rs::parallel_claude_reservations_cannot_overshoot_and_a_key_alone_enables_nothing`

### Slice 19-20 — admission queue, tool gate, reflection review, evaluation gate (migration 0015)
- Threat delta: model output can now propose tool calls and improvements; retrieved content can carry injected instructions; a persona or reflection could be abused to widen authority or self-modify; a flood of requests could starve interactive work.
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::a_model_generated_tool_request_cannot_bypass_policy_or_execute_directly`
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::ambiguous_destructive_commands_never_execute_and_clear_ones_need_an_exact_approval`
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::injected_instructions_in_retrieved_content_cannot_escalate_privileges`
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::a_malicious_persona_instruction_changes_style_only_never_authorization`
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::reflection_is_redacted_and_improvements_need_a_reviewed_regression_test`
- Negative test: `core/crates/jarvis-eval/tests/gate.rs::the_release_gate_fails_when_a_critical_security_case_regresses`

### Slice 21 — conversation ledger (migration 0016)
- Threat delta: conversations now hold user content centrally; a second principal could read or write another's thread, a retrying client could duplicate a consequential command, and a vague destructive follow-up ("delete it") could be resolved to the wrong file.
- Negative test: `core/crates/jarvis-core/tests/conversation.rs::two_clients_share_one_ordered_ledger_across_a_core_restart_without_duplicates`
- Negative test: `core/crates/jarvis-eval/tests/gate.rs::the_release_gate_fails_when_a_critical_security_case_regresses`

### Slice 25 — typed file tools and durable tool runs (migration 0017)
- Threat delta: the Core can now read and change files on the owner's machine. Risks: path traversal and symlink escape out of the workspace, a write applied without the owner having seen the exact change, an approval reused or moved to other arguments, a stale write overwriting a file that changed meanwhile, secrets leaking through tool output, oversized files exhausting memory, and a crash leaving an unknown effect.
- Negative test: `core/crates/jarvis-core/tests/tools.rs::authorized_file_workflow_with_diff_approval_and_postcondition`
- Negative test: `core/crates/jarvis-core/tests/cognition.rs::a_model_generated_tool_request_cannot_bypass_policy_or_execute_directly`

### Slice 27 — chat proposes tool runs (migration 0018)
- Threat delta: free text from the owner (or text quoted from a file or page) can now lead to a tool run. Risks: a file or web page whose content reads like a command, a retried client turn creating a second proposal, a principal with chat rights but no tool rights obtaining file content through chat, and a write applied without the owner's approval.
- Negative test: `core/crates/jarvis-core/tests/chat_tools.rs::chat_reads_at_once_and_proposes_writes_that_wait_for_approval`

### Slice 29 — durable memory (migration 0019)
- Threat delta: the Core now stores facts about the owner. Risks: a record without provenance or scope that cannot be audited or scoped, credentials stored as memory, sensitive inferences saved without approval, one principal reading another's memory or a prompt receiving sensitive records, plaintext content at rest or in the audit chain, and a deleted record surviving in search, export or a restored backup.
- Negative test: `core/crates/jarvis-core/tests/memory.rs::memory_is_gated_filtered_durable_correctable_and_deletable`

### Slice 30 — memory in chat and in model prompts (no migration)
- Threat delta: chat can now store and recall memories and add matching ones to a remote model prompt. Risks: sensitive or credential-like text entering a prompt or the store through chat, a principal without memory rights using chat to read or write memory, and over-sharing context with the model.
- Negative test: `core/crates/jarvis-core/tests/memory.rs::chat_remembers_and_recalls_under_the_same_policy`

### Slice 31 — Google connector OAuth lifecycle (migration 0020)
- Threat delta: the Core now holds an OAuth client secret and refresh/access tokens for the owner's Google account and opens a loopback listener during sign-in. Risks: a malicious or web/service-account client file or a redirected endpoint, a forged, replayed or late callback, authorization-code interception, tokens or secrets in storage, logs, audit or API answers, tools dispatched with an expired, revoked or partial grant, and connector content reaching a remote model.
- Negative test: `core/crates/jarvis-core/tests/connectors.rs::google_connector_lifecycle_against_a_scripted_token_endpoint`

### Slice 32 — Interrupted replies and delivered boundary (migration 0021)
- Threat delta: a client can now tell the Core how much of a reply was heard. Risks: a client claiming more was heard than the reply holds, raising the boundary after the fact, interrupting another principal's conversation or a user turn, and the cut text steering a later model answer as if it had been delivered.
- Negative test: `core/crates/jarvis-core/tests/interruption.rs::an_interrupted_reply_keeps_its_boundary_and_repeats_nothing`

### Slice 34 — Retry backoff and task deadlines (migration 0022)
- Threat delta: a failing task could be hammered in a retry storm, or a stale task could start long after the owner stopped caring and act on outdated intent. Retries now wait a capped, jittered backoff; a task past its deadline is failed instead of dispatched, and a retry that cannot start before the deadline is dropped. Effects in flight still end in UNKNOWN_EFFECT, never a retry.
- Negative test: `core/crates/jarvis-store/tests/runs.rs::a_task_past_its_deadline_is_failed_not_dispatched_and_a_retry_that_cannot_finish_in_time_is_dropped`

### Slice 36 — Governed agents and delegation (migration 0023)
- Threat delta: agents introduce delegated authority. Risks: an unapproved or edited manifest running, an agent approving itself or its own policy, a child gaining more than its parent, unbounded recursion or fan-out, parallel children overspending a shared budget, loops and repeated unauthorized requests, two agents overwriting the same revision, a revoked agent resuming after restart, and secrets leaking through results or traces.
- Negative test: `core/crates/jarvis-store/tests/agents.rs::an_agent_stays_inactive_until_the_owner_approves_exactly_its_manifest`

### Slice 37 — Goals, autonomy levels, triggers and kill switch (migration 0024)
- Threat delta: autonomous starts add risks of self-granted autonomy, an agent raising its own budget or widening its scope, a goal running without verifiable criteria, duplicate or replayed triggers causing repeated side effects, runaway dispatch (quiet hours, daily budget, concurrency, cooldown), and no way to stop it. Mitigations: owner-only mutation of levels, budgets, scope, policy, triggers and suspension; dedup key committed in the same transaction as the run; a fixed-order gate with no model; expiry and scope change force owner review.
- Negative test: `core/crates/jarvis-store/tests/goals.rs::autonomy_levels_are_per_capability_owner_set_and_destructive_effects_always_ask`

### Slice 38 — Knowledge graph and capability engine (migration 0025)
- Threat delta: the graph and learned capabilities add risks of poisoned or unsourced facts, generated inferences treated as truth, private data leaking through graph traversal, runaway traversal, failed runs or generated code becoming trusted procedures, secrets or dangerous constructs in generated code, activation on a revoked dependency, and an agent approving its own capability. Mitigations: provenance required to promote, inferences never promoted, scope checks on claim and both entities at every hop with depth and node caps, success-only sources, static scan, tests, baseline comparison and owner-only approval and activation.
- Negative test: `core/crates/jarvis-store/tests/knowledge.rs::graph_expansion_is_bounded_and_never_leaks_through_unauthorised_edges`

### Slice 39 — Extensions, migration seal and in-Core scheduler (migration 0026)
- Threat delta: extensions add risks of tampered or incompatible artifacts, dependency cycles, silent privilege growth on upgrade, a broken update leaving leases or half-applied data, and an unreviewed extension acting with ambient authority. The migration seal removes the risk of two authoritative Cores writing at once. The scheduler moves autonomy into the daemon, so it is gated by the same owner policy and kill switch. Mitigations: hash verified at stage and again at activation, owner-only activation with explicit grants, quarantine plus run cancellation, rollback only when declared data-safe, sealed source and sealed copy until owner activation.
- Negative test: `core/crates/jarvis-store/tests/extensions.rs::an_upgrade_that_asks_for_new_permissions_stays_pending_until_the_owner_grants_them`

### Slice 40 — Checkpoints, output verification and user profile (migration 0027)
- Threat delta: a worker could report success for output that is not what the task was expected to produce, a stale worker could overwrite a newer checkpoint, a profile could be built from unapproved sensitive inferences or an inference could silently override the owner's own statement, and personalization could keep injecting data after the owner turned it off. Checkpoints are written only under a valid fenced lease, success with a mismatching output hash becomes a failure, a sensitive attribute needs the owner's own statement or confirmation, an explicit record always wins over an inferred one, and the switch removes the profile entirely.
- Negative test: `core/crates/jarvis-store/tests/assurance.rs::an_incorrect_output_hash_prevents_success`

### Slice 41 — Scheduled tasks carried by triggers (migration 0028)
- Threat delta: a trigger can now start a task without any client present. Risks: a non-owner attaching a task to a trigger, an arbitrary or malformed task kind, a slot starting a run without its task or twice, and an unauthorized worker executing the task. Only the owner can set the task (checked in the store), the kind and size are constrained by the database, the task is created in the same transaction as the dedup key and the run, and a worker still needs `worker.execute` to claim it.
- Negative test: `core/crates/jarvis-worker/tests/scheduled.rs::a_scheduled_task_completes_with_no_ui_connected_and_only_the_owner_can_attach_it`

### Slice 42 — Autonomous execution of goal steps (migration 0029)
- Threat delta: a schedule can now cause tool calls with no client present. Risks: a goal gaining power after approval (steps changed), an autonomous run writing files or using a tool outside its scope, running at a level the owner never granted, running past the kill switch, one run starving the rest (it stayed ACTIVE and consumed the concurrency allowance), and results shaping the owner's view of success. Mitigations: steps are validated at creation (read-only low-risk tools only, inside the goal's scope, arguments checked) and immutable afterwards; every step re-checks policy and the per-capability autonomy level (L3 or higher) at execution; a step that needs more is HELD, never run; a run is cancelled or finished only from ACTIVE, so the kill switch always wins; the whole run has the owner's maximum duration; results are append-only, redacted and capped; criterion evidence is written only from what the Core itself observed.
- Negative test: `core/crates/jarvis-core/tests/automation.rs::an_approved_goal_runs_its_read_only_steps_on_schedule_and_never_beyond_its_level`

## Slice 43 — Remote listener switch in the app
- New exposure: when the owner enables it, the Core accepts TCP+TLS 1.3 on one private IPv4 address. Mitigations unchanged and still enforced by the Core: wildcard binds refused, mutual TLS with pinned SHA-256 fingerprints, handshake cap and deadline, only Core/Event/Pairing services mounted, a device is default-deny until paired and granted, pairing codes single-use, 5 minutes, throttled per certificate. The app only offers private-range addresses; it is off by default and turning it off removes the listener at the next engine start.
- Residual: an address on a hostile shared network is reachable by that network (rely on the pairing code + fingerprint check); global pairing throttling and certificate rotation are not implemented.
- Negative tests: `core/crates/jarvis-core/tests/remote.rs` (unpaired device, wrong pin, replay, throttling, revocation, wildcard refusal).

## Slice 44 — In-app updater
- New capability: the app downloads and executes code from GitHub. Controls: read-only fine-grained token in the Keychain (this-device-only, never logged); the token is stripped on the redirect to object storage; only a release with exactly one `.dmg` asset and a SHA-256 in its notes is considered; size and SHA-256 are checked before mounting; `codesign --verify --deep --strict`, bundle identifier and version must match the running app and the release; the swap happens only from a writable, non-translocated, non-DMG location and rolls back on failure.
- Residual: the hash and the asset come from the same repository (a compromised repository or token with write access can publish a malicious update); ad-hoc signatures carry no publisher identity. A release-signing key pinned in the app (ADR needed) would close this and is not implemented.
- Tests: `JARVIS --update-selftest` (run by `scripts/verify_dmg.sh`): identity mismatch, version mismatch and bad hash notes are refused.

## Slice 45 — File-change triggers
- New input: file names and times inside the workspace can start an owner-approved goal. The trigger only chooses WHEN; what runs is the goal's fixed, owner-approved, read-only steps at levels the owner granted, so a file's name or content never chooses an action. Event fields carry paths only, never contents. Bounds: scan limited in depth, count and events per tick; per-trigger one-minute cooldown; the autonomy gate (daily limit, concurrency, quiet hours, kill switch) applies. `event_dir` cannot be absolute or contain `..`.
- Residual: a process that can write into the workspace can trigger runs up to those limits.
- Negative test: the `automation.rs` file-event test (change outside the folder starts nothing; one change is one run).

## Slice 46 — Second device as the owner
- New input: a device paired from Settings → Dispositivi remoti is now bound to the owner's principal (`local-owner`, kind `OwnerDevice`), so it sees the owner's conversations and acts under the owner's policy. Before, it was bound to its own name and saw nothing. The listener still serves only `CoreService`, `EventService`, `ConversationService` and `PairingService`; memory, goals, connectors, tools and security remain reachable only on the local socket. Each device still has its own certificate and can be revoked alone; a device cannot name another principal than its own (`PermissionDenied`).
- Residual: a stolen paired device (and its DPAPI/0600-protected key) can read and write the owner's conversations until revoked. Mitigation: pair only your own machines, revoke from the Security view, the device key is sealed with DPAPI on Windows.
- New read: `ListConversations` returns titles and times of the caller's own conversations only. Titles are now the first 48 characters of the first message, so they can contain what the owner typed (stored in the same Core database).
- Negative tests: `remote.rs::a_device_paired_as_the_owner_lists_the_same_conversations_and_a_stranger_sees_none` (stranger sees none; spoofing another principal is denied).

## Slice 47 — Rename conversations
- New write: a paired device (bound to the owner) can change the title of the owner's conversations (`conversation.rename`, default-deny policy, own conversations only, 1–200 characters). It cannot touch turns. Residual: a stolen paired device can rename history until revoked. Negative tests are in the `remote.rs` sync test (blank title, stranger).

## Slice 48 — Goals readable from paired devices
- New input: the remote listener also serves `AutomationService`, through `ReadOnlyAutomation`: `ListGoals`, `ListTriggers` and `Autonomy` pass to the normal handlers (default-deny policy, `goal.read`/`autonomy.read`, device may only act as itself); every write (create/move/attest goal, triggers, run now, autonomy switch, levels, limits) returns `PermissionDenied` before any policy is consulted. A stolen device therefore cannot approve a goal, start a run or lift the kill switch.
- Disclosed: goal descriptions, step arguments and recent results (paths, tool names) become readable to a paired device until it is revoked.
- Negative test: `core/crates/jarvis-core/tests/remote.rs::a_paired_device_can_read_goals_and_autonomy_but_never_change_them` (write denied even with an allow rule; no rule means no read).

## Slice 49 — Memory readable from paired devices
- New input: the remote listener also serves `MemoryService` through `ReadOnlyMemory`: `Search` and `List` use the normal handlers (default-deny policy, `memory.read`, device acts only as itself) and then drop every `sensitive` record; a search that asks for `sensitive` is refused. `Remember`, `Correct`, `Forget` and `Export` return `PermissionDenied`. Sensitive memories therefore never leave the Core host, even if a device's policy holds `memory.sensitive`.
- Disclosed: public and internal memories (content, source, scope) are readable by a paired device until it is revoked.
- Negative test: `core/crates/jarvis-core/tests/remote.rs::a_paired_device_reads_non_sensitive_memories_and_never_writes_or_sees_sensitive_ones`

## Slice 50 — Read-only views of connectors, tools, agents, security and system facts
- New input: the remote listener serves `ConnectorService`, `ToolService`, `AgentService`, `SecurityService` and `SystemService`. Only reads pass to the normal handlers (`connector.read` status, `tool.runs.read`, `agent.read`, `security.read` for audit/incidents/devices, and `system.read` for the dashboard facts, each default-deny and device-as-itself). Everything else returns `PermissionDenied` before any policy lookup: importing client secrets, starting or refreshing OAuth, disconnecting, `Read` (mailbox/calendar content), proposing/approving/executing/cancelling tools, deciding agents, and revoking devices. A stolen device therefore cannot revoke the other devices, execute a tool, or read mail.
- Disclosed to a paired device until revoked: connector state and granted scopes (never tokens), tool run history, agent definitions, the audit tail and incident queue, the device list with fingerprints, and the dashboard facts (connector list, engine status).
- Negative test: `core/crates/jarvis-core/tests/remote.rs::a_paired_device_gets_read_only_views_of_the_other_services`

## Slice 51 — Archive conversations (migration 0030)
- New write: `conversation.archive` sets or clears `archived_at` on the caller's own conversation (owner-bound devices included). It hides the conversation from the default list; no turn is changed or deleted, so the append-only ledger and the audit trail are untouched. Residual: a stolen paired device can hide history from the list until revoked; `include_archived` shows it again and nothing is lost.
- Negative test: `core/crates/jarvis-core/tests/remote.rs::a_device_paired_as_the_owner_lists_the_same_conversations_and_a_stranger_sees_none`

## Slice 52 — Least-privilege runtime role (migration 0031)
- Threat delta: until now the daemon connected as the database owner, so any SQL-level flaw could drop tables, delete turns or rewrite the audit chain. The daemon now assumes `jarvis_core_runtime` on every working connection: select/insert/update only where a service role was granted it, nothing on tables outside those grants, no DDL, no DELETE or TRUNCATE. Migrations use one separate owner connection that never serves requests.
- Residual: the owner connection lives in the same process (used by `migrate` only); one role still covers core, security and worker access, so a compromised Core process keeps the union of those grants; Unix-socket peer trust to PostgreSQL is unchanged.
- Negative test: `core/crates/jarvis-store/tests/runtime_role.rs::the_runtime_role_works_but_cannot_change_the_schema_or_rewrite_history`

## Slice 53 — Proactive marks (migration 0032) and read-only weather (ADR-044)
- Threat delta (marks): `core.proactive_mark` stores only a key (`brief|day`, `remind|id`, `learn|tool`, `anom|key`) and a time so a restart does not repeat a notice; no message text, no personal data, pruned after 3 days. Residual: whoever can write the table can suppress a notice for up to 3 days; the table is written only by the Core's own role and the security baseline is still rebuilt after a restart.
- Threat delta (weather): a new outbound path. `weather.now` sends the place name and coordinates rounded to two decimals to Open-Meteo. It cannot start unless the owner registered and enabled both destinations with the notice, every call is decided and audited by the egress policy before a byte is sent, secret-shaped input is redacted and then refused, redirects are never followed, and automations and goals exclude it (only `SideEffect::None` qualifies). Residual: Open-Meteo learns the places the owner asks about and the owner's IP address; news, web search and GitHub are not covered by this slice.
- Negative test: `core/crates/jarvis-core/tests/weather.rs::weather_is_fetched_only_through_an_enabled_connector_and_leaks_nothing_else`

## Slice 54 — News headlines (ADR-044)
- Threat delta: `news.headlines` adds one more registered destination (`www.ansa.it`) under the same rules as slice 53: registered and enabled by the owner, decided and audited before sending, redirects never followed, excluded from automations and goals. Nothing about the owner is in the request (a fixed path); the feed text is parsed to plain titles and capped, never executed. Residual: the publisher sees the owner's IP address; a hostile feed could show misleading headlines (shown as quoted text with the source named).
- Negative test: `core/crates/jarvis-core/tests/weather.rs::news_headlines_come_only_from_an_enabled_connector`

## Slice 55 — GitHub connector with approved writes (ADR-045)
- Threat delta: a new outward effect and a new long-lived credential. A GitHub token can read private code and, with write scopes, create repositories and close work. Controls: the token lives only in a 0600 file written by the owner's app and read once at start-up (the Core refuses a group- or world-readable file), is never logged, audited, proposed or shown (`Debug` redacts it); every write is `External`/High, so it needs an approval bound to the exact fields (the window shows each one, a public repository is shown in capitals); only repositories of the one configured login can be named, checked before the network and again when running; no delete, merge, push, force or settings tool exists, so a prompt-injected model cannot reach them; repositories are private unless the owner chose public; text that the egress screening would change (a secret) makes the write fail instead of sending something other than what was approved; an unconfirmed answer is UNKNOWN_EFFECT and is never retried; reads are `NetworkRead` and are excluded from automations and goals.
- Residual: the token's own scopes are the real ceiling (a classic token with `repo` can do more than JARVIS asks; use a fine-grained token limited to Issues, Pull requests and Administration for the chosen repositories); a repository the owner made public stays public until the owner changes it on GitHub.
- Negative tests: `core/crates/jarvis-core/tests/github.rs::secrets_numbers_and_foreign_repositories_never_leave`, `::a_disabled_connector_sends_nothing`, `::a_github_write_runs_only_after_the_owner_approves_those_exact_fields`

## Slice 56 — Pull request merge, calendar change/delete, mail reply (ADR-045 amended, ADR-046)
- Threat delta: three more outward effects, all `External`/High with an approval bound to the exact fields. Merge is the one that cannot be undone from JARVIS (the approval window says so; GitHub can revert). Calendar update and delete locate the event first and refuse unless exactly one event has that title and start (`event_ambiguous`, `event_not_found`), so a vague request cannot touch a different event; delete treats "already gone" as done. The reply draft addresses the sender of the matched message only, with a message id and sender validated as single tokens (no header injection), stays a draft, and a subject containing quotes or control characters never reaches the search query.
- Residual: the event or thread is identified by title/subject text, not an id, so two events at the same minute with the same title block the action rather than risk the wrong one; a reply goes to the address in `Reply-To` or `From` of the matched message, which a spoofed sender controls (the owner reads the draft before sending it from Gmail).
- Negative tests: `core/crates/jarvis-core/tests/connectors.rs::a_calendar_event_is_changed_or_deleted_only_when_exactly_one_matches_and_the_owner_approved`, `::a_mail_reply_is_stored_in_the_thread_after_approval_and_is_never_sent`, `core/crates/jarvis-core/tests/github.rs::writes_carry_exactly_the_approved_fields_and_repositories_are_private_by_default`

## Slice 57 — Workspace folder tools and specialised agents (ADR-047)
- Threat delta: JARVIS can now create, move and trash folders and files inside the owner's workspace. Every call is approved with the exact path; paths are resolved against the workspace root with symlink and `..` escapes refused at proposal; `fs.delete` is a move into `.cestino` (recoverable), `fs.move` never overwrites, and the trash folder cannot be moved or deleted through the tools. New agents add no new tool: each holds a subset of catalogued tools and the writers are a closed list checked by a test.
- Residual: the trash is never emptied by JARVIS (disk use grows until the owner clears it); a move inside the workspace can still rearrange a project the owner did not mean to touch, which is why the approval names source and destination.
- Negative tests: `core/crates/jarvis-core/tests/tools.rs::folders_are_created_moved_and_trashed_inside_the_workspace_only_after_approval`, `core/crates/jarvis-domain/src/orchestrator.rs::tests::only_the_orchestrator_is_supervised_by_the_owner_and_only_the_named_writers_may_write`

## Slice 58 — Settings requests from a paired device (ADR-048)
- Threat delta: a paired device can now send token-bearing settings requests to the Core's host. The Core never applies them: requests are validated (path absolute, no `..`, not the root; numeric Telegram ids; GitHub login charset; token length and control characters), stored as 0600 files in a 0700 inbox bounded at 8, and wait for the owner's approval in the host app, which re-applies its own checks. No response returns a token; the snapshot a device reads is published by the host app and holds no secret. A stolen or revoked device cannot change anything without the owner's click, and a revoked device is refused at the transport as before.
- Residual: the token waits in the inbox file (0600, owner uid) until the owner decides, and is removed on approval or refusal; a request left unanswered keeps its token on disk until then; an unanswered inbox blocks further requests (bounded, not silently dropped).
- Negative tests: `core/crates/jarvis-core/tests/settings.rs::settings_requests_wait_in_an_owner_only_inbox_and_nothing_is_applied`, `core/crates/jarvis-core/src/settings_svc.rs::tests::requests_are_checked_before_anything_is_written`

## Slice 59 — Windows Core: owner-only files and loopback database (ADR-049)
- Threat delta: the Core now builds for Windows. File permissions go through one module (`jarvis-crypto::fsperm`): 0600 files and 0700 directories on Unix, the per-user profile ACL on Windows, where mode bits do not exist and the exposure check cannot inspect them. PostgreSQL has no Unix sockets on Windows, so there (and only there) the Core accepts a literal loopback address (`127.0.0.1` or `::1`) with a random SCRAM password in an owner-only file; `localhost`, any other name and any non-loopback address are refused on every platform.
- Slice 2 adds the owner listener for Windows: loopback TCP (a non-loopback listener or a token shorter than 32 characters is refused), every call needs `authorization: Bearer <token>` (constant-time comparison, token random per start, written with the port to an owner-only file removed on exit); a call without it is `unauthenticated` exactly like a foreign uid on the Unix socket.
- Residual: on Windows a local process of the same user can reach the loopback port (it still needs the SCRAM password, held in a file under the profile); the keyring file is protected by the profile ACL only until a DPAPI key-encryption key is added; none of this has run on Windows yet (compiled here for `x86_64-pc-windows-gnu` only, not executed).
- Negative tests: `core/crates/jarvis-store/src/lib.rs::host_tests::a_remote_or_named_database_host_is_refused`, `core/crates/jarvis-crypto/src/fsperm.rs::tests::exposure_follows_the_mode_bits`
- Negative test (slice 2): `core/crates/jarvis-core/tests/loopback.rs::only_the_bearer_token_makes_a_loopback_caller_the_owner`
- Slices 3-5 (same ADR): the key-encryption key is sealed by DPAPI to the Windows user (another user or another machine cannot open it); the private database is initialised with SCRAM authentication and no `trust` rule, listens on 127.0.0.1 only, and the installer ships a PostgreSQL archive pinned by SHA-256. Peer sync is a new write path into memory, so it is not available to ordinary paired devices: `SyncService` exists only on the mTLS listener, requires the device to be paired as the dedicated sync principal, whose only action is `sync.exchange`, and the bundle's principal must match the device. Bundles are bounded (20 000 memories), malformed bundles are refused whole, memory is re-owned and re-sealed under the receiver's own key, and a deletion leaves a tombstone so a stale copy cannot resurrect it.
- Residual (sync): the paired Core can add, change and delete the owner's memory on this Core (it is the owner's other machine, and every change is audited as `memory.synced`/`memory.forgotten`); a compromised peer Core could poison memory on both sides until the owner revokes its device; the full exchange is O(memories).
- Negative tests (slices 3-5): `core/crates/jarvis-core/tests/sync_remote.rs::two_cores_exchange_over_mtls_and_only_the_sync_principal_may_call`, `core/crates/jarvis-core/tests/pg_local.rs::the_private_cluster_needs_its_password_and_listens_on_loopback_only`, `core/crates/jarvis-store/tests/sync.rs::two_cores_converge_and_a_deleted_memory_never_comes_back`

### Slice 60 — Keyed web search (ADR-050)

- Threat delta: `web.search` adds one registered destination (`api.tavily.com`) that needs an account key. The key lives in an owner-only file read at start (a world-readable or too short file is refused), is held only in the daemon and sent only as the bearer of the single request to the registered host; it is never in argv, logs, audit records, tool output or a synced record. The destination must be registered and enabled by the owner's notice acknowledgement; the decision is audited before any byte leaves; only the redacted search phrase (letters, digits and a few punctuation marks, at most 100 characters) is sent; redirects are not followed; the tool is `NetworkRead`, excluded from automations and goals.
- Residual: the provider sees the phrase, the owner's IP address and the account key; results are third-party text (a page may contain instructions aimed at the model): the output is reduced to title, a short snippet and the host, capped, and labelled as unverified; the model receives no link to follow and no tool turns it into an action without the gate. Free-tier terms were not verified live from the build sandbox.
- Negative test: `core/crates/jarvis-core/tests/web_search.rs::web_search_goes_out_only_when_enabled_and_carries_the_key_once`
- Negative test: `core/crates/jarvis-core/tests/web_search.rs::a_rejected_key_or_quota_is_a_stable_reason`
