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

### Third increment: compaction, `forget`, checkpoints, approvals (16 December 2026)

What changed:

- **Summary compaction** (`ram-agent/src/compact.rs`). Before a call whose estimated input
  passes 85% of the window (standard profile), and always after a provider's context-overflow
  error (any profile, then one retry), the loop asks the model for a summary of everything
  before the current prompt plus all but the last two steps. The latest step is never
  summarized away. The conversation continues as `[system, summary, prompt, kept steps]`.
  Logged as `context.reduced` (reduction `summary`, `keep_from_call`, `trigger`) and rebuilt
  by `ram_core::apply_summary`; a test checks that replay equals what the retried call saw.
  The summarizer sees each tool output's head and tail, is told to carry an earlier summary
  forward, and runs at most four times a turn on the threshold.
- **Output cap.** One tool output is cut to about a quarter of the window (head and tail, with
  a note on how to read less); the cut text is what is logged.
- **`forget` tool** (both profiles): the model clears its own older tool outputs, keeping the
  last `keep_last` steps. Answered by the loop and logged like automatic clearing.
- **Checkpoints.** Before a turn's first write or command, the workspace is snapshotted into a
  shadow git store under `<session root>/checkpoints/<workspace key>` and `checkpoint.created`
  is logged. `ramharness rewind --session-id S [--checkpoint N] [--yes]` prints the plan and
  the shell commands it cannot undo, restores with `--yes`, and appends a system notice so the
  model learns about it on the next turn. `--no-checkpoints` turns it off.
- **Approvals.** `--permission-mode read-only|workspace-write|danger-full-access` adds the
  `ram-policy` engine. "ask" goes to the terminal in text mode (`run`), to connected clients as
  `approval/request` in `serve` (two-minute timeout), and is denied with a remedy otherwise.
  Decisions other than allow are logged as `policy.decision`. Without the flag, the sandbox
  stays the only boundary, as before.
- Policy denials add up over the turn (note at 3, stop at 5), whatever the arguments and even
  between successful calls.

Live runs, local only: raminfer `Qwen3.5-2B-Q8_0`, `--ctx 8192 --parallel 4`. The cloud runs
could not happen: OpenRouter withdrew the free Muse Ember model (HTTP 404, paid slug only), and
the free tier's 50 requests a day were used up; the cloud column is pending (next free model:
`z-ai/glm-5.3:free`).

| Scenario | Result |
| --- | --- |
| Edit `greeting.txt`, `rewind` (plan), `rewind --yes`, resume and ask | Edit made; plan "restore 1"; file back to `hello`; the resumed model read it and said the edit was undone |
| Edit under `--permission-mode read-only`, JSON mode (no approver), before the turn-wide denial count | 18 calls, edits and commands denied each time between successful reads; file unchanged |
| Same, after | 3 calls, 61 s; the model told the user it cannot write; file unchanged |
| Five 34 KB files, last word of each, minimal profile, window 8192 | Correct in 6 calls, 153 s; the model read only the file ends with shell commands, no overflow |
| Same, standard profile, before the output cap and latest-step rule | First summary swallowed the step that read `a.txt`; the model re-read it in a loop |
| Same, after both, before head-and-tail summaries | Summaries every step lost the last words; the model kept re-reading; stopped by hand |
| Same, after all fixes | Not finished in 9 min: four summaries (the cap), then the model cleared its own reads with `forget` and re-read them. Summary calls stayed bounded. A 2B model cannot hold this task in an 8k window with the file tools; the minimal profile solved it |

Observations:

- The 2B model called `forget` on its own in the read-only run.
- The repetition stop fired live for the first time, inside a summarizing call on filler text.
- A 2B model is a weak summarizer: it rewrote progress from scratch. Routing summaries to a
  stronger model is an H1 routing item.
- On this stress task the minimal profile (Freehand style) beat the standard one with the same
  2B model: it chose `Get-Content -Tail` and never filled the window. One task, one run each;
  a Harness Lab question, not a conclusion.

### Provider data on tool calls (16 December 2026)

One cloud smoke run on Google AI Studio's OpenAI-compatible endpoint (`gemini-3.5-flash-lite`)
failed on its second call: HTTP 400, "Function call is missing a thought_signature". Gemini
attaches `extra_content` (thought signatures) to each tool call and requires it back. Tool calls
now keep that field (`ModelToolCall::extra`, `TurnToolCall::extra`), log it in `model.call`,
replay it, and send it back unchanged; other providers see the plain OpenAI shape. Unit and
replay tests cover it. A live rerun on Gemini passed: three calls (glob, read, answer), the
signatures were logged and accepted, and a transient 503 was retried.

### Rate limits (16 December 2026)

Free cloud tiers answer HTTP 429 often (OpenRouter's free tier: 50 requests a day; Gemini's
per-minute quota). A 429 is now retried up to six times with its own wait: the `Retry-After`
header, else the body's Gemini `retryDelay` ("17s") or OpenRouter `X-RateLimit-Reset` (epoch
ms), else backoff of 1, 2, 4, 8, 16, then 30 seconds. A wait over two minutes (a daily quota)
is reported at once instead of hanging the turn. A unit test covers both body formats.

### `exec` on the actor (16 December 2026)

`ramharness exec` is now an alias onto the session actor (Architecture.md's convergence item):
its flags map onto `run` (`--sandbox` to the permission mode, `-C` to the workspace, `-o`,
`--ephemeral`, stdin), and the fork loop runs only with `--legacy` or a fork-only option, which
prints a note. Live on NVIDIA NIM, `exec` fixed a planted bug in `calc.py` with both
`qwen/qwen4-35b-a3b` (edit, then ran it to verify) and `nvidia/nemotron-3.5-super-vl-120b-a12b`
(read, edit), each writing its last message with `-o`; a piped-stdin `--json` turn returned the
actor schema. The Phase 2 benchmark must be rerun on this path before its numbers are cited
for the actor.

### Cloud runs on NVIDIA NIM (16 December 2026)

Every R2 scenario ran on NIM with `qwen/qwen4-35b-a3b` and
`nvidia/nemotron-3.5-super-vl-120b-a12b`, both models and all scenarios in parallel:

| Scenario | Qwen 4 35B-A3B | Nemotron 3.5 Super VL |
| --- | --- | --- |
| fix a failing test, standard profile | tests pass, 10.7 s | tests pass, 8.6 s |
| same, minimal profile | tests pass, 6.9 s | tests pass, 31.1 s |
| resume: recall a number from the earlier turn's tool output | correct | correct |
| edit, `rewind`, resume | file restored; model reports the revert | same |
| read-only permission mode | file unchanged | file unchanged |
| five 34 KB files in an 8k window (compaction) | all five last words, ~3 summaries, 94 s | same, 50.5 s |

The first Qwen batch lost three runs to NIM itself: HTTP 429 without `Retry-After` and one 502.
Rate-limit retries without a hint now wait 4, 8, 16, 30, 30 s (88 s, longer than a per-minute
window); the rerun passed every scenario, riding out a 429 that lasted four attempts.

### Benchmark rerun on the actor (16 December 2026)

The Phase 2 benchmark's 50 tasks, rerun through `exec` on the actor (`docs/phase2-gate.md`
§5a): Qwen 4 50/50, Nemotron 3.5 Super VL 50/50, Nemotron 3.5 Lightning 45/50. It found two
faults, both fixed:

- **Trust.** The server never set a project-trust decision, and `Unknown` fails closed, so
  under any permission mode every shell call was refused. `run` and `exec` now trust the
  folder they start in, as `claude -p` and `codex exec` do; `serve` keeps `Unknown`. Loop test
  `shell_runs_only_in_a_trusted_workspace`.
- **The shell's purpose.** With no shell, models said directories could not be deleted; with a
  shell some still refused ("I can't delete files"). The standard prompt now says to use the
  shell for what the file tools do not cover: running programs and tests, deleting, moving or
  copying files and directories, and git. Task 0044 (delete a directory) then passed on all
  three models.

`.env*` files stay protected for the file tools. The sandbox denies `.env*` files that exist
when the session starts, so a shell cannot read the user's secrets; a `.env*` file the model
creates during the turn is not covered (task 0045 passed that way), and holds no user secret.

### Read-only shell commands in parallel (16 December 2026)

The conflict-aware scheduler has run each step's calls since the first increment, but every
shell call claimed the whole workspace exclusively, so commands never overlapped. A command
that only reads now claims a read of its folder instead (`ram-tools/src/readonly.rs`): one
simple command (no `;`, `|`, `&`, redirection, substitution or script block) from a list of
read-only programs (`ls`, `cat`, `rg`, `Get-Content`, `git status/log/diff/show`, ...), without
flags that write or run programs (`find -delete/-exec`, `rg --pre`, `git -c`, `--output`).
Policy still classes it as a command and the sandbox is unchanged; only scheduling differs.
Live on Qwen 4: three `pwsh` reads in one step ran 892, 893 and 983 ms and finished together in
1,061 ms.

## Addendum (17 December 2026): `todo_write`

The standard profile has a `todo_write` tool, like Claude Code's TodoWrite.

- **What it takes.** The model sends the whole list each time. Each item has `content` and a
  `status` of `pending`, `in_progress` or `completed`.
- **Who answers.** The loop answers the call itself, with no sandbox and no policy, in one line:
  `Todo list saved: 3 items, 1 done, 1 pending, in progress: fix the bug.`
- **What it refuses**, each with the fix in the message:
  - more than one item in progress;
  - more than 50 items;
  - an empty item, or one over 500 bytes;
  - arguments that do not parse.
- **Where the list is kept.** It lives in the transcript, so `--resume` keeps it with no extra
  state.
  - A summary replaces those calls. So when the latest list is in the summarized part and still
    has open items, the loop appends it to the summary as a checklist before logging it, and
    replay rebuilds the same text.
  - When the latest call is in the steps that compaction keeps, it is not repeated.
- **The loop guard.** `todo_write` counts as bookkeeping in the guard, like `forget`, so it
  cannot reset the failure counts of a call that keeps failing.
- **Tests:** unit tests in `todo.rs`, and `the_todo_list_survives_a_summary_and_replays_identically`
  in `tests/loop.rs`.
- **Live check** on NIM Super VL with a two-bug fix plus a new test file: the model called
  `todo_write` 3 times and fixed both functions. The turn used 36k tokens.

## Addendum (17 December 2026): `/compact` and which message is the prompt

- **Bug found.** Compaction kept "the last user message" as the prompt, in both the loop
  (`compact::plan`) and replay (`ram_core::apply_summary`). Turn-start notes (mentioned files,
  hook context, MCP prompts, images) are user messages after the prompt, so a summary kept a
  note and summarized the user's request away. Notes are now flagged (`ChatMessage.note`,
  `TurnMessage.note`, set for every `context.note`), and both sides skip them. Test:
  `a_summary_after_a_mention_keeps_the_prompt_and_replays_identically`.
- **Second bug, same cause.** A resumed actor numbered turns by counting user messages, so notes
  raised the count and summaries lowered it (live: indexes 1, 3, 2). The server now passes the
  log's own count (`SessionConfig::with_log_history`); without one, notes are not counted. Test:
  `a_resume_numbers_turns_from_the_log_not_the_messages`. Live: the next turn was 4.
- **`/compact [focus]`.** The prompt `/compact` summarizes everything before it with the same
  `compact()` path (trigger `manual`, PreCompact matcher `manual`), adds the focus to the
  summarizer's instructions, logs `context.reduced` and ends the turn with a fixed reply and no
  further model call. With nothing to summarize it says so. Test:
  `slash_compact_summarizes_with_the_focus_and_replays_identically` (summary, focus and replay
  identity). Live on NIM Super VL: a fact read in turn 1 was compacted in turn 2 and recalled
  in turn 3 without reading the file.
- **Built-in `/init` and `/review`** are command templates (`commands::BUILT_IN`), replaced by a
  file command of the same name. Live: `/review` ran `git status` and `git diff HEAD`.

## Open

- Summaries by a separate, stronger model (H1 routing).
- Approved calls do not yet honour arguments edited by a client.
- A Harness Lab suite on local and cloud models is needed before any profile is called better.

## Addendum, 19 December 2026: `forget` keeps a note

`forget` takes an optional `note` (up to 4,000 characters): what the model still needs from the
outputs it clears, such as paths, line numbers, values or conclusions. The tool's result repeats
it as "Your note on them: ...". The result is logged like any tool result, so the note outlives
the outputs and a resume keeps it. This is "summarize, then drop": the model decides what is
worth keeping, which automatic clearing cannot do.

- **Test:** `forget_clears_older_outputs_and_replays_identically` checks the note in the
  result and that replay is unchanged.
- **Live (Gemini 3.5 Flash Lite):** the model read a 4,000-line log in two parts, found the odd
  line, and called `forget` with `keep_last: 0` and the finding in `note`. Three outputs,
  about 30,000 tokens, were cleared, and the answer was right.

## Addendum, 22 December 2026: tools that live in two places

Some programs on `PATH` only start another one the sandbox could not read, so they failed there:

- **A virtual environment's Python** starts the installation named in its `pyvenv.cfg`. That folder is now
  readable too, for environments on `PATH` and for `.venv` and `venv` in the workspace. The agent can write that
  file, so the folder must be a Python installation (interpreter and standard library together) and may
  not hold the workspace or your home.
- **rustup's `cargo` and `rustc`** start the toolchain in `~/.rustup`. It is readable, and `RUSTUP_HOME` is set.
  `~/.cargo` itself stays hidden, because it can hold a registry token.
- **Oracle's `java`** on `PATH` is a launcher that hangs in a Windows container. The JDK's own folder takes its place.

`ram-tools/tests/mxc.rs` starts each of these inside the sandbox when it is installed.
