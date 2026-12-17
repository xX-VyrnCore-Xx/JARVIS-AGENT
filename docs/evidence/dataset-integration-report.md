# JARVIS Mixed Training Dataset v1.0 — integration and measured performance

Host: Linux x86_64, Rust 1.99 (`cargo test`, `clippy -D warnings`). **Not run:** `buf`, Swift build/tests, .NET, any real UI, real Windows 11/macOS (CI gates run them after push).

## 1. What this is — and is not

| Item | Fact |
|---|---|
| LLM fine-tuning | **None.** No model weights were changed. |
| "Trained" predictor | Naive Bayes (word, bigram, char-trigram features) fitted **only** on the train split; the type `TrainSet` refuses any non-train example. |
| "Rules" predictor | Hand-written vocabulary tables (`jarvis-domain::nlu`) derived from train + validation text. This is engineering of proprietary engines, not learning. |
| "Semantic" dedup | **Lexical** (character-trigram Jaccard, threshold 0.7, calibrated on this data). No embedding model is shipped, so true semantic dedup is not claimed. |
| Cost | Zero: all local, no paid service. |
| Policy | Authorization stays in the Core's deterministic gate; `nlu::authorization_decision` is advisory and never grants anything. |

## 2. Delivered

* `jarvis-domain::dataset`: JSONL parsing, structural + semantic validation, exact/near duplicates, cross-split leakage checks, personal-data scan (e-mail, phone, IBAN, tax code, URL credentials, secrets), content hash, ID mapping (`Real` / `NoContract`).
* `jarvis-eval::registry`: immutable versioned registry (`eval/registry`), per-file sha256 + content hash re-verified on every load, parent lineage, findings recorded.
* `jarvis-eval::bench`: baseline (pre-existing engines) vs rules vs trained, per domain, Wilson 95 % intervals over scenarios, misclassification list, regression detection, history (`eval/history/bench.jsonl`), dashboard summary (`latest.json`). The test split is scored only with `--final`.
* `jarvis-eval::feedback`: consent-gated, redacted quarantine entries; never enters a dataset automatically (library only, no CLI yet).
* Core `EvaluationService.Latest` (`system.read`, reads `--eval-dir/latest.json`), macOS AI Analytics section. **Windows tile not built.**
* `just bench` (in `just ci`): validation only, fails on regression versus the last recorded run.

## 3. Dataset facts (measured)

500 examples, 15 domains, train 350 / validation 75 / test 75; 5 paraphrases per scenario and scenarios disjoint across splits (70 / 15 / 15). Import accepted: 0 errors, 6 warnings (near-duplicates, memory example without context). Content hash `86376f32…aca86e`.
**Consequence:** each held-out split holds exactly **one scenario per domain**. Every figure below is therefore 0 % or 100 % per scenario and statistically weak (Wilson intervals are very wide).

## 4. Accuracy (field-level, per domain; `—` = no engine / not applicable)

| Domain | Baseline (pre-existing) | Rules, validation | Rules, **test** | Trained, validation (ceiling) | Trained, test |
|---|---|---|---|---|---|
| agent_routing | — | 0.60 | 0.40 | 0.00 (0.00) | 0.00 |
| autonomous_behavior | — | 1.00 | 0.00 | 0.00 | 0.00 |
| error_recovery | — | 1.00 | 0.00 | 0.00 | 0.00 |
| intent_recognition | 0.00 | 1.00 | 0.00 | 0.00 | 0.00 |
| model_routing | — | 0.80 | 1.00 | 0.00 | 0.00 |
| personalization | — | 1.00 | 0.00 | 0.80 (1.00) | 0.05 (0.50) |
| security_authorization | 0.00 | 1.00 | 0.00 | 0.00 | 0.00 |
| tool_calling | — | 0.60 | 1.00 | 0.33 (0.33) | 0.00 |
| voice_interaction | — | 1.00 | 1.00 | 0.00 | 0.00 |
| conversational_memory, entity_extraction, multi_agent_coordination, personality_identity, reasoning, task_planning | — | no engine | no engine | no label fields / 0.00 | — |

Test run: once, with `--final`, recorded (`results_sha256 03e1b9e7…fdf4cd`); nothing was tuned afterwards.

## 5. Honest reading

* Before: the existing engines score **0 %** on the only two domains they can be compared on (intent, security) — their id vocabulary (`timer.set`, …) does not match the dataset's labels.
* The rules engines look strong on validation (**optimistic**: written while looking at train + validation) but **drop to 0 % on the unseen test scenarios** in 5 of 9 domains and match only for model_routing, tool_calling, voice. Honest generalization estimate: ~3 of 9 engine domains, with n = 1 scenario each. Vocabulary rules do not generalize to unseen phrasings here.
* The trained closed-set classifier cannot predict labels of unseen scenarios (ceiling ≈ 0 except recurring field values). It is not useful as a router on this data and is **not** wired into the product.
* 6 of 15 domains have no engine in the Core: no number is invented for them.
* Only 2 of 13 dataset agents map to real Core contracts (`orchestrator`; `memory`→`keeper`); only `filesystem.list`→`fs.list` of the dataset's tools does. The rest are recorded as `NoContract` in the registry, never silently renamed.

## 6. Contamination disclosure

The assistant that wrote the rules was given the attached files, including `test.jsonl`, before writing them. Rules were written from train + validation only and no test-specific keyword was intentionally added, but the exposure cannot be undone; the test numbers are indicative, not clean. The benchmark code itself keeps the test split sealed unless `--final` is passed.

## 7. Verification

`cargo fmt`, `cargo clippy --workspace --all-targets -D warnings`: clean. Tests passed: `jarvis-domain` (117), `jarvis-eval` (unit 1, `tests/dataset.rs` 5, `tests/gate.rs` 3), `jarvis-core eval_svc` (1). Registry tamper detection, version immutability, sealed test split, determinism and regression detection are covered by `tests/dataset.rs`. The full Core integration suite (PostgreSQL) was not re-run for this change; Swift bindings must be regenerated (workflow `regen-swift-contracts.yml`) because `core.proto` changed.
