# ADR 0027 — What the Lab says about routing between cloud models

**Version:** 1.0
**Date:** 17 December 2026
**Status:** Accepted (measurement; it changes the routing plan in ADR 0017 and ADR 0025)
**Owner:** Suyash

## Context

ADR 0017 planned a per-turn router: a small, fast model would take most turns, and a stronger
model would take over when the turn went badly. ADR 0025 added the routing file that such a
router would read. Before building it, we measured whether the idea pays off. The test was the
24-task coding suite (`harness/tasks/coding.json`) on four NVIDIA NIM models, all of which
start answering quickly. Every run was hermetic: `RAMHARNESS_USER_HOME`, `--jobs 1`,
`--retries 3`. Tokens are exact. They are summed from every `model.call` in each run's durable
session log (the Lab's own count was fixed during this work, see "Lab fixes"). Pass/fail comes
from `harness/tasks/coding/verify.py`. The verifier runs the shipped tests as shipped, and any
test the agent added must also pass.

## Results

| Run | Models | Passed | Median tokens/task | Mean | Total |
| --- | --- | --- | --- | --- | --- |
| `c2-super` | Nemotron 3.5 Super VL (120B, A12B) | **23/24** | **36 490** | 45 037 | **1.08 M** |
| `c3-esc` | Bolt, escalating to Super VL (3 failed calls or 12 steps) | 20/24 | 64 991 | 92 795 | 2.23 M |
| `c3-lessons` | Bolt + 4 shared lessons (variant) | 14/24 | 82 574 | 102 960 | 2.47 M |
| `c3-bolt` | Nemotron 3.5 Bolt (E4B) | 14/24 | 76 575 | 174 044 | 4.18 M |
| `c2-nano` | Nemotron 3 Nano Omni (30B, A3B, reasoning) | 15/23 | 82 003 | 118 001 | 2.71 M |

Qwen 4 (35B, A3B) also passed 24/24 when its earlier run was re-verified with the fixed verifier.

Escalation detail for `c3-esc`:

- 17 of 24 tasks escalated.
- Bolt spent 0.88 M tokens and Super VL spent 1.35 M.
- Super VL alone would have done the whole suite for 1.08 M.

Two more Bolt baselines (13/24 at 2.85 M, 13/24 at 3.24 M) agree with `c3-bolt`. Across the
three, Bolt passes about 56% of the tasks.

### Can a better trigger save escalation?

`esc_signal` replayed the session logs of 119 Bolt runs and checked which signals come before
a failure:

- **The current trigger** (any 3 failed tool calls, or more than 12 steps) fires on 39 of 50
  failures, and also on 40 of 69 passes.
- **The best single trigger found** (2 or more harness-level failures, or more than 20 steps)
  fires on 27 of 50 failures and 20 of 69 passes.

No threshold separates the two groups well. A small model's turn looks the same whether or not
it is about to fail, until it has already spent the tokens.

## Decision

- **Do not build the per-turn small-first router** for cloud coding work. Among these cloud
  models, small-first is a false economy:
  - the small model fails often enough that most turns escalate;
  - an escalated turn pays for the small model's attempt, then for the strong model restarting
    with a longer transcript.
  - The measured cost is twice the tokens of the strong model alone, with 3 fewer passes.
- **Recommend one strong, fast model as the default.**
  - Today that is Nemotron 3.5 Super VL on NIM.
  - Keep `--escalate-to` and the routing file's `escalate_to` as opt-in tools, for cases where
    the small model is free and the strong one is not (local raminfer first, cloud second).
    That trade was not measured here, because local models were reserved for the raminfer
    track.
- **Do not promote the shared lessons for Bolt.** They cut total tokens by 41% against the
  4.18 M baseline. They did not raise the pass rate (52% across two runs, against 56%).
  `Score::beats` requires more passes, or at least 10% fewer tokens at equal passes, so the
  variant was not promoted.
- **Routing still matters for fallbacks** (provider errors, queues, quota) and for summaries:
  - fallbacks keep a session alive;
  - summaries are cheap work that any model does well.
  - ADR 0017's fallback chain and the summarizer route stay as they are.

## Lab fixes made while measuring

- **Added tests no longer fail a task.** The verifier had refused any test the agent added,
  which cost Qwen 4 nine tasks. It now runs the shipped tests in a clean copy, and the agent's
  own tests must pass. Selftest: 48/48.
- **The 2000-event cap.** It dropped `turn.completed` and its usage. Deltas are wrapped as
  `{"type":"event","event":{…}}` in the exec stream; they are now unwrapped and skipped, so
  they no longer count against the cap.
- **Per-model counting.** `UsageReport.by_model` and the report's "Tokens by model" table count
  every `model.call`. The CLI result line has `usage_by_model` as well.

## Consequences

- PROGRESS "Next action" no longer lists the per-turn router.
- Measuring the local-small/cloud-strong pair is left for when raminfer is free again.
- The Lab keeps the routes and the escalation flag, so the measurement can be repeated on any
  new model pair with one command:

  ```
  ram-harness run-all --manifest harness/tasks/coding.json --routing FILE
  ```
