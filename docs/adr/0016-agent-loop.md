# ADR 0016 — Agent loop behind the TurnProvider seam (R2, first increment)

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (implements the owner-approved R2 step, Phases.md §3.1a)
**Owner:** Suyash

## Context

Before this change `ramharness run` was text only: the `ram-core` actor sent a prompt to a
provider and logged the reply, while the tools, policy and scheduler existed only as libraries.
The only path that ran tools was the legacy Codex loop behind `ramharness exec`.

## Decision

1. The agent loop is a provider. New crate `ram-agent` implements `ram_core::TurnProvider`, so
   the actor keeps owning the log, budgets and cancellation, and the loop can be swapped like
   any other seam.
2. Seams inside the loop: `ModelClient` (wire protocol), `Profile` (prompt, tools, step budget,
   meter, as data) and `ram_tools::ToolDispatcher` (policy and sandbox).
3. Pre-spawn barrier: `TurnEvent::ToolStarted` carries a `DurableAck`. The actor writes
   `tool.started` with fsync and only then fires the ack; the loop waits for it before running
   the call. Crash recovery already reads `tool.started` (`call_id`, `tool`).
4. New event `model.call` per model call: step, usage, cached input tokens, tool-call count.
   Tool results use the existing `tool.completed`, `tool.failed` and `tool.denied`.
5. One OpenAI-compatible client (`OpenAiChatClient`) for raminfer, NIM, OpenAI, OpenRouter,
   Ollama and generic endpoints. It joins tool calls that arrive whole (raminfer) or in
   fragments (OpenAI, NIM), and reads cache hits from `usage.prompt_tokens_details` or
   raminfer's `timings.cache_n`.
6. Profiles: `minimal` (Freehand-style: platform shell only, a short runtime-only prompt) and
   `standard` (file tools plus shell, short working rules); `chat` keeps the text-only path.
   Both append a `[meter]` line after each tool step.
7. Bad calls never fail the turn: malformed JSON, tools outside the profile and policy
   refusals go back to the model as tool results with a remedy.
8. Sandbox: MXC when available, otherwise `LocalBackend` unconfined (file tools stay
   policy-checked); `RAMHARNESS_REQUIRE_SANDBOX=1` refuses to start instead. Under MXC on
   Windows the `bash` tool is not offered (ADR 0007).
9. The sandbox exposes host toolchain folders read-only (folders on PATH holding python, node,
   git, cargo, go, java, dotnet, uv, pip, deno, bun), skipping the home folder, any folder that
   contains the workspace and WindowsApps aliases. `RAMHARNESS_SANDBOX_TOOLCHAINS=0` turns
   this off. Without it the agent could not run the project's tests.

## Evidence (16 December 2026, Windows 11, MXC backend)

Tests: `ram-agent` (unit, plus two actor-level integration tests with a scripted model and the
real dispatcher and log), `ram-server`, `ram-core`, `ramharness-cli`, `ram-tools` policy tests:
all pass; clippy `-D warnings` clean on the touched crates.

Live smoke test, OpenRouter `meta/muse-ember-1.1:free`, task "fix calc.py so test_calc.py
passes, then run the tests" (one task, one run per arm; not a benchmark):

| Run | Result | Wall | Model calls | Tool runs | Input tokens (cached) | Output |
| --- | --- | --- | --- | --- | --- | --- |
| standard, before toolchain fix | fixed, could not verify (no python in sandbox) | 78 s | — | many | — | — |
| standard, after toolchain fix | fixed and verified | 12 s | — | 5 (1 bash failure) | — | — |
| standard, bash removed under MXC | fixed and verified | 11 s | 5 | 5 | 10,081 (7,492) | 428 |
| minimal | fixed and verified | 6 s | 3 | 2 | 3,313 (2,012) | 387 |

Local model runs (raminfer) are pending: the owner asked for cloud-only testing while local
models were busy.

## Open

- History carries only prompts and final replies across turns, not tool calls and results.
- Model-editable context (Freehand), compaction and the context engine are not yet in the loop.
- Checkpoints (`ram-checkpoint`) and approvals (`ram-policy` ask mode) are not yet driven by it.
- `ramharness exec` still uses the legacy fork loop.
- A Harness Lab suite on local and cloud models is needed before any profile is called better.
