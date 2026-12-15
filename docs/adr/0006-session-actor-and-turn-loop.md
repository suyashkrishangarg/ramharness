# ADR 0006 — Session actor and turn loop

- **Status:** accepted
- **Date:** 25 October 2026
- **Checkpoint:** C1.3
- **Crates:** `engine/crates/ram-core`
- **Log contract:** `engine/crates/ram-events`
- **Golden fixture:** `engine/crates/ram-core/testdata/golden/basic-session.jsonl`

## Context

C1.2 made the event log durable and replayable, but nothing owned a session:
`codex-exec` wrote events through `EventTap` on the fork's notification path,
and there was no bounded command path, no turn state machine, no cancellation
tree, no budgets and no subscriber fan-out with a resync story. C1.3 has to
turn one prompt into a replayable, cancellable turn while keeping exactly one
writer per session, and prove it with a fake provider and a golden session.

The checkpoint acceptance is:

1. one prompt produces a replayable transcript;
2. cancel drops every task and process;
3. a slow subscriber resyncs without losing events;
4. the golden session matches exactly.

C1.3 has no tools yet, so "process" cancellation is a C1.4 acceptance item;
this checkpoint proves task-tree cancellation and leaves a single cancellation
token tree that tool dispatch can extend.

## Decision

### One actor thread and one writer per session

`SessionActor::spawn` creates a dedicated OS thread running a current-thread
Tokio runtime. That thread opens the `SessionLog`, records `session.started`
durably and only then returns a `SessionHandle`. The log lives on the thread
and is never shared, so there is no lock on the append path and no second
writer by construction.

A process-wide registry keyed by `std::path::absolute(root)` plus the session
id rejects a second live actor for the same session with
`CoreError::SessionAlreadyOpen`. The guard is released when the actor thread
exits, including startup failure, so a clean shutdown can reopen the session.
The registry is in-process only; a cross-process file lock is deferred until
the daemon arrives in C1.5.

### Bounded command queue

`SessionHandle` submits `Prompt`, `Cancel` and `Shutdown` over a bounded
`mpsc` channel (`queue_capacity`, default 16). `submit` waits for space;
`try_submit` returns `CoreError::QueueFull`. A prompt is acknowledged only
after `turn.started` is durable and the provider task is spawned, so callers
never observe a turn id that is not in the log.

While a turn is running, a second `Prompt` is rejected with
`CoreError::TurnBusy` rather than queued. Queueing prompts behind a long turn
would hide cancellation latency and make the command bound meaningless.

### Turn state machine

```text
Idle --Prompt--> Running --provider completes--> Idle
                   |  \--Cancel--> turn.cancelled --> Idle
                   |  \--timeout--> turn.failed --> Idle
                   \--Shutdown/Drop--> turn.cancelled + session.ended(interrupted)
```

`Running` selects over, in priority order:

1. provider completion;
2. the per-turn provider event channel;
3. commands;
4. root cancellation;
5. the turn deadline (or cancellation grace deadline).

Provider output is drained from the channel before any terminal `turn.*`
event is written. This matters: a biased select can observe completion while
item events still sit in the channel. The first golden run failed on exactly
this ordering bug; the drain is now part of `close_turn`, so completion,
cancel, timeout, shutdown and drop all preserve output that preceded the
result.

### Cancellation tree

The session owns a root `CancellationToken`; each turn receives a child. A
`Cancel` command cancels only the current child. Shutdown and handle drop
cancel the root, which cancels every descendant. The provider contract
requires observing the token and dropping its own children.

A provider that ignores cancellation is aborted after `cancel_grace` (default
2 s), and the actor awaits the aborted task so the turn cannot outlive its
terminal event. Cancellation while idle is a no-op.

On drop, the actor keeps the command sender alive until the thread joins;
otherwise the actor sees an unexpected channel close and records
`channel closed` instead of the real `shutdown` cause.

### Budgets

- `max_turns` gates new turns by count.
- `max_tokens` gates new turns by cumulative reported usage.
- `max_turn_duration` is enforced by the actor with a deadline and records
  `turn.failed` with `reason = "timeout"`.

Token usage is reported at the end of a turn, so the token budget cannot
interrupt the turn that crosses it; the next prompt is rejected. Mid-stream
token enforcement needs provider-side accounting and is deferred until the
real NIM provider lands.

### Event fan-out and resync

`EventBus` publishes every appended event to a Tokio broadcast channel and to
a bounded history ring (`history_capacity`, default 4096). History is updated
before the broadcast, so a lagged subscriber can always fill the gap.

`EventStream` tracks the next expected sequence number:

- a leading gap (subscriber started late) is filled from history;
- `Lagged` fills the missing range from history;
- if the range has aged out, it fails with `HistoryUnavailable` instead of
  silently skipping events;
- durable replay of the segment is the fallback for older history.

`TurnHandle` subscribes at the current sequence, so waiting for one turn does
not depend on retaining the whole session. `subscribe()` starts at seq 0 and
is used by the slow-subscriber test.

### Provider seam

`TurnProvider` is object-safe without `async-trait`: `run_turn` returns a
boxed `Send` future. The provider streams
`TurnEvent::{ItemStarted, ItemDelta, ItemCompleted}` over a bounded channel and
receives the cancellation token. `TurnOutcome` carries the final message and
`TokenUsage`.

`TurnIdSource` is UUIDv7 in production and sequential (`turn-0001`) for golden
sessions. The source name is recorded in `session.started` so replay explains
the id shape.

### Event contract

- `session.started` — agent, provider, turn-id source, recovery report.
- `turn.started` — turn id, 1-based turn index, prompt.
- `item.started` / `item.completed` — fsynced; `item.delta` rides group commit.
- `turn.completed` — final message and usage.
- `turn.failed` — reason (`timeout`, `error`) and error text.
- `turn.cancelled` — reason (`cancel`, `provider`, `shutdown`, `channel closed`).
- `session.ended` — `closed` on clean shutdown, `interrupted` on mid-turn
  shutdown, drop or channel close; carries turn count and cumulative usage.

`ram-events::kinds` gained `TURN_FAILED`, `TURN_CANCELLED` and `ITEM_DELTA`.
Every canonical event is appended before it is broadcast.

### Golden session

`tests/support` contains a scripted fake provider with `Complete`, `Block`,
`CancelChild` and `Sleep` behaviors. `basic-session.jsonl` is a two-turn
fixture compared after replay as normalized `(seq, kind, payload)` triples.
`event_uid` (UUIDv7) and `recorded_at_ms` are the only volatile envelope
fields, so the fixture stays byte-stable across runs and machines.

## Consequences

Positive:

- The log has exactly one writer per session, enforced both structurally (the
  thread owns it) and by a registry.
- Cancellation is a single tree that tool dispatch can extend with process
  groups in C1.4.
- A slow subscriber cannot silently lose events; it either resyncs or gets a
  loud `HistoryUnavailable`.
- The golden fixture catches event ordering and payload drift, not just
  "something was logged".
- Turn ids are deterministic in tests without leaking test hooks into
  production ids.

Negative:

- A dedicated OS thread and runtime per session costs memory; fine for one
  local agent, revisited when the daemon multiplexes many sessions.
- History is bounded; very old resync ranges require durable replay.
- A second prompt is rejected rather than queued; clients must wait or cancel.
- Token budgets are coarse (next-turn gate) until provider-side accounting.
- The actor is not yet on the `ramharness exec` path; C1.5 owns that integration.

## Alternatives considered

- **Spawn a turn task per prompt with a shared `Arc<Mutex<SessionLog>>`.**
  Rejected: it makes "one writer" a convention, puts a lock on the append path
  and makes cancellation and ordering harder to reason about.
- **Unbounded command channel.** Rejected: a stalled actor would grow memory
  without bound; `QueueFull` is an honest signal.
- **Broadcast only, no history.** Rejected: a lagged subscriber would have to
  re-read the log, and during an active turn buffered events may not be
  flushed; the bounded history gives an exact in-memory resync.
- **Unbounded history.** Rejected: memory grows with session length; the log is
  the durable store.
- **`async-trait`.** Rejected: one boxed future per turn is cheap and avoids a
  dependency.
- **Multi-thread Tokio runtime per session.** Rejected: the actor is
  single-threaded by design; provider work that needs parallelism can spawn
  onto its own runtime in C1.5.
- **Put SQLite index updates on the actor path.** Rejected in C1.2 and still
  rejected: the index is auxiliary. C1.5 will register actor sessions through
  the existing `IndexWriter`.

## References

- `engine/crates/ram-core/src/actor.rs`
- `engine/crates/ram-core/src/bus.rs`
- `engine/crates/ram-core/src/provider.rs`
- `engine/crates/ram-core/src/turn_id.rs`
- `engine/crates/ram-core/tests/actor.rs`
- `engine/crates/ram-core/tests/support/mod.rs`
- `engine/crates/ram-core/testdata/golden/basic-session.jsonl`
- `engine/crates/ram-events/src/lib.rs` (`kinds`)
- `Phases.md` §5 (C1.3)
- `PROGRESS.md` §15
