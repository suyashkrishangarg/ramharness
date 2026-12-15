# Crash recovery

A session is durable. If the engine dies mid-turn, the next `ramharness run
--resume` or `session/resume` repairs the log, reaps what the dead run left
running, and resumes **idle**. It never re-runs a turn or a tool.

The design rationale is in [ADR 0009](adr/0009-crash-recovery.md).

## What a crash leaves behind

| Evidence in the log | Meaning |
| --- | --- |
| `turn.started` with no `turn.completed` / `turn.failed` / `turn.cancelled` | A turn was in flight |
| `tool.started` with no `tool.completed` / `tool.failed` / `tool.denied` | A tool was in flight, and its side effect is unknown |
| `item.started` with no `item.completed` | A streamed item was cut off |
| A final frame without a trailing newline | The last write was torn |

## What recovery does

1. Replays every segment.
2. Truncates a torn final frame to the last complete one and makes the
   truncation durable. Earlier torn segments are treated as corruption, not as
   a crash.
3. Pairs starts with terminal events. Anything unpaired is interrupted.
4. Reaps the processes recorded by interrupted tools, refusing to kill a pid
   whose creation time no longer matches.
5. Appends durable markers, in order:
   `turn.interrupted`, `tool.interrupted` (one per tool, plus one per open
   item), then `log.recovered`.
6. Appends `session.resumed` with recovery detail and one `system.notice`.
7. Starts the session in **Idle**.

A second open of the repaired log finds nothing to repair and appends no
markers. Recovery is idempotent.

## What the client sees

`session/resume` (and therefore `ramharness run --resume`) returns:

```json
{
  "session_id": "demo",
  "turns": 1,
  "messages": 2,
  "last_seq": 3,
  "recovery": {
    "unclean": true,
    "torn_tail": true,
    "truncated_bytes": 27,
    "interrupted_items": [],
    "interrupted_turns": [
      {"started_seq": 1, "turn_id": "turn-1", "prompt": "delete the file"}
    ],
    "interrupted_tools": [
      {"started_seq": 2, "call_id": "c1", "tool": "bash", "process": {"pid": 1234, "created_at": 133900000000000000}}
    ],
    "segments": 1
  },
  "notice": "The previous run ended unexpectedly. The last turn did not finish. 1 tool(s) had started and their results are unknown; do not assume they completed and do not repeat their side effects. The session resumed idle; nothing was re-run."
}
```

On a clean start or clean resume, `recovery.unclean` is `false`, the interrupted
arrays are empty, and `notice` is `null`. A clean `session.started` payload is
byte-identical to the C1.3 golden fixture; the extra recovery keys appear only
when something was repaired.

The same notice is recorded as `system.notice` and seeded into the conversation
history as a `system` message, so the first resumed turn's provider request
contains it. The model is told that results are unknown and that nothing was
re-run, because repeating a side effect is worse than asking.

`ramharness log <id> --json` exposes the same evidence without resuming:

```json
{
  "session_id": "demo",
  "segments": 1,
  "torn_tail": true,
  "unclean": true,
  "interrupted_items": [],
  "interrupted_turns": [...],
  "interrupted_tools": [...],
  "events": [...]
}
```

## Processes

A `tool.started` that launched a process records a durable identity:

```json
{"pid": 1234, "created_at": 133900000000000000, "group": 1234}
```

- `pid` is the direct child.
- `created_at` is the Windows creation time or the Linux start time; it makes
  reaping pid-reuse-safe.
- `group` is the Unix process group, so the whole tree can be signalled at once.

Two mechanisms prevent orphans:

- **Engine death.** On Windows every command runs in a job object with
  `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, so the kernel kills the tree when the
  engine's last handle closes. On Unix the command starts a new process group;
  recovery kills it from the identity.
- **Command exit with a surviving child.** The backend kills the tree after the
  direct child exits, before joining the output readers. A grandchild cannot
  hold a pipe open and stall the engine.

`reaped_processes` counts the trees recovery killed. `reap_failures` names any
identity it refused or could not kill. A refused pid is left alone: killing an
unrelated process is worse than reporting a leftover.

## Guarantees

- **Resume always succeeds.** 50/50 trials in `ram-core/tests/recovery.rs`,
  including torn frames on half the trials.
- **No duplicated side effects.** Recovery never calls a provider and never
  enters a tool loop. The chaos test writes one side-effect line per real
  execution and asserts it stays one.
- **Interrupted work is visible.** `turn.interrupted` and `tool.interrupted` are
  in the log; `ramharness log --json` exposes them.
- **Orphans are removed or reported.** The chaos test records a live sleeper,
  kills the session, and asserts the sleeper is gone after resume.
- **A clean start is unchanged.** The C1.3 golden fixture still matches exactly.

## Limits

- The Unix process-group path is implemented but not exercised on a Unix host in
  C1.6. Treat Unix reaping as unverified until a Linux/macOS run is recorded.
- Windows 10 AppContainer, macOS Seatbelt and Linux Bubblewrap backends are not
  implemented yet; the job object and process-group mechanisms above are
  backend-independent.
- Reaping removes the recorded process and, where the OS provides it, its tree.
  A process that detached itself from the tree (a new Windows job, a new Unix
  session) cannot be found from the identity.
- Recovery does not retry a provider call and does not reconstruct a partial
  assistant message. The interrupted turn stays unfinished by design.
- There is no PTY yet; interactive tools and terminal cleanup move with the
  PTY work in a later checkpoint.
