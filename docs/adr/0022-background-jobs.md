# ADR 0022 — Background jobs

**Version:** 1.0
**Date:** 16 December 2026
**Status:** Accepted (owner direction: Claude Code features, background tasks)
**Owner:** Suyash

## Context

Claude Code lets the model start a slow command or subagent in the background (`run_in_background`)
and keep working. Two things are needed here. Background work must not escape the sandbox, the
policy or the log. And the sandbox backends ran a command to completion and returned its output
at the end: there was no streaming process API (see "Output so far").

## Decision

- **`run_in_background: true`** is offered, in the standard profile only, on:
  - the shell tools (`bash`, `pwsh`);
  - the `task` tool (ADR 0020).

  The minimal profile decides as little as possible and offers neither the flag nor the job
  tools.
- **A background call takes the normal path up to the point where it would run:** PreToolUse
  hooks, policy, the turn's checkpoint, and the durable `tool.started` record (logged without the
  flag). Then it runs as a job (`ram-agent::jobs::Jobs`):
  - Shell: one plan through `scheduler::run` on a blocking thread, with its own `CancelToken`.
    With no `timeout_ms` set, it gets the tool's longest timeout (600 s).
  - `task`: the call future in a task, with the source's timeout.

  The call's own result is `Started in the background as job-N…`.
- **Two tools, answered by the loop:**
  - `job_output {id?, wait_secs?}`: one job's result, waiting up to 600 s for it to end. Without
    an id, it lists the session's jobs.
  - `job_stop {id}`: cancels the token or aborts the task.

  Their results are logged like any tool result, so what the model reads stays in the log.
- **Jobs belong to the session.** `Jobs` sits behind an `Arc` shared by the loop clones that run
  each turn, so a job outlives the turn that started it. Dropping the session's provider stops
  every job that is still running.
- **The model hears about endings.** The last tool result of each step lists jobs that ended
  since the model last heard (`[jobs] job-1 (…) ended: completed. Read it with job_output.`).
- **One reminder per turn.** If the model gives a final answer while jobs run, it gets one
  logged `context.note` before the answer is accepted: `[jobs] Still running: …`. This event is
  the generalized ADR 0021 `hook.feedback`, with `source` `jobs` or a hook name.
- **Output so far** (added 17 December 2026).
  - A background shell call runs with a `CancelToken` that carries an output tap: a buffer that
    keeps the last 16 KiB of output.
  - The local and AppContainer backends copy stdout and stderr into the tap as they arrive.
  - `job_output` on a running job shows the tap's last 40 lines under "Output so far", so the
    model can watch a server's log or a long build.
  - The full result is still read once the job ends.
  - The MXC backend does not stream: its API returns output when the process ends, so jobs
    under MXC show their output only at the end.

## Evidence

- **Unit tests** (`jobs.rs`):
  - A job runs on, and its result is read when it ends; reading it counts as being told.
  - Stopping calls the stop function, and endings are reported once.
  - Unknown ids are refused.
  - The background flag is added to a schema.
- **Integration** (`ram-agent/tests/jobs.rs`, real shell): a background command returns at once
  and its output is read with `job_output`. A 20 s job left running gets the reminder, and
  `job_stop` ends it: the test takes 1.5 s, so the process really stopped.
- **Server** (`ram-server/tests/subagents.rs`): a background `task` is read with `job_output`.
- **Live (16 December 2026).** A 20 s Python test script; the agent must write `pending` to
  `summary.txt` while the tests run, then the result line.
  - Qwen 4 (NIM): job-1 was started; `pending` was written during the run; the agent waited with
    `job_output`; the final file is `TESTS PASSED 12/12`. 28 s in all, against 20 s for the tests
    alone.
  - raminfer Qwen3.5-2B: correct final content in 219 s, but it mixed jobs with its own
    `… &` shell backgrounding and restarted the script (job-3). Windows PowerShell 5.1 wrote the
    file as UTF-16.
  - Worktree test: the 2B model once sent a `task` to the background instead of setting
    `isolation`, then polled `job_output` correctly while the child ran.

## Consequences

- Not done yet:
  - Streaming output for running jobs.
  - Background jobs in the minimal profile.
  - A client-side job list in `serve`.
- A one-shot `run` or `exec` that ends with jobs still running stops them; the reminder makes
  the model choose explicitly.

Streaming evidence (17 December 2026): `a_tap_keeps_the_last_bytes_and_is_shared` (ram-sandbox),
`a_running_job_shows_its_output_so_far` (jobs.rs), and the integration test
`a_running_command_shows_its_output_so_far`. That test runs a real shell through the local backend:
the command prints a line and then sleeps for 20 s, and `job_output` shows the line while the
command is still running. `appcontainer_output_reaches_the_tap_while_the_command_runs` checks the same for AppContainer:
a watcher thread sees the first line in the tap while the command is still sleeping.

## Addendum (18 December 2026): job tools appear with the first job

`job_output` and `job_stop` are sent to the model only once the session has
started a background job. Before that they do nothing, yet their schemas cost
about 185 tokens on every call. In the Lab's 52 runs on Super VL, 84% of all
input tokens were the first call's context resent at each step, and models
called neither tool in about 3,000 tool calls. The request shrinks from 13
tools (8,644 characters of schema) to 11 (7,902).

## Addendum (19 December 2026): `monitor` streams a background command

This is Claude Code's Monitor tool, done as an argument on the shell tools. `monitor: true` implies
`run_in_background`. The job's new output lines reach the model as a `monitor` note at the start of each
step: `[monitor job-N (summary)]` and then the lines. Each line is shown once. A partial line waits for
its newline or for the job to end. A step shows at most 100 lines of 2,000 characters each, and
"(N bytes of output came too fast to show)" says what was dropped. The cancel token's tap now counts
every byte it has seen, so `tapped_since(offset)` returns only what is new even after the 16 KB
window rolls. The MXC backend feeds the tap on both of its paths: the prestarted run and
`execute_cancellable`. Before this, the second path read its output only when the command ended.

Evidence: `a_tap_reads_what_came_since_an_offset` and `a_tapped_run_streams_its_output_before_it_ends`
(ram-sandbox: a watcher sees the first line while a real MXC run is still sleeping for 3 s, and sees
nothing when the tap is not passed). `a_watched_job_streams_each_line_once` (jobs unit test).
`a_monitored_command_streams_its_lines_before_each_step` (ram-agent). Live Gemini 3.5 Flash Lite run
through MXC: tick-1 and tick-2 arrived as notes while the command ran, and the rest arrived at the end.
