# ADR 0009 — Crash recovery: mark, reap, never replay

- **Status:** accepted
- **Date:** 28 October 2026
- **Checkpoint:** C1.6
- **Crates:** `engine/crates/ram-events`, `engine/crates/ram-core`,
  `engine/crates/ram-sandbox`, `engine/crates/ram-server`,
  `engine/crates/ram-cli`
- **Protocol:** schema 1.1, new event kinds `turn.interrupted`,
  `tool.interrupted`, `log.recovered`, `system.notice`

## Context

The engine can die at any instant: the operator kills it, the host loses power,
or a bug aborts the process. At that instant a session may have

1. a durable `turn.started` with no terminal event,
2. a durable `tool.started` with no result, and possibly a live child process,
3. a final frame that was only partly written (a torn tail), and
4. a client that will reconnect and ask to resume.

The dangerous response is to "finish" the turn: re-running a tool whose side
effect may already have happened can delete a file twice, post a comment twice
or leave a half-applied patch. The C1.6 acceptance is explicit: 100% resume in
50 trials, no orphan processes, no duplicated tool side effects, and
interrupted tools visible in the log.

A second constraint is compatibility. C1.3 committed a golden fixture for a
clean two-turn session. A clean start must keep producing exactly that payload;
recovery detail may only appear when something was actually repaired.

## Decision

### Recovery is marker-based

`SessionLog::open` reads every segment before it appends anything. It pairs
`turn.started` with terminal turn events by `turn_id`, `tool.started` with
terminal tool events by `call_id`, and `item.started` with `item.completed` by
`item_id`. Whatever has no terminal event is an interrupted item.

For the final segment only, a frame without a trailing newline is treated as a
torn tail: its bytes are measured, the file is truncated to the last complete
frame, and `sync_data` makes the truncation durable. Earlier segments are never
allowed to be torn; that is corruption, not a crash.

When the report is unclean, `open` appends, in order:

1. `turn.interrupted` for every open turn, with the original `started_seq`,
   `turn_id` and `reason: "crash"`;
2. `tool.interrupted` for every open tool, with `started_seq`, `call_id`,
   `tool` and `reason: "crash"`;
3. `tool.interrupted` for every open non-tool item (sequence number only);
4. `log.recovered`, carrying the full report.

The markers close exactly what they name, so a second open of the repaired log
sees a clean session and appends nothing. Recovery is idempotent.

### Nothing is re-executed

The actor resumes **Idle**. It does not call the provider, does not re-enter the
tool loop, and does not synthesise a `turn.completed`. A prompt that was in
flight stays unfinished in the transcript, and the model is told so. This is
the only safe default: the engine cannot know whether a side effect happened
before the process died, and asking the user is cheaper than a duplicate
delete.

### The notice is durable and visible

After `session.resumed`, an unclean resume appends one `system.notice` with
`code: "crash_recovery"`, a human-readable message and the counts. The same
text is seeded into the conversation history, so the first resumed turn's
provider request contains a `system` message saying the previous run ended
unexpectedly, that tool results are unknown, and that nothing was re-run.

`history_from_log` synthesises the notice when it sees a dangling turn or tool,
because the CLI and server call it *before* `SessionLog::open` repairs the log.
After repair, the durable `system.notice` is the source. Both paths produce the
same text from `ram_core::crash_notice`.

### Clean starts stay byte-identical

`session.started` keeps the C1.3 payload. `interrupted_turns`,
`interrupted_tools`, `unclean`, `reaped_processes` and `reap_failures` are added
to the `recovery` object only when the report is unclean. A clean session never
sees the new keys.

### Process identity, not a pid

A pid is not a durable identity: Windows reuses pids, and a crash can leave the
number pointing at an unrelated process. Every `tool.started` that launches a
process records

```json
{"pid": 1234, "created_at": 133900000000000000, "group": 1234}
```

`created_at` is the Windows creation time (100 ns units since 1601) or the
Linux `/proc/<pid>/stat` start time; `group` is the process group on Unix.
`ram_sandbox::process::reap` refuses to kill when the creation time does not
match (`RefusedPidReused`) or when the platform cannot prove it
(`RefusedUnknown`). A refusal is reported, never silently ignored.

Two mechanisms cover the two ways a tree can outlive its command:

- **The engine dies.** On Windows every `LocalBackend` command runs in a job
  object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`; the kernel kills the tree
  when the last handle closes with the process. On Unix the command starts a
  new process group, and recovery kills the group from the recorded identity.
- **The command exits but a child survives.** The backend kills the tree after
  the direct child exits and *before* joining the output readers. A grandchild
  holding stdout/stderr can no longer stall the engine.

The actor reaps every recorded process from `recovery.interrupted_tools` before
it reports ready. `reaped_processes` and `reap_failures` are part of the
recovery payload and the notice.

### Clients see the repair

`session/resume` returns a `recovery` object (the same field names as the
`session.resumed` payload) and, when unclean, a `notice` string. `ramharness run
--json` carries both on its `session` line; text mode prints the notice to
stderr. `ramharness log --json` exposes `unclean`, `interrupted_turns` and
`interrupted_tools` alongside the events.

## Consequences

- A resumed session is usable immediately and its history is honest about the
  gap. The cost is that an interrupted turn is never completed automatically;
  the user or the model must decide what to do next.
- Recovery writes to the log before the session accepts commands. A crash
  during recovery leaves the same open events, so the next open repairs again;
  markers are appended only after the report is computed, and a torn tail is
  truncated first.
- Windows reaping is per recorded process. The job object is the tree-wide
  guarantee while the engine lives; after a crash, a grandchild that was not
  itself recorded is only removed if it was in the job (it was, for
  `LocalBackend`) or in the Unix process group (it was).
- The Unix path is implemented but has not been exercised on a Unix host in
  this checkpoint. It is a blocker, not a claim.
- Reaping a pid whose creation time cannot be read is refused. On a platform
  without process creation times the operator must clean up manually rather
  than risk killing an unrelated process.

## Alternatives rejected

- **Replay the log through the tool loop.** This is exactly the duplicate-side-
  effect failure the checkpoint forbids. It also cannot reconstruct the model
  context that produced the tool call.
- **Re-run the last turn from the prompt.** Same problem, plus it would charge
  the provider twice and could produce a different answer than the user saw.
- **A heartbeat file or lock file.** It detects that the previous process died,
  but it does not identify which turn, tool or process was in flight. The log
  already has that information; a second source can disagree with it.
- **Kill by pid.** Unsafe on pid reuse. Creation time is cheap and available on
  both target platforms.
- **Mark interrupted but keep the process running.** The process may still hold
  locks or write to the workspace while the engine believes the session is
  idle. Reaping is part of resume, not an optional cleanup.

## Evidence

- `ram-core/tests/recovery.rs`: 50/50 trials. A real child process opens a
  session, records a live sleeper, syncs and blocks; the parent kills it, adds a
  torn frame on every other trial, then resumes through `SessionActor`. Every
  trial asserts one interrupted turn and tool, the three markers, one
  `system.notice`, exactly one `turn.started`/`tool.started`, no
  `turn.completed`/`tool.completed`, one side-effect line, the provider not
  called until the explicit prompt, the recorded sleeper dead, and the notice in
  the next provider request. Runtime: 3.3 s for all 50.
- `ram-events` tests cover torn-tail truncation, marker idempotence, and the
  old-log corpus.
- `ram-sandbox` tests cover job-object tree kill, reaping, pid-reuse refusal and
  identity JSON round-trip.
- `ram-server` and `ramharness-cli` tests cover `session/resume` recovery fields, the
  notice, `ramharness log --json` fields, and a full crashed-session resume through
  the binary.
