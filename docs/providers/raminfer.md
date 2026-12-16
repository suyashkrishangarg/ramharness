# raminfer — default local provider

**Version:** 0.1
**Date:** 16 December 2026
**Status:** Reference. Owner decision (16 December 2026): raminfer is the default local inference engine; ramharness lets it handle inference.
**Owner:** Suyash

raminfer is the owner's Windows-first C++20 inference engine at
`C:\Users\suyash\Downloads\projects\raminfer` (GitHub `suyashkrishangarg/raminfer`). Its own
docs are the source of truth: `README.md`, `GUIDE.md` (every command and endpoint),
`ARCHITECTURE.md` (design, including planned work) and `progress.md` (verified log). This file
records what ramharness relies on and what was checked from ramharness's side.

## 1. Verified from ramharness's side (16 December 2026)

Binary `build/raminfer.exe` (built 16 December 2026), `serve -m models/Qwen3.5-4B-Q4_K_M.packed
--port 8091 --ctx 8192 --parallel 2`, on the i5-13420H, 16 GB laptop.

| Check | Result |
| --- | --- |
| `GET /health` | `{"status":"ok"}` |
| `GET /v1/models` | lists every model on disk with `n_ctx`, size and load status |
| OpenAI `/v1/chat/completions` with `tools`, non-streaming | `finish_reason: tool_calls`, one `bash` call with valid JSON arguments; usage reported |
| Same, `stream: true` | the call arrives whole in one `delta.tool_calls` chunk, then `finish_reason: tool_calls` |
| Anthropic `/v1/messages` with `tools` | `stop_reason: tool_use`, a `tool_use` block with parsed `input`; usage includes `cache_read_input_tokens` and `cache_creation_input_tokens` fields |
| OpenAI `/v1/responses` | `status: completed`, a `message` output item, usage with `cached_tokens` and `reasoning_tokens` fields |
| Prompt-prefix reuse | repeating a 290-token request: `timings.cache_n` 283, `prompt_n` 7, prompt time 144–169 ms |
| Decode speed in that run | 12–14 tokens/s (Qwen3.5-4B Q4_K_M, CPU) |

Findings for the provider adapter:

1. On the OpenAI chat route, prefix reuse shows in `timings.cache_n`, not in
   `usage.prompt_tokens_details.cached_tokens`. The ramharness token ledger must read `timings`
   when the provider is raminfer, or cache hits will be counted as fresh input.
2. The 4B model answered a Windows path request with `ls -la /tmp`. Small local models need the
   scaffolded profile: the platform, the shell and the working directory stated plainly.

## 2. Capabilities raminfer documents (not re-verified here)

From README.md and GUIDE.md as of 16 December 2026. Each is marked verified in raminfer's own
progress log; ramharness should re-check any of them before depending on it.

| Capability | How ramharness can use it |
| --- | --- |
| OpenAI chat and completions, Anthropic Messages (+ `count_tokens`), OpenAI Responses (`previous_response_id`), Ollama `/api/*` | One OpenAI-compatible adapter covers it; Anthropic route available for parity tests |
| Function calling with per-model template parsing, `tool_choice` `auto`/`none` | Native tool calls for the agent loop |
| JSON Schema, `json_object` and GBNF grammars, also with thinking on | Constrained decoding to make weak local models emit valid tool calls; no cloud harness can do this |
| `POST /apply-template` returns the exact prompt text | Prefix-stability tests for the cache-stable context layout |
| Prompt-prefix reuse, `--prompt-cache DIR` persisted across restarts (first token 70–125x sooner on a 2,700-token document) | Keep the static prefix byte-stable; a resumed session starts warm |
| `--parallel N` (default 4) slots, each keeping its own conversation cache; `--cache-ram` | Subagents run concurrently on one loaded model |
| Slot save/restore/erase (`POST /slots/0?action=save|restore|erase`) and DeltaNet state snapshots | Session fork and rewind without re-reading the prompt |
| Model switching per request (`model` field), `/v1/models` | The router can pick a local model per request |
| Old turns dropped in large steps when the context is full (`timings.dropped_messages`) | The harness must do its own compaction first and treat a non-zero `dropped_messages` as a context-engine failure |
| `reasoning_content`, thinking control (`think` low/medium/high, skip reasoning) | Map the harness's effort setting to it |
| Lossless speculative decoding: MTP head, draft model, DFlash block drafter (Qwen3.5-4B code 14.1 → 31.4 t/s) | Faster local turns at identical output |
| `/v1/embeddings` (mean or last pooling), Ollama `/api/embed` | Local embedder for `ram-rag`, no cloud call |
| Vision (`image_url`), speech to text (`/v1/audio/transcriptions`) | Screenshot and voice input for the feature layer |
| `logprobs` with up to 20 alternatives | Confidence signals for routing and verification |
| KV cache in 8 or 4 bits (`--cache-type q8_0|q4_0`) | Longer local contexts in 16 GB |
| LoRA adapters (`--lora`) | Later: harness-tuned adapters |
| MoE models larger than RAM (Qwen3.6-35B-A3B, Qwen4-35B-A3B) | The strongest local tier on this laptop, at a few tokens/s |

## 3. Planned in raminfer (ARCHITECTURE.md, not yet shipped)

- An MCP server (stdio and streamable HTTP) with `generate`, `chat`, `list_models`, `load_model`,
  `engine_status`, `snapshot_save/restore`.
- `/v1/engine/manifest`, `/v1/engine/status`, `/metrics`.
- More GPU backends (D3D12) and CUDA validation on more models.

When these ship, ramharness should use `/metrics` and `engine_status` for routing decisions
(load, free slots, tokens/s) instead of guessing.

## 4. Local models on this machine (16 December 2026)

Already in `raminfer/models` (no download needed): Qwen3.5 0.8B, 2B, 4B, 9B (with MTP heads and
DFlash drafters), Nanbeige4.3-3B, Ternary-Bonsai-2.5-27B, Qwen3.6-35B-A3B, Qwen4-35B-A3B,
Inkling-2-Mini. The working local test model for ramharness is **Qwen3.5-4B Q4_K_M**; the
9B and the 35B MoE models are the stronger tiers for later comparison runs.

## 5. Division of work

raminfer owns inference: tokenization, templates, tool-call parsing, caching, speculation,
scheduling across slots. ramharness owns the agent: context layout, tools, sandbox, policy,
routing, the event log. ramharness does not patch raminfer; gaps found here go to raminfer as
requests.
