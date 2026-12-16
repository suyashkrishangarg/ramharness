# ADR 0017 — Model routing: fallback chains, summarizer, escalation (H1, first increment)

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (H1, owner direction: "local and cloud models with routing and auto routing")
**Owner:** Suyash

## Context

A session used one model for everything. Two problems showed up in the R2 benchmark reruns
(ADR 0016): free cloud tiers answer HTTP 429 under load, and a turn then waits on that one
model (up to 88 s of backoff per call) or fails; and every call, including compaction
summaries, ran on the same model whatever it cost.

## Decision

Routing lives in `ram-agent` (`route.rs`) behind the existing `ModelClient` seam, so the loop,
the log and the providers do not change shape:

- **Fallback chain** (`FallbackClient`). `--fallback ROUTE` (repeatable) lists models to try in
  order when the one before fails. A route is `provider` or `provider:model`
  (`openrouter:z-ai/glm-5.3:free`, `raminfer`). With a fallback, the primary gives up on a
  rate limit after one retry instead of six. A failed model rests for 60 s, so later calls go
  straight to the next one; when every model is resting they are tried anyway. Cancellation and
  context overflow are not fallback reasons (the loop compacts on overflow). Each attempt
  streams under its own item id.
- **Summarizer** (`--summarizer ROUTE`). Compaction summaries go to this model instead of the
  main one, so a cheap or local model can do the bookkeeping.
- **Escalation, the auto-routing cascade** (`--escalate-to ROUTE`). A turn starts on the main
  (fast, cheap) model and moves to the stronger one for the rest of the turn after 3 failed tool
  calls (errors, denials, malformed calls) or 12 steps. This is the FrugalGPT-style cascade:
  easy turns never touch the expensive model. The thresholds are a starting point; the Lab must
  tune them.
- **Served model in the log.** `model.call` now records `model: "provider:model"` for every
  step, so routing is auditable from the event log alone.

The flags exist on `run`, `exec` and `serve`.

## Evidence

Unit tests (`route.rs`): fallback answers and the failed primary rests; a rested primary is
tried again after its cool-down; overflow does not fall back; all failures are reported
together; escalation waits for its thresholds. Loop test
`a_troubled_turn_escalates_to_the_strong_model`: three failed steps on `fast`, then the
answer from `strong`, with each `model.call` naming its model.

Live (16 December 2026; local = raminfer Qwen3.5-2B Q8_0, cloud = NIM `qwen/qwen4-35b-a3b`;
four runs in parallel):

| Run | Route | Result |
| --- | --- | --- |
| local → cloud fallback | `raminfer` (server down) `--fallback nim:qwen/qwen4-35b-a3b` | tests pass, 14 s; one fallback, then all 4 calls on Qwen 4 (the dead model rested) |
| cloud → local fallback | `nim` with a model id that does not exist `--fallback raminfer` | tests pass, 73 s; all 4 calls on raminfer |
| local summarizer | Qwen 4, 8k window, five 34 KB files, `--summarizer raminfer` | all five last words; 3 summaries written by raminfer |
| cascade, no trouble | `raminfer --escalate-to nim:qwen/qwen4-35b-a3b`, fix a failing test | tests pass on raminfer alone (6 calls); never escalated |
| cascade, trouble | same, read-only mode | the 2B model invented a path (`~/scratchpad/...`) three times, was denied, and the turn moved to Qwen 4 at step 4, which read the file at once |

## Open

- Choosing the first model per turn by predicted difficulty (a learned or rule router) instead
  of a cascade; needs Lab data first.
- Cost and token meter per model across a session.
- Per-route options (context window, rate-limit patience) and a routing config file instead of
  flags.
