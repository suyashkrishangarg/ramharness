# ADR 0024 — Harness variants and the evolve loop

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: a self-evolving harness, tested on a local and a cloud model)
**Owner:** Suyash

## Context

The owner wants a harness that improves itself. Published work points one way: change the
harness, not the weights. Examples are meta-agents that rewrite an agent's prompt and tools from
traces (ADAS, the Darwin-Gödel Machine, Agent Workflow Memory) and "lessons" memories built from
failed runs. The risk is just as well known: a loop that scores on the tasks it learns from
overfits, and a free-form self-edit of code is hard to audit or roll back.

Most of what matters in ramharness is already data in the `Profile`. That covers the system
prompt, the tool descriptions, the tool list, the step limit, the meter and the context
thresholds. So a change the loop proposes can be a small, typed document, not a patch.

## Decision

- **Variants** (`ram-agent::variant`, schema `ramharness.variant.v1`):
  - A JSON document, with unknown fields refused. It holds:
    - `rules`, appended as "More working rules";
    - `lessons`, appended as "Lessons from earlier runs of this harness";
    - `tool_descriptions`, which replace a tool's description;
    - `disabled_tools`;
    - `max_steps` (4–10,000), `meter`;
    - `clear_tool_outputs_at`, `compact_at` (0 = off), `keep_recent_steps`, `max_output_share`.
  - Limits keep variants small: at most 20 rules and lessons together, 600 bytes each.
  - Applying a variant refuses an unknown tool name or disabling every tool.
  - `ramharness run|exec --variant FILE` applies one. `ramharness variant-check FILE` validates
    one against this host's standard profile.
- **`ram-harness evolve`**:
  1. Score the base variant on training tasks and on held-out tasks.
  2. Each iteration writes a brief: for every failed training run, the prompt, the verifier's
     output, timeouts and errors, and the agent's last 14 steps from its trace. It also writes
     `schema.md`, the current best variant and the history of every candidate with its
     rationale and scores.
  3. **ramharness itself**, on a proposer model, reads them in that folder and writes
     `candidate.json`. `variant-check` validates it, with one retry carrying the error.
  4. A candidate must beat the best on training: more passes, or the same passes with at least
     10% fewer tokens. Only then is it scored on held-out tasks. It is promoted only if held-out
     passes do not drop.
- **`--cost`**: strong cloud models pass the whole suite with the base variant (Qwen 4 10/10,
  Nemotron 3.5 Super 15/15), so there is nothing to fix. In cost mode the loop goes on after a
  perfect training score. The brief adds a table of every run (tokens, model steps, seconds) and
  the two most expensive traces, and the proposer aims at the token tie-break.
- The history is both the proposer's memory, so it does not repeat a failed idea, and the audit
  trail. Candidates, briefs, proposer transcripts, run folders, `history.json`, `best.json` and
  `report.md` all stay in the output folder.
- **An empty reply is not an answer** (found while building the baseline). A local model
  sometimes returns no text and no tool call. The loop now asks once more (`context.note`,
  source `harness`) before ending the turn. The empty assistant message is dropped from the live
  conversation, as the log replays none.
- **Bookkeeping does not hide a loop** (found by the first evolve run). A 2B model alternated a
  failing `edit` with a no-op `forget` 18 times. Each "success" cleared the repeat guard's counts,
  so the turn ran to the 180 s timeout. Successes of `forget` and `job_output` no longer count as
  progress, so the guard now ends that turn at the 5th identical failure.
- **A missing search base is an error that says where paths start.** Models pass the workspace's
  own name (`workspace`, `workspace/hello.txt`) as a path. `glob` used to answer "no files
  matched", and `list_dir` "not_a_file … is not a directory". Both now fail with `not_found` and
  the remedy "Relative paths start at the workspace root (…); use "." for the root itself".
- **A shell `cwd` that does not exist fails** (found by the proposer). In its rationale, the
  proposer wrote that "pwsh ran with cwd C:\Windows\system32". The traces confirmed it: the model
  passed `cwd: "workspace"`, the dispatcher resolved it to a folder that does not exist, and the
  sandbox backend ran the command in `C:\Windows\system32`. The dispatcher now refuses a
  missing `cwd` before any backend runs, with the same `not_found` remedy. This bug would hit
  any model.
- **Lab runs are hermetic** (found by the Gemini proposer). Every run loaded skills from the host
  user's home folder. One of them, `trail` ("Use for ANY task…"), made Gemini spend its first
  steps on a CLI that is not installed. That was most of its 412k-token baseline on 8 tasks. A new
  variable, `RAMHARNESS_USER_HOME`, replaces the folder that user-level skills, MCP servers and
  hooks come from, and the Lab points it at each run's own folder. All loops were rerun after
  this fix; the contaminated runs are kept as `*-hostskills`.
- **NIM rate limits are retried again.** The Lab's retry check matched only the old fork's
  wording, so it missed the actor engine's 429 lines. About 16 concurrent NIM sessions on one key
  then failed whole runs. It now matches `HTTP 429` and `rate-limited` in `harness_stderr`,
  including runs that timed out while waiting.
- **`--provider gemini`** (Google's OpenAI-compatible endpoint, `GEMINI_API_KEY`) joins the
  provider families. The Lab redacts its key and the `AIza…` key shape.
- **The brief condenses traces** into model steps, results (`FAILED`/`DENIED` marked) and the final
  reply. Raw traces carry one event per streamed token, and the first version of the brief
  showed only those. It also missed failed calls, the most important evidence.
  `ram-harness evolve-brief DIR` prints a brief for any scored folder.

## Results (17 December 2026, hermetic runs)

- **Setup:** 3 iterations, with Qwen 4 (`qwen/qwen4-35b-a3b`, NIM) as the proposer. The cloud
  targets ran 8 training and 7 held-out tasks with `--cost`. The local target ran 6 training
  and 4 held-out tasks. Each task ran once per score.

| Target | Base (train / held-out) | Best | Outcome |
| --- | --- | --- | --- |
| Nemotron 3.5 Bolt e4b (NIM) | 6/8 · 7/7 | c3: 8/8 · 7/7 | c1 fixed the 2 failures; c3 kept 8/8 with 18% fewer tokens than c1 |
| Gemini 3.5 Flash Lite | 7/8 · 7/7 | c2: 8/8 · 7/7 | c1 fixed the failure; c2 cut tokens 26% on training and 20% on held-out against the base |
| Nemotron 3.5 Super VL (NIM) | 8/8 · 7/7 | base | no candidate saved 10% of tokens (best: 4%); nothing promoted |
| Qwen3.5 2B Q8 (raminfer, local) | 2/6 · 0/4 | c3: 2/6 · 1/4 | c1 tied and c2 lost; c3 routes file work through shell pipelines and keeps 2/6 with 55% fewer tokens (123k → 55k) |

- **Transfer to Qwen 4, all 15 tasks:**
  - base variant: 15/15, 168k tokens;
  - Bolt's best: 15/15, 187k tokens (this total includes one rate-limited attempt that was
    retried);
  - Gemini's best: 15/15, 147k tokens (12% fewer);
  - the 2B's best: 15/15, 154k tokens (8% fewer; one rate-limited attempt was retried).

  The evolved variants did not lose a pass on a model they were not evolved on.
- **What the proposer wrote, unprompted, across targets:**
  - `read`'s line-number prefix is not file content (2B, Bolt);
  - Windows PowerShell 5.1 traps: `>` writes UTF-16, the pipeline binds only the last
    expression, and you cannot pipe into a cast;
  - do not retype content, transform it with a shell pipeline;
  - do not glob a path the prompt already gives.

  These recur across models, so they are candidates for the default profile.
- **On the 2B a variant buys cost, not passes.** Two candidates tied or lost. The third kept
  2/6 at less than half the tokens by sending file work to shell pipelines. Most of the 2B's
  failures were a harness-level loop or a path confusion, and those got code fixes (listed
  above), not rules.
- **These are single runs.** Each task ran once per score, and run-to-run variance was not
  measured. A single promotion is weak
  evidence: the held-out gate and the Qwen 4 transfer check are what make these results usable.
  Use `--rounds 3` for decisions that matter.

## Consequences

- Self-improvement stays reviewable. A variant is a small JSON file that can be diffed, and
  promotion needs held-out evidence.
- A variant cannot change code. Loop changes, like the empty-reply nudge, are still made by hand
  from what the briefs show.
- Scores are noisy on small suites. `--rounds N` repeats each task, and the token tie-break needs
  a 10% margin.
- Local evaluation is bound by prefill speed. raminfer on this CPU prefills about 120 tokens/s
  with no batching gain at `--parallel 4`, so a 2.6k-token system prompt costs about 25 s per
  first call. Lab runs on a local model use `--jobs 1`. Smaller prompts and fewer tools are a
  real speed win locally, and the token tie-break rewards them.

## Follow-ups

- Run the loop with more rounds and a larger suite once raminfer batches prefill.
- Per-model variants chosen by the router (a variant per route).
- Promote the recurring lessons into the standard profile once a test shows they help.
  Adding two of them to the default descriptions (the `read` line-number prefix, and UTF-16 from
  `>`) was measured and reverted:
  - Bolt: 12/15 at 139k tokens, against 13/15 at 149k;
  - Qwen 4: 15/15 at 164k, against 15/15 at 168k.

  That is neutral within single-run noise. The 2B, which needs them most, is the test to run
  next, with `--rounds 3`.
- Done (17 December 2026): the brief states the fixed prompt cost (median first-call input tokens) and what 100 tokens of rules cost per run, so cost-mode candidates weigh removing text too.
