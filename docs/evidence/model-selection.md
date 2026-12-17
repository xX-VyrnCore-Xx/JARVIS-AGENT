# NVIDIA NIM model selection — measured, 2026-12-17

Host: Linux, Python 3 + the Core's Rust tests. Key: owner's NVIDIA key via the environment proxy (never printed or stored). Script: `scripts/bench_models.py`. Data: `eval/models/nim-validation.json`.

## Method
30 examples (2 per domain) of the registered dataset's **validation** split; few-shot context (3 scenarios per domain) from the **train** split; the test split is never sent. Quality = share of gold fields reproduced exactly (zero-shot on unseen scenario vocabularies, so absolute values are low for every model); latency = median wall-clock per request; pacing 1 request / 2 s (< 40 RPM, ADR-005). Sample is small: treat the order as indicative.

## Results
| Model | Quality | Median latency | Failures | Registered |
|---|---|---|---|---|
| qwen/qwen4-35b-a3b | 0.263 | 1.7 s | 0/30 | yes |
| poolside/laguna-xs-2.1 | 0.197 | 7.7 s | 0/30 | yes |
| nvidia/nemotron-3.5-bolt-e4b | 0.184 | 0.7 s | 0/30 | yes |
| nvidia/nemotron-3-nano-omni-30b-a3b-reasoning | 0.171 | 7.8 s | 0/30 | yes (max_tokens 2500) |
| nvidia/nemotron-3.5-lightning-30b-a3b | 0.118 | 24.6 s | 0/30 | yes (max_tokens 2500) |
| thinkingmachines/inkling-2-mini | 0.105 | 2.8 s | 0/30 | yes |
| moonshotai/kimi-k3.1-pro | 0.300 | 26.8 s | **25/30 timeouts** | no (not reliable) |

Not usable with this key: `google/gemma-3-4b-it`, `google/gemma-3-12b-it`, `nvidia/nemotron-3.5-decision-8b` (HTTP 404 although listed); `minimaxai/minimax-m3.1-flash`, `nvidia/nemotron-3-ultra-550b-a55b`, `z-ai/glm-5.3-flash` (smoke-test timeouts); `thinkingmachines/inkling-2-small` and `stepfun-ai/step-5-preview` were not measured. A model being listed by `/v1/models` does not mean it is invocable.

## What changed in the Core
* `jarvis-domain::inference::route`: simple tasks rank by 10-point quality band then latency (unmeasured latency last); complex tasks rank by exact quality. Privacy, cost, quota and the local/NIM/Claude ordering are unchanged. Test: `nim_model_is_chosen_per_task_from_measured_quality_and_latency`.
* `jarvis-core --nim-models-file eval/models/nim-validation.json`: registers every measured model that answered all requests (quality x 100, measured latency) with the same key; `--nim-model` stays required and is replaced by its measured entry when present. Test: `only_fully_answering_measured_models_are_registered`.
* With these figures, complex tasks go to `qwen/qwen4-35b-a3b`; simple tasks also start there (same 20-point band top), falling back by the order above. If it fails, the gateway tries the next eligible model.

## Not verified
Real end-to-end Core run with the key and a live Postgres (no chat was sent through the Core); the router order is unit-tested only. Embedding model and voice work are not part of this change.
