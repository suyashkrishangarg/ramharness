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

### Second increment: tool history, clearing, loop guards (16 December 2026)

What changed:

- `model.call` is logged durably with the assistant text and tool calls. The next turn and a
  resumed session rebuild the exact tool transcript from the log (`TranscriptBuilder`, shared by
  the live actor and `history_from_log`). Tool results are logged in call order with the meter
  included, so the log holds exactly what the model read.
- The standard profile clears tool outputs older than the last three steps once a call's input
  passes 60% of `--context-window`. The clearing is logged as `context.reduced` and replayed
  identically. The minimal profile leaves context to the model.
- `CLAUDE.md` is read after `AGENTS.md` in each folder; the profile appends the chain to the
  system prompt.
- Loop guards (`ram-agent/src/guard.rs`): a stream whose tail is one period repeated at least 10
  times over at least 2000 bytes is stopped and cut after the first period; a failing tool call
  that recurs while nothing succeeds gets a note in its result at 3 and ends the turn at 5.
- When the `pwsh` tool resolves to Windows PowerShell 5.1, the tool description and runtime line
  say so and state that `&&` and `||` do not work; the 5.1 parse error maps to a specific
  remedy.
- The session index retries opening on `SQLITE_BUSY`; several processes sharing one root failed
  with "database is locked" before.

Live runs, all in parallel. Cloud: OpenRouter `meta/muse-ember-1.1:free`. Local: raminfer,
`Qwen3.5-2B-Q8_0`, `--ctx 16384 --parallel 2`, thinking off (the default for Qwen3.5), no
vision or speech. One run per row; not a benchmark. "Verified" means `python test_calc.py`
passes when rerun outside the harness.

| Scenario | Model | Profile | Result | Wall | Calls | Input (cached) | Output |
| --- | --- | --- | --- | --- | --- | --- | --- |
| fix calc.py | cloud | standard | verified | 7 s | 5 | 10,097 (5,572) | 383 |
| fix calc.py | cloud | minimal | verified | 6–9 s | 3 | 3,299 (1,896) | 342 |
| fix calc.py | local 2B | standard | verified | 266 s | 6 | 13,055 (10,669) | 587 |
| fix calc.py, before the PowerShell fixes | local 2B | minimal | looped on `cd x && ...` 35–51 times; ended on context overflow | 500 s | 51 | 422,522 | 5,711 |
| fix calc.py, after | local 2B | minimal | verified | 236 s | 9 | 14,370 (12,873) | 1,004 |
| two turns: run a script, then recall its output after `--resume` | cloud | standard | exact number recalled, nothing re-run | 4 s + 2 s | 3 | 5,118 (4,316) | 235 |
| same | local 2B | standard | exact number recalled, nothing re-run | 131 s + 67 s | 5 | 8,910 (5,073) | 224 |
| read five 1.4 KB files with `--context-window 6000`, list each last word | cloud | standard | correct; 2 clearings logged | 10 s | 6 | 28,840 (13,624) | 629 |
| same, before the loop guard | local 2B | standard | 2 clearings, then one reply repeated the file text without end; stopped by hand | — | 5 | — | — |
| same, after | local 2B | standard | correct; 2 clearings logged | 197 s | 6 | 28,902 (9,663) | 281 |

Observations:

- Clearing resets the provider's prompt cache from the cleared message on (cached input fell
  to 0 on the next local call). Clearing in larger batches, less often, would keep more of the
  prefix cached; to measure in the Harness Lab.
- The repetition stop is covered by unit tests; the 2B model did not loop on the rerun, so it
  has not yet fired live.
- The local 2B model is 20–40x slower than the cloud model on these tasks and needs more calls,
  but it finished every task once the shell was described correctly.

## Open

- A context-window overflow (HTTP 400) ends the turn; it should clear tool outputs and retry once.
- Model-editable context (Freehand) and summary compaction are not yet in the loop.
- Checkpoints (`ram-checkpoint`) and approvals (`ram-policy` ask mode) are not yet driven by it.
- `ramharness exec` still uses the legacy fork loop.
- A Harness Lab suite on local and cloud models is needed before any profile is called better.
